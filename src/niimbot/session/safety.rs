use super::*;
use crate::niimbot::simulated::{Fault, SimulatedPrinter};
use std::sync::{Arc, Mutex};

fn sample(rows: &Rows) -> Job<'_> {
    Job {
        rows,
        copies: 1,
        density: Density::for_model(3, "M3").unwrap(),
        label_type: 1,
        head_dots: 850,
        fast: false,
    }
}

fn one_row(value: u8) -> Rows {
    Rows {
        width: 8,
        rows: vec![vec![value]],
    }
}

#[tokio::test(start_paused = true)]
async fn refused_or_unanswered_starts_never_cancel_an_unidentified_job() {
    for (model, routine, start) in [
        ("D11", Routine::Paged, PrintStart::Plain),
        ("B21S", Routine::Buffered, PrintStart::Total(1)),
        (
            "M3",
            Routine::SelfDescribed,
            PrintStart::Extended(1, Quality::Best),
        ),
        (
            "M3",
            Routine::WholeImage,
            PrintStart::WholeImage(1.try_into().unwrap(), Quality::Best),
        ),
    ] {
        for occupied in [false, true] {
            let mut session = Session::new(SimulatedPrinter::new(model, routine));
            let id = session.identify().await.unwrap();
            let start = Request::PrintStart(start);
            if occupied {
                for request in [
                    Request::LabelType(1),
                    Request::Density(sample(&one_row(0)).density),
                    start.clone(),
                ] {
                    session.wire.feed(&request.frame().encode());
                }
                let mut decoder = Reassembler::default();
                let responses = decoder.push(&session.wire.drain().unwrap());
                assert_eq!(responses.last(), Some(&Frame::new(0x02, vec![1])));
            } else {
                session.wire.fault = Some(Fault::LostStartAck);
            }
            let before = session.wire.log.len();
            let failure = session
                .print(&id, &sample(&one_row(0x80)))
                .await
                .unwrap_err();
            assert!(!failure.dispatched);
            assert_eq!(
                failure.error,
                if occupied {
                    Error::Busy
                } else {
                    Error::NoAnswer("print start")
                }
            );
            let trace: Vec<_> = session.wire.log[before..].iter().map(|f| f.op).collect();
            assert_eq!(trace.iter().filter(|&&op| op == 1).count(), 1);
            assert!(
                !trace
                    .iter()
                    .any(|op| matches!(op, 0xa7 | 0x83..=0x85 | 0xda | 0xf3))
            );
            // In either case the printer still owns its original job.
            assert!(session.wire.has_active_job());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_stale_initial_cache_count_never_reaches_the_ledger_observer() {
    let mut session = Session::new(
        SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(Fault::StaleInitialCount),
    );
    let id = session.identify().await.unwrap();
    let counts = Arc::new(Mutex::new(Vec::new()));
    let observed = counts.clone();
    session.set_print_control(Some(PrintControl::new(move |n| {
        observed.lock().unwrap().push(n)
    })));
    let failure = session.print(&id, &sample(&one_row(1))).await.unwrap_err();
    assert!(!failure.dispatched);
    assert!(
        failure
            .error
            .to_string()
            .contains("complete images for only 0")
    );
    assert!(counts.lock().unwrap().is_empty());
    assert!(session.wire.log.iter().all(|frame| frame.op != 0xa7));
    assert_eq!(session.wire.printed(), 0);
}

#[tokio::test(start_paused = true)]
async fn numbered_masks_share_the_verified_stream_and_confirm_only_the_settled_first_label() {
    let mut session = Session::new(SimulatedPrinter::new("M3", Routine::WholeImage));
    let id = session.identify().await.unwrap();
    let counts = Arc::new(Mutex::new(Vec::new()));
    let observed = counts.clone();
    let control = PrintControl::new(move |n| observed.lock().unwrap().push(n));
    session.set_print_control(Some(control.clone()));
    let first = one_row(0x40);
    let second = one_row(0x20);
    session.print(&id, &sample(&first)).await.unwrap();
    session.wire.fault = Some(Fault::DisconnectBlock { after_pages: 1 });
    let failure = session.print(&id, &sample(&second)).await.unwrap_err();
    assert!(failure.dispatched);
    assert_eq!(
        failure.error,
        Error::Transport(crate::link::Error::Disconnected)
    );
    assert_eq!(counts.lock().unwrap().iter().max(), Some(&1));
    assert_eq!(session.wire.printed(), 1);
    assert_eq!(session.wire.pages.len(), 1);
    assert_eq!(session.wire.pages[0].rows, first.rows);
    assert_eq!(session.wire.log.iter().filter(|f| f.op == 0xc1).count(), 1);
    assert_eq!(session.wire.log.iter().filter(|f| f.op == 0xa7).count(), 2);
}

/// Injects a notice on its own read or immediately after the named response in that read.
struct NoticeWire {
    printer: SimulatedPrinter,
    response: u8,
    separate: bool,
    pending: bool,
}

impl Wire for NoticeWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        self.printer.send(bytes).await
    }
    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        if std::mem::take(&mut self.pending) {
            return Ok(Some(self.printer.fault_notice(7)));
        }
        let mut received = self.printer.recv(wait).await?;
        if let Some(bytes) = &mut received
            && bytes.starts_with(&[0x55, 0x55, self.response])
        {
            if self.separate {
                self.pending = true;
            } else {
                bytes.extend(self.printer.fault_notice(7));
            }
        }
        Ok(received)
    }
    async fn close(&mut self) -> Option<String> {
        self.printer.close().await
    }
}

#[tokio::test(start_paused = true)]
async fn setup_and_last_strip_notices_stop_the_next_ordinary_command() {
    for (response, next, dispatched) in
        [(0x33, 0x21, false), (0x31, 0x01, false), (0x88, 0xe3, true)]
    {
        for separate in [false, true] {
            let mut session = Session::new(NoticeWire {
                printer: SimulatedPrinter::new("M3", Routine::WholeImage),
                response,
                separate,
                pending: false,
            });
            let id = session.identify().await.unwrap();
            let failure = session
                .print(&id, &sample(&one_row(0xff)))
                .await
                .unwrap_err();
            assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
            assert_eq!(failure.dispatched, dispatched);
            assert!(session.wire.printer.violations.is_empty());
            let trace = &session.wire.printer.log;
            assert!(!trace.iter().any(|f| f.op == next));
            if !dispatched {
                assert!(
                    !trace
                        .iter()
                        .any(|f| matches!(f.op, 0x01 | 0xa7 | 0xda | 0xf3))
                );
            }
        }
    }
}

enum Interrupt {
    Stop(PrintControl),
    FailAfterPrefix,
    Overheat,
}

struct InterruptedWire {
    printer: SimulatedPrinter,
    action: Interrupt,
    closed: bool,
    started: bool,
    later_writes: usize,
    limit: usize,
    fault_sent: bool,
}

impl Wire for InterruptedWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        if self.started {
            self.later_writes += 1;
        }
        if !self.started && matches!(bytes, [0x55, 0x55, 0x83..=0x85 | 0xa7, ..]) {
            assert!(self.printer.log.iter().all(|f| f.op != 0xa7));
            self.started = true;
            match &self.action {
                Interrupt::Stop(control) => {
                    self.printer.feed(bytes);
                    assert!(
                        self.printer.log.iter().all(|f| f.op != 0xa7),
                        "strip must span writes"
                    );
                    control.request_stop();
                    return Ok(());
                }
                Interrupt::Overheat => {}
                Interrupt::FailAfterPrefix => {
                    self.printer.feed(&bytes[..7]);
                    return Err(crate::link::Error::Timeout);
                }
            }
        }
        self.printer.send(bytes).await
    }
    async fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> Result<usize, crate::link::Error> {
        let prefix = &bytes[..self.limit.min(bytes.len())];
        submitted();
        self.send(prefix).await?;
        Ok(prefix.len())
    }
    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        if self.started && !self.fault_sent && matches!(self.action, Interrupt::Overheat) {
            self.fault_sent = true;
            return Ok(Some(self.printer.fault_notice(7)));
        }
        self.printer.recv(wait).await
    }
    async fn close(&mut self) -> Option<String> {
        self.closed = true;
        if matches!(self.action, Interrupt::FailAfterPrefix) {
            return std::future::pending().await;
        }
        self.printer.close().await
    }
    fn max_write(&self) -> Option<usize> {
        // The platform accepts only a prefix of this advertised maximum.
        Some(220)
    }
}

#[tokio::test(start_paused = true)]
async fn interrupted_strip_writes_finish_the_frame_or_close_the_stream() {
    for stop in [true, false] {
        let control = PrintControl::new(|_| {});
        let mut session = Session::new(InterruptedWire {
            printer: SimulatedPrinter::new("M3", Routine::WholeImage),
            action: if stop {
                Interrupt::Stop(control.clone())
            } else {
                Interrupt::FailAfterPrefix
            },
            started: false,
            closed: false,
            later_writes: 0,
            limit: 20,
            fault_sent: false,
        });
        session.set_print_control(Some(control));
        let id = session.identify().await.unwrap();
        let rows = Rows {
            width: 256,
            rows: vec![(0..32).collect()],
        };
        let failure = timeout(
            CLOSE_LIMIT + Duration::from_secs(2),
            session.print(&id, &sample(&rows)),
        )
        .await
        .expect("even a lost close acknowledgement has a deadline")
        .unwrap_err();
        assert!(failure.dispatched);
        if stop {
            assert!(
                failure
                    .error
                    .to_string()
                    .contains("Stopped by the operator")
            );
            assert!(session.wire.later_writes >= 4);
            let trace: Vec<_> = session.wire.printer.log.iter().map(|f| f.op).collect();
            assert!(trace.ends_with(&[0xa7, 0xda, 0xa3, 0xf3]), "{trace:x?}");
            assert!(session.wire.printer.ended && session.wire.printer.violations.is_empty());
        } else {
            assert_eq!(failure.error, Error::Transport(crate::link::Error::Timeout));
            assert!(session.wire.closed);
            assert!(session.identify().await.is_err());
            assert_eq!(session.wire.later_writes, 0);
            assert!(
                !session
                    .wire
                    .printer
                    .log
                    .iter()
                    .any(|f| matches!(f.op, 0xda | 0xf3 | 0xa7))
            );
            assert_eq!(
                session.close().await.as_deref(),
                Some(crate::diag!("workflow.printer.warning.close_timeout"))
            );
        }
    }
}

/// Delivers a stale negative after the second transmission and its 89 have both arrived.
/// The actual acceptance is already waiting in the subsequent read.
struct LateRejection {
    printer: SimulatedPrinter,
    image_writes: u8,
    delayed: bool,
    delivered: bool,
}

impl Wire for LateRejection {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        self.printer.send(bytes).await?;
        if bytes.starts_with(&[0x55, 0x55, 0xa7]) {
            self.image_writes += 1;
        }
        if bytes.starts_with(&[0x55, 0x55, 0x89]) && self.image_writes == 2 && !self.delivered {
            self.delayed = true;
        }
        Ok(())
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        if std::mem::take(&mut self.delayed) {
            self.delivered = true;
            return Ok(Some(
                Frame::new(0x88, vec![0, 0, 2, 0, 0, 0, 0, 0, 77, 0, 0]).encode(),
            ));
        }
        self.printer.recv(wait).await
    }

    async fn close(&mut self) -> Option<String> {
        self.printer.close().await
    }
}

#[tokio::test(start_paused = true)]
async fn opposite_answers_after_the_replay_query_stop_before_sending_more_image() {
    let mut session = Session::new(LateRejection {
        printer: SimulatedPrinter::new("M3", Routine::WholeImage)
            .with_fault(Fault::RejectBlockOnce),
        image_writes: 0,
        delayed: false,
        delivered: false,
    });
    let id = session.identify().await.unwrap();
    let rows = one_row(0x5a);
    let failure = session.print(&id, &sample(&rows)).await.unwrap_err();
    assert!(failure.dispatched);
    assert_eq!(failure.error, strip_conflict());
    let wire = session.into_wire();
    assert!(wire.delivered);
    assert_eq!(wire.image_writes, 2);
    let after_replay: Vec<_> = wire
        .printer
        .log
        .iter()
        .rev()
        .take_while(|f| f.op != 0xa7)
        .map(|f| f.op)
        .collect();
    assert_eq!(after_replay, [0xf3, 0xa3, 0xda, 0x89]);
    assert_eq!(wire.printer.printed(), 0);
    assert!(wire.printer.pages.is_empty());
    assert!(wire.printer.violations.is_empty());
}

#[tokio::test(start_paused = true)]
async fn overheat_after_the_first_raster_write_stops_at_the_receivers_frame_boundary() {
    let rows = Rows {
        width: 64,
        rows: vec![vec![0; 8], (0..8).collect(), vec![0xff; 8]],
    };
    let blank = rows.frames(0, 3, 850)[0].frame().encode().len();
    for (name, routine, limit, at_boundary) in [
        ("M3", Routine::WholeImage, 20, false),
        ("D11", Routine::Paged, 20, false),
        ("D11", Routine::Paged, blank, true),
    ] {
        let mut session = Session::new(InterruptedWire {
            printer: SimulatedPrinter::new(name, routine),
            action: Interrupt::Overheat,
            closed: false,
            started: false,
            later_writes: 0,
            limit,
            fault_sent: false,
        });
        let id = session.identify().await.unwrap();
        let failure = session.print(&id, &sample(&rows)).await.unwrap_err();
        assert!(failure.dispatched, "{name} {limit}: {failure:?}");
        assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
        let wire = session.into_wire();
        assert!(wire.fault_sent);
        assert_eq!(wire.printer.printed(), 0);
        assert_eq!(wire.closed, !at_boundary);
        assert_eq!(wire.later_writes, usize::from(at_boundary));
        let trace: Vec<_> = wire.printer.log.iter().map(|f| f.op).collect();
        assert_eq!(trace.contains(&0xf3), at_boundary);
        assert!(
            !trace
                .iter()
                .any(|op| matches!(op, 0x85 | 0xa7 | 0xe3 | 0xda))
        );
        assert!(
            wire.printer.violations.is_empty(),
            "{:?}",
            wire.printer.violations
        );
    }
}
