//! The driver against the simulated printer: every routine, every implemented model, and every
//! injected fault. Time is virtual, so the vendor's real waits cost nothing here.
use super::catalog;
use super::request::Density;
use super::session::{Identity, Job, JobError, Routine, Session, choose_routine};
use super::simulated::{Fault, SimulatedPrinter};
use super::{Error, PrinterFault, Rows, Wire};
use crate::Mask;
use crate::printers::{self, Direction, Tier};
use std::time::Duration;

/// A test chart: a frame on every edge, blank bands, a run of identical rows longer than one
/// frame can carry, a diagonal that tells every orientation apart, and scattered dots.
fn chart(width: u32, height: u32, dpi: u16) -> Mask {
    let mut m = Mask::blank(width, height);
    m.dpi = dpi;
    for x in 0..width {
        m.set(x as i32, 0, true);
        m.set(x as i32, height as i32 - 1, true);
    }
    for y in 0..height {
        m.set(0, y as i32, true);
        m.set(width as i32 - 1, y as i32, true);
    }
    // Repeated rows in the middle third.
    for y in height / 3..height / 3 + height / 6 {
        for x in (2..width.saturating_sub(2)).step_by(5) {
            m.set(x as i32, y as i32, true);
        }
    }
    // A diagonal from the top-left corner, thicker at its start.
    for i in 0..width.min(height) {
        m.set(i as i32, i as i32, true);
        if i < 6 {
            m.set(i as i32 + 1, i as i32, true);
        }
    }
    let mut seed: u32 = 77;
    for _ in 0..(width * height / 200) {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (x, y) = ((seed >> 8) % width, (seed >> 20) % height);
        m.set(x as i32, y as i32, true);
    }
    m
}

/// The proof dot that printhead column `col` of printed row `row` should carry, worked out
/// from the rotation independently of the encoder.
fn source_dot(mask: &Mask, direction: Direction, col: u32, row: u32) -> bool {
    match direction {
        Direction::Top => mask.ink(col, row),
        Direction::Left => col < mask.height && mask.ink(row, mask.height - 1 - col),
        Direction::Right => col < mask.height && mask.ink(mask.width - 1 - row, col),
    }
}

fn assert_dot_for_dot(printer: &SimulatedPrinter, mask: &Mask, direction: Direction, what: &str) {
    assert!(!printer.pages.is_empty(), "{what}: nothing printed");
    for page in &printer.pages {
        let along = match direction {
            Direction::Top => mask.height,
            Direction::Left | Direction::Right => mask.width,
        };
        assert_eq!(page.rows.len() as u32, along, "{what}: rows");
        for (r, row) in page.rows.iter().enumerate() {
            for c in 0..u32::from(page.cols) {
                let printed = row[(c / 8) as usize] & (0x80 >> (c % 8)) != 0;
                assert_eq!(
                    printed,
                    source_dot(mask, direction, c, r as u32),
                    "{what}: column {c} of row {r}"
                );
            }
        }
    }
}

struct Outcome {
    identity: Result<Identity, Error>,
    job: Option<Result<(), JobError>>,
    printer: SimulatedPrinter,
}

async fn print(
    printer: SimulatedPrinter,
    mask: &Mask,
    direction: Direction,
    copies: u16,
) -> Outcome {
    let entry = printer.profile.entry;
    let mut session = Session::new(printer);
    let identity = session.identify().await;
    let job = match &identity {
        Ok(id) => {
            let rows = Rows::from_mask(mask, direction);
            let (_, _, default) = entry.density;
            let job = Job {
                rows: &rows,
                copies,
                density: Density::for_model(default, entry.name).unwrap(),
                label_type: entry.media[0],
                head_dots: id.reported_head.map(u32::from).unwrap_or(rows.width),
                fast: false,
            };
            let mut remaining = copies;
            Some(loop {
                let count = id.copies_per_transfer(rows.len(), remaining);
                match session
                    .print(
                        id,
                        &Job {
                            copies: count,
                            ..job
                        },
                    )
                    .await
                {
                    Ok(()) if count < remaining => remaining -= count,
                    result => break result,
                }
            })
        }
        Err(_) => None,
    };
    Outcome {
        identity,
        job,
        printer: session.into_wire(),
    }
}

fn direction(model: &str) -> Direction {
    printers::named(model).unwrap().direction
}

/// A chart that fills `model`'s printable width across the head.
fn full_width_chart(model: &str, along: u32) -> Mask {
    let m = printers::named(model).unwrap();
    match m.direction {
        Direction::Top => chart(m.head_dots, along, m.dpi),
        Direction::Left | Direction::Right => chart(along, m.head_dots, m.dpi),
    }
}

fn assert_clean(o: &Outcome, what: &str) {
    assert!(
        o.printer.violations.is_empty(),
        "{what}: {:?}",
        o.printer.violations
    );
}

/// Every routine a model's printer could select: the self-described one for any model on
/// protocol 3.00 or later, and the family routine for each connection answer.
fn routines_for(model: &str) -> Vec<(Routine, u8)> {
    let entry = catalog::by_name(model).unwrap();
    let mut out = vec![(Routine::SelfDescribed, 3)];
    let old = super::reply::Transfer::default();
    for agreement in [2, 3] {
        if let Some(r) = choose_routine(agreement, &old, None, entry.ids[0]) {
            out.push((r, agreement));
        }
    }
    out
}

#[tokio::test(start_paused = true)]
async fn every_implemented_model_prints_the_chart_through_each_routine_it_can_take() {
    let implemented: Vec<_> = printers::all()
        .into_iter()
        .filter(|m| m.tier == Tier::Supported && m.vendor == printers::Vendor::Niimbot)
        .collect();
    assert_eq!(implemented.len(), 8);
    for model in implemented {
        for (routine, agreement) in routines_for(model.name) {
            let what = format!("{} via {routine:?} answering {agreement}", model.name);
            let mask = full_width_chart(model.name, 230);
            let printer = SimulatedPrinter::new(model.name, routine).answering(agreement);
            let o = print(printer, &mask, model.direction, 2).await;
            let id = o.identity.as_ref().unwrap();
            assert_eq!(id.routine(), Some(routine), "{what}");
            assert_eq!(o.job.clone().unwrap(), Ok(()), "{what}");
            assert_clean(&o, &what);
            assert_dot_for_dot(&o.printer, &mask, model.direction, &what);
            assert_eq!(o.printer.printed(), 2, "{what}");
            assert!(o.printer.ended, "{what}: print end");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_routines_send_their_own_command_sequences() {
    let mask = chart(96, 40, 203);
    let paged = print(
        SimulatedPrinter::new("D11", Routine::Paged),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    assert_clean(&paged, "paged");
    // Label type, density, print start, page start, page size, copies, page end, print end.
    let tail: Vec<u8> = paged
        .printer
        .steps()
        .into_iter()
        .skip_while(|&op| op != 0x23)
        .collect();
    assert_eq!(tail, [0x23, 0x21, 0x01, 0x03, 0x13, 0x15, 0xE3, 0xF3]);
    let buffered = print(
        SimulatedPrinter::new("D11", Routine::Buffered),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    assert_clean(&buffered, "buffered");
    let tail: Vec<u8> = buffered
        .printer
        .steps()
        .into_iter()
        .skip_while(|&op| op != 0x23)
        .collect();
    assert_eq!(tail, [0x23, 0x21, 0x01, 0x13, 0xE3, 0xF3]);
    let start = buffered.printer.log.iter().find(|f| f.op == 0x01).unwrap();
    assert_eq!(start.data, [0, 1]);
    let described = print(
        SimulatedPrinter::new("M3", Routine::SelfDescribed),
        &chart(851, 30, 300),
        Direction::Top,
        3,
    )
    .await;
    assert_clean(&described, "self-described");
    let start = described.printer.log.iter().find(|f| f.op == 0x01).unwrap();
    assert_eq!(
        start.data,
        [0, 3, 0, 0, 0, 0, 0, 0],
        "quality byte 0, no compression"
    );
    let size = described.printer.log.iter().find(|f| f.op == 0x13).unwrap();
    assert_eq!(
        size.data,
        [0, 30, 0x03, 0x53, 0, 3],
        "851 columns, three copies"
    );
}

#[tokio::test(start_paused = true)]
async fn the_m3_keeps_its_partly_used_last_byte_white() {
    let mask = chart(851, 120, 300);
    let o = print(
        SimulatedPrinter::new("M3", Routine::SelfDescribed),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    assert_clean(&o, "M3");
    let page = &o.printer.pages[0];
    assert_eq!(page.cols, 851);
    for row in &page.rows {
        // Dot 850 is the last real one; 851-855 are padding.
        assert_eq!(row[106] & 0b0001_1111, 0, "padding stays white");
    }
    assert_dot_for_dot(&o.printer, &mask, Direction::Top, "M3");
}

#[tokio::test(start_paused = true)]
async fn the_d11_turns_its_label_a_quarter_clockwise() {
    // A 40 × 12 mm label: its 96-dot height crosses the head, its width feeds.
    let mut mask = Mask::blank(320, 96);
    mask.dpi = 203;
    mask.set(0, 0, true); // top-left corner
    mask.set(319, 0, true); // top-right
    let o = print(
        SimulatedPrinter::new("D11", Routine::Paged),
        &mask,
        Direction::Left,
        1,
    )
    .await;
    assert_clean(&o, "D11");
    let page = &o.printer.pages[0];
    assert_eq!((page.cols, page.rows.len()), (96, 320));
    // The label's left edge feeds first, and its top edge is at the far end of the head.
    assert_eq!(
        page.rows[0][11], 0x01,
        "top-left lands at the last dot of the first row"
    );
    assert_eq!(
        page.rows[319][11], 0x01,
        "top-right at the last dot of the last row"
    );
    assert_dot_for_dot(&o.printer, &mask, Direction::Left, "D11 rotation");
    // The B16 turns the other way.
    let mut b16 = Mask::blank(320, 96);
    b16.dpi = 203;
    b16.set(0, 0, true);
    let o = print(
        SimulatedPrinter::new("B16", Routine::Paged),
        &b16,
        Direction::Right,
        1,
    )
    .await;
    assert_clean(&o, "B16");
    assert_eq!(
        o.printer.pages[0].rows[319][0], 0x80,
        "top-left ends up last, at dot 0"
    );
    assert_dot_for_dot(&o.printer, &b16, Direction::Right, "B16 rotation");
}

#[tokio::test(start_paused = true)]
async fn identity_reports_what_the_printer_said() {
    let printer = SimulatedPrinter::new("M3", Routine::SelfDescribed).with_roll(14, 200, 1);
    let mut session = Session::new(printer);
    let id = session.identify().await.unwrap();
    assert_eq!(id.model.unwrap().name, "M3");
    assert_eq!(id.model_id, 6400);
    assert_eq!(id.firmware.as_deref(), Some("1.21"));
    assert_eq!(id.hardware.as_deref(), Some("1.00"));
    assert_eq!(id.battery, Some(75));
    assert_eq!(id.reported_head, Some(864));
    assert_eq!(id.generation(), 4);
    assert_eq!(id.routine(), Some(Routine::SelfDescribed));
    let roll = id.roll.clone().unwrap();
    assert_eq!((roll.used, roll.total, roll.label_type), (14, 200, 1));
    assert_eq!(roll.stock_code, "50x30");
    assert_eq!(id.live.unwrap().cover_open, Some(false));
    let printer = session.into_wire();
    assert_clean(
        &Outcome {
            identity: Ok(id),
            job: None,
            printer,
        },
        "identify",
    );
}

#[tokio::test(start_paused = true)]
async fn a_flaky_printer_still_gets_every_dot_once() {
    for (model, routine) in [
        ("D110", Routine::Paged),
        ("B21S", Routine::Buffered),
        ("M3", Routine::SelfDescribed),
    ] {
        let mut printer = SimulatedPrinter::new(model, routine)
            .with_fault(Fault::Flaky)
            .with_roll(3, 100, 1);
        printer.profile.batch_rows = 40;
        let mask = full_width_chart(model, 170);
        let o = print(printer, &mask, direction(model), 2).await;
        let what = format!("flaky {model}");
        assert!(
            o.identity.as_ref().unwrap().roll.is_some(),
            "{what}: tag read again"
        );
        assert_eq!(o.job.clone().unwrap(), Ok(()), "{what}");
        assert_clean(&o, &what);
        assert_dot_for_dot(&o.printer, &mask, direction(model), &what);
        let connects = o.printer.log.iter().filter(|f| f.op == 0xC1).count();
        assert!(
            connects >= 2,
            "{what}: the lost connection answer was asked again"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn batches_follow_the_printer_and_long_pages_repeat_per_copy() {
    let mask = chart(384, 500, 203);
    let mut printer = SimulatedPrinter::new("B21S", Routine::Buffered);
    printer.profile.batch_rows = 64;
    printer.profile.cached_rows = 300;
    let o = print(printer, &mask, Direction::Top, 3).await;
    assert_eq!(o.job.unwrap(), Ok(()));
    assert_eq!(o.identity.unwrap().copies_per_transfer(500, 3), 1);
    assert!(o.printer.violations.is_empty());
    assert_eq!(o.printer.pages.len(), 3);
    assert!(o.printer.pages.iter().all(|p| p.copies == 1));
    let checks: Vec<_> = o
        .printer
        .log
        .iter()
        .filter(|f| f.op == 0x86)
        .map(|f| f.u16_at(0).unwrap())
        .collect();
    assert_eq!(checks, [63, 127, 191, 255, 319, 383, 447, 499].repeat(3));
    assert_eq!(o.printer.printed(), 3);
    assert_dot_for_dot(&o.printer, &mask, Direction::Top, "repeat");
}

#[tokio::test(start_paused = true)]
async fn writes_never_exceed_the_link_or_the_printers_own_size() {
    let mut printer = SimulatedPrinter::new("B21S", Routine::Buffered);
    printer.profile.write_size = Some(100);
    let mask = chart(384, 200, 203);
    let o = print(printer, &mask, Direction::Top, 1).await;
    assert_eq!(o.job.clone().unwrap(), Ok(()));
    assert_eq!(o.identity.as_ref().unwrap().write_size, Some(100));
    assert!(
        o.printer.largest_write <= 100,
        "{}",
        o.printer.largest_write
    );
    assert_clean(&o, "write size");
}

#[tokio::test(start_paused = true)]
async fn the_classic_page_start_can_be_turned_on_for_testing() {
    let mut printer = SimulatedPrinter::new("B21S", Routine::Buffered);
    printer.profile.accepts_page_start = true;
    let mask = chart(384, 50, 203);
    let rows = Rows::from_mask(&mask, Direction::Top);
    let mut session = Session::new(printer);
    session.send_page_start_always(true);
    let id = session.identify().await.unwrap();
    let job = Job {
        rows: &rows,
        copies: 1,
        density: Density::for_model(3, "M3").unwrap(),
        label_type: 1,
        head_dots: 384,
        fast: false,
    };
    session.print(&id, &job).await.unwrap();
    let printer = session.into_wire();
    assert!(printer.violations.is_empty(), "{:?}", printer.violations);
    let tail: Vec<u8> = printer
        .steps()
        .into_iter()
        .skip_while(|&op| op != 0x01)
        .collect();
    assert_eq!(tail, [0x01, 0x03, 0x13, 0xE3, 0xF3]);
}

#[tokio::test(start_paused = true)]
async fn an_asleep_printer_times_out_and_an_old_one_is_refused() {
    let mask = chart(96, 20, 203);
    let o = print(
        SimulatedPrinter::new("D11", Routine::Paged).with_fault(Fault::Asleep),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    assert_eq!(o.identity.unwrap_err(), Error::NoAnswer("connection"));
    let o = print(
        SimulatedPrinter::new("D11", Routine::Paged).with_fault(Fault::Unsupported),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    assert_eq!(o.identity.unwrap_err(), Error::OldProtocol);
    let mut recovering = SimulatedPrinter::new("D11", Routine::Paged);
    recovering.profile.connect_answer = Some(0x5A);
    let o = print(recovering, &mask, Direction::Top, 1).await;
    assert_eq!(o.identity.unwrap_err(), Error::FirmwareRecovery);
}

#[tokio::test(start_paused = true)]
async fn an_open_cover_stops_the_job_before_anything_is_sent() {
    let mask = chart(851, 20, 300);
    let o = print(
        SimulatedPrinter::new("M3", Routine::SelfDescribed).with_fault(Fault::LidOpen),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    let failure = o.job.unwrap().unwrap_err();
    assert_eq!(failure.error, Error::Printer(PrinterFault::COVER_OPEN));
    assert!(!failure.dispatched);
    assert!(
        !o.printer
            .log
            .iter()
            .any(|f| matches!(f.op, 0x01 | 0x23 | 0x21))
    );
    // Without a heartbeat the printer answers print start with the notice instead; nothing
    // has printed and there is no accepted job to close.
    let mut quiet = SimulatedPrinter::new("D11", Routine::Paged).with_fault(Fault::LidOpen);
    quiet.profile.heartbeat = false;
    let o = print(quiet, &chart(96, 20, 203), Direction::Top, 1).await;
    let failure = o.job.unwrap().unwrap_err();
    assert_eq!(failure.error, Error::Printer(PrinterFault::COVER_OPEN));
    assert!(!failure.dispatched);
    assert!(!o.printer.ended, "a refused start gives us no job to end");
    assert!(!o.printer.cancelled, "a printer fault needs no cancel");
    assert!(o.printer.pages.is_empty());
}

#[tokio::test(start_paused = true)]
async fn running_out_mid_job_is_an_uncertain_failure_that_is_closed_not_resent() {
    // The notice arrives in the same read as a status reply, and still wins.
    let mask = chart(384, 60, 203);
    let o = print(
        SimulatedPrinter::new("B21S", Routine::Buffered).with_fault(Fault::NoPaper),
        &mask,
        Direction::Top,
        3,
    )
    .await;
    let failure = o.job.clone().unwrap().unwrap_err();
    assert_eq!(failure.error, Error::Printer(PrinterFault::NO_PAPER));
    assert!(failure.dispatched);
    assert_eq!(o.printer.printed(), 1);
    assert!(o.printer.ended);
    assert_eq!(
        o.printer.log.iter().filter(|f| f.op == 0x01).count(),
        1,
        "never started again"
    );
    assert_clean(&o, "no paper");
}

#[tokio::test(start_paused = true)]
async fn operator_stop_uses_the_cancel_command_and_retains_the_observed_count() {
    use super::session::PrintControl;
    use std::sync::{Arc, Mutex};
    struct StopPrinter {
        printer: SimulatedPrinter,
        lose_ack: bool,
    }
    impl Wire for StopPrinter {
        async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
            self.printer.send(bytes).await?;
            if self.lose_ack && bytes.starts_with(&[0x55, 0x55, 0xda]) {
                // The printer really cancelled. Only its acknowledgement was lost.
                assert_eq!(
                    self.printer.drain(),
                    Some(super::frame::Frame::new(0xd0, vec![1]).encode())
                );
            }
            Ok(())
        }
        async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
            self.printer.recv(wait).await
        }
        async fn close(&mut self) -> Option<String> {
            self.printer.close().await
        }
    }
    for lose_ack in [false, true] {
        let printer = StopPrinter {
            printer: SimulatedPrinter::new("M3", Routine::SelfDescribed),
            lose_ack,
        };
        let mut session = Session::new(printer);
        let id = session.identify().await.unwrap();
        let rows = Rows::from_mask(&chart(240, 30, 300), Direction::Top);
        let control_ref = Arc::new(Mutex::new(None::<PrintControl>));
        let receiver = control_ref.clone();
        let confirmed = Arc::new(Mutex::new(0));
        let observed = Arc::clone(&confirmed);
        let control = PrintControl::new(move |printed| {
            *observed.lock().unwrap() = printed;
            if printed == 2 {
                receiver.lock().unwrap().as_ref().unwrap().request_stop();
            }
        });
        *control_ref.lock().unwrap() = Some(control.clone());
        session.set_print_control(Some(control));
        let error = session
            .print(
                &id,
                &Job {
                    rows: &rows,
                    copies: 10,
                    density: Density::for_model(3, "M3").unwrap(),
                    label_type: 1,
                    head_dots: 851,
                    fast: false,
                },
            )
            .await
            .unwrap_err();
        control_ref.lock().unwrap().take();
        assert!(error.dispatched, "{error:?}");
        assert!(error.error.to_string().contains("Stopped by the operator"));
        let printer = session.into_wire().printer;
        assert!(printer.cancelled);
        assert!(printer.ended);
        assert_eq!(
            error.cleanup,
            lose_ack.then_some(Error::NoAnswer(super::request::Request::Cancel.step()))
        );
        assert_eq!(printer.printed(), 3);
        assert_eq!(*confirmed.lock().unwrap(), 3);
        let steps: Vec<_> = printer.log.iter().map(|f| f.op).collect();
        let cleanup: Vec<_> = steps.iter().copied().skip_while(|&op| op != 0xda).collect();
        assert_eq!(cleanup, [0xda, 0xa3, 0xf3]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_silent_owned_job_gets_one_end_and_retains_its_uncertain_balance() {
    let mask = chart(384, 300, 203);
    let o = print(
        SimulatedPrinter::new("B21S", Routine::Buffered).with_fault(Fault::Hang),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    let failure = o.job.unwrap().unwrap_err();
    assert!(failure.dispatched, "rows went out");
    assert!(
        matches!(failure.error, Error::NoAnswer(_)),
        "{:?}",
        failure.error
    );
    assert!(
        o.printer.log.iter().any(|f| f.op == 0xDA),
        "cancel was tried"
    );
    let after_cancel: Vec<_> = o
        .printer
        .log
        .iter()
        .map(|f| f.op)
        .skip_while(|op| *op != 0xda)
        .collect();
    assert_eq!(after_cancel, [0xda, 0xa3, 0xa3, 0xa3, 0xf3]);
    let cleanup = failure.cleanup.unwrap().to_string();
    for request in [
        super::request::Request::Cancel,
        super::request::Request::Status,
        super::request::Request::PrintEnd,
    ] {
        assert!(cleanup.contains(request.step()), "{cleanup}");
    }
    assert_eq!(o.printer.printed(), 0);
    let starts = o.printer.log.iter().filter(|f| f.op == 0x01).count();
    assert_eq!(starts, 1);
}

#[tokio::test(start_paused = true)]
async fn a_jammed_printer_is_reported_as_stalled() {
    for (model, routine, width) in [
        ("D11", Routine::Paged, 96),
        ("B21S", Routine::Buffered, 384),
    ] {
        let mut printer = SimulatedPrinter::new(model, routine);
        printer.profile.jammed = true;
        let o = print(printer, &chart(width, 40, 203), Direction::Top, 1).await;
        let failure = o.job.unwrap().unwrap_err();
        assert_eq!(failure.error, Error::Stalled);
        assert!(failure.dispatched);
        assert!(o.printer.cancelled && o.printer.ended);
        let steps: Vec<_> = o.printer.log.iter().map(|f| f.op).collect();
        assert!(steps.ends_with(&[0xda, 0xa3, 0xf3]), "{routine:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn no_routine_means_no_job() {
    let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
    printer.profile.extra_capabilities = vec![(29, vec![1])];
    let o = print(printer, &chart(851, 20, 300), Direction::Top, 1).await;
    assert_eq!(o.identity.unwrap().routine(), None);
    let failure = o.job.unwrap().unwrap_err();
    assert!(!failure.dispatched);
    assert!(
        !o.printer
            .log
            .iter()
            .any(|f| matches!(f.op, 0x01 | 0x21 | 0x23))
    );
}

#[tokio::test(start_paused = true)]
async fn a_narrow_label_goes_at_its_own_width() {
    // Neither SDK pads a narrow image out to the printhead; the printer places it by its own
    // alignment. Unconfirmed on hardware, so the simulated printer checks the width it gets.
    let mask = chart(203, 80, 300);
    let o = print(
        SimulatedPrinter::new("M3", Routine::SelfDescribed),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    assert_clean(&o, "narrow");
    assert_eq!(o.printer.pages[0].cols, 203);
    assert_dot_for_dot(&o.printer, &mask, Direction::Top, "narrow");
}

#[tokio::test(start_paused = true)]
async fn speed_goes_only_to_a_printer_listing_high_speed_and_stores_nothing() {
    let mask = chart(851, 10, 300);
    let rows = Rows::from_mask(&mask, Direction::Top);
    for modes in [None, Some(0u8), Some(1), Some(2), Some(3)] {
        for fast in [false, true] {
            let what = format!("modes {modes:?}, fast {fast}");
            let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
            printer.profile.extra_capabilities = modes.map(|m| (27, vec![m])).into_iter().collect();
            let mut session = Session::new(printer);
            let id = session.identify().await.unwrap();
            let listed = modes == Some(3);
            assert_eq!(id.high_speed(), listed, "{what}");
            let job = Job {
                rows: &rows,
                copies: 2,
                density: Density::for_model(3, "M3").unwrap(),
                label_type: 1,
                head_dots: 856,
                fast,
            };
            let result = session.print(&id, &job).await;
            let printer = session.into_wire();
            assert!(
                printer.violations.is_empty(),
                "{what}: {:?}",
                printer.violations
            );
            if fast && !listed {
                let refused = result.unwrap_err();
                assert!(!refused.dispatched, "{what}");
                assert!(refused.error.to_string().contains("Quality"), "{what}");
                // Refused before label type, density or print start went out.
                assert!(
                    !printer
                        .log
                        .iter()
                        .any(|f| matches!(f.op, 0x01 | 0x21 | 0x23)),
                    "{what}"
                );
                continue;
            }
            result.unwrap();
            let start = printer.log.iter().find(|f| f.op == 0x01).unwrap();
            // Eight bytes: no template flag, no compression, quality last.
            assert_eq!(start.data, [0, 2, 0, 0, 0, 0, 0, u8::from(fast)], "{what}");
            assert!(!printer.log.iter().any(|f| f.op == 0x22), "{what}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn printers_before_self_description_never_take_speed() {
    let mask = chart(96, 40, 203);
    let rows = Rows::from_mask(&mask, Direction::Left);
    let mut session = Session::new(SimulatedPrinter::new("D11", Routine::Buffered));
    let id = session.identify().await.unwrap();
    assert!(!id.high_speed());
    let job = Job {
        rows: &rows,
        copies: 1,
        density: Density::for_model(2, "D11").unwrap(),
        label_type: 1,
        head_dots: 96,
        fast: true,
    };
    assert!(!session.print(&id, &job).await.unwrap_err().dispatched);
    assert!(!session.into_wire().log.iter().any(|f| f.op == 0x01));
}

#[tokio::test(start_paused = true)]
async fn protocol_302_printers_without_compression_take_plain_rows() {
    let mut printer = SimulatedPrinter::new("B4", Routine::SelfDescribed);
    printer.profile.version = Some((3, 2));
    let mask = chart(832, 60, 203);
    let o = print(printer, &mask, Direction::Top, 1).await;
    assert_eq!(o.identity.as_ref().unwrap().generation(), 5);
    assert_eq!(o.job.clone().unwrap(), Ok(()));
    assert_clean(&o, "3.02");
    assert_dot_for_dot(&o.printer, &mask, Direction::Top, "3.02");
}

#[tokio::test(start_paused = true)]
async fn a_repeated_resend_request_resends_the_batch_once() {
    let mut printer = SimulatedPrinter::new("B21S", Routine::Buffered);
    printer.profile.repeats_resend_request = true;
    let mask = chart(384, 120, 203);
    let o = print(printer, &mask, Direction::Top, 1).await;
    assert_eq!(o.job.clone().unwrap(), Ok(()));
    assert_clean(&o, "repeated resend request");
    let first_rows = o
        .printer
        .log
        .iter()
        .filter(|f| matches!(f.op, 0x83..=0x85) && f.u16_at(0) == Some(0));
    assert_eq!(
        first_rows.count(),
        2,
        "row 0 went out twice, not three times"
    );
    assert_dot_for_dot(&o.printer, &mask, Direction::Top, "repeated resend request");
}

#[tokio::test(start_paused = true)]
async fn a_stray_not_supported_answer_doesnt_abort_a_setting() {
    for op in [0x23, 0x21] {
        let mut printer = SimulatedPrinter::new("D11", Routine::Paged);
        printer.profile.stray_not_supported = Some(op);
        let mask = chart(96, 40, 203);
        let o = print(printer, &mask, Direction::Top, 1).await;
        assert_eq!(o.job.clone().unwrap(), Ok(()), "{op:#04x}");
        assert_clean(&o, "stray not supported");
    }
    // A command the printer really doesn't know is still reported as such.
    let mut printer = SimulatedPrinter::new("D11", Routine::Paged);
    printer.profile.reports_head = false;
    let mut session = Session::new(printer);
    let id = session.identify().await.unwrap();
    assert_eq!(
        id.reported_head, None,
        "the information block was answered not supported"
    );
}

#[tokio::test(start_paused = true)]
async fn page_notices_count_copies_when_the_status_poll_is_unknown() {
    let mut printer = SimulatedPrinter::new("D11", Routine::Paged);
    printer.profile.notices_instead_of_status = true;
    let mask = chart(96, 60, 203);
    let o = print(printer, &mask, Direction::Top, 3).await;
    assert_eq!(o.job.clone().unwrap(), Ok(()));
    assert_eq!(o.printer.printed(), 3);
    assert!(o.printer.ended, "print end after the last notice");
    assert_clean(&o, "page notices");
}

#[tokio::test(start_paused = true)]
async fn a_completed_d11_page_notice_settles_copies_with_silent_or_lagging_status() {
    for fault in [Fault::SilentStatus, Fault::LaggingStatus] {
        let mut printer = SimulatedPrinter::new("D11", Routine::Paged).with_fault(fault);
        printer.profile.notices_instead_of_status = true;
        let o = print(printer, &chart(96, 60, 203), Direction::Top, 3).await;
        assert_eq!(o.job, Some(Ok(())), "{fault:?}");
        assert_clean(&o, "D11 notices");
        assert_eq!(o.printer.printed(), 3);
        assert!(o.printer.ended);
    }
}

#[tokio::test(start_paused = true)]
async fn a_pairing_refusal_stops_the_session_at_the_first_write() {
    /// Refuses the first write after the connection request, as an unpaired printer would
    /// refuse a protected characteristic, and counts what was tried after.
    struct Protected {
        printer: SimulatedPrinter,
        writes: u32,
    }
    impl Wire for Protected {
        async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
            self.writes += 1;
            if self.writes > 1 {
                return Err(crate::link::Error::PairingRequired);
            }
            self.printer.send(bytes).await
        }
        async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
            self.printer.recv(wait).await
        }
        async fn close(&mut self) -> Option<String> {
            None
        }
    }
    let mut session = Session::new(Protected {
        printer: SimulatedPrinter::new("M3", Routine::SelfDescribed),
        writes: 0,
    });
    assert_eq!(
        session.identify().await,
        Err(crate::link::Error::PairingRequired.into())
    );
    assert_eq!(session.into_wire().writes, 2, "no write is tried again");
}

#[tokio::test(start_paused = true)]
async fn captured_table_tails_require_an_explicit_usable_image_budget_before_setup() {
    use super::{
        frame::{Frame, Reassembler},
        m3_capture,
        reply::Capabilities,
    };
    let capture = Reassembler::default().push(m3_capture::CAPS).pop().unwrap();
    let prefix = capture
        .data
        .strip_suffix(&[34, 1, 1, 35, 4, 0, 0, 16, 0])
        .unwrap();
    for (tail, expected) in [
        (&[][..], Ok(Routine::SelfDescribed)),
        (
            &[34, 1][..],
            Err("The printer did not supply its capability table."),
        ),
        (&[34, 1, 0][..], Ok(Routine::SelfDescribed)),
        (
            &[34, 1, 1][..],
            Err("Image compression requires a budget in key 35."),
        ),
        (
            &[34, 1, 1, 35, 4, 0, 0, 0, 0][..],
            Err("Key 35 leaves no room for raster data."),
        ),
        (&[34, 1, 1, 35, 4, 0, 0, 16, 0][..], Ok(Routine::WholeImage)),
    ] {
        let bytes = Frame::new(0xbf, [prefix, tail].concat()).encode();
        let frames = Reassembler::default().push(&bytes);
        assert_eq!(frames.len(), 1);
        let mut session = Session::new(SimulatedPrinter::new("M3", Routine::WholeImage));
        let mut id = session.identify().await.unwrap();
        id.capabilities = Capabilities::parse(&frames[0]);
        let decision = id.print_routine();
        match expected {
            Ok(routine) => assert_eq!(decision.unwrap().0, routine),
            Err(reason) => {
                assert!(decision.unwrap_err().contains(reason));
                let rows = Rows::from_mask(&chart(472, 236, 300), Direction::Top);
                let job = Job {
                    rows: &rows,
                    copies: 1,
                    density: Density::for_model(3, "M3").unwrap(),
                    label_type: 1,
                    head_dots: 850,
                    fast: false,
                };
                let refusal = session.print(&id, &job).await.unwrap_err();
                assert!(!refusal.dispatched);
                assert!(refusal.error.to_string().contains(reason));
                assert!(
                    session
                        .into_wire()
                        .log
                        .iter()
                        .all(|f| !matches!(f.op, 0x23 | 0x21 | 0x01 | 0xa7))
                );
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn whole_image_black_mark_is_refused_before_setup_and_gap_keeps_its_geometry() {
    let mut session = Session::new(SimulatedPrinter::new("M3", Routine::WholeImage));
    let id = session.identify().await.unwrap();
    assert_eq!(id.capabilities.as_ref().unwrap().number(12), Some(1));
    let mask = chart(472, 236, 300);
    let rows = Rows::from_mask(&mask, Direction::Top);
    let job = Job {
        rows: &rows,
        copies: 1,
        density: Density::for_model(3, "M3").unwrap(),
        label_type: 2,
        head_dots: 850,
        fast: false,
    };
    let refusal = session.print(&id, &job).await.unwrap_err();
    assert!(!refusal.dispatched);
    assert!(refusal.error.to_string().contains("Black-mark spacing"));
    session
        .print(
            &id,
            &Job {
                label_type: 1,
                ..job
            },
        )
        .await
        .unwrap();
    let sim = session.into_wire();
    let stock_and_size: Vec<_> = sim
        .log
        .iter()
        .filter(|f| matches!(f.op, 0x23 | 0x21 | 0x13))
        .map(|f| f.data.as_slice())
        .collect();
    assert_eq!(
        stock_and_size,
        [
            &[1][..],
            &[3][..],
            &[0, 236, 1, 216, 0, 1, 0, 0, 0, 0, 0][..]
        ]
    );
    assert_dot_for_dot(&sim, &mask, Direction::Top, "gap");
}

#[tokio::test(start_paused = true)]
async fn a_density_accepted_by_another_printer_cannot_reach_the_setter() {
    let mut session = Session::new(SimulatedPrinter::new("D11", Routine::Paged));
    let id = session.identify().await.unwrap();
    let rows = Rows::from_mask(&chart(96, 8, 203), Direction::Top);
    let job = Job {
        rows: &rows,
        copies: 1,
        density: Density::for_model(15, "A63").unwrap(),
        label_type: 1,
        head_dots: 96,
        fast: false,
    };
    let refusal = session.print(&id, &job).await.unwrap_err();
    assert!(!refusal.dispatched);
    assert!(
        refusal
            .error
            .to_string()
            .contains("D11 takes densities 1 to 3")
    );
    assert!(
        session
            .into_wire()
            .log
            .iter()
            .all(|f| !matches!(f.op, 0x21 | 0x23 | 0x01))
    );
}

#[tokio::test(start_paused = true)]
async fn page_columns_are_logical_and_the_packed_edge_survives_on_every_routine() {
    for (model, routine) in [
        ("D11", Routine::Paged),
        ("B21S", Routine::Buffered),
        ("M3", Routine::SelfDescribed),
        ("M3", Routine::WholeImage),
    ] {
        for (width, last_byte) in [(473, 0x80), (849, 0x80), (850, 0xc0)] {
            let mask = chart(width, 8, 300);
            let mut printer = SimulatedPrinter::new(model, routine);
            printer.profile.head_dots = 850;
            let result = print(printer, &mask, Direction::Top, 1).await;
            assert_eq!(result.job, Some(Ok(())), "{routine:?}");
            assert_clean(&result, "head edge");
            let sim = result.printer;
            let size = sim.log.iter().find(|f| f.op == 0x13).unwrap();
            assert_eq!(size.u16_at(2).map(u32::from), Some(width));
            assert_eq!(sim.pages[0].rows[0].last(), Some(&last_byte));
            assert_dot_for_dot(&sim, &mask, Direction::Top, "head edge");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn agreement_two_q_families_send_each_copy_as_a_plain_page() {
    for name in ["B32", "B203", "B1", "K3"] {
        let mask = chart(32, 201, 203);
        let result = print(
            SimulatedPrinter::new(name, Routine::Buffered).answering(2),
            &mask,
            Direction::Top,
            2,
        )
        .await;
        assert_eq!(result.job, Some(Ok(())), "{name}");
        assert_clean(&result, name);
        let sim = result.printer;
        for section in sim.log.split(|f| f.op == 0xe3).take(2) {
            let first_batch = section.iter().position(|f| f.op == 0x86).unwrap();
            assert_eq!(section[first_batch + 1].op, 0xa3);
            assert!(matches!(section[first_batch + 2].op, 0x83..=0x85));
        }
        let phases: Vec<_> = sim
            .log
            .iter()
            .filter(|f| matches!(f.op, 1 | 3 | 0x13 | 0x15 | 0x86 | 0xe3 | 0xf3))
            .map(|f| (f.op, f.data.as_slice()))
            .collect();
        let single: &[(u8, &[u8])] = &[
            (1, &[1]),
            (3, &[1]),
            (0x13, &[0, 201, 0, 32]),
            (0x86, &[0, 199, 1]),
            (0x86, &[0, 200, 1]),
            (0xe3, &[1]),
            (0xf3, &[1]),
        ];
        assert_eq!(phases, single.repeat(2), "{name}");
        assert_eq!(sim.printed(), 2);
        assert_dot_for_dot(&sim, &mask, Direction::Top, name);
    }
}

#[tokio::test(start_paused = true)]
async fn every_source_row_survives_the_m3_strip_boundaries() {
    let mut mask = crate::Mask::blank(472, 236);
    mask.dpi = 300;
    let (rows, remainder) = mask.bits.as_chunks_mut::<59>();
    assert!(remainder.is_empty());
    for (row, bytes) in rows.iter_mut().enumerate() {
        bytes.fill(u8::try_from(row).unwrap());
    }
    let outcome = print(
        SimulatedPrinter::new("M3", Routine::WholeImage),
        &mask,
        Direction::Top,
        1,
    )
    .await;
    assert_eq!(outcome.job, Some(Ok(())));
    let strips: Vec<_> = outcome
        .printer
        .log
        .iter()
        .filter(|frame| frame.op == 0xa7)
        .collect();
    assert_eq!(strips.len(), 4);
    for (strip, (first, past_last)) in
        strips
            .into_iter()
            .zip([(0, 69), (69, 138), (138, 207), (207, 236)])
    {
        let expected = &mask.bits[first * 59..past_last * 59];
        let mut decoded = vec![0; expected.len()];
        let result = lzo::decompress_into(&strip.data[2..], &mut decoded).unwrap();
        assert_eq!(result, expected.len());
        assert_eq!(decoded, expected, "source rows {first}..{past_last}");
    }
}

#[tokio::test(start_paused = true)]
async fn m3_prints_every_frozen_dot_and_counts_the_physical_copies() {
    let chart = chart(472, 236, 300);
    let mut blank = Mask::blank(472, 236);
    blank.dpi = 300;
    let mut solid = blank.clone();
    solid.bits.fill(0xff);
    let mut checker = blank.clone();
    for (r, row) in checker.bits.as_chunks_mut::<59>().0.iter_mut().enumerate() {
        row.fill(if r % 2 == 0 { 0xaa } else { 0x55 });
    }
    for (name, mask) in [
        ("blank", blank),
        ("solid", solid),
        ("checker", checker),
        ("chart", chart),
    ] {
        for copies in [1, 3] {
            let o = print(
                SimulatedPrinter::new("M3", Routine::WholeImage),
                &mask,
                Direction::Top,
                copies,
            )
            .await;
            let id = o.identity.as_ref().unwrap();
            assert_eq!(id.agreement, 3);
            assert_eq!(id.transfer.version, Some((3, 2)));
            assert_eq!(id.reported_head, Some(850));
            assert_eq!(id.reported_dpi, Some(300));
            assert_eq!(id.routine(), Some(Routine::WholeImage));
            assert_eq!(id.model.unwrap().name, "M3");
            assert_eq!(o.job, Some(Ok(())), "{name}");
            assert_clean(&o, name);
            assert_dot_for_dot(&o.printer, &mask, Direction::Top, name);
            assert_eq!(o.printer.pages.len(), 1);
            assert_eq!(o.printer.pages[0].copies, copies);
            assert_eq!(o.printer.pages[0].cols, 472);
            assert_eq!(o.printer.printed(), u32::from(copies));
            let sequence: Vec<_> = o
                .printer
                .log
                .iter()
                .map(|f| f.op)
                .skip_while(|op| *op != 0x01)
                .filter(|op| *op != 0xa3)
                .collect();
            assert_eq!(
                sequence,
                [
                    0x01, 0x13, 0xa7, 0x89, 0xa7, 0x89, 0xa7, 0x89, 0xa7, 0x89, 0xe3, 0xf3
                ]
            );
            assert!(o.printer.ended);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn m3_resends_only_the_strip_the_printer_explicitly_rejected() {
    let mask = chart(472, 236, 300);
    let mut printer =
        SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(Fault::RejectBlockOnce);
    printer.profile.repeats_resend_request = true;
    let o = print(printer, &mask, Direction::Top, 3).await;
    assert_eq!(o.job, Some(Ok(())));
    let strips: Vec<_> = o.printer.log.iter().filter(|f| f.op == 0xa7).collect();
    assert_eq!(
        strips.iter().map(|f| f.u16_at(0)).collect::<Vec<_>>(),
        [Some(0), Some(0), Some(1), Some(2), Some(3)]
    );
    assert_eq!(strips[0], strips[1]);
    assert_dot_for_dot(&o.printer, &mask, Direction::Top, "rejected first strip");
    assert_eq!(o.printer.printed(), 3);
    assert_clean(&o, "rejected first strip");
}

#[tokio::test(start_paused = true)]
async fn m3_faults_preserve_the_dispatch_boundary_and_never_restart_the_job() {
    let mask = chart(472, 236, 300);
    for (fault, started, expected_printed) in [
        (Fault::RejectEveryBlock, true, 0),
        (Fault::SilenceAfterBlock(1), true, 0),
        (Fault::NoticeMidPage, true, 0),
        (Fault::LidOpen, false, 0),
        (Fault::NoPaper, true, 1),
        (Fault::DisconnectBlock { after_pages: 0 }, true, 0),
    ] {
        let o = print(
            SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(fault),
            &mask,
            Direction::Top,
            3,
        )
        .await;
        let failure = o.job.as_ref().unwrap().as_ref().unwrap_err();
        assert_eq!(failure.dispatched, started, "{fault:?}: {failure:?}");
        assert_eq!(o.printer.printed(), expected_printed, "{fault:?}");
        let count = |op| o.printer.log.iter().filter(|f| f.op == op).count();
        assert_eq!(count(0x01), usize::from(started), "{fault:?}");
        match fault {
            Fault::LidOpen => assert_eq!(failure.error, Error::Printer(PrinterFault::COVER_OPEN)),
            Fault::NoPaper => assert_eq!(failure.error, Error::Printer(PrinterFault::NO_PAPER)),
            Fault::NoticeMidPage => assert_eq!(failure.error, Error::Printer(PrinterFault(7))),
            Fault::DisconnectBlock { .. } => assert_eq!(
                failure.error,
                Error::Transport(crate::link::Error::Disconnected)
            ),
            Fault::SilenceAfterBlock(_) => assert_eq!(count(0xa7), 2),
            Fault::RejectEveryBlock => {
                assert_eq!(
                    count(0xa7),
                    2,
                    "one initial strip and one explicitly requested replay"
                );
                assert!(
                    o.printer
                        .log
                        .iter()
                        .filter(|f| f.op == 0xa7)
                        .all(|f| f.u16_at(0) == Some(0))
                );
            }
            _ => panic!("unexpected test fault {fault:?}"),
        }
        assert_clean(&o, &format!("{fault:?}"));
    }
}

#[test]
fn m3_rejects_a_block_check_outside_a_page_and_malformed_extended_frames() {
    for bytes in [
        super::frame::Frame::new(0x89, vec![0, 0]).encode(),
        vec![0x55, 0x55, 0xa7, 0xff, 0xff, 0xff, 0xff],
        // One compressed byte, zero index, incorrect XOR.
        vec![
            0x55, 0x55, 0xa7, 0, 0, 0, 3, 0, 0, 0x11, 0, 0xaa, 0xaa, 0, 0,
        ],
        super::frame::Frame::new(0x03, vec![1]).encode(),
    ] {
        let mut sim = SimulatedPrinter::new("M3", Routine::WholeImage);
        for byte in bytes {
            sim.feed(&[byte]);
        }
        let mut parser = super::frame::Reassembler::default();
        let notice = parser.push(&sim.drain().unwrap());
        assert_eq!(notice, [super::frame::Frame::new(0xdb, vec![6])]);
        assert!(sim.pages.is_empty());
        assert_eq!(sim.violations.len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn m3_waits_for_matching_acknowledgements_without_replaying_image_bytes() {
    let mask = chart(471, 80, 300);
    for (fault, queries) in [(Fault::UnsolicitedAck, 0), (Fault::DelayedAck, 4)] {
        let o = print(
            SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(fault),
            &mask,
            Direction::Top,
            1,
        )
        .await;
        assert_eq!(o.job, Some(Ok(())), "{fault:?}");
        let count = |op| o.printer.log.iter().filter(|f| f.op == op).count();
        assert_eq!(count(0x89), queries);
        assert_eq!(count(0xa7), 2);
        assert_eq!(o.printer.pages[0].cols, 471);
        assert!(
            o.printer.pages[0]
                .rows
                .iter()
                .all(|row| row.len() == 59 && row.last().unwrap() & 1 == 0)
        );
        assert_dot_for_dot(
            &o.printer,
            &mask,
            Direction::Top,
            "471 dots plus one padding bit",
        );
        assert_clean(&o, "wait for strip");
    }
}

#[tokio::test(start_paused = true)]
async fn m3_bad_strip_replies_stop_before_page_end() {
    let mask = chart(80, 30, 300);
    for fault in [
        Fault::OverheatAck,
        Fault::ShortAck,
        Fault::WrongAck,
        Fault::FutureAck,
    ] {
        let o = print(
            SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(fault),
            &mask,
            Direction::Top,
            1,
        )
        .await;
        let failure = o.job.as_ref().unwrap().as_ref().unwrap_err();
        assert!(failure.dispatched);
        if fault == Fault::OverheatAck {
            assert_eq!(failure.error, Error::Printer(PrinterFault(7)));
        } else {
            assert!(
                matches!(failure.error, Error::Garbled(_) | Error::Job(_)),
                "{fault:?}: {:?}",
                failure.error
            );
        }
        assert_eq!(o.printer.log.iter().filter(|f| f.op == 0xa7).count(), 1);
        assert!(o.printer.pages.is_empty());
        assert_clean(&o, "fault during acknowledgement");
    }
}

#[tokio::test(start_paused = true)]
async fn reported_density_and_media_are_checked_before_either_job_setter() {
    for (key, value, why) in [
        (7, vec![2, 1], "Key 7 allows density 1–2"),
        (7, vec![1, 2], "invalid density range"),
        (7, vec![2], "invalid length"),
        (9, vec![0, 0, 0, 2], "does not list media type 1"),
        (9, vec![1], "invalid length"),
    ] {
        let mut sim = SimulatedPrinter::new("M3", Routine::SelfDescribed);
        sim.profile.extra_capabilities = vec![(key, value)];
        let o = print(sim, &chart(80, 25, 300), Direction::Top, 1).await;
        let failure = o.job.unwrap().unwrap_err();
        assert!(!failure.dispatched);
        assert!(failure.error.to_string().contains(why), "{failure:?}");
        assert!(
            !o.printer
                .log
                .iter()
                .any(|f| matches!(f.op, 0x21 | 0x23 | 0x01))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn m3_needs_the_exact_b3_count_after_the_page_end() {
    for fault in [Fault::ExcessCount, Fault::NoFinalStatus] {
        let o = print(
            SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(fault),
            &chart(80, 25, 300),
            Direction::Top,
            1,
        )
        .await;
        let failure = o.job.unwrap().unwrap_err();
        assert!(failure.dispatched);
        match fault {
            Fault::ExcessCount => assert!(
                failure
                    .error
                    .to_string()
                    .contains("reports 2 labels for a 1-copy job")
            ),
            Fault::NoFinalStatus => assert!(matches!(failure.error, Error::NotSupported(_))),
            _ => panic!("unexpected test fault"),
        }
        assert_eq!(o.printer.pages.len(), 1);
        assert_eq!(o.printer.log.iter().filter(|f| f.op == 0x01).count(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn m3_stop_while_awaiting_the_first_strip_leaves_the_remaining_strips_unsent() {
    use super::session::PrintControl;
    let control = PrintControl::new(|_| {});
    let mut session = Session::new(
        SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(Fault::SilenceAfterBlock(0)),
    );
    let id = session.identify().await.unwrap();
    session.set_print_control(Some(control.clone()));
    let rows = Rows::from_mask(&Mask::blank(472, 236), Direction::Top);
    let job = Job {
        rows: &rows,
        copies: 3,
        density: Density::for_model(3, "M3").unwrap(),
        label_type: 1,
        head_dots: 850,
        fast: false,
    };
    let (result, ()) = tokio::join!(session.print(&id, &job), async {
        tokio::time::sleep(Duration::from_millis(250)).await;
        control.request_stop();
    });
    let failure = result.unwrap_err();
    assert!(failure.dispatched);
    assert!(
        failure
            .error
            .to_string()
            .contains("Stopped by the operator")
    );
    let sim = session.into_wire();
    assert_eq!(sim.log.iter().filter(|f| f.op == 0xa7).count(), 1);
    assert!(sim.pages.is_empty());
    assert!(sim.log.iter().any(|f| f.op == 0xda));
}
