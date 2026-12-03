use super::{Fault, Frame, Reassembler, Routine, SimulatedPrinter};
use crate::niimbot::request::{Density, ImageStrip};
use crate::niimbot::{Job, Rows, Session};
use crate::{Mask, printers::Direction};

/// One short request and all replies it made available.
fn exchange(sim: &mut SimulatedPrinter, op: u8, data: &[u8]) -> Vec<Frame> {
    sim.feed(&Frame::new(op, data.to_vec()).encode());
    Reassembler::default().push(&sim.drain().expect("simulator reply"))
}

fn open_page(sim: &mut SimulatedPrinter, rows: u16, cols: u16) {
    assert_eq!(exchange(sim, 0xaf, &[1])[0].op, 0xbf);
    assert_eq!(exchange(sim, 0x23, &[1])[0].data, [1]);
    assert_eq!(exchange(sim, 0x21, &[3])[0].data, [1]);
    assert_eq!(exchange(sim, 0x01, &[0, 1, 0, 0, 0, 1, 0, 0])[0].data, [1]);
    let mut size = rows.to_be_bytes().to_vec();
    size.extend(cols.to_be_bytes());
    size.extend([0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(exchange(sim, 0x13, &size)[0].op, 0x14);
}

#[test]
fn an_expanded_strip_survives_a_fragmented_long_header_and_payload() {
    let mut sim = SimulatedPrinter::new("M3", Routine::WholeImage);
    let mut seed = 0x497c_04edu32;
    let raw: Vec<_> = (0..510 * 8)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed.to_le_bytes()[2]
        })
        .collect();
    let strip = ImageStrip::new(0, &raw).unwrap();
    assert!(
        strip.bytes().len() - 14 > 4096,
        "LZO output exceeds the raw budget"
    );
    open_page(&mut sim, 510, 64);
    assert_eq!(exchange(&mut sim, 0xa3, &[1])[0].u16_at(4), Some(20_000));
    for chunk in strip.bytes().chunks(3) {
        sim.feed(chunk);
    }
    assert_eq!(exchange(&mut sim, 0x89, &[0, 0])[0].data[2], 1);
    assert_eq!(exchange(&mut sim, 0xe3, &[1])[0].op, 0xe4);
    assert_eq!(exchange(&mut sim, 0xa3, &[1])[0].u16_at(0), Some(1));
    assert_eq!(exchange(&mut sim, 0xf3, &[1])[0].op, 0xf4);
    assert_eq!(sim.printed(), 1);
    assert_eq!(sim.pages[0].rows.concat(), raw);
    assert!(sim.violations.is_empty(), "{:?}", sim.violations);
}

#[test]
fn each_strip_fits_the_latest_cache_report_and_the_profile_image_budget() {
    for refresh in [false, true] {
        let mut sim = SimulatedPrinter::new("M3", Routine::WholeImage);
        sim.profile.cached_rows = 3;
        // Two 8-byte rows per strip, with twelve bytes reserved.
        sim.profile
            .extra_capabilities
            .push((35, 28u32.to_be_bytes().to_vec()));
        open_page(&mut sim, 4, 64);
        assert_eq!(exchange(&mut sim, 0xa3, &[1])[0].u16_at(4), Some(3));
        sim.feed(ImageStrip::new(0, &[0x33; 16]).unwrap().bytes());
        let ack = exchange(&mut sim, 0x89, &[0, 0]);
        assert_eq!(ack[0].data[2], 1);
        assert_eq!(ack[0].u16_at(7), Some(1));
        if refresh {
            assert_eq!(exchange(&mut sim, 0xa3, &[1])[0].u16_at(4), Some(3));
        }
        sim.feed(ImageStrip::new(1, &[0xaa; 16]).unwrap().bytes());
        if refresh {
            assert_eq!(exchange(&mut sim, 0x89, &[0, 1])[0].data[2], 1);
            assert_eq!(exchange(&mut sim, 0xe3, &[1])[0].op, 0xe4);
            assert_eq!(
                sim.pages[0].rows.concat(),
                [[0x33; 16], [0xaa; 16]].concat()
            );
        } else {
            let frames = Reassembler::default().push(&sim.drain().unwrap());
            assert_eq!(frames[0].op, 0xdb);
            assert_eq!(
                sim.violations,
                ["strip exceeds the last reported free cache"]
            );
            assert!(sim.pages.is_empty());
        }
    }
}

#[test]
fn print_end_requires_a_settled_page_or_cancel_status() {
    for step in 0..4 {
        let mut sim = SimulatedPrinter::new("M3", Routine::WholeImage);
        open_page(&mut sim, 1, 8);
        if step == 1 {
            exchange(&mut sim, 0xa3, &[1]);
            sim.feed(ImageStrip::new(0, &[0x80]).unwrap().bytes());
            exchange(&mut sim, 0x89, &[0, 0]);
            exchange(&mut sim, 0xe3, &[1]);
        } else if step >= 2 {
            assert_eq!(exchange(&mut sim, 0xda, &[1])[0].op, 0xd0);
            if step == 3 {
                assert_eq!(exchange(&mut sim, 0xa3, &[1])[0].u16_at(0), Some(0));
            }
        }
        let reply = exchange(&mut sim, 0xf3, &[1]);
        assert_eq!(
            reply[0].op,
            if step == 3 { 0xf4 } else { 0xdb },
            "step {step}"
        );
        assert_eq!(sim.ended, step == 3);
    }
}

#[tokio::test(start_paused = true)]
async fn lost_acceptance_and_split_rejections_recover_only_the_current_strip() {
    for (fault, image_writes) in [(Fault::DropPositiveAck, 1), (Fault::SplitNegativeAck, 2)] {
        let mut session =
            Session::new(SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(fault));
        let id = session.identify().await.unwrap();
        let mut mask = Mask::blank(64, 24);
        mask.bits.fill(0xa3);
        let rows = Rows::from_mask(&mask, Direction::Top);
        session
            .print(
                &id,
                &Job {
                    rows: &rows,
                    copies: 1,
                    density: Density::for_model(3, "M3").unwrap(),
                    label_type: 1,
                    head_dots: 850,
                    fast: false,
                },
            )
            .await
            .unwrap();
        let sim = session.into_wire();
        assert_eq!(
            sim.log.iter().filter(|f| f.op == 0xa7).count(),
            image_writes
        );
        assert!(sim.log.iter().filter(|f| f.op == 0x89).count() >= 2);
        assert_eq!(sim.pages[0].rows.concat(), mask.bits);
        assert_eq!(sim.printed(), 1);
        assert!(sim.violations.is_empty(), "{:?}", sim.violations);
    }
}

#[test]
fn an_index_query_repeats_rejection_until_a_new_strip_arrives() {
    let mut sim =
        SimulatedPrinter::new("M3", Routine::WholeImage).with_fault(Fault::RejectBlockOnce);
    open_page(&mut sim, 1, 8);
    exchange(&mut sim, 0xa3, &[1]);
    let strip = ImageStrip::new(0, &[0x81]).unwrap();
    sim.feed(strip.bytes());
    for _ in 0..2 {
        assert_eq!(exchange(&mut sim, 0x89, &[0, 0])[0].data[2], 2);
    }
    sim.feed(strip.bytes());
    for _ in 0..2 {
        assert_eq!(exchange(&mut sim, 0x89, &[0, 0])[0].data[2], 1);
    }
    assert_eq!(exchange(&mut sim, 0xe3, &[1])[0].op, 0xe4);
    assert_eq!(sim.pages[0].rows, [vec![0x81]]);
    assert!(sim.violations.is_empty(), "{:?}", sim.violations);
}

/// Prints `copies` of a small label on a simulated M3 and returns the job's outcome with
/// every count the driver published as printed.
async fn counted_run(
    fault: Option<Fault>,
    copies: u16,
) -> (
    Result<(), super::super::session::JobError>,
    Vec<u32>,
    SimulatedPrinter,
) {
    use crate::niimbot::session::PrintControl;
    use std::sync::{Arc, Mutex};
    let mut printer = SimulatedPrinter::new("M3", Routine::WholeImage);
    printer.fault = fault;
    let mut session = Session::new(printer);
    let id = session.identify().await.unwrap();
    let mut mask = Mask::blank(240, 30);
    mask.dpi = 300;
    for x in 0..240 {
        mask.set(x, 15, true);
    }
    let rows = Rows::from_mask(&mask, Direction::Top);
    let published = Arc::new(Mutex::new(Vec::new()));
    let seen = published.clone();
    session.set_print_control(Some(PrintControl::new(move |n| {
        seen.lock().unwrap().push(n);
    })));
    let result = session
        .print(
            &id,
            &Job {
                rows: &rows,
                copies,
                density: Density::for_model(3, "M3").unwrap(),
                label_type: 1,
                head_dots: 851,
                fast: false,
            },
        )
        .await;
    let published = published.lock().unwrap().clone();
    (result, published, session.into_wire())
}

/// Running out at the end of a roll: the printer counts the label it was on when the
/// labels ran out or stopped feeding. Only labels it finished before that are counted; the
/// last one waits for the operator to look at it.
#[tokio::test(start_paused = true)]
async fn a_label_counted_as_the_roll_runs_out_is_held_for_the_operator() {
    // A clean run counts every label, the last once the print end is accepted.
    let (result, published, printer) = counted_run(None, 3).await;
    assert_eq!(result, Ok(()));
    assert_eq!(published.last(), Some(&3));
    assert_eq!(printer.printed(), 3);

    for (fault, printed, counted) in [
        // The fault arrives with the count of the last label.
        (Fault::RunsOutCounting(3), 3, 2),
        // Mid-run: the label it ran out on isn't counted either.
        (Fault::RunsOutCounting(2), 2, 1),
        // Every label counted cleanly, then the labels didn't feed as the job closed.
        (Fault::NoticeAtEnd(0x02), 3, 2),
        (Fault::NoticeAtEnd(0x0B), 3, 2),
    ] {
        let (result, published, printer) = counted_run(Some(fault), 3).await;
        let error = result.unwrap_err();
        assert_eq!(printer.printed(), printed, "{fault:?}");
        assert_eq!(
            published.last().copied().unwrap_or(0),
            counted,
            "{fault:?}: {error:?}"
        );
        assert!(error.dispatched, "{fault:?}");
        assert_eq!(error.held, 1, "{fault:?}: {error:?}");
        assert!(
            error
                .to_string()
                .contains(crate::diag!("printer.protocol.check_last_label")),
            "{fault:?}: {error}"
        );
        assert!(
            matches!(error.error, crate::niimbot::Error::Printer(f) if f.0 == 0x02 || f.0 == 0x0B)
        );
        assert!(crate::niimbot::session::names_media_fault(
            &error.to_string()
        ));
        assert!(
            printer.violations.is_empty(),
            "{fault:?}: {:?}",
            printer.violations
        );
    }

    // Any other fault as the job closes doesn't undo a label the printer finished.
    let (result, published, _) = counted_run(Some(Fault::NoticeAtEnd(0x01)), 3).await;
    let error = result.unwrap_err();
    assert_eq!(published.last(), Some(&3), "{error:?}");
    assert_eq!(error.held, 0);
    assert!(!crate::niimbot::session::names_media_fault(
        &error.to_string()
    ));
}

#[test]
fn the_last_counted_run_is_the_latest_settled_segment_with_labels() {
    let mut p = crate::Project::demo();
    p.variants.truncate(2);
    let a = p.approve(0).unwrap();
    let b = p.approve(1).unwrap();
    assert!(p.last_counted_run().is_none());
    p.record_sent(a, 1).unwrap();
    p.record_confirmed(a, 1).unwrap();
    assert_eq!(p.last_counted_run().map(|(_, proof)| proof.id), Some(a));
    p.record_sent(b, 1).unwrap();
    p.release_unsuccessful(b, 1).unwrap();
    assert_eq!(
        p.last_counted_run().map(|(_, proof)| proof.id),
        Some(a),
        "a run that printed nothing isn't the one to check"
    );
    p.record_sent(b, 1).unwrap();
    p.record_confirmed(b, 1).unwrap();
    assert_eq!(p.last_counted_run().map(|(_, proof)| proof.id), Some(b));
}
