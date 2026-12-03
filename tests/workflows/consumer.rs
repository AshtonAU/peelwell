//! A first print's rough edges: a hung printer, an interrupted job once it's counted, a label
//! too wide to approve and trying Press without a printer.
use super::*;

/// Open the design, open Press's printer panel, scan and verify the simulated printer.
fn verify(path: &Path) -> String {
    format!(
        r#"{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.1,"key":"verify"}}"#,
        open(path)
    )
}

fn approved(sandbox: &Sandbox, name: &str) -> PathBuf {
    let mut project = Project::demo();
    project.variants[0].quantity = 3;
    project.approve(0).unwrap();
    sandbox.save(name, &project)
}

#[test]
fn a_hung_connection_check_can_be_cancelled_and_gives_up_by_itself() {
    let sandbox = Sandbox::new();
    let path = approved(&sandbox, "hang.peelwell");
    // Give each gesture and its resulting view separate frames on the simulated clock.
    let steps = format!(
        r#"{{"t":1,"key":"open"}},{{"t":3,"type":"file-dialog","path":{:?}}},{{"t":5,"key":"press"}},{{"t":7,"key":"printer-chip"}},{{"t":9,"key":"scan"}},{{"t":11,"key":"verify"}}"#,
        path.to_str().unwrap()
    );
    let tree = sandbox.run_mode(
        &format!(r#"[{steps},{{"t":14,"type":"mark","name":"checking"}}]"#),
        "checking",
        "1440x900",
        "hang",
    );
    assert!(
        element(&tree, "cancel-check").is_some(),
        "Cancel is offered"
    );
    assert!(
        text_at(&tree, "printer-status/words/title").ends_with(" 2 s"),
        "the seconds so far show: {}",
        text_at(&tree, "printer-status/words/title")
    );
    assert_eq!(element(&tree, "scan").unwrap()["focusable"], false);

    // Cancel leaves the printer plainly unchecked, with Scan and Verify back.
    let tree = sandbox.run_mode(
        &format!(
            r#"[{steps},{{"t":14,"key":"cancel-check"}},{{"t":16,"type":"mark","name":"cancelled"}}]"#
        ),
        "cancelled",
        "1440x900",
        "hang",
    );
    assert!(element(&tree, "cancel-check").is_none());
    assert!(text_at(&tree, "notice").starts_with("Check cancelled."));
    assert!(text_at(&tree, "printer-status/words/title").ends_with("not checked yet"));
    assert_ne!(element(&tree, "scan").unwrap()["focusable"], false);
    assert_ne!(element(&tree, "verify").unwrap()["focusable"], false);

    // Left alone, Peelwell stops waiting after its limit and says the printer didn't answer.
    let tree = sandbox.run_mode(
        &format!(r#"[{steps},{{"t":104,"type":"mark","name":"gave-up"}}]"#),
        "gave-up",
        "1440x900",
        "hang",
    );
    assert!(element(&tree, "cancel-check").is_none());
    assert_eq!(
        text_at(&tree, "printer-status/words/title"),
        "The printer didn't answer in time"
    );
    assert!(text_at(&tree, "notice").contains("90 seconds"));
    assert_ne!(element(&tree, "verify").unwrap()["focusable"], false);
}

#[test]
fn a_hung_scan_can_be_stopped_or_time_out_with_a_printer_already_chosen() {
    for (stop, after, expected) in [
        (r#",{"t":4.3,"key":"cancel-check"}"#, 5.0, "Scan stopped."),
        ("", 35.0, "The scan took too long"),
    ] {
        let sandbox = Sandbox::new();
        let path = approved(&sandbox, "scan.peelwell");
        let config = sandbox.config_dir();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("settings.json"),
            r#"{"version":1,"virtual_printer":true,"last_printer":"virtual","last_printer_name":"Virtual printer"}"#,
        ).unwrap();
        let events = format!(
            r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":2.1,"key":"scan"}},{{"t":4.2,"type":"mark","name":"scanning"}}{stop},{{"t":{after},"type":"mark","name":"stopped"}},{{"t":{},"type":"key","name":"Escape"}},{{"t":{},"type":"mark","name":"ready"}}]"#,
            open(&path),
            after + 0.3,
            after + 0.5
        );
        if !stop.is_empty() {
            let tree = sandbox.run_mode(&events, "scanning", "1100x720", "scan-hang");
            assert!(element(&tree, "cancel-check").is_some());
            assert_eq!(element(&tree, "scan").unwrap()["focusable"], false);
        }
        let tree = sandbox.run_mode(&events, "stopped", "1100x720", "scan-hang");
        assert!(text_at(&tree, "notice").starts_with(expected));
        assert_eq!(
            text_at(&tree, "printer-status/words/title"),
            "Virtual printer chosen"
        );
        assert!(element(&tree, "cancel-check").is_none());
        assert_ne!(element(&tree, "scan").unwrap()["focusable"], false);
        let tree = sandbox.run_mode(&events, "ready", "1100x720", "scan-hang");
        assert_ne!(element(&tree, "review-run").unwrap()["focusable"], false);
    }
}

#[test]
fn counting_an_interrupted_job_clears_the_interruption() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    let earlier = project.approve(1).unwrap();
    project.record_sent(earlier, 1).unwrap();
    project.variants[0].quantity = 3;
    project.approve(0).unwrap();
    let path = sandbox.save("interrupted.peelwell", &project);
    let steps = format!(
        r#"[{},{{"t":2.4,"type":"key","name":"Escape"}},{{"t":2.7,"key":"review-run"}},{{"t":3.0,"key":"confirm"}},{{"t":3.4,"type":"mark","name":"interrupted"}},{{"t":3.6,"key":"reconcile"}},{{"t":3.9,"key":"field-reconcile"}},{{"t":4.0,"type":"type","text":"0"}},{{"t":4.3,"key":"confirm"}},{{"t":4.7,"type":"mark","name":"counted"}}]"#,
        verify(&path)
    );
    // Each run changes the file, so the interrupted state is looked at in a sandbox of its own.
    let before = Sandbox::new();
    let first = before.save("interrupted.peelwell", &project);
    let tree = before.run_mode(
        &steps.replace(path.to_str().unwrap(), first.to_str().unwrap()),
        "interrupted",
        "1440x900",
        "interrupted",
    );
    assert_eq!(
        text_at(&tree, "printer-attention/text/title"),
        "The print was interrupted"
    );
    let tree = sandbox.run_mode(&steps, "counted", "1440x900", "interrupted");
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        (saved.approvals[0].sent, saved.approvals[0].confirmed),
        (1, 0),
        "the older proof still needs its own count"
    );
    assert_eq!(
        (saved.approvals[1].sent, saved.approvals[1].confirmed),
        (0, 0)
    );
    assert!(
        text_at(&tree, "printer-attention/text/title")
            != peelwell::t!("workflow.printer.problem.interrupted.title"),
        "the banner no longer says to count"
    );
    assert!(text_at(&tree, "printer-attention/text/title").ends_with("not checked yet"));
    assert!(text_at(&tree, "notice").ends_with("Verify the printer before printing the rest."));
}

#[test]
fn a_label_wider_than_the_printhead_cannot_be_approved_in_the_window() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.width_mm = 100.0;
    let path = sandbox.save("wide.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.2,"key":"approve"}},{{"t":1.6,"type":"mark","name":"design"}}]"#,
            open(&path)
        ),
        "design",
    );
    assert_eq!(element(&tree, "approve").unwrap()["focusable"], false);
    assert!(shows_text(
        &tree,
        peelwell::t!("inspector.approval.blocked")
    ));
    assert!(shows_text(
        &tree,
        &peelwell::t!("workflow.approval.too_wide", printer = "M3")
    ));
    assert!(Project::load(&path).unwrap().approvals.is_empty());
}

#[test]
fn press_without_a_printer_offers_the_virtual_printer() {
    let sandbox = Sandbox::new();
    let path = approved(&sandbox, "virtual.peelwell");
    let tree = sandbox.run_mode(
        &format!(
            r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.8,"key":"try-virtual"}},{{"t":2.4,"key":"review-run"}},{{"t":2.8,"key":"confirm"}},{{"t":3.2,"type":"mark","name":"printed"}}]"#,
            open(&path)
        ),
        "printed",
        "1440x900",
        "none",
    );
    assert!(
        text_at(&tree, "notice").starts_with("Saved a virtual print of 3 labels for the M3."),
        "{}",
        text_at(&tree, "notice")
    );
    assert!(element(&tree, "show-in-folder").is_some());
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.approvals[0].sent, 0,
        "a virtual print changes no counts"
    );
}

#[test]
fn print_confirmation_only_names_a_separately_loaded_ribbon() {
    for (printer, height, ribbon) in [("D11", 12.0, false), ("M3", 20.0, true)] {
        let sandbox = Sandbox::new();
        let mut project = Project::demo();
        project
            .master
            .retarget(&printers::named(printer).unwrap())
            .unwrap();
        project.master.width_mm = 40.0;
        project.master.height_mm = height;
        project.approve(0).unwrap();
        let path = sandbox.save("materials.peelwell", &project);
        let steps = format!(
            r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"try-virtual"}},{{"t":1.8,"key":"print-sample"}},{{"t":2.1,"type":"mark","name":"confirm"}}]"#,
            open(&path)
        );
        let tree = sandbox.run(&steps, "confirm");
        let material = text_at(&tree, "kv-material/v");
        assert!(material.contains("stock"), "{material}");
        assert_eq!(material.contains("ribbon"), ribbon, "{material}");
    }
}

#[test]
fn an_unconverted_object_can_be_removed_before_approving_the_import() {
    let sandbox = Sandbox::new();
    let source = sandbox.path("spools.glabels");
    std::fs::write(&source, include_bytes!("../fixtures/import/spools.glabels")).unwrap();
    let saved = sandbox.path("spools.peelwell");
    let steps = serde_json::json!([
        {"t":0.4,"key":"import-design"},
        {"t":0.7,"type":"file-dialog","path":source},
        {"t":1.5,"key":"remove-unsupported"},
        {"t":1.9,"key":"approve"},
        {"t":2.3,"type":"file-dialog","path":saved},
        {"t":2.7,"type":"mark","name":"approved"}
    ]);
    let tree = sandbox.run_sized(&steps.to_string(), "approved", "1100x720");
    assert!(shows_text(
        &tree,
        &peelwell::t!("press.run.approved_proof", id = 1)
    ));
    let design = Project::load(saved).unwrap();
    assert!(design.master.imported.unwrap().is_empty());
    assert_eq!(design.approvals.len(), 1);
}

fn tracked_order(sandbox: &Sandbox, name: &str, quantity: u32) -> (PathBuf, PathBuf, (u32, u32)) {
    let mut inventory = peelwell::stock::Stock::default();
    let roll = inventory.add_rolls("m2-laser-silver-40x20", 1, "").unwrap()[0];
    let ribbon = inventory.add_ribbon("M3", "black").unwrap();
    inventory
        .set_loaded_roll("simulated-m3", Some(roll))
        .unwrap();
    inventory
        .set_loaded_ribbon("simulated-m3", Some(ribbon))
        .unwrap();
    let initial = (
        inventory.rolls[0].remaining,
        inventory.ribbons[0].remaining_mm,
    );
    let stock = save_test_stock(sandbox, &inventory);
    let mut project = Project::demo();
    project.variants[0].choose_product(inventory.loaded_roll("simulated-m3").unwrap().0);
    project.variants[0].ribbon = peelwell::Ribbon::Black;
    project.variants[0].quantity = quantity;
    project.approve(0).unwrap();
    (sandbox.save(name, &project), stock, initial)
}

fn assert_stock_count(path: &Path, initial: (u32, u32), confirmed: u32) {
    let stock: peelwell::stock::Stock =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(stock.rolls[0].remaining, initial.0 - confirmed);
    assert_eq!(stock.ribbons[0].remaining_mm, initial.1 - confirmed * 23);
}

#[test]
fn active_batch_shows_measured_progress_in_the_rail_and_press() {
    let sandbox = Sandbox::new();
    let (path, _, _) = tracked_order(&sandbox, "printing.peelwell", 24);
    let steps = format!(
        r#"[{},{{"t":2.5,"type":"key","name":"Escape"}},{{"t":2.8,"key":"review-run"}},{{"t":3.2,"key":"confirm"}},{{"t":14.0,"type":"mark","name":"printing"}}]"#,
        verify(&path)
    );
    let tree = sandbox.run_mode(&steps, "printing", "1100x720", "progress");
    let title = text_at(&tree, "live-job/active/text/title");
    let count: u32 = title
        .strip_prefix("Printing ")
        .unwrap()
        .strip_suffix(" of 24")
        .unwrap()
        .parse()
        .unwrap();
    // Partway through: how far depends on the machine's speed, so any count mid-run will do, as long
    // as the title, the rail, the ledger, the saved design and the progress bar all agree on it.
    assert!((1..24).contains(&count), "mid-run, got {count} of 24");
    let rail = text_at(&tree, "quantity-row/quantity");
    let rail_count: u32 = rail
        .strip_suffix(" of 24 printed")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(rail_count, count);
    assert_eq!(text_at(&tree, "ledger/confirmed/n"), count.to_string());
    assert_eq!(
        text_at(&tree, "ledger/unconfirmed/n"),
        (24 - count).to_string()
    );
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        (saved.approvals[0].sent, saved.approvals[0].confirmed),
        (24, count)
    );
    // An older reader sees the full conservative reservation in the base design.
    let base: Project = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        (base.approvals[0].sent, base.approvals[0].confirmed),
        (24, 0)
    );
    assert!(text_at(&tree, "live-job/active/text/body").ends_with(" s remaining"));
    let width = |key| element(&tree, key).unwrap()["rect"][2].as_f64().unwrap();
    let fraction = width("live-job/progress/done") / width("live-job/progress");
    assert!((fraction - f64::from(count) / 24.0).abs() < 0.01);
    assert_eq!(element(&tree, "stop").unwrap()["focusable"], true);
    assert!(element(&tree, "approve-order").is_none());
    assert!(element(&tree, "queue-order-all").is_none());
    assert!(element(&tree, "roll-change-reason").is_some());
}

#[test]
fn stopping_a_queued_batch_keeps_confirmed_labels_and_holds_the_rest_after_restart() {
    let sandbox = Sandbox::new();
    let (path, stock, initial) = tracked_order(&sandbox, "stopped.peelwell", 24);
    let steps = format!(
        r#"[{},{{"t":2.5,"type":"key","name":"Escape"}},{{"t":2.8,"key":"queue-order-all"}},{{"t":3.2,"key":"queue-next"}},{{"t":4.0,"key":"confirm"}},{{"t":11.3,"key":"stop"}},{{"t":15.0,"type":"mark","name":"end"}}]"#,
        verify(&path)
    );
    let tree = sandbox.run_mode(&steps, "end", "1440x900", "progress");
    let saved = Project::load(&path).unwrap();
    let a = &saved.approvals[0];
    assert_stock_count(&stock, initial, a.confirmed);
    assert_eq!(a.sent, 24);
    assert_eq!(a.confirmed, 4);
    assert_eq!(a.segments.len(), 1);
    assert_eq!(a.segments[0].confirmed, a.confirmed);
    assert!(element(&tree, "reconcile").is_some());

    let queue_path = sandbox.state_dir().join("queue.json");
    let pending = std::fs::read(&queue_path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let restored = sandbox.run(
        &format!(
            r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"show-queue"}},{{"t":1.9,"key":"queue-next"}},{{"t":2.6,"type":"mark","name":"held"}}]"#,
            open(&path)
        ),
        "held",
    );
    assert!(shows_text(
        &restored,
        &peelwell::t!(
            "workflow.queue.count_interrupted",
            design = saved.title,
            id = a.id
        )
    ));
    assert_eq!(std::fs::read(&queue_path).unwrap(), pending);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_stock_count(&stock, initial, a.confirmed);
}

#[test]
fn print_extra_adds_to_the_same_row_and_counts_it() {
    let sandbox = Sandbox::new();
    let (path, stock, initial) = tracked_order(&sandbox, "extra.peelwell", 3);
    let steps = format!(
        r#"[{},{{"t":2.5,"type":"key","name":"Escape"}},{{"t":2.8,"key":"print-extra"}},{{"t":3.1,"key":"review-extra"}},{{"t":3.5,"key":"confirm"}},{{"t":4.0,"type":"mark","name":"end"}}]"#,
        verify(&path)
    );
    sandbox.run_mode(&steps, "end", "1440x900", "counted");
    let saved = Project::load(&path).unwrap();
    assert_eq!(saved.approvals.len(), 1, "no second row for the extra");
    let proof = &saved.approvals[0];
    assert_eq!((proof.ordered(), proof.extras(), proof.quantity), (3, 1, 4));
    assert_eq!((proof.sent, proof.confirmed), (1, 1));
    assert_stock_count(&stock, initial, proof.confirmed);
    assert!(saved.is_current(proof));
}

#[test]
fn a_roll_swap_after_review_releases_extra_and_queued_runs_before_printing() {
    let confirmation = 4.0;
    for (first, second, copies) in [
        ("print-extra", "review-extra", 1),
        ("queue-order-all", "queue-next", 3),
    ] {
        let sandbox = Sandbox::new();
        let (path, stock, initial) = tracked_order(&sandbox, "roll-swap.peelwell", 3);
        let frozen = Project::load(&path).unwrap().approvals.remove(0);
        let steps = format!(
            r#"[{},{{"t":2.5,"type":"key","name":"Escape"}},{{"t":2.8,"key":"{first}"}},{{"t":3.2,"key":"{second}"}},{{"t":{confirmation},"key":"confirm"}}]"#,
            verify(&path)
        );
        let reason = peelwell::t!("workflow.print.blocker.roll_changed");
        wait_for_roll_refusal(&sandbox, &steps, confirmation, reason);
        let saved = Project::load(&path).unwrap();
        assert_eq!(saved.approvals[0].mask, frozen.mask);
        let dispatched = saved.approvals.last().unwrap();
        assert_eq!(dispatched.mask, frozen.mask);
        // Extras join the original approval's row.
        assert_eq!(saved.approvals.len(), 1);
        assert_eq!(dispatched.id, frozen.id);
        assert_eq!(dispatched.extras(), u32::from(first == "print-extra"));
        assert_eq!((dispatched.sent, dispatched.confirmed), (0, 0));
        assert_eq!(dispatched.segments.len(), 1);
        let segment = &dispatched.segments[0];
        assert_eq!(
            (segment.reserved, segment.released, segment.confirmed),
            (copies, copies, 0)
        );
        assert_stock_count(&stock, initial, 0);
        let log = sandbox.last_print_log();
        assert!(log.contains(&format!("Failed: {reason}")));
        assert!(log.contains(" TX "));
        assert!(!log.contains("[image data]"));
    }
}

fn wait_for_roll_refusal(sandbox: &Sandbox, steps: &str, confirmation: f64, reason: &str) {
    let (mut app, trace) = sandbox.trace(steps, "changed-roll");
    let mut attention = None;
    // Once verified, Press removes the attention banner. A new drawing of its detail
    // after confirmation is the refusal. Rune traces element identities without text.
    common::wait_for_frame(&mut app, &trace, reason, |frame| {
        for meta in frame["m"].as_array().into_iter().flatten() {
            if meta["nm"]
                .as_str()
                .is_some_and(|p| p.ends_with("/printer-attention/text/body"))
            {
                attention = meta["id"].as_u64();
            }
        }
        attention.is_some_and(|id| {
            frame["t"]
                .as_f64()
                .is_some_and(|ms| ms > confirmation * 1000.)
                && frame["e"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|change| change[0] == id)
        })
    });
    #[cfg(unix)]
    let notice = {
        use peelwell::control::{Reply, Request, read_message, write_message};
        let socket = common::wait_for_socket(&mut app, &sandbox.path("control.sock"));
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        write_message(&socket, &Request::Status).unwrap();
        read_message::<Reply>(socket).unwrap().status.unwrap()
    };
    app.kill().unwrap();
    app.wait().unwrap();
    #[cfg(unix)]
    assert!(!notice.printing && notice.notice.as_deref().is_some_and(|n| n.contains(reason)));
}
