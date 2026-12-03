use super::*;
use crate::Project;
use crate::niimbot::simulated::SimulatedPrinter;
use std::sync::{Arc, Mutex};

/// The receiver processes the actual command. The hook controls when and how its replies
/// reach the driver, independently of the receiver's printed count and job ownership.
type Delivery = dyn FnMut(u8, &mut SimulatedPrinter, &mut Vec<Frame>) -> Duration;

struct DelayedWire {
    printer: SimulatedPrinter,
    replies: VecDeque<(Instant, Vec<u8>)>,
    delivery: Box<Delivery>,
    fragment: Option<Fragment>,
}

enum Fragment {
    DelaySuffix(u8, usize),
    TerminalFault {
        cut: usize,
        finish: bool,
    },
    SeparateReady(u8),
    DelayNotice,
    DelayLast(u8, Duration),
    LateStatusPrefix,
    DisconnectAfter(u8),
    Disconnected,
    AmbiguousStart,
    /// Emit a prefix next to the last setup reply, or next to the final physical count.
    BeforeCommand {
        command: u8,
        delay_ms: u64,
    },
    /// An earlier job's acceptance becomes readable while the next start is still unsent.
    BeforeStart {
        empty_reads: u8,
    },
}

impl DelayedWire {
    fn new(
        printer: SimulatedPrinter,
        delivery: impl FnMut(u8, &mut SimulatedPrinter, &mut Vec<Frame>) -> Duration + 'static,
    ) -> Self {
        Self {
            printer,
            delivery: Box::new(delivery),
            fragment: None,
            replies: VecDeque::new(),
        }
    }
}

impl Wire for DelayedWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        let before = self.printer.log.len();
        self.printer.send(bytes).await?;
        if let Some(op) = self
            .printer
            .log
            .get(before..)
            .and_then(|frames| frames.last())
            .map(|f| f.op)
        {
            let mut frames = self
                .printer
                .drain()
                .map_or_else(Vec::new, |data| Reassembler::default().push(&data));
            let delay = (self.delivery)(op, &mut self.printer, &mut frames);
            if !frames.is_empty() {
                let at = Instant::now() + delay;
                let mut bytes: Vec<_> = frames.into_iter().flat_map(|f| f.encode()).collect();
                match self.fragment {
                    Some(Fragment::DelaySuffix(target, cut)) if target == op => {
                        self.fragment = None;
                        let tail = bytes.split_off(cut);
                        self.replies.push_back((at, bytes));
                        self.replies
                            .push_back((at + Duration::from_millis(750), tail));
                    }
                    Some(Fragment::TerminalFault { cut, finish }) if op == 0xf3 => {
                        self.fragment = None;
                        let db = self.printer.fault_notice(7);
                        bytes.extend(&db[..cut]);
                        self.replies.push_back((at, bytes));
                        if finish {
                            self.replies
                                .push_back((at + Duration::from_millis(100), db[cut..].to_vec()));
                        }
                    }
                    Some(Fragment::SeparateReady(target))
                        if target == op && Reassembler::default().push(&bytes).len() > 1 =>
                    {
                        self.fragment = None;
                        for frame in Reassembler::default().push(&bytes) {
                            self.replies.push_back((at, frame.encode()));
                        }
                    }
                    Some(Fragment::DelayLast(target, delay)) if op == target => {
                        let mut frames = Reassembler::default().push(&bytes);
                        let last = frames.pop().unwrap().encode();
                        self.replies
                            .push_back((at, frames.into_iter().flat_map(|f| f.encode()).collect()));
                        self.replies.push_back((at + delay, last));
                        self.fragment = None;
                    }
                    Some(Fragment::DelayNotice) if op == 0xe3 => {
                        let notice = bytes.split_off(Frame::new(0xe4, vec![1]).encode().len());
                        self.replies.push_back((at, bytes));
                        // Status polling has timed out by now. This push has no
                        // authority even while the driver is waiting for its first E0.
                        self.replies.push_back((
                            at + Duration::from_millis(5750),
                            Frame::new(0xb3, vec![0, 2, 0, 0]).encode(),
                        ));
                        self.replies
                            .push_back((at + Duration::from_secs(6), notice));
                        self.fragment = None;
                    }
                    Some(Fragment::LateStatusPrefix)
                        if op == 0xa3 && self.printer.pages.len() == 1 =>
                    {
                        self.fragment = None;
                        let mut frames = Reassembler::default().push(&bytes);
                        let adverse = frames.pop().unwrap().encode();
                        self.replies
                            .push_back((at, frames.into_iter().flat_map(|f| f.encode()).collect()));
                        self.replies
                            .push_back((at + Duration::from_millis(10), adverse[..3].to_vec()));
                        self.replies
                            .push_back((at + Duration::from_millis(80), adverse[3..].to_vec()));
                    }
                    Some(Fragment::BeforeCommand { command, delay_ms })
                        if (command == 0x01 && op == 0x21)
                            || (command == 0xf3 && op == 0xa3 && self.printer.printed() == 1) =>
                    {
                        self.fragment = None;
                        let echo =
                            Frame::new(if command == 1 { 2 } else { 0xf4 }, vec![1]).encode();
                        bytes.extend(&echo[..3]);
                        self.replies.push_back((at, bytes));
                        self.replies
                            .push_back((at + Duration::from_millis(delay_ms), echo[3..].to_vec()));
                    }
                    Some(Fragment::AmbiguousStart) if op == 1 => {
                        self.fragment = None;
                        let mut incomplete = vec![0, 0x55, 0x55, 0x7f];
                        incomplete.extend(bytes);
                        self.replies.push_back((at, incomplete));
                    }
                    _ => self.replies.push_back((at, bytes)),
                }
            }
        }
        Ok(())
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        if matches!(self.fragment, Some(Fragment::Disconnected)) {
            return Err(crate::link::Error::Disconnected);
        }
        if self.replies.is_empty()
            && wait.is_zero()
            && self.printer.log.last().is_some_and(|f| f.op == 0x21)
            && let Some(Fragment::BeforeStart { empty_reads }) = &mut self.fragment
        {
            if *empty_reads == 0 {
                self.fragment = None;
                return Ok(Some(Frame::new(0x02, vec![1]).encode()));
            }
            *empty_reads -= 1;
        }
        if let Some((at, _)) = self.replies.front()
            && *at <= Instant::now() + wait
        {
            tokio::time::sleep_until(*at).await;
            let bytes = self.replies.pop_front().map(|(_, bytes)| bytes);
            if let (Some(Fragment::DisconnectAfter(op)), Some(bytes)) = (&self.fragment, &bytes)
                && !self.printer.pages.is_empty()
                && Reassembler::default()
                    .push(bytes)
                    .iter()
                    .any(|frame| frame.op == *op)
            {
                self.fragment = Some(Fragment::Disconnected);
            }
            return Ok(bytes);
        }
        sleep(wait).await;
        Ok(None)
    }

    async fn close(&mut self) -> Option<String> {
        self.printer.close().await
    }
}

fn ticket(rows: &Rows, copies: u16) -> Job<'_> {
    Job {
        rows,
        copies,
        density: Density::for_model(3, "M3").unwrap(),
        label_type: 1,
        head_dots: 850,
        fast: false,
    }
}

fn rows() -> Rows {
    Rows {
        width: 8,
        rows: vec![vec![0x61]; 3],
    }
}

const ROUTINES: [(&str, Routine); 4] = [
    ("D11", Routine::Paged),
    ("B21S", Routine::Buffered),
    ("M3", Routine::SelfDescribed),
    ("M3", Routine::WholeImage),
];

#[tokio::test(start_paused = true)]
async fn a_reply_read_before_start_cannot_authorize_the_next_job() {
    use crate::niimbot::simulated::Fault;
    for (name, routine) in ROUTINES {
        for empty_reads in [0, 1] {
            let printer = SimulatedPrinter::new(name, routine).with_fault(Fault::LostStartAck);
            let mut wire = DelayedWire::new(printer, |_, _, _| Duration::ZERO);
            wire.fragment = Some(Fragment::BeforeStart { empty_reads });
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
            assert!(!failure.dispatched, "{name}/{routine:?}: {failure}");
            let printer = session.into_wire().printer;
            assert_eq!(printer.printed(), 0);
            assert!(
                printer.log.iter().all(|f| !matches!(
                    f.op,
                    0x03 | 0x13 | 0x83..=0x85 | 0xa7 | 0xda | 0xe3 | 0xf3
                ))
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_single_slow_start_settles_ownership_before_stop_or_a_coalesced_fault() {
    for (name, routine) in ROUTINES {
        for scenario in [
            "slow",
            "accepted fault",
            "busy fault",
            "accepted stop",
            "malformed",
        ] {
            let control = PrintControl::new(|_| {});
            let stop = control.clone();
            let wire = DelayedWire::new(
                SimulatedPrinter::new(name, routine),
                move |op, sim, frames| {
                    if op != 1 {
                        return Duration::ZERO;
                    }
                    match scenario {
                        "accepted fault" | "busy fault" => {
                            if scenario == "busy fault" {
                                frames[0].data = vec![0];
                            }
                            frames.extend(Reassembler::default().push(&sim.fault_notice(7)));
                        }
                        "accepted stop" => stop.request_stop(),
                        "malformed" => frames[0].data = vec![1, 0],
                        _ => {}
                    }
                    Duration::from_millis(700)
                },
            );
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            session.set_print_control(Some(control));
            let result = session.print(&id, &ticket(&rows(), 1)).await;
            let sim = session.into_wire().printer;
            let trace: Vec<_> = sim.log.iter().map(|f| f.op).collect();
            assert_eq!(trace.iter().filter(|&&op| op == 1).count(), 1);
            if scenario == "slow" {
                result.unwrap();
                assert_eq!(sim.printed(), 1);
            } else {
                let failure = result.unwrap_err();
                assert!(!failure.dispatched);
                if scenario.ends_with("fault") {
                    assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
                }
                assert_eq!(trace.contains(&0xda), scenario == "accepted stop");
                assert_eq!(
                    trace.contains(&0xf3),
                    matches!(scenario, "accepted fault" | "accepted stop")
                );
                if scenario == "malformed" {
                    assert!(matches!(failure.error, Error::Garbled(_)));
                }
                assert!(!trace.iter().any(|op| matches!(op, 0x83..=0x85 | 0xa7)));
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_ending_job_never_reclaims_the_printer_on_stop_or_lost_f4() {
    for (name, routine) in ROUTINES {
        for lost in [false, true] {
            let confirmed = Arc::new(Mutex::new(0));
            let count = confirmed.clone();
            let control = PrintControl::new(move |n| *count.lock().unwrap() = n);
            let stop = control.clone();
            let wire = DelayedWire::new(
                SimulatedPrinter::new(name, routine),
                move |op, _, frames| {
                    if op == 0xf3 {
                        if lost {
                            frames.clear();
                        } else {
                            stop.request_stop();
                        }
                    }
                    Duration::ZERO
                },
            );
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            session.set_print_control(Some(control));
            let result = session.print(&id, &ticket(&rows(), 1)).await;
            let sim = session.into_wire().printer;
            assert_eq!(*confirmed.lock().unwrap(), 1);
            assert_eq!(sim.printed(), 1);
            assert!(sim.ended);
            assert_eq!(result.is_err(), lost);
            assert_eq!(sim.log.iter().filter(|f| f.op == 1).count(), 1);
            assert_eq!(sim.log.iter().filter(|f| f.op == 0xf3).count(), 1);
            assert!(!sim.log.iter().any(|f| f.op == 0xda));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn malformed_and_wrong_agreement_status_cannot_confirm_a_label() {
    for (name, routine) in ROUTINES {
        let wrong_form = if routine == Routine::Paged { 8 } else { 4 };
        for len in [5, 6, 7, wrong_form] {
            let confirmed = Arc::new(Mutex::new(0));
            let count = confirmed.clone();
            let wire = DelayedWire::new(
                SimulatedPrinter::new(name, routine),
                move |op, sim, frames| {
                    if op == 0xa3 && !sim.pages.is_empty() {
                        let mut data = vec![0; len];
                        data[1] = 1;
                        if let Some(fault) = data.get_mut(6) {
                            *fault = 7;
                        }
                        *frames = vec![Frame::new(0xb3, data)];
                    }
                    Duration::ZERO
                },
            );
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            session.set_print_control(Some(PrintControl::new(move |n| *count.lock().unwrap() = n)));
            let failure = session.print(&id, &ticket(&rows(), 3)).await.unwrap_err();
            assert!(failure.dispatched);
            assert_eq!(*confirmed.lock().unwrap(), 0);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn post_cancel_counts_settle_in_the_saved_ledger_even_if_status_reports_a_fault() {
    for mode in ["status", "fault status", "notices"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reserved.peelwell");
        let mut project = Project::demo();
        let approval = project.approve(0).unwrap();
        project.record_sent(approval, 3).unwrap();
        project.save(&path).unwrap();
        let path_for_observer = path.clone();
        let control = PrintControl::new(move |n| {
            let mut stored = Project::load(&path_for_observer).unwrap();
            let prior = stored.approvals[0].confirmed;
            assert!(n >= prior);
            stored.record_confirmed(approval, n - prior).unwrap();
            stored.save(&path_for_observer).unwrap();
        });
        let stop = control.clone();
        let printer = if mode == "notices" {
            let mut sim = SimulatedPrinter::new("D11", Routine::Paged);
            sim.profile.notices_instead_of_status = true;
            sim
        } else {
            SimulatedPrinter::new("M3", Routine::WholeImage)
        };
        let mut first_cancel_status = true;
        let wire = DelayedWire::new(printer, move |op, sim, frames| {
            if mode == "notices" {
                match op {
                    0xe3 => {
                        frames.retain(|f| f.op != 0xe0 || f.u16_at(0) == Some(1));
                        stop.request_stop();
                    }
                    0xda => frames.push(Frame::new(0xe0, vec![0, 2])),
                    0xf3 => frames.push(Frame::new(0xe0, vec![0, 3])),
                    _ => {}
                }
            } else if op == 0xa3 && !sim.cancelled && frames.iter().any(|f| f.u16_at(0) == Some(1))
            {
                // Another physical copy comes out before the printer sees DA. Its fresh
                // post-cancel status is the first time the host learns about this label.
                for _ in 0..2 {
                    sim.feed(&Request::Status.frame().encode());
                    assert!(sim.drain().is_some());
                }
                assert_eq!(sim.printed(), 2);
                stop.request_stop();
            } else if op == 0xa3 && sim.cancelled && mode == "fault status" && first_cancel_status {
                first_cancel_status = false;
                frames[0].data[6] = 7;
                let mut preceding = frames[0].clone();
                preceding.data[..2].copy_from_slice(&1u16.to_be_bytes());
                preceding.data[6] = 0;
                frames.insert(0, preceding);
            }
            Duration::ZERO
        });
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.set_print_control(Some(control));
        let failure = session.print(&id, &ticket(&rows(), 3)).await.unwrap_err();
        assert!(failure.dispatched);
        assert_eq!(
            failure.cleanup,
            (mode == "fault status").then_some(Error::Printer(PrinterFault(7)))
        );
        let sim = session.into_wire().printer;
        let settled = Project::load(&path).unwrap();
        let proof = &settled.approvals[0];
        assert_eq!(proof.confirmed, sim.printed());
        assert_eq!(
            proof.segments[0].pending(),
            if mode == "notices" { 0 } else { 1 }
        );
        let trace: Vec<_> = sim
            .log
            .iter()
            .skip_while(|f| f.op != 0xda)
            .map(|f| f.op)
            .collect();
        if mode == "notices" {
            assert_eq!(trace, [0xda, 0xf3]);
        } else if mode == "fault status" {
            assert_eq!(trace, [0xda, 0xa3, 0xa3, 0xa3, 0xf3]);
        } else {
            assert_eq!(trace, [0xda, 0xa3, 0xa3, 0xf3]);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn conflicting_start_answers_never_grant_ownership_and_later_faults_are_surfaced() {
    for first in [0, 1] {
        let wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |op, _, frames| {
                if op == 1 {
                    *frames = vec![
                        Frame::new(2, vec![first]),
                        Frame::new(2, vec![1 - first]),
                        Frame::new(0xe0, vec![0]),
                        Frame::new(0xdb, vec![7]),
                        Frame::new(0xdb, vec![2]),
                    ];
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let outcome = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
        assert!(!outcome.dispatched);
        assert!(matches!(outcome.error, Error::Garbled(_)));
        assert_eq!(outcome.notices, [PrinterFault(7), PrinterFault(2)]);
        assert!(
            session
                .wire
                .printer
                .log
                .iter()
                .all(|f| !matches!(f.op, 0xa7 | 0xda | 0xe3 | 0xf3))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn identification_faults_survive_a_healthy_heartbeat_until_the_first_job() {
    let mut injected = false;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, _, frames| {
            if op == 0xaf && !injected {
                injected = true;
                frames.extend([
                    Frame::new(0xdb, vec![7]),
                    Frame::new(0xb3, vec![0, 0, 0, 0, 0, 8, 2, 0]),
                    Frame::new(0x88, vec![0, 0, 1, 0, 0, 0, 0, 0, 8, 1, 0]),
                ]);
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    assert_eq!(id.notice, Some(PrinterFault(7)));
    assert_eq!(id.live.unwrap().cover_open, Some(false));
    let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert!(!failure.dispatched);
    assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
    assert_eq!(failure.notices, [PrinterFault(2), PrinterFault(1)]);
    assert!(
        session
            .wire
            .printer
            .log
            .iter()
            .all(|f| !matches!(f.op, 0x01 | 0x21 | 0x23 | 0xa7))
    );
    let id = session.identify().await.unwrap();
    assert_eq!(id.notice, None);
    session.print(&id, &ticket(&rows(), 1)).await.unwrap();
    assert_eq!(session.wire.printer.printed(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_late_heartbeat_preserves_cover_and_paper_faults_before_any_image() {
    for (name, routine, heartbeat) in [
        ("D11", Routine::Paged, Frame::new(0xdd, vec![0; 10])),
        (
            "M3",
            Routine::WholeImage,
            Frame::new(0xd9, vec![0, 0, 3, 0, 1, 1]),
        ),
    ] {
        let wire = DelayedWire::new(
            SimulatedPrinter::new(name, routine),
            move |op, sim, frames| {
                if op == 0x13 {
                    sim.fault_notice(1);
                    frames.push(heartbeat.clone());
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
        assert!(!failure.dispatched);
        assert_eq!(failure.error, Error::Printer(PrinterFault::COVER_OPEN));
        assert_eq!(
            failure.notices.contains(&PrinterFault::NO_PAPER),
            routine == Routine::WholeImage
        );
        assert!(
            session
                .wire
                .printer
                .log
                .iter()
                .all(|f| !matches!(f.op, 0x83..=0x85 | 0xa7 | 0xe3))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_page_notice_cannot_confirm_copies_on_a_status_counted_routine() {
    for (name, routine) in ROUTINES
        .into_iter()
        .filter(|(_, r)| *r != Routine::Paged)
        .chain([("B21", Routine::Paged)])
    {
        let wire = DelayedWire::new(SimulatedPrinter::new(name, routine), |op, sim, frames| {
            match op {
                0xe3 | 0xf3 => frames.push(Frame::new(0xe0, vec![0, 3])),
                0xa3 if !sim.pages.is_empty() => {
                    let status = frames.iter_mut().find(|f| f.op == 0xb3).unwrap();
                    status.data[..2].copy_from_slice(&[0, 0]);
                    frames.extend(Reassembler::default().push(&sim.fault_notice(7)));
                }
                _ => {}
            }
            Duration::ZERO
        });
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.set_print_control(Some(PrintControl::new(|count| {
            panic!("stale page notice confirmed {count}")
        })));
        let failure = session.print(&id, &ticket(&rows(), 3)).await.unwrap_err();
        assert!(failure.dispatched);
        assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
        assert!(session.wire.printer.ended);
    }
}

#[tokio::test(start_paused = true)]
async fn a_tagged_terminal_refusal_retains_the_job_until_its_bounded_retry() {
    use crate::niimbot::simulated::Fault;
    for (name, routine) in ROUTINES {
        let wire = DelayedWire::new(
            SimulatedPrinter::new(name, routine).with_fault(Fault::RefuseEndOnce),
            |op, sim, frames| {
                if op == 0xf3 {
                    let tries = sim.log.iter().filter(|f| f.op == op).count();
                    assert_eq!(frames[0].data, [u8::from(tries == 2)]);
                    assert_eq!(sim.has_active_job(), tries == 1);
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.print(&id, &ticket(&rows(), 1)).await.unwrap();
        let sim = &session.wire.printer;
        assert_eq!(sim.printed(), 1);
        assert!(sim.ended && !sim.cancelled);
        assert_eq!(sim.log.iter().filter(|f| f.op == 0xf3).count(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn a_fault_split_across_query_deadlines_still_stops_the_page() {
    for op in [0xdb, 0x88] {
        let mut first = true;
        let mut wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |request, sim, frames| {
                if request == 0x89 && first {
                    first = false;
                    let fault = sim.fault_notice(7);
                    if op == 0xdb {
                        frames.splice(0..0, Reassembler::default().push(&fault));
                    } else {
                        frames[0].data[9] = 7;
                    }
                }
                Duration::ZERO
            },
        );
        wire.fragment = Some(Fragment::DelaySuffix(0x89, 4));
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
        assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
        assert!(failure.dispatched);
        assert_eq!(
            session
                .wire
                .printer
                .log
                .iter()
                .filter(|f| f.op == 0x89)
                .count(),
            1,
            "a partial fault must finish before another query"
        );
        assert!(!session.wire.printer.log.iter().any(|f| f.op == 0xe3));
    }
}

#[tokio::test(start_paused = true)]
async fn a_partial_outer_frame_cannot_grant_start_ownership_on_a_live_deadline() {
    let mut wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        |_, _, _| Duration::ZERO,
    );
    wire.fragment = Some(Fragment::AmbiguousStart);
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert!(!failure.dispatched);
    assert_eq!(failure.error, Error::Transport(crate::link::Error::Timeout));
    assert!(session.wire.printer.has_active_job());
    assert!(
        session
            .wire
            .printer
            .log
            .iter()
            .all(|f| !matches!(f.op, 0xa7 | 0xda | 0xe3 | 0xf3))
    );
}

#[tokio::test(start_paused = true)]
async fn split_earlier_acceptance_cannot_start_or_close_a_new_job() {
    for (name, routine) in ROUTINES {
        for command in [1, 0xf3] {
            for delay_ms in [750, 6000] {
                let mut wire = DelayedWire::new(
                    SimulatedPrinter::new(name, routine),
                    move |op, _, replies| {
                        if op == command {
                            replies.clear();
                        }
                        Duration::ZERO
                    },
                );
                wire.fragment = Some(Fragment::BeforeCommand { command, delay_ms });
                let mut session = Session::new(wire);
                let id = session.identify().await.unwrap();
                let error = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
                let wire = session.into_wire();
                assert!(wire.fragment.is_none());
                assert_eq!(error.dispatched, command == 0xf3);
                assert_eq!(wire.printer.printed(), u32::from(command == 0xf3));
                let trace = wire.printer.log;
                assert_eq!(
                    trace.iter().filter(|f| f.op == command).count(),
                    usize::from(delay_ms < 5000)
                );
                assert!(!trace.iter().any(|f| f.op == 0xda));
                if command == 1 {
                    assert!(
                        !trace
                            .iter()
                            .any(|f| matches!(f.op, 0x13 | 0xa7 | 0xf3 | 0x83..=0x85))
                    );
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn untagged_error_on_either_side_of_start_acceptance_preserves_the_job() {
    for (name, routine) in ROUTINES {
        for leading in [false, true] {
            for split in [false, true] {
                let mut printer = SimulatedPrinter::new(name, routine);
                printer.profile.stray_not_supported = Some(1);
                let mut wire = DelayedWire::new(printer, move |op, _, frames| {
                    if op == 1 {
                        assert_eq!(frames.iter().map(|f| f.op).collect::<Vec<_>>(), [0, 2]);
                        if !leading {
                            frames.reverse();
                        }
                    }
                    Duration::ZERO
                });
                if split {
                    wire.fragment = Some(Fragment::DelaySuffix(1, 8));
                }
                let mut session = Session::new(wire);
                let id = session.identify().await.unwrap();
                session.print(&id, &ticket(&rows(), 1)).await.unwrap();
                assert_eq!(session.wire.printer.printed(), 1);
                assert_eq!(
                    session
                        .wire
                        .printer
                        .log
                        .iter()
                        .filter(|f| f.op == 1)
                        .count(),
                    1
                );
                assert!(session.wire.printer.ended);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn untagged_replies_cannot_hide_connection_setup_or_job_confirmations() {
    for stray in [Frame::new(0, vec![1]), Frame::new(0xc4, vec![0])] {
        let wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |_, _, frames| {
                if !frames.is_empty() {
                    frames.insert(0, stray.clone());
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let control = PrintControl::new(|_| {});
        session.set_print_control(Some(control.clone()));
        session.print(&id, &ticket(&rows(), 1)).await.unwrap();
        let printer = session.into_wire().printer;
        assert_eq!(printer.printed(), 1);
        assert_eq!(control.last.load(std::sync::atomic::Ordering::Acquire), 1);
        for command in [0xc1, 0xa5, 0x23, 0x21, 0x01, 0xe3, 0xf3] {
            assert_eq!(
                printer.log.iter().filter(|f| f.op == command).count(),
                1,
                "{command:02x}"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_first_querys_late_rejection_during_the_second_query_leaves_the_strip_pending() {
    for (name, routine) in ROUTINES {
        let image = routine == Routine::WholeImage;
        let query = if image { 0x89 } else { 0x86 };
        let mut first_answer = None;
        let mut printer = SimulatedPrinter::new(name, routine);
        if image {
            printer.fault = Some(crate::niimbot::simulated::Fault::RejectBlockOnce);
        } else {
            printer.profile.reject_first_batch = true;
        }
        let wire = DelayedWire::new(printer, move |op, _, replies| {
            if op != query {
                return Duration::ZERO;
            }
            let current = replies.pop().unwrap();
            assert_eq!(current.u16_at(0), Some(0));
            if let Some(late) = first_answer.take() {
                // The replay was accepted. Its own answer is lost; only query one's answer arrives.
                assert_eq!(current.data[2], 1);
                replies.push(late);
            } else {
                assert_eq!(current.data[2], 2);
                // A spontaneous rejection arrives 100 ms into the first query's wait.
                replies.push(current.clone());
                first_answer = Some(current);
            }
            Duration::from_millis(100)
        });
        let counts = Arc::new(Mutex::new(None));
        let saved = counts.clone();
        let mut control = PrintControl::new(|_| {});
        control.set_checkpoint(move |value| {
            *saved.lock().unwrap() = Some(value);
            Ok(())
        });
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.set_print_control(Some(control.clone()));
        let raster = Rows {
            width: 8,
            rows: vec![vec![0x61]],
        };
        let failure = session.print(&id, &ticket(&raster, 1)).await.unwrap_err();
        assert!(failure.dispatched);
        assert_eq!(
            failure.error,
            Error::Refused(if image {
                crate::diag!("printer.protocol.strip_refused")
            } else {
                crate::diag!("printer.protocol.step.image_rows")
            })
        );
        let receiver = session.into_wire().printer;
        let commands: Vec<_> = receiver
            .log
            .iter()
            .filter(|f| matches!(f.op, 0xa7 | 0x83..=0x86 | 0x89))
            .map(|f| (f.op == query, f.u16_at(0).unwrap()))
            .collect();
        assert_eq!(commands, [(false, 0), (true, 0), (false, 0), (true, 0)]);
        assert_eq!((receiver.printed(), control.observed()), (0, 0));
        let counts = counts.lock().unwrap().unwrap();
        assert_eq!((counts.confirmed, counts.pending), (0, 1));
    }
}

#[tokio::test(start_paused = true)]
async fn settled_strip_acceptance_does_not_mask_the_next_strips_rejection() {
    use crate::niimbot::simulated::Fault;
    let mut previous = None;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |command, printer, replies| {
            if command == 0x89 {
                let ack = reply::ImageAck::parse(&replies[0]).unwrap();
                match (ack.index, ack.answer) {
                    (0, BatchAnswer::Received) => {
                        previous = Some(replies[0].clone());
                        printer.fault = Some(Fault::RejectEveryBlock);
                    }
                    (1, BatchAnswer::SendAgain) => {
                        replies.insert(0, previous.take().unwrap());
                        printer.fault = None;
                    }
                    _ => {}
                }
            }
            Duration::ZERO
        },
    );
    let raster = Rows {
        width: 472,
        rows: vec![vec![0xa3; 59]; 72],
    };
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.print(&id, &ticket(&raster, 1)).await.unwrap();
    let printer = session.into_wire().printer;
    let indices: Vec<_> = printer
        .log
        .iter()
        .filter(|f| f.op == 0xa7)
        .map(|f| f.u16_at(0).unwrap())
        .collect();
    assert_eq!(indices, [0, 1, 1]);
    assert_eq!(printer.printed(), 1);
    assert_eq!(printer.pages[0].rows, raster.rows);
}

#[tokio::test(start_paused = true)]
async fn a_malformed_start_reply_cannot_mask_acceptance_or_establish_ownership() {
    use crate::niimbot::simulated::Fault;
    for answer in [Some(true), Some(false), None] {
        for split in [false, true] {
            let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage);
            if answer == Some(false) {
                for request in [
                    Request::LabelType(1),
                    Request::Density(ticket(&rows(), 1).density),
                    Request::PrintStart(PrintStart::WholeImage(
                        1.try_into().unwrap(),
                        Quality::Best,
                    )),
                ] {
                    printer.feed(&request.frame().encode());
                }
                assert_eq!(
                    Reassembler::default()
                        .push(&printer.drain().unwrap())
                        .last(),
                    Some(&Frame::new(2, vec![1]))
                );
            } else if answer.is_none() {
                printer.fault = Some(Fault::LostStartAck);
            }
            let malformed = Frame::new(2, vec![]);
            let cut = malformed.encode().len();
            let mut wire = DelayedWire::new(printer, move |op, _, frames| {
                if op == 1 {
                    assert_eq!(frames.first().and_then(Frame::first), answer.map(u8::from));
                    frames.insert(0, malformed.clone());
                }
                Duration::ZERO
            });
            if split {
                wire.fragment = Some(Fragment::DelaySuffix(1, cut));
            }
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            let begin = session.wire.printer.log.len();
            let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
            let expected = if answer == Some(false) {
                Error::Busy
            } else {
                Error::Garbled(crate::diag!("printer.protocol.print_start"))
            };
            assert_eq!(failure.error, expected);
            assert!(!failure.dispatched);
            assert!(failure.cleanup.is_none(), "{failure}");
            let printer = session.into_wire().printer;
            assert_eq!(printer.has_active_job(), answer != Some(true));
            let trace: Vec<_> = printer.log[begin..]
                .iter()
                .map(|f| f.op)
                .skip_while(|&op| op != 1)
                .collect();
            if answer == Some(true) {
                assert_eq!(trace, [1, 0xda, 0xa3, 0xf3]);
            } else {
                assert_eq!(trace, [1]);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn malformed_notice_before_a_later_start_acceptance_still_closes_the_owned_job() {
    let malformed = ROUTINES.map(|(name, routine)| {
        (
            name,
            routine,
            Frame::new(0xd9, vec![1]),
            Error::Garbled(crate::diag!("printer.protocol.step.status")),
        )
    });
    let early_count = (
        "D11",
        Routine::Paged,
        Frame::new(0xe0, vec![0, 1]),
        Error::Job(crate::diag!(
            "printer.protocol.count_ahead",
            reported = 1,
            copies = 1,
            possible = 0
        )),
    );
    for (name, routine, notice, expected) in malformed.into_iter().chain([early_count]) {
        let cut = notice.encode().len();
        let mut wire = DelayedWire::new(
            SimulatedPrinter::new(name, routine),
            move |op, _, frames| {
                if op == 1 {
                    frames.insert(0, notice.clone());
                }
                Duration::ZERO
            },
        );
        wire.fragment = Some(Fragment::DelaySuffix(1, cut));
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
        assert_eq!(failure.error, expected);
        assert!(!failure.dispatched);
        assert!(failure.cleanup.is_none(), "{failure}");
        let printer = session.into_wire().printer;
        assert!(!printer.has_active_job());
        let controls: Vec<_> = printer
            .log
            .iter()
            .filter_map(|f| matches!(f.op, 1 | 0xda | 0xa3 | 0xf3).then_some(f.op))
            .collect();
        assert_eq!(controls, [1, 0xda, 0xa3, 0xf3]);
    }
}

#[tokio::test(start_paused = true)]
async fn stop_during_stock_or_density_leaves_the_printer_without_a_job() {
    for (name, routine) in ROUTINES {
        for setter in [0x21, 0x23] {
            let control = PrintControl::new(|_| {});
            let stop = control.clone();
            let wire = DelayedWire::new(SimulatedPrinter::new(name, routine), move |op, _, _| {
                if op == setter {
                    stop.request_stop();
                }
                Duration::ZERO
            });
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            session.set_print_control(Some(control));
            let error = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
            assert!(!error.dispatched);
            let log = session.wire.printer.log;
            assert_eq!(log.last().unwrap().op, setter);
            assert!(
                !log.iter()
                    .any(|f| matches!(f.op, 1 | 0x13 | 0xa7 | 0xe3 | 0xda | 0xf3))
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_fresh_preflight_heartbeat_clears_a_closed_lid_but_must_be_complete() {
    for mode in ["closed", "notice", "truncated"] {
        let mut reads = 0;
        let wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |op, _, frames| {
                if op == 0xdc && frames.first().is_some_and(|f| f.op == 0xd9) {
                    reads += 1;
                    if reads == 1 {
                        frames[0].data[4] = 1;
                        if mode == "notice" {
                            frames.push(Frame::new(0xdb, vec![7]));
                        }
                    } else if mode == "truncated" {
                        frames[0].data.truncate(5);
                    }
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        assert_eq!(id.live.unwrap().cover_open, Some(true));
        let outcome = session.print(&id, &ticket(&rows(), 1)).await;
        if mode == "closed" {
            outcome.unwrap();
            assert_eq!(session.wire.printer.printed(), 1);
        } else {
            let error = outcome.unwrap_err();
            assert!(!error.dispatched);
            if mode == "notice" {
                assert_eq!(error.error, Error::Printer(PrinterFault(7)));
            } else {
                assert!(matches!(error.error, Error::Garbled(_)));
            }
            assert!(
                session
                    .wire
                    .printer
                    .log
                    .iter()
                    .all(|f| !matches!(f.op, 0x23 | 0x21 | 1 | 0xa7))
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn late_identification_and_nonterminal_batch_receipts_complete_each_routine() {
    for (name, routine) in ROUTINES {
        let mut queried = 0;
        let wire = DelayedWire::new(
            SimulatedPrinter::new(name, routine),
            move |op, _, frames| {
                if op == 0x13 {
                    frames.extend([
                        Frame::new(0x49, vec![1, 1]),
                        Frame::new(0xb4, vec![0, 220]),
                        Frame::new(0x1b, vec![0]),
                    ]);
                }
                if matches!(op, 0x86 | 0x89) {
                    queried += 1;
                    if queried == 1 {
                        frames[0].data[2] = 3;
                    }
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.print(&id, &ticket(&rows(), 1)).await.unwrap();
        let sim = session.wire.printer;
        assert_eq!(sim.printed(), 1);
        assert_eq!(
            sim.log
                .iter()
                .filter(|f| matches!(f.op, 0x86 | 0x89))
                .count(),
            2
        );
        assert_eq!(sim.pages[0].rows, rows().rows);
    }
}

#[tokio::test(start_paused = true)]
async fn contradictory_counts_with_a_fault_settle_only_after_an_independent_read() {
    let mut injected = false;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, sim, frames| {
            if op == 0xa3 && sim.printed() == 1 && !injected {
                injected = true;
                assert!(!sim.fault_notice(7).is_empty());
                frames[0].data[6] = 7;
                let mut preceding = frames[0].clone();
                preceding.data[..2].fill(0);
                preceding.data[6] = 0;
                frames.insert(0, preceding);
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let count = Arc::new(Mutex::new(Vec::new()));
    let seen = count.clone();
    session.set_print_control(Some(PrintControl::new(move |n| {
        seen.lock().unwrap().push(n)
    })));
    let failure = session.print(&id, &ticket(&rows(), 3)).await.unwrap_err();
    assert!(failure.dispatched);
    assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
    assert_eq!(session.wire.printer.printed(), 1);
    assert_eq!(*count.lock().unwrap(), [1]);
}

#[tokio::test(start_paused = true)]
async fn a_fault_receipt_for_the_completed_image_settles_its_physical_count() {
    let mut fault_reported = false;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, sim, frames| {
            if op == 0xa3 && sim.printed() == 1 && !fault_reported {
                fault_reported = true;
                let fault = sim.fault_notice(7);
                assert!(!fault.is_empty());
                *frames = vec![Frame::new(0x88, vec![0, 0, 1, 0, 1, 0, 0, 0, 8, 7, 0])];
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let count = Arc::new(Mutex::new(Vec::new()));
    let seen = count.clone();
    session.set_print_control(Some(PrintControl::new(move |n| {
        seen.lock().unwrap().push(n)
    })));
    let error = session.print(&id, &ticket(&rows(), 3)).await.unwrap_err();
    assert!(error.dispatched);
    assert_eq!(error.error, Error::Printer(PrinterFault(7)));
    assert_eq!(session.wire.printer.printed(), 1);
    assert_eq!(*count.lock().unwrap(), [1]);
}

#[tokio::test(start_paused = true)]
async fn a_jammed_printers_accepted_end_never_confirms_a_lone_positive_fault_receipt() {
    let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage);
    printer.profile.jammed = true;
    let wire = DelayedWire::new(printer, |op, sim, frames| {
        if op == 0xa3 && !sim.pages.is_empty() {
            sim.fault_notice(7);
            *frames = vec![Frame::new(0x88, vec![0, 0, 1, 0, 1, 0, 0, 0, 8, 7, 0])];
        }
        if op == 0xf3 {
            assert_eq!(frames, &[Frame::new(0xf4, vec![1])]);
        }
        Duration::ZERO
    });
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let control = PrintControl::new(|_| {});
    session.set_print_control(Some(control.clone()));
    let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert!(failure.dispatched);
    assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
    assert!(session.wire.printer.ended);
    assert_eq!(session.wire.printer.printed(), 0);
    assert_eq!(control.observed(), 0);
}

#[tokio::test(start_paused = true)]
async fn paged_copies_reply_and_final_pause_match_the_printer_while_buffered_rows_start_directly() {
    for (name, routine) in ROUTINES {
        let mut checked = None;
        let wire = DelayedWire::new(
            SimulatedPrinter::new(name, routine),
            move |op, _, frames| {
                if op == 0x15 {
                    frames[0].data = vec![0];
                }
                if op == 0x86 {
                    checked = Some(Instant::now());
                }
                if op == 0xe3 && routine == Routine::Paged {
                    assert!(checked.unwrap().elapsed() >= Duration::from_millis(500));
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.print(&id, &ticket(&rows(), 1)).await.unwrap();
        let sim = session.wire.printer;
        assert_eq!(sim.printed(), 1);
        if matches!(routine, Routine::SelfDescribed | Routine::Buffered) {
            let mut ops = sim.log.iter().map(|f| f.op).skip_while(|op| *op != 0x13);
            assert_eq!(ops.next(), Some(0x13));
            assert!(matches!(ops.next(), Some(0x83..=0x85)));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_split_old_heartbeat_cannot_clear_an_open_lid_for_a_silent_preflight() {
    let mut reads = 0;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, _, frames| {
            if op == 0xdc && frames.first().is_some_and(|f| f.op == 0xd9) {
                reads += 1;
                if reads == 1 {
                    frames[0].data[4] = 1;
                } else {
                    frames.clear();
                }
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    assert_eq!(id.live.unwrap().cover_open, Some(true));
    let old = Frame::new(0xd9, vec![0, 0, 3, 0, 0, 0]).encode();
    let now = Instant::now();
    session.wire.replies.push_back((now, old[..3].to_vec()));
    session
        .wire
        .replies
        .push_back((now + Duration::from_millis(100), old[3..].to_vec()));
    let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert!(!failure.dispatched);
    assert_eq!(failure.error, Error::Printer(PrinterFault::COVER_OPEN));
    assert!(
        session
            .wire
            .printer
            .log
            .iter()
            .all(|f| !matches!(f.op, 0x23 | 0x21 | 1 | 0xa7))
    );
}

#[tokio::test(start_paused = true)]
async fn an_unsolicited_positive_split_across_a_silent_index_query_still_settles_its_image() {
    let printer = SimulatedPrinter::new("M3", Routine::WholeImage)
        .with_fault(crate::niimbot::simulated::Fault::UnsolicitedAck);
    let mut wire = DelayedWire::new(printer, |op, _, replies| {
        if op == 0x89 {
            replies.clear();
        }
        Duration::ZERO
    });
    wire.fragment = Some(Fragment::DelaySuffix(0xa7, 3));
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.print(&id, &ticket(&rows(), 1)).await.unwrap();
    let wire = session.into_wire();
    assert!(wire.fragment.is_none());
    assert_eq!(wire.printer.printed(), 1);
    assert_eq!(wire.printer.pages[0].rows, rows().rows);
    assert_eq!(wire.printer.log.iter().filter(|f| f.op == 0x89).count(), 0);
    assert_eq!(wire.printer.log.iter().filter(|f| f.op == 0xa7).count(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_unrelated_answer_cannot_preempt_a_single_write_start() {
    for extra in [Frame::new(0xc4, vec![0]), Frame::new(0x77, vec![1])] {
        let mut wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |op, _, frames| {
                if op == 1 {
                    frames.insert(0, extra.clone());
                }
                Duration::ZERO
            },
        );
        wire.fragment = Some(Fragment::DelaySuffix(1, 8));
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.print(&id, &ticket(&rows(), 1)).await.unwrap();
        assert!(session.wire.printer.ended);
        assert_eq!(session.wire.printer.printed(), 1);
        assert_eq!(
            session
                .wire
                .printer
                .log
                .iter()
                .filter(|f| f.op == 1)
                .count(),
            1
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_busy_notice_cannot_authorize_a_second_page_end() {
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        |op, _, replies| {
            if op == 0xe3 {
                *replies = vec![Frame::new(0xc4, vec![0])];
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let err = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert!(err.dispatched);
    assert_eq!(err.error, Error::Busy);
    let sim = session.wire.printer;
    assert_eq!(sim.log.iter().filter(|f| f.op == 0xe3).count(), 1);
    assert!(sim.violations.is_empty());
}

#[tokio::test(start_paused = true)]
async fn terminal_fault_prefixes_and_opposite_end_replies_never_settle_as_success() {
    for finish in [true, false] {
        for cut in 1..Frame::new(0xdb, vec![7]).encode().len() {
            let mut wire = DelayedWire::new(
                SimulatedPrinter::new("M3", Routine::WholeImage),
                |_, _, _| Duration::ZERO,
            );
            wire.fragment = Some(Fragment::TerminalFault { cut, finish });
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            let count = PrintControl::new(|_| {});
            session.set_print_control(Some(count.clone()));
            let failed = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
            assert!(failed.dispatched);
            if finish {
                assert_eq!(failed.error, Error::Printer(PrinterFault(7)));
            } else {
                assert_eq!(failed.error, Error::Transport(crate::link::Error::Timeout));
            }
            assert_eq!(count.last.load(std::sync::atomic::Ordering::Acquire), 1);
            assert_eq!(
                session
                    .wire
                    .printer
                    .log
                    .iter()
                    .filter(|f| f.op == 0xf3)
                    .count(),
                1
            );
            assert!(!session.wire.printer.log.iter().any(|f| f.op == 0xda));
        }
    }
    for answer in [0, 1] {
        let wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |op, _, frames| {
                if op == 0xf3 {
                    *frames = [answer, 1 - answer]
                        .map(|v| Frame::new(0xf4, vec![v]))
                        .into();
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        assert!(
            session
                .print(&id, &ticket(&rows(), 1))
                .await
                .unwrap_err()
                .dispatched
        );
        assert_eq!(
            session
                .wire
                .printer
                .log
                .iter()
                .filter(|f| f.op == 0xf3)
                .count(),
            1
        );
        assert!(!session.wire.printer.log.iter().any(|f| f.op == 0xda));
    }
}

#[tokio::test(start_paused = true)]
async fn conflicting_capacity_readings_require_new_room_before_the_following_strip() {
    for separate in [false, true] {
        let mut polls = 0;
        let mut wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |op, sim, frames| {
                let strips = sim.log.iter().filter(|f| f.op == 0xa7).count();
                if op == 0x89 && strips == 1 {
                    frames[0].data[7..9].fill(0);
                }
                if op == 0xa3 && strips == 1 {
                    polls += 1;
                    if polls == 1 {
                        let mut low = frames[0].clone();
                        low.data[4..6].fill(0);
                        frames.push(low);
                    }
                }
                if op == 0xa7 && strips == 2 {
                    assert_eq!(polls, 2, "the first poll included an adverse reading");
                }
                Duration::ZERO
            },
        );
        if separate {
            wire.fragment = Some(Fragment::SeparateReady(0xa3));
        }
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let raster = Rows {
            width: 472,
            rows: vec![vec![0x31; 59]; 72],
        };
        session.print(&id, &ticket(&raster, 1)).await.unwrap();
        assert_eq!(session.wire.printer.pages[0].rows, raster.rows);
        assert_eq!(session.wire.printer.printed(), 1);
        assert!(session.wire.fragment.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn conflicting_preflight_heartbeats_keep_the_lid_open_in_either_order() {
    for separate in [false, true] {
        for first in [0, 1] {
            let mut reads = 0;
            let mut wire = DelayedWire::new(
                SimulatedPrinter::new("M3", Routine::WholeImage),
                move |op, _, frames| {
                    if op == 0xdc && frames[0].op == 0xd9 {
                        reads += 1;
                        if reads == 2 {
                            frames[0].data[4] = first;
                            let mut other = frames[0].clone();
                            other.data[4] = 1 - first;
                            frames.push(other);
                        }
                    }
                    Duration::ZERO
                },
            );
            if separate {
                wire.fragment = Some(Fragment::SeparateReady(0xdc));
            }
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
            assert_eq!(failure.error, Error::Printer(PrinterFault::COVER_OPEN));
            assert!(!failure.dispatched);
            assert!(
                !session
                    .wire
                    .printer
                    .log
                    .iter()
                    .any(|f| matches!(f.op, 0x23 | 0x21 | 1 | 0xa7))
            );
            assert!(session.wire.fragment.is_none());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn negotiated_twenty_and_two_hundred_twenty_byte_image_writes_both_wait_eighteen_ms() {
    struct TimedBle {
        printer: SimulatedPrinter,
        limit: u16,
        strip: bool,
        writes: Vec<(Instant, usize)>,
    }
    impl Wire for TimedBle {
        async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
            self.strip |= bytes.starts_with(&[0x55, 0x55, 0xa7]);
            if self.strip {
                self.writes.push((Instant::now(), bytes.len()));
            }
            let n = self.printer.log.len();
            self.printer.send(bytes).await?;
            if self.printer.log[n..].iter().any(|f| f.op == 0xa7) {
                self.strip = false;
            }
            Ok(())
        }
        async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
            self.printer.recv(wait).await
        }
        async fn close(&mut self) -> Option<String> {
            self.printer.close().await
        }
        fn max_write(&self) -> Option<usize> {
            Some(usize::from(self.limit))
        }
    }
    let mut random = 173819u32;
    let raster = Rows {
        width: 472,
        rows: (0..55)
            .map(|_| {
                (0..59)
                    .map(|_| {
                        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                        random.to_be_bytes()[0]
                    })
                    .collect()
            })
            .collect(),
    };
    for limit in [20, 220] {
        let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage);
        printer.profile.write_size = Some(limit);
        let mut session = Session::new(TimedBle {
            printer,
            limit,
            strip: false,
            writes: vec![],
        });
        let id = session.identify().await.unwrap();
        assert_eq!(id.write_size, Some(limit));
        session.print(&id, &ticket(&raster, 1)).await.unwrap();
        assert_eq!(session.wire.printer.pages[0].rows, raster.rows);
        let writes = session.wire.writes;
        assert!(writes.len() > 2);
        for pair in writes.windows(2) {
            assert_eq!(pair[0].1, usize::from(limit));
            assert_eq!(pair[1].0 - pair[0].0, Duration::from_millis(18));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_page_end_acknowledgement_is_settled_by_physical_count_without_replay() {
    for (name, routine) in ROUTINES {
        let wire = DelayedWire::new(SimulatedPrinter::new(name, routine), |op, _, frames| {
            if op == 0xe3 {
                frames.retain(|frame| frame.op != 0xe4);
            }
            Duration::ZERO
        });
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.print(&id, &ticket(&rows(), 1)).await.unwrap();
        assert_eq!(session.wire.printer.printed(), 1);
        assert_eq!(session.wire.printer.pages[0].rows, rows().rows);
        assert_eq!(
            session
                .wire
                .printer
                .log
                .iter()
                .filter(|f| f.op == 0xe3)
                .count(),
            1
        );
        assert!(!session.wire.printer.log.iter().any(|f| f.op == 0xda));
    }
}

#[tokio::test(start_paused = true)]
async fn a_status_prefix_arriving_during_publication_quiet_keeps_an_unprinted_copy_uncredited() {
    let mut sim = SimulatedPrinter::new("M3", Routine::WholeImage);
    sim.profile.jammed = true;
    let mut first = true;
    let mut wire = DelayedWire::new(sim, move |op, sim, frames| {
        if op == 0xa3 && !sim.pages.is_empty() {
            assert_eq!(sim.printed(), 0);
            if first {
                first = false;
                let mut stale = frames[0].clone();
                stale.data[..2].copy_from_slice(&1u16.to_be_bytes());
                frames.insert(0, stale);
            } else {
                frames.extend(Reassembler::default().push(&sim.fault_notice(7)));
            }
        }
        Duration::ZERO
    });
    wire.fragment = Some(Fragment::LateStatusPrefix);
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.set_print_control(Some(PrintControl::new(|n| {
        panic!("credited {n} without a physical copy")
    })));
    let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
    assert!(failure.dispatched);
    assert!(session.wire.fragment.is_none());
    assert_eq!(session.wire.printer.printed(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_lone_indexed_count_requires_confirmation_if_the_link_drops_before_status() {
    for (index, counts, fault, expected) in [
        (1, vec![1], 0, 1),
        (1, vec![1], 7, 1),
        (0, vec![1], 0, 0),
        (1, vec![1, 0], 0, 0),
        (1, vec![0, 1], 7, 0),
    ] {
        let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage);
        printer.profile.jammed = expected == 0;
        let mut wire = DelayedWire::new(printer, move |op, sim, frames| {
            if op == 0xa3 && !sim.pages.is_empty() && sim.printed() == expected {
                *frames = counts
                    .iter()
                    .map(|&n| Frame::new(0x88, vec![0, index, 1, 0, n, 0, 0, 0, 8, fault, 0]))
                    .collect();
            }
            Duration::ZERO
        });
        wire.fragment = Some(Fragment::DisconnectAfter(0x88));
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let count = PrintControl::new(|_| {});
        session.set_print_control(Some(count.clone()));
        let raster = Rows {
            width: 472,
            rows: vec![vec![0x63; 59]; 70],
        };
        let failure = session.print(&id, &ticket(&raster, 1)).await.unwrap_err();
        assert!(failure.dispatched);
        assert_eq!(
            failure.error,
            Error::Transport(crate::link::Error::Disconnected)
        );
        if fault != 0 {
            assert!(failure.notices.contains(&PrinterFault(fault)));
        }
        assert_eq!(session.wire.printer.printed(), expected);
        assert_eq!(
            count.last.load(std::sync::atomic::Ordering::Acquire),
            0,
            "a receipt alone cannot establish the printed count"
        );
        assert!(matches!(
            session.wire.fragment,
            Some(Fragment::Disconnected)
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn a_decreasing_page_notice_before_publication_cannot_credit_the_higher_count() {
    let mut wire = DelayedWire::new(
        SimulatedPrinter::new("D11", Routine::Paged),
        |op, sim, frames| {
            if op == 0xe3 {
                assert_eq!(sim.printed(), 0);
                frames.extend([Frame::new(0xe0, vec![0, 2]), Frame::new(0xe0, vec![0, 0])]);
            }
            Duration::ZERO
        },
    );
    wire.fragment = Some(Fragment::DisconnectAfter(0xe0));
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.set_print_control(Some(PrintControl::new(|n| {
        panic!("published {n} copies which never printed")
    })));
    let failure = session.print(&id, &ticket(&rows(), 2)).await.unwrap_err();
    assert!(failure.dispatched);
    assert_eq!(
        failure.error,
        Error::Transport(crate::link::Error::Disconnected)
    );
    assert_eq!(session.wire.printer.printed(), 0);
    assert!(matches!(
        session.wire.fragment,
        Some(Fragment::Disconnected)
    ));
}

#[tokio::test(start_paused = true)]
async fn conflicting_identity_replies_in_either_order_block_identification_before_setup() {
    for (command, reply_op) in [
        (0xc1, 0xc2),
        (0xa5, 0xb5),
        (0xaf, 0xbf),
        (0x40, 0x48),
        (0x40, 0x49),
        (0x40, 0x4c),
        (0xa4, 0xb4),
        (0xdc, 0xde),
        (0x1a, 0x1b),
    ] {
        for reverse in [false, true] {
            for separate in [false, true] {
                let mut printer = if reply_op == 0xde {
                    SimulatedPrinter::new("D11", Routine::Paged)
                } else {
                    SimulatedPrinter::new("M3", Routine::WholeImage)
                };
                printer.profile.write_size = Some(220);
                if reply_op == 0x1b {
                    printer = printer.with_roll(1, 100, 1);
                }
                let mut wire = DelayedWire::new(printer, move |op, _, frames| {
                    if op == command && frames.first().is_some_and(|frame| frame.op == reply_op) {
                        let mut different = frames[0].clone();
                        match reply_op {
                            0xc2 => different.data = vec![0x5a],
                            0xbf => {
                                let width = different
                                    .data
                                    .windows(4)
                                    .position(|value| value == [10, 2, 3, 0x52])
                                    .unwrap();
                                different.data[width + 3] = 0x60;
                            }
                            0xb5 => different.data[12] = 1,
                            0xde => different.data[5] ^= 1,
                            _ => different.data[0] ^= 1,
                        }
                        frames.push(different);
                        if reverse {
                            frames.reverse();
                        }
                    }
                    Duration::ZERO
                });
                if separate {
                    wire.fragment = Some(Fragment::SeparateReady(command));
                }
                let mut session = Session::new(wire);
                let error = session.identify().await.unwrap_err();
                assert!(matches!(error, Error::Job(_)), "{reply_op:02x}: {error}");
                assert_eq!(session.wire.printer.log.last().unwrap().op, command);
                assert!(
                    session
                        .wire
                        .printer
                        .log
                        .iter()
                        .all(|frame| !matches!(frame.op, 0x23 | 0x21 | 0x01 | 0xa7))
                );
                assert!(session.wire.fragment.is_none());
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn equivalent_identity_encodings_and_volatile_battery_readings_preserve_the_routine() {
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        |_, _, frames| {
            if let Some(frame) = frames.first() {
                let mut alternate = frame.clone();
                match frame.op {
                    0xb5 => alternate.data[0] ^= 1,        // reserved transfer byte
                    0xbf => alternate.data.rotate_left(3), // first TLV has one value byte
                    0x48 => {
                        assert_eq!(alternate.data.pop(), Some(0)); // single high-byte ID
                    }
                    0x4a => alternate.data[0] = 2,
                    _ => return Duration::ZERO,
                }
                frames.push(alternate);
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    assert_eq!(id.routine(), Some(Routine::WholeImage));
    assert_eq!(id.model.unwrap().name, "M3");
    session.print(&id, &ticket(&rows(), 1)).await.unwrap();
    assert_eq!(session.wire.printer.pages[0].rows, rows().rows);
}

#[tokio::test(start_paused = true)]
async fn the_first_strip_requires_a_solicited_zero_count_and_room_after_size() {
    for pushed in [0, 1] {
        for fresh in [0, 1] {
            for fragmented in [false, true] {
                let mut polls = 0;
                let mut wire = DelayedWire::new(
                    SimulatedPrinter::new("M3", Routine::WholeImage),
                    move |op, sim, frames| {
                        if op == 0x13 {
                            frames.push(Frame::new(0xb3, vec![0, pushed, 0, 0, 0x4e, 0x20, 0, 0]));
                        }
                        if op == 0xa3 && sim.log.iter().all(|f| f.op != 0xa7) && !sim.cancelled {
                            polls += 1;
                            frames[0].data[1] = fresh;
                            if polls == 1 {
                                frames[0].data[4..6].fill(0);
                            }
                        }
                        if op == 0xa7 {
                            assert_eq!(polls, 2, "only the second fresh poll offered room");
                            assert_eq!(fresh, 0);
                        }
                        Duration::ZERO
                    },
                );
                if fragmented {
                    wire.fragment = Some(Fragment::DelaySuffix(0x13, 12));
                }
                let mut session = Session::new(wire);
                let id = session.identify().await.unwrap();
                let result = session.print(&id, &ticket(&rows(), 1)).await;
                if fresh == 0 {
                    result.unwrap();
                } else {
                    let e = result.unwrap_err();
                    assert!(!e.dispatched);
                    assert_eq!(
                        e.error.to_string(),
                        crate::diag!(
                            "printer.protocol.count_ahead",
                            reported = 1,
                            copies = 1,
                            possible = 0
                        )
                    );
                }
                assert_eq!(session.wire.printer.printed(), u32::from(fresh == 0));
                assert!(session.wire.fragment.is_none());
                assert!(session.wire.printer.log.iter().any(|f| f.op == 0xa3));
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn unsolicited_setup_status_latches_faults_in_either_arrival_order() {
    for op in [0x21, 0x23] {
        for first in [false, true] {
            for separate in [false, true] {
                for code in [0, 7] {
                    let mut wire = DelayedWire::new(
                        SimulatedPrinter::new("M3", Routine::WholeImage),
                        move |sent, sim, frames| {
                            if sent == op {
                                if code != 0 {
                                    sim.fault_notice(code);
                                }
                                frames.insert(
                                    if first { 0 } else { frames.len() },
                                    Frame::new(0xb3, vec![0, 1, 0, 0, 0, 0, code, 0]),
                                );
                            }
                            Duration::ZERO
                        },
                    );
                    if separate {
                        wire.fragment = Some(Fragment::SeparateReady(op));
                    }
                    let mut session = Session::new(wire);
                    let id = session.identify().await.unwrap();
                    let result = session.print(&id, &ticket(&rows(), 1)).await;
                    if code == 0 {
                        result.unwrap();
                        assert_eq!(session.wire.printer.printed(), 1);
                    } else {
                        assert_eq!(
                            result.unwrap_err().error,
                            Error::Printer(PrinterFault(code))
                        );
                        assert!(session.wire.printer.log.iter().all(|f| f.op != 1));
                    }
                    assert!(session.wire.fragment.is_none());
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_rejected_strip_keeps_its_slot_and_its_successor_needs_capacity() {
    use crate::niimbot::simulated::Fault;
    let mut transmissions = Vec::new();
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(Fault::RejectBlockOnce),
        move |op, sim, frames| {
            if op == 0xa7 {
                transmissions.push(sim.log.last().unwrap().u16_at(0).unwrap());
            }
            if op == 0x89 && frames[0].data[2] == 2 {
                assert_eq!(frames[0].u16_at(7), Some(0));
            }
            if op == 0x89 && transmissions == [0, 0] {
                frames[0].data[7..9].fill(0);
            }
            if op == 0xa3 {
                assert_ne!(transmissions, [0], "a same-strip replay already has room");
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let mask = Rows {
        width: 472,
        rows: vec![vec![0xa3; 59]; 72],
    };
    session.print(&id, &ticket(&mask, 1)).await.unwrap();
    let commands: Vec<_> = session
        .wire
        .printer
        .log
        .iter()
        .filter(|f| matches!(f.op, 0xa3 | 0xa7 | 0xe3))
        .map(|f| f.op)
        .take_while(|op| *op != 0xe3)
        .collect();
    assert_eq!(commands, [0xa3, 0xa7, 0xa7, 0xa3, 0xa7]);
    assert_eq!(session.wire.printer.pages[0].rows, mask.rows);
}

#[tokio::test(start_paused = true)]
async fn a_slow_first_page_notice_survives_silent_status_poll_exhaustion() {
    let mut printer = SimulatedPrinter::new("D11", Routine::Paged)
        .with_fault(crate::niimbot::simulated::Fault::SilentStatus);
    printer.profile.notices_instead_of_status = true;
    let mut wire = DelayedWire::new(printer, |op, _, frames| {
        if op == 0xe3 {
            assert_eq!(
                frames.iter().map(|f| f.op).collect::<Vec<_>>(),
                [0xe4, 0xe0]
            );
        }
        Duration::ZERO
    });
    wire.fragment = Some(Fragment::DelayNotice);
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.print(&id, &ticket(&rows(), 1)).await.unwrap();
    assert!(session.wire.fragment.is_none());
    assert_eq!(
        session
            .wire
            .printer
            .log
            .iter()
            .filter(|f| f.op == 0xa3)
            .count(),
        5
    );
    assert_eq!(session.wire.printer.printed(), 1);
    assert!(session.wire.printer.ended && !session.wire.printer.cancelled);
}

#[tokio::test(start_paused = true)]
async fn a_split_fault_during_stop_selects_fault_close_before_cancel() {
    let control = PrintControl::new(|_| {});
    let stop = control.clone();
    let mut wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, sim, frames| {
            if op == 0x89 {
                stop.request_stop();
                frames.extend(Reassembler::default().push(&sim.fault_notice(7)));
            }
            Duration::ZERO
        },
    );
    wire.fragment = Some(Fragment::DelaySuffix(0x89, 21));
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.set_print_control(Some(control));
    let e = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert_eq!(e.error, Error::Printer(PrinterFault(7)), "{e}");
    assert!(e.dispatched && session.wire.fragment.is_none());
    let wire: Vec<_> = session
        .wire
        .printer
        .log
        .iter()
        .filter(|f| matches!(f.op, 0xa7 | 0xda | 0xf3))
        .map(|f| f.op)
        .collect();
    assert_eq!(wire, [0xa7, 0xf3]);
}

#[tokio::test(start_paused = true)]
async fn classic_cover_only_heartbeats_gate_the_first_row() {
    for model_id in [256, 258, 260] {
        for open in [false, true] {
            let mut printer = SimulatedPrinter::new("B3S", Routine::Paged);
            printer.profile.model_id = model_id;
            let wire = DelayedWire::new(printer, move |op, sim, frames| {
                if op == 0x13 {
                    let mut dd = vec![0; 10];
                    dd[8] = u8::from(open);
                    if open {
                        sim.fault_notice(1);
                    }
                    frames.push(Frame::new(0xdd, dd));
                }
                Duration::ZERO
            });
            let mut session = Session::new(wire);
            let id = session.identify().await.unwrap();
            let result = session.print(&id, &ticket(&rows(), 1)).await;
            if open {
                let failure = result.unwrap_err();
                assert_eq!(failure.error, Error::Printer(PrinterFault::COVER_OPEN));
                assert!(!failure.dispatched);
                assert!(
                    session
                        .wire
                        .printer
                        .log
                        .iter()
                        .all(|f| !matches!(f.op, 0x83..=0x85))
                );
            } else {
                result.unwrap();
                assert_eq!(session.wire.printer.printed(), 1);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn stock_type_three_is_a_stock_refusal_before_density_or_start() {
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        |op, _, frames| {
            if op == 0x23 {
                frames[0].data[0] = 3;
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let e = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert_eq!(
        e.error.to_string(),
        crate::diag!("printer.protocol.stock_refused")
    );
    assert!(!e.dispatched);
    assert_eq!(session.wire.printer.log.last().unwrap().op, 0x23);
}

#[tokio::test(start_paused = true)]
async fn ten_responsive_pending_queries_can_accept_the_same_strip_on_the_eleventh() {
    let mut pending = 10;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, _, frames| {
            if op == 0x89 && pending > 0 {
                frames[0].data[2] = 0;
                pending -= 1;
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let control = PrintControl::new(|_| {});
    session.set_print_control(Some(control.clone()));
    let id = session.identify().await.unwrap();
    session.print(&id, &ticket(&rows(), 1)).await.unwrap();
    let sim = &session.wire.printer;
    assert_eq!(sim.log.iter().filter(|f| f.op == 0x89).count(), 11);
    assert_eq!(sim.log.iter().filter(|f| f.op == 0xa7).count(), 1);
    assert_eq!(sim.printed(), 1);
    assert_eq!(control.last.load(std::sync::atomic::Ordering::Acquire), 1);
}

#[tokio::test(start_paused = true)]
async fn silence_and_pending_have_independent_strip_query_limits() {
    for pending_limit in [14, 15] {
        let mut silent = 9;
        let mut pending = pending_limit;
        let wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |op, _, frames| {
                if op == 0x89 {
                    if silent > 0 {
                        silent -= 1;
                        frames.clear();
                    } else if pending > 0 {
                        pending -= 1;
                        frames[0].data[2] = 0;
                    }
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let outcome = session.print(&id, &ticket(&rows(), 1)).await;
        if pending_limit == 15 {
            let failure = outcome.unwrap_err();
            assert!(failure.dispatched);
            assert_eq!(failure.error, Error::Stalled);
        } else {
            outcome.unwrap();
        }
        let sim = session.into_wire().printer;
        assert_eq!(sim.printed(), u32::from(pending_limit == 14));
        assert_eq!(sim.log.iter().filter(|f| f.op == 0xa7).count(), 1);
        assert_eq!(sim.log.iter().filter(|f| f.op == 0x89).count(), 24);
    }
}

#[tokio::test(start_paused = true)]
async fn pending_rechecks_after_an_unsolicited_pending_receipt_have_the_same_bound() {
    let mut queries = 0;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, _, frames| {
            if op == 0xa7 {
                frames.push(Frame::new(0x88, vec![0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0]));
            }
            if op == 0x89 {
                queries += 1;
                assert!(
                    queries <= 15,
                    "printer keeps replying without authorizing a replay"
                );
                frames[0].data[2] = 0;
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let error = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert!(error.dispatched);
    assert_eq!(error.error, Error::Stalled);
    let receiver = session.into_wire().printer;
    assert_eq!(receiver.log.iter().filter(|f| f.op == 0x89).count(), 15);
    assert_eq!(receiver.log.iter().filter(|f| f.op == 0xa7).count(), 1);
    assert_eq!(receiver.printed(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_long_page_has_time_for_the_documented_pending_budget_on_every_strip() {
    let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage);
    printer
        .profile
        .extra_capabilities
        .push((35, 20u32.to_be_bytes().to_vec()));
    let mut pending = 0;
    let wire = DelayedWire::new(printer, move |op, _, replies| {
        if op == 0xa7 {
            pending = 14;
        }
        if op == 0x89 && pending > 0 {
            pending -= 1;
            replies[0].data[2] = 0;
        }
        Duration::ZERO
    });
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let rows = Rows {
        width: 64,
        rows: vec![vec![0x55; 8]; 8],
    };
    session.print(&id, &ticket(&rows, 1)).await.unwrap();
    let receiver = session.into_wire().printer;
    assert_eq!(receiver.log.iter().filter(|f| f.op == 0x89).count(), 8 * 15);
    assert_eq!(receiver.pages[0].rows, rows.rows);
    assert_eq!(receiver.printed(), 1);
}

#[tokio::test(start_paused = true)]
async fn five_advancing_count_pairs_keep_polling_until_the_last_copy_is_confirmed() {
    let pairs = Arc::new(Mutex::new(0));
    let injected = pairs.clone();
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, sim, frames| {
            let mut n = injected.lock().unwrap();
            if op == 0xa3 && !sim.pages.is_empty() && *n < 5 {
                let earlier = sim.printed();
                sim.finish_waiting_copy();
                assert_eq!(sim.printed(), earlier + 1);
                let mut later = frames[0].clone();
                assert_eq!(frames[0].u16_at(0), Some(earlier as u16));
                later.data[..2].copy_from_slice(&(sim.printed() as u16).to_be_bytes());
                frames.push(later);
                *n += 1;
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let control = PrintControl::new(|_| {});
    session.set_print_control(Some(control.clone()));
    let id = session.identify().await.unwrap();
    session.print(&id, &ticket(&rows(), 12)).await.unwrap();
    assert_eq!(*pairs.lock().unwrap(), 5);
    assert_eq!(session.wire.printer.printed(), 12);
    assert_eq!(control.last.load(std::sync::atomic::Ordering::Acquire), 12);
}

#[tokio::test(start_paused = true)]
async fn complete_d11_page_notices_close_without_asking_a_busy_status_endpoint() {
    let mut sim = SimulatedPrinter::new("D11", Routine::Paged);
    sim.profile.notices_instead_of_status = true;
    let wire = DelayedWire::new(sim, |op, _, frames| {
        if op == 0xa3 {
            *frames = vec![Frame::new(0xc4, vec![0])];
        }
        Duration::ZERO
    });
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let control = PrintControl::new(|_| {});
    session.set_print_control(Some(control.clone()));
    session.print(&id, &ticket(&rows(), 3)).await.unwrap();
    let sim = &session.wire.printer;
    let trace: Vec<_> = sim.log.iter().map(|f| f.op).collect();
    assert!(trace.ends_with(&[0xe3, 0xf3]), "{trace:x?}");
    assert!(!trace.contains(&0xda));
    assert_eq!(sim.printed(), 3);
    assert_eq!(control.last.load(std::sync::atomic::Ordering::Acquire), 3);
}

#[tokio::test(start_paused = true)]
async fn the_last_d11_page_notice_settles_even_beside_a_busy_status_reply() {
    for before_busy in [true, false] {
        let mut sim = SimulatedPrinter::new("D11", Routine::Paged);
        sim.profile.notices_instead_of_status = true;
        let mut last = None;
        let wire = DelayedWire::new(sim, move |op, _, frames| {
            if op == 0xe3 {
                let final_notice = frames.pop().unwrap();
                assert_eq!(final_notice, Frame::new(0xe0, vec![0, 3]));
                last = Some(final_notice);
            }
            if op == 0xa3 {
                *frames = vec![Frame::new(0xc4, vec![0])];
                frames.insert(usize::from(!before_busy), last.take().unwrap());
            }
            Duration::ZERO
        });
        let mut session = Session::new(wire);
        let control = PrintControl::new(|_| {});
        session.set_print_control(Some(control.clone()));
        let id = session.identify().await.unwrap();
        session.print(&id, &ticket(&rows(), 3)).await.unwrap();
        let sim = session.into_wire().printer;
        let trace: Vec<_> = sim.log.iter().map(|f| f.op).collect();
        assert!(trace.ends_with(&[0xe3, 0xa3, 0xf3]), "{trace:x?}");
        assert!(!trace.contains(&0xda));
        assert_eq!(sim.printed(), 3);
        assert_eq!(control.observed(), 3);
    }
}

#[tokio::test(start_paused = true)]
async fn numbered_starts_revalidate_the_tag_and_preserve_its_last_actual_count() {
    for change in [
        "tag",
        "size",
        "media",
        "total",
        "missing",
        "used",
        "stalled near end",
        "new balance",
        "late incompatible",
        "late compatible then changed",
        "temporarily unread",
        "advancing tag",
        "design replaced",
    ] {
        let total = match change {
            "new balance" => 0,
            "stalled near end" => 100,
            _ => 200,
        };
        let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage).with_roll(14, total, 1);
        let initial = printer.profile.roll.clone().unwrap();
        if change.starts_with("late ") {
            printer.profile.roll = None;
        }
        let mut ended = 0;
        let mut transient_answer = false;
        let commands = Arc::new(Mutex::new(Vec::new()));
        let trace = commands.clone();
        let wire = DelayedWire::new(printer, move |op, sim, frames| {
            trace.lock().unwrap().push(op);
            if change == "temporarily unread" && op == 0x1a && ended == 1 && !transient_answer {
                frames[0].data = vec![0];
                transient_answer = true;
            }
            if op == 0xf3 {
                ended += 1;
                let roll = sim.profile.roll.get_or_insert_with(|| initial.clone());
                match change {
                    "late incompatible" => roll.code = "40x20".into(),
                    "late compatible then changed" if ended == 2 => roll.tag[0] ^= 1,
                    "late compatible then changed" | "temporarily unread" | "design replaced" => {}
                    "advancing tag" => roll.used = 17,
                    "tag" => roll.tag[0] ^= 1,
                    "size" => roll.code = "40x20".into(),
                    "media" => roll.label_type = 2,
                    "total" => roll.total = 100,
                    "used" => roll.used = 10,
                    "missing" => sim.profile.roll = None,
                    "stalled near end" => roll.used = 99,
                    "new balance" => roll.total = if roll.total == 0 { 200 } else { 100 },
                    _ => unreachable!(),
                }
            }
            Duration::ZERO
        });
        let mut design = Project::demo();
        design.master.width_mm = 50.;
        design.master.height_mm = 30.;
        let mask = design.render(0).unwrap();
        let mut second = mask.clone();
        second.bits[0] ^= 0x80;
        let mut third = mask.clone();
        third.bits[0] ^= 0x40;
        let all_masks = [mask, second, third];
        let masks = &all_masks[..if change == "advancing tag" { 2 } else { 3 }];
        let job = crate::device::Job {
            model: crate::printers::named("M3").unwrap(),
            media: crate::Media::Gap,
            print_mode: Default::default(),
            mask: &masks[0],
            copies: masks.len() as u32,
            density: 2,
            offset: Default::default(),
            experimental: true,
        };
        let mut control = PrintControl::new(|_| {});
        control.set_reviewed_sample(
            "M3",
            Some(("sauto", crate::preferences::SampleCheck::Accepted)),
        );
        if change == "design replaced" {
            let trace = commands.clone();
            control.set_reservation_check(move || {
                if trace.lock().unwrap().contains(&0xf3) {
                    return Err("The reserved design was replaced".into());
                }
                Ok(())
            });
        }
        let session = Session::new(wire);
        let result = crate::device::print_transfers(
            &job,
            None,
            Some(masks),
            None,
            Some(control),
            move || std::future::ready(Ok(session)),
        )
        .await;
        let commands = commands.lock().unwrap();
        let starts = commands.iter().filter(|&&op| op == 1).count();
        if change == "design replaced" {
            assert_eq!(starts, 1);
            assert_eq!(commands.last(), Some(&0xf3));
            let error = result.unwrap_err();
            assert!(error.detail.contains("The reserved design was replaced"));
            assert_eq!(
                error.transfers.unwrap(),
                crate::device::TransferCounts {
                    confirmed: 1,
                    pending: 0
                }
            );
            continue;
        }
        if change == "advancing tag" {
            let reading = result.unwrap();
            assert_eq!(starts, 2);
            assert_eq!(reading.starting_roll.unwrap().used, 14);
            assert_eq!(reading.roll_status().unwrap().used, 18);
            continue;
        }
        if change == "temporarily unread" {
            assert_eq!(starts, 3);
            assert_eq!(result.unwrap().roll_status().unwrap().used, 17);
            assert_eq!(commands.iter().filter(|&&op| op == 0x1a).count(), 4);
            continue;
        }
        let failure = result.unwrap_err();
        if change == "stalled near end" {
            assert_eq!(
                failure.refusal,
                Some(crate::device::Refusal::RollTooShort { left: 0 })
            );
        }
        let counts = failure.transfers.unwrap();
        let completed = if matches!(
            change,
            "new balance" | "late compatible then changed" | "stalled near end"
        ) {
            2
        } else {
            1
        };
        assert_eq!(
            (counts.confirmed, counts.pending),
            (completed, 0),
            "{change}"
        );
        assert_eq!(starts, completed as usize);
        let end = commands.iter().rposition(|op| *op == 0xf3).unwrap();
        let remaining = &commands[end + 1..];
        if change == "missing" {
            assert!(remaining.len() > 1 && remaining.iter().all(|&op| op == 0x1a));
        } else {
            assert_eq!(remaining, [0x1a], "{change}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_d11_notice_before_page_end_acceptance_leaves_the_jammed_successor_pending() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("numbered.peelwell");
    let mut design = Project::demo();
    let proof = design.approve(0).unwrap();
    design.record_sent(proof, 2).unwrap();
    let writer = design.save_for_dispatch(&path, proof).unwrap();
    let snapshot = Mutex::new((writer, design));
    let mut control = PrintControl::new(|_| {});
    control.set_checkpoint(move |counts| {
        let mut locked = snapshot.lock().unwrap();
        let (writer, project) = &mut *locked;
        writer.checkpoint(project, counts)
    });
    let mut printer = SimulatedPrinter::new("D11", Routine::Paged);
    printer.profile.notices_instead_of_status = true;
    let wire = DelayedWire::new(printer, |op, sim, frames| {
        if op == 0xe3 && sim.pages.len() == 2 {
            assert_eq!(sim.printed(), 1);
            frames.insert(0, Frame::new(0xe0, vec![0, 1]));
        }
        Duration::ZERO
    });
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.set_print_control(Some(control.clone()));
    session.print(&id, &ticket(&rows(), 1)).await.unwrap();
    session.wire.printer.hold_after(0, control.clone());
    let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
    assert!(failure.dispatched);
    assert_eq!(session.wire.printer.printed(), 1);
    assert_eq!(control.observed(), 1);
    let reopened = Project::load(path).unwrap();
    let proof = &reopened.approvals[0];
    assert_eq!(proof.confirmed, 1);
    assert_eq!(proof.segments[0].pending(), 1);
}

#[tokio::test(start_paused = true)]
async fn each_unanswered_strip_is_queried_at_the_vendor_interval_and_advances_on_its_answer() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let observed = trace.clone();
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, _, _| {
            if matches!(op, 0xa7 | 0x89 | 0xe3) {
                observed.lock().unwrap().push((op, Instant::now()));
            }
            if op == 0x89 {
                Duration::from_millis(137)
            } else {
                Duration::ZERO
            }
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let rows = Rows {
        width: 472,
        rows: vec![vec![0x80; 59]; 70],
    };
    session.print(&id, &ticket(&rows, 1)).await.unwrap();
    assert_eq!(session.wire.printer.pages[0].rows, rows.rows);
    let trace = trace.lock().unwrap();
    assert_eq!(
        trace.iter().map(|(op, _)| *op).collect::<Vec<_>>(),
        [0xa7, 0x89, 0xa7, 0x89, 0xe3]
    );
    for commands in trace.windows(2) {
        let elapsed = commands[1].1 - commands[0].1;
        let expected = Duration::from_millis(if commands[0].0 == 0xa7 { 500 } else { 137 });
        // Empty reads on the simulated wire yield to the next Tokio timer tick.
        assert!(
            (expected..=expected + Duration::from_millis(10)).contains(&elapsed),
            "{commands:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn delayed_lower_cache_capacity_holds_strip_zero_until_new_room() {
    let mut polls = 0;
    let mut wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, sim, frames| {
            if op == 0xa3 && !sim.log.iter().any(|f| f.op == 0xa7) {
                polls += 1;
                if polls == 1 {
                    let mut low = frames[0].clone();
                    low.data[4..6].fill(0);
                    frames.push(low);
                }
            }
            if op == 0xa7 {
                assert_eq!(polls, 2);
            }
            Duration::ZERO
        },
    );
    wire.fragment = Some(Fragment::DelayLast(0xa3, Duration::from_millis(50)));
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.print(&id, &ticket(&rows(), 1)).await.unwrap();
    assert_eq!(session.wire.printer.pages[0].rows, rows().rows);
}

#[tokio::test(start_paused = true)]
async fn busy_optional_status_allows_a_feeding_printers_later_page_notice() {
    for copies in [1, 3] {
        let mut sim = SimulatedPrinter::new("D11", Routine::Paged);
        sim.profile.notices_instead_of_status = true;
        let mut last = None;
        let mut wire = DelayedWire::new(sim, move |op, _, frames| {
            if op == 0xe3 {
                last = frames.pop();
            }
            if op == 0xa3 {
                *frames = vec![Frame::new(0xc4, vec![0]), last.take().unwrap()];
            }
            Duration::ZERO
        });
        wire.fragment = Some(Fragment::DelayLast(0xa3, Duration::from_secs(1)));
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let control = PrintControl::new(|_| {});
        session.set_print_control(Some(control.clone()));
        session.print(&id, &ticket(&rows(), copies)).await.unwrap();
        assert_eq!(session.wire.printer.printed(), u32::from(copies));
        assert_eq!(control.observed(), u32::from(copies));
        assert!(!session.wire.printer.cancelled);
    }
}

#[tokio::test(start_paused = true)]
async fn an_unconfirmed_post_cancel_count_still_closes_the_owned_job_once() {
    let control = PrintControl::new(|_| {});
    let stop = control.clone();
    let mut polled = false;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        move |op, sim, frames| {
            if op == 0xe3 {
                stop.request_stop();
            }
            if op == 0xa3 && sim.cancelled {
                if polled {
                    frames.clear();
                } else {
                    frames[0].data[..2].copy_from_slice(&1u16.to_be_bytes());
                    polled = true;
                }
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    session.set_print_control(Some(control.clone()));
    assert!(
        session
            .print(&id, &ticket(&rows(), 2))
            .await
            .unwrap_err()
            .dispatched
    );
    assert_eq!(control.observed(), 0);
    let ops: Vec<_> = session.wire.printer.log.iter().map(|f| f.op).collect();
    assert_eq!(ops.iter().filter(|op| **op == 0xf3).count(), 1);
    assert_eq!(ops.iter().filter(|op| **op == 0xa7).count(), 1);
    assert!(ops.ends_with(&[0xa3, 0xf3]));
}

#[tokio::test(start_paused = true)]
async fn silent_optional_identity_fits_verify_and_mandatory_status_allows_eleven_writes() {
    let wire = DelayedWire::new(
        SimulatedPrinter::new("B21S", Routine::Buffered),
        |op, _, frames| {
            if !matches!(op, 0xc1 | 0xa5) && !frames.iter().any(|f| f.op == 0x48) {
                frames.clear();
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = timeout(Duration::from_secs(20), session.identify())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(id.model.unwrap().name, "B21S");
    assert!(id.firmware.is_none() && id.roll.is_none());

    for answered in [Some(6), None] {
        let mut polls = 0;
        let wire = DelayedWire::new(
            SimulatedPrinter::new("M3", Routine::WholeImage),
            move |op, sim, frames| {
                if op == 0xa3 && !sim.cancelled && sim.log.iter().all(|f| f.op != 0xa7) {
                    polls += 1;
                    if Some(polls) != answered {
                        frames.clear();
                    }
                }
                Duration::ZERO
            },
        );
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        let result = session.print(&id, &ticket(&rows(), 1)).await;
        assert_eq!(result.is_ok(), answered.is_some(), "{result:?}");
        let before_image = session
            .wire
            .printer
            .log
            .iter()
            .take_while(|f| !matches!(f.op, 0xa7 | 0xda));
        assert_eq!(
            before_image.filter(|f| f.op == 0xa3).count(),
            answered.unwrap_or(11)
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_or_negative_cancel_reply_does_not_abandon_an_owned_job() {
    for answer in [None, Some(0u8)] {
        let control = PrintControl::new(|_| {});
        let stop = control.clone();
        let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage);
        if answer.is_some() {
            printer = printer.with_fault(crate::niimbot::simulated::Fault::RefuseCancel);
        }
        let wire = DelayedWire::new(printer, move |op, _, frames| {
            if op == 0xe3 {
                stop.request_stop();
            }
            if op == 0xda && answer.is_none() {
                assert_eq!(frames, &[Frame::new(0xd0, vec![1])]);
                frames.clear();
            }
            Duration::ZERO
        });
        let mut session = Session::new(wire);
        let id = session.identify().await.unwrap();
        session.set_print_control(Some(control));
        let failure = session.print(&id, &ticket(&rows(), 1)).await.unwrap_err();
        assert_eq!(failure.error, Error::Stopped);
        assert_eq!(
            failure.cleanup,
            Some(if answer.is_some() {
                Error::Refused(Request::Cancel.step())
            } else {
                Error::NoAnswer(Request::Cancel.step())
            })
        );
        let trace: Vec<_> = session
            .wire
            .printer
            .log
            .iter()
            .map(|f| f.op)
            .skip_while(|op| *op != 0xda)
            .collect();
        if answer.is_some() {
            assert!(!session.wire.printer.cancelled);
            assert_eq!(session.wire.printer.printed(), 1);
            assert_eq!(trace, [0xda, 0xa3, 0xa3, 0xf3]);
        } else {
            assert_eq!(trace, [0xda, 0xa3, 0xf3]);
        }
        assert!(session.wire.printer.ended);
    }
}

#[tokio::test(start_paused = true)]
async fn a_busy_d11_status_endpoint_can_resume_counting_without_page_notices() {
    let mut busy = true;
    let wire = DelayedWire::new(
        SimulatedPrinter::new("D11", Routine::Paged),
        move |op, _, frames| {
            if op == 0xa3 && busy {
                *frames = vec![Frame::new(0xc4, vec![0])];
                busy = false;
            }
            Duration::ZERO
        },
    );
    let mut session = Session::new(wire);
    let id = session.identify().await.unwrap();
    let control = PrintControl::new(|_| {});
    session.set_print_control(Some(control.clone()));
    session.print(&id, &ticket(&rows(), 2)).await.unwrap();
    assert_eq!(control.observed(), 2);
    assert_eq!(session.wire.printer.printed(), 2);
    assert!(!session.wire.printer.cancelled);
}

#[tokio::test(start_paused = true)]
async fn a_d11_notice_above_every_previous_page_range_still_confirms_the_new_page() {
    let mut printer = SimulatedPrinter::new("D11", Routine::Paged);
    printer.profile.notices_instead_of_status = true;
    let mut session = Session::new(printer);
    let id = session.identify().await.unwrap();
    let control = PrintControl::new(|_| {});
    session.set_print_control(Some(control.clone()));
    for copies in [1, 3] {
        session.print(&id, &ticket(&rows(), copies)).await.unwrap();
    }
    assert_eq!(session.wire.printed(), 4);
    assert_eq!(control.observed(), 4);
    assert!(!session.wire.log.iter().any(|f| f.op == 0xa3));
}
