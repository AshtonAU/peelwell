use super::*;

#[test]
fn press_refuses_a_printer_of_another_model() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project
        .master
        .retarget(&printers::named("D11").unwrap())
        .unwrap();
    project.master.width_mm = 40.0;
    project.master.height_mm = 12.0;
    project.approve(0).unwrap();
    let path = sandbox.save("tape.peelwell", &project);
    // The wrong-model scenario finds an M3; the proof was approved for a D11.
    let tree = sandbox.run_mode(
        &format!(
            r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.6,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.6,"type":"mark","name":"press"}}]"#,
            open(&path)
        ),
        "press",
        "1240x820",
        "wrong-model",
    );
    assert!(
        shows_text(&tree, "approved for the NIIMBOT D11"),
        "Press explains why it won't print"
    );
    let saved = Project::load(&path).unwrap();
    assert_eq!(saved.approvals[0].sent, 0, "nothing was counted as sent");
}

#[test]
fn the_printer_chip_keeps_every_printer_control() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("chip.peelwell", &project);
    let closed = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.8,"type":"mark","name":"press"}}]"#,
            open(&path)
        ),
        "press",
    );
    assert!(
        text_at(&closed, "approved/text") == peelwell::t!("press.run.approved_proof", id = 1)
            && shows_text(&closed, peelwell::t!("press.ledger.unsent")),
        "Press shows the proof and its ledger"
    );
    assert!(
        shows_text(&closed, peelwell::t!("printers.chip.none_chosen")),
        "Press says the printer needs attention while its panel is closed"
    );
    let open_panel = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.6,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.6,"type":"mark","name":"panel"}}]"#,
            open(&path)
        ),
        "panel",
    );
    for control in [
        "Refresh",
        "Found",
        "Print density",
        "Decrease print density",
        "Increase print density",
    ] {
        assert!(
            open_panel.contains(control),
            "the printer panel offers {control}"
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn usb_port_selection_requires_verification_and_reports_the_printer() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("usb.peelwell", &project);
    let tree = sandbox.run(
        &format!(r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.6,"key":"printer-chip"}},{{"t":1.8,"key":"transport-usb"}},{{"t":2.0,"key":"printer-simulated-usb"}},{{"t":2.2,"key":"verify"}},{{"t":2.6,"type":"mark","name":"verified"}}]"#,open(&path)),
        "verified",
    );
    assert!(shows_text(&tree, "USB serial (simulated)"));
    assert_eq!(text_at(&tree, "printer-chip/name"), "USB simulator");
    assert!(shows_text(&tree, "Connection verified"));
    assert!(shows_text(&tree, "Refresh ports"));
}

#[test]
#[cfg(target_os = "linux")]
fn a_remembered_serial_path_is_not_selectable_until_found_again() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("saved-port.peelwell", &project);
    let prefs = serde_json::json!({
        "version": 1, "welcome_seen": true, "remember_printer": true,
        "scan_on_press": false, "last_printer": "/dev/ttyACM9",
        "last_printer_name": "M2 audio", "verified_usb_ids": [2045, 11]
    });
    std::fs::write(
        sandbox.config_dir().join("settings.json"),
        prefs.to_string(),
    )
    .unwrap();
    let events = format!(
        r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.6,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.4,"type":"mark","name":"ports"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "ports");
    assert!(element(&tree, "printer-simulated-usb").is_some());
    assert!(!shows_text(&tree, "M2 audio"));
    assert!(element(&tree, "printer-/dev/ttyACM9").is_none());
    assert_eq!(
        text_at(&tree, "printer-chip/name"),
        peelwell::t!("printers.chip.none_chosen")
    );
}

#[test]
fn press_saves_a_material_profile_without_changing_the_proof() {
    let sandbox = Sandbox::new();
    let mut p = Project::demo();
    p.approve(0).unwrap();
    let path = sandbox.save("calibration.peelwell", &p);
    let sequence = format!(
        r#"{},{{"t":1.4,"key":"press"}},{{"t":1.6,"key":"printer-chip"}},{{"t":1.8,"key":"open-calibration"}},{{"t":2.1,"key":"quality-profile"}},{{"t":2.7,"key":"save-profile"}}"#,
        open(&path)
    );
    let tree = sandbox.run_sized(&format!(
        r#"[{sequence},{{"t":2.9,"key":"field-offset-x"}},{{"t":3.1,"type":"key","name":"End"}},{{"t":3.2,"type":"type","text":"65"}},{{"t":3.5,"key":"save-profile"}},{{"t":3.8,"type":"mark","name":"saved"}}]"#
    ), "saved", "1440x900");
    assert!(shows_text(&tree, "-64 to 64 dots"));
    assert_eq!(
        Project::load(&path).unwrap().approvals[0].mask,
        p.approvals[0].mask
    );
    let folder = sandbox.config_dir().join("media-profiles");
    let saved = peelwell::profiles::MediaProfile::load(
        &folder,
        "M3",
        p.approvals[0].stock,
        p.approvals[0].ribbon,
    )
    .unwrap()
    .unwrap();
    assert_eq!(saved.offset, peelwell::profiles::Offset::default());
}

#[test]
fn a_verified_printer_leaves_the_sample_action_visible_above_its_notice() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("sample.peelwell", &project);
    for size in ["1100x720", "1440x900"] {
        let tree = sandbox.run_sized(&format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.1,"key":"verify"}},{{"t":2.4,"type":"key","name":"Escape"}},{{"t":2.8,"type":"mark","name":"ready"}}]"#, open(&path)), "ready", size);
        assert_eq!(text_at(&tree, "printer-chip/name"), "Simulated M3");
        let rect = |key| {
            let element = element(&tree, key).unwrap();
            let rect = &element["rect"];
            (rect[1].as_f64().unwrap(), rect[3].as_f64().unwrap())
        };
        let (top, height) = rect("run-scroll");
        for action in ["print-sample", "review-run"] {
            let (button, button_height) = rect(action);
            assert!(
                button >= top && button + button_height <= top + height,
                "{action} at {button}+{button_height} exceeds viewport {top}+{height} in {size}"
            );
        }
        assert!(top + height <= rect("toast").0);
    }
}

#[test]
fn the_alignment_chart_offers_a_reusable_name_and_preserves_the_source_design() {
    let sandbox = Sandbox::new();
    let project = Project::demo();
    let path = sandbox.save("original.peelwell", &project);
    let original = std::fs::read(&path).unwrap();
    let tree = sandbox.run_sized(&format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"open-calibration"}},{{"t":2.1,"key":"quality-profile"}},{{"t":2.7,"key":"alignment-chart"}},{{"t":3.3,"type":"mark","name":"chart"}}]"#,open(&path)),"chart","1440x900");
    assert!(shows_text(&tree, "Temporary calibration chart"));
    assert!(shows_text(
        &tree,
        &format!(
            "M3 calibration {} × {} mm",
            project.master.width_mm, project.master.height_mm
        )
    ));
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[test]
fn a_roll_of_another_size_blocks_printing_and_design_offers_its_size() {
    let sandbox = Sandbox::new();
    let mut original = Project::demo();
    original.approve(0).unwrap();
    let path = sandbox.save("known-roll.peelwell", &original);
    // The simulated roll's tag names the nearest other M-series size, 34 × 17 mm; the proof
    // is 40 × 20 mm.
    let verify = format!(
        r#"{},{{"t":1.1,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.1,"key":"verify"}},{{"t":2.5,"type":"key","name":"Escape"}}"#,
        open(&path)
    );
    let tree = sandbox.run_mode(
        &format!(r#"[{verify},{{"t":2.9,"type":"mark","name":"press"}}]"#),
        "press",
        "1440x900",
        "wrong-roll",
    );
    assert_eq!(
        text_at(&tree, "roll-size/text/title"),
        "Load 40 × 20 mm labels"
    );
    let body = text_at(&tree, "roll-size/text/body");
    assert!(
        body.starts_with("The loaded roll is 34 × 17 mm; this proof is 40 × 20 mm."),
        "{body}"
    );
    assert_eq!(element(&tree, "print-sample").unwrap()["focusable"], false);
    assert!(
        element(&tree, "use-roll-size").is_none(),
        "Press doesn't resize"
    );
    // A roll that matches is good news; one without a tag can't be checked.
    let tree = sandbox.run_mode(
        &format!(r#"[{verify},{{"t":2.9,"type":"mark","name":"press"}}]"#),
        "press",
        "1440x900",
        "ok",
    );
    assert!(element(&tree, "roll-size").is_none());
    assert!(text_at(&tree, "roll-balance/text/body").contains("matching this proof"));
    let tree = sandbox.run_mode(
        &format!(r#"[{verify},{{"t":2.9,"type":"mark","name":"press"}}]"#),
        "press",
        "1440x900",
        "untagged",
    );
    assert_eq!(
        text_at(&tree, "roll-unchecked/text/title"),
        "Roll size not checked"
    );
    // Design offers the roll's size; the approved dots stay as they were.
    let steps = format!(
        r#"[{verify},{{"t":2.9,"key":"roll-open-design"}},{{"t":3.2,"key":"master-scope"}},{{"t":3.5,"key":"use-roll-size"}},{{"t":3.9,"type":"key","name":"s","cmd":true}},{{"t":4.6,"type":"mark","name":"saved"}}]"#
    );
    sandbox.run_mode(&steps, "saved", "1440x900", "wrong-roll");
    let fresh = Project::load(path).unwrap();
    assert_eq!((fresh.master.width_mm, fresh.master.height_mm), (34., 17.));
    assert_eq!(fresh.approvals, original.approvals);
}

/// A newcomer's first label, counted: from the library to one printed sample of a jar label
/// with a name, a detail line and a QR code, in eleven interactions. The sample goes through
/// the same approval and ledger as Press: the approval is saved, then the count before sending.
#[test]
fn a_first_jar_label_prints_a_sample_in_eleven_steps() {
    let sandbox = Sandbox::new();
    let path = sandbox.path("oats.peelwell");
    let steps = [
        r#"{"t":1.0,"key":"create"}"#,
        r#"{"t":1.6,"key":"template-pantry"}"#,
        r#"{"t":2.2,"type":"type","text":"Rolled oats"}"#,
        r#"{"t":2.9,"type":"key","name":"Tab"}"#,
        r#"{"t":3.2,"type":"type","text":"WHOLEGRAIN 750 g"}"#,
        r#"{"t":4.0,"key":"add-artwork"}"#,
        r#"{"t":4.3,"key":"add-qr"}"#,
        r#"{"t":4.7,"type":"type","text":"oats"}"#,
        r#"{"t":5.2,"key":"approve-sample"}"#,
        &format!(
            r#"{{"t":5.5,"type":"file-dialog","path":{:?}}}"#,
            path.to_str().unwrap()
        ),
        r#"{"t":6.2,"key":"confirm"}"#,
    ];
    assert_eq!(steps.len(), 11, "the path stays under twelve interactions");
    let tree = sandbox.run_mode(
        &format!(
            r#"[{},{{"t":7.5,"type":"mark","name":"end"}}]"#,
            steps.join(",")
        ),
        "end",
        "1440x900",
        "counted",
    );
    let saved = Project::load(&path).unwrap();
    // The template's title and detail show the variant's own words, typed on the label.
    assert_eq!(saved.variants[0].name, "Rolled oats");
    assert_eq!(saved.variants[0].detail, "WHOLEGRAIN 750 g");
    assert!(saved.master.layers.iter().any(|l| matches!(
        &l.kind,
        peelwell::LayerKind::Code { value, .. } if value == "oats"
    )));
    assert_eq!(saved.approvals.len(), 1, "approved once, as by hand");
    let a = &saved.approvals[0];
    assert_eq!((a.sent, a.confirmed), (1, 1), "the sample is in the ledger");
    assert!(
        shows_text(&tree, "Simulated M3"),
        "the printer was found by the scan"
    );
}

#[test]
fn speed_needs_the_opt_in_a_listing_printer_and_its_own_frozen_proof() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.variants[0].quantity = 3;
    project.approve(0).unwrap();
    let path = sandbox.save("speed.peelwell", &project);
    let stop = r#"{"t":3.6,"type":"mark","name":"end"}"#;
    // Without the opt-in, or on a printer that doesn't list high speed, there's no choice.
    for (opted_in, mode) in [(false, "counted"), (true, "no-speed")] {
        if opted_in {
            sandbox.allow_experimental();
        }
        let verify = verify_in_press(&path, opted_in);
        let tree = sandbox.run_mode(&format!("[{verify},{stop}]"), "end", "1440x900", mode);
        assert!(element(&tree, "mode-speed").is_none(), "{mode}");
    }
    let verify = verify_in_press(&path, true);
    let change = format!(r#"{verify},{{"t":3.0,"key":"mode-speed"}}"#);
    sandbox.allow_experimental();
    let tree = sandbox.run_mode(&format!("[{change},{stop}]"), "end", "1440x900", "counted");
    assert!(shows_text(&tree, "Approve for Speed?"));
    assert!(shows_text(&tree, "remaining 3 labels"));
    assert_eq!(Project::load(&path).unwrap().approvals.len(), 1);
    sandbox.allow_experimental();
    let tree = sandbox.run_mode(
        &format!(
            r#"[{change},{{"t":3.4,"key":"confirm-mode"}},{{"t":3.6,"type":"key","name":"Escape"}},{{"t":3.8,"key":"print-sample"}},{{"t":4.1,"key":"confirm"}},{{"t":4.8,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
        "counted",
    );
    assert!(shows_text(
        &tree,
        "Test label printed and recorded as a misprint. The labels still to print haven’t changed."
    ));
    let project = Project::load(&path).unwrap();
    assert_eq!(project.approvals.len(), 2);
    let (first, second) = (&project.approvals[0], &project.approvals[1]);
    assert_eq!(first.mask, second.mask);
    assert_eq!(
        (first.sent, first.print_mode),
        (0, peelwell::PrintMode::Quality)
    );
    assert_eq!(
        (second.sent, second.confirmed, second.print_mode),
        (1, 1, peelwell::PrintMode::Speed)
    );
    // The sample was a test label, so all three are still to print. Back to Quality for the
    // three left; proof #2 keeps its count.
    let back = format!(r#"{verify},{{"t":3.0,"key":"mode-quality"}}"#);
    sandbox.allow_experimental();
    let tree = sandbox.run_mode(&format!("[{back},{stop}]"), "end", "1440x900", "counted");
    assert!(shows_text(&tree, "remaining 3 labels"));
    assert!(shows_text(&tree, "keeps its count of 1 label"));
    sandbox.allow_experimental();
    sandbox.run_mode(
        &format!(
            r#"[{back},{{"t":3.4,"key":"confirm-mode"}},{{"t":3.8,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
        "counted",
    );
    let updated = Project::load(&path).unwrap();
    let third = &updated.approvals[2];
    assert_eq!(
        (third.quantity, third.print_mode),
        (3, peelwell::PrintMode::Quality)
    );
    assert_eq!(third.mask, first.mask);
    assert_eq!(
        (updated.approvals[1].sent, updated.approvals[1].confirmed),
        (1, 1)
    );
}

#[test]
fn press_offers_quality_for_a_speed_proof_it_cannot_print() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project
        .approve_with_mode(0, peelwell::PrintMode::Speed, true)
        .unwrap();
    let path = sandbox.save("fast.peelwell", &project);
    let setup = |experimental| {
        format!(
            r#"{},{{"t":3.0,"type":"key","name":"Escape"}}"#,
            verify_in_press(&path, experimental)
        )
    };
    let end = r#"{"t":3.3,"type":"mark","name":"end"}"#;
    let opted_out = sandbox.run_mode(
        &format!("[{},{end}]", setup(false)),
        "end",
        "1440x900",
        "counted",
    );
    assert!(shows_text(&opted_out, "Experimental Speed is off"));
    assert!(element(&opted_out, "approve-quality").is_some());
    assert!(element(&opted_out, "print-sample").is_none());
    sandbox.allow_experimental();
    let setup = setup(true);
    let tree = sandbox.run_mode(&format!("[{setup},{end}]"), "end", "1440x900", "no-speed");
    assert!(element(&tree, "speed-unavailable").is_some());
    assert!(element(&tree, "print-sample").is_none());
    sandbox.allow_experimental();
    sandbox.run_mode(
        &format!(
            r#"[{setup},{{"t":3.3,"key":"approve-quality"}},{{"t":3.6,"key":"confirm-mode"}},{{"t":4.1,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
        "no-speed",
    );
    let saved = Project::load(path).unwrap();
    assert_eq!(saved.approvals.len(), 2);
    assert_eq!(saved.approvals[1].print_mode, peelwell::PrintMode::Quality);
    assert_eq!((saved.approvals[0].sent, saved.approvals[1].sent), (0, 0));
}

#[cfg(target_os = "linux")]
fn prepare_m3_press(sandbox: &Sandbox, checks: Value, project: &Project) -> (PathBuf, String) {
    let prefs = serde_json::json!({
        "version": 1, "welcome_seen": true, "remember_printer": false,
        "features": {"sample_step": false},
        "routine_samples": checks
    });
    std::fs::write(
        sandbox.config_dir().join("settings.json"),
        prefs.to_string(),
    )
    .unwrap();
    let path = sandbox.save("batch.peelwell", project);
    let verify = format!(
        r#"{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"transport-usb"}},{{"t":2.0,"key":"printer-simulated-usb"}},{{"t":2.2,"key":"verify"}},{{"t":2.6,"type":"key","name":"Escape"}}"#,
        open(&path)
    );
    (path, verify)
}

#[cfg(target_os = "linux")]
fn prepare_m3_sample(sandbox: &Sandbox, checks: Value) -> (PathBuf, String, Project) {
    let mut project = Project::demo();
    project.master.width_mm = 50.0;
    project.master.height_mm = 30.0;
    project.variants[0].quantity = 3;
    project.approve(0).unwrap();
    let (path, verify) = prepare_m3_press(sandbox, checks, &project);
    (path, verify, project)
}

#[cfg(target_os = "linux")]
fn numbered_design(name: &str, roll: (f32, f32)) -> Project {
    let mut project = Project::demo();
    let model = printers::named(name).unwrap();
    project.master.retarget(&model).unwrap();
    (project.master.width_mm, project.master.height_mm) =
        peelwell::labels::design_size(&model, roll.0, roll.1);
    project.master.set_built_in_layout(false).unwrap();
    project.master.dynamic_fields = true;
    project.master.layers.push(peelwell::Layer::placed(
        "Serial".into(),
        [8., 8., 180., 48.],
        peelwell::LayerKind::text("{serial}", 24., false, "left"),
    ));
    project.variants[0].stock = peelwell::Stock::White;
    project.variants[0].quantity = 3;
    project.variants[0].counter.start = 101;
    project.approve(0).unwrap();
    project
}

#[cfg(target_os = "linux")]
#[test]
fn press_confirms_three_numbered_d11_pages_from_page_notices() {
    let sandbox = Sandbox::new();
    let project = numbered_design("D11", (12., 40.));
    let (path, verify) = prepare_m3_press(&sandbox, serde_json::json!({}), &project);
    let steps = format!(r#"[{verify},{{"t":3.2,"key":"review-run"}},{{"t":4.0,"key":"confirm"}}]"#);
    let (mut app, trace) = sandbox.trace(&steps, "progress");
    common::wait_for_elements(&mut app, &trace, &["complete".into()]);
    let saved = Project::load(&path).unwrap();
    let proof = &saved.approvals[0];
    assert_eq!(
        (proof.sent, proof.confirmed, proof.unconfirmed()),
        (3, 3, 0)
    );
    let [segment] = proof.segments.as_slice() else {
        panic!("expected one numbered run")
    };
    assert_eq!(segment.serials.unwrap().at(2).unwrap(), 103);
    let log = sandbox.last_print_log();
    assert_eq!(log.matches("55 55 E0 02 00 01").count(), 3, "{log}");
    assert!(!log.contains("55 55 B3 "), "{log}");
}

#[cfg(target_os = "linux")]
fn wait_for_m3_action(sandbox: &Sandbox, steps: &str, mode: &str, key: &str) {
    let (mut app, trace) = sandbox.trace(steps, mode);
    common::wait_for_elements(&mut app, &trace, &[key.to_owned()]);
}

#[cfg(target_os = "linux")]
#[test]
fn an_unchecked_numbered_bluetooth_m3_only_allocates_the_reviewed_sample() {
    let sandbox = Sandbox::new();
    let project = numbered_design("M3", (50., 30.));
    let (path, _) = prepare_m3_press(&sandbox, serde_json::json!({}), &project);
    let choose = format!(
        r#"{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.5,"type":"key","name":"Escape"}}"#,
        open(&path)
    );
    let tree = sandbox.run_mode(&format!(r#"[{choose},{{"t":3.0,"type":"key","name":"p","cmd":true}},{{"t":3.5,"type":"mark","name":"blocked"}}]"#), "blocked", "1440x900","m3");
    assert!(shows_text(&tree, "Verify the connection"), "{tree}");
    let unopened = Project::load(&path).unwrap();
    let proof = &unopened.approvals[0];
    assert!(proof.segments.is_empty());
    assert_eq!(unopened.next_range(proof, 1).unwrap().unwrap().first, 101);

    let verify = verify_in_press(&path, false);
    wait_for_m3_action(
        &sandbox,
        &format!(
            r#"[{verify},{{"t":3.1,"type":"key","name":"Escape"}},{{"t":3.5,"type":"key","name":"p","cmd":true}},{{"t":4.8,"type":"key","name":"Enter"}}]"#
        ),
        "m3",
        "accept-sample",
    );
    let saved = Project::load(&path).unwrap();
    let proof = &saved.approvals[0];
    assert_eq!(
        (
            proof.segments.len(),
            proof.segments[0].reserved,
            proof.confirmed
        ),
        (1, 1, 1)
    );
    assert_eq!(saved.next_range(proof, 1).unwrap().unwrap().first, 102);
}

#[cfg(target_os = "linux")]
#[test]
fn press_releases_only_the_untouched_suffix_of_an_interrupted_numbered_m3_run() {
    let sandbox = Sandbox::new();
    let project = numbered_design("M3", (50., 30.));
    let (path, verify) = prepare_m3_press(
        &sandbox,
        serde_json::json!({"M3":{"simulated/sauto":"accepted"}}),
        &project,
    );
    wait_for_m3_action(
        &sandbox,
        &format!(
            r#"[{verify},{{"t":3.2,"type":"key","name":"p","cmd":true}},{{"t":4.5,"type":"key","name":"Enter"}}]"#
        ),
        "m3-disconnect-after-one",
        "reconcile",
    );
    let saved = Project::load(&path).unwrap();
    let proof = &saved.approvals[0];
    let [segment] = proof.segments.as_slice() else {
        panic!("expected one three-label reservation")
    };
    assert_eq!(
        (
            segment.reserved,
            segment.confirmed,
            segment.pending(),
            segment.released
        ),
        (3, 1, 1, 1)
    );
    assert_eq!(saved.next_range(proof, 1).unwrap().unwrap().first, 104);
}

#[test]
#[cfg(target_os = "linux")]
fn a_running_m3_sample_offers_the_frame_boundary_stop() {
    let sandbox = Sandbox::new();
    let (_, verify, _) = prepare_m3_sample(&sandbox, serde_json::json!({}));
    let script = format!(
        r#"[{verify},{{"t":3.0,"type":"key","name":"p","cmd":true}},{{"t":3.3,"type":"key","name":"Enter"}},{{"t":3.6,"type":"mark","name":"printing"}}]"#
    );
    let tree = sandbox.run_mode(&script, "printing", "1440x900", "m3");
    assert!(shows_text(&tree, "Stop printing"));
    assert!(!shows_text(&tree, "Stop after this label"));
}

#[cfg(target_os = "linux")]
fn print_first_m3_sample(sandbox: &Sandbox, checks: Value) -> (PathBuf, String, Project) {
    let (path, verify, project) = prepare_m3_sample(sandbox, checks);
    wait_for_m3_action(
        sandbox,
        &format!(
            r#"[{verify},{{"t":3.0,"type":"key","name":"p","cmd":true}},{{"t":3.3,"type":"key","name":"Enter"}}]"#
        ),
        "m3",
        "accept-sample",
    );
    // Inspect the saved sample screen. The trace identifies actions but omits their text.
    let tree = sandbox.run_mode(
        &format!(r#"[{verify},{{"t":3.0,"type":"mark","name":"inspection"}}]"#),
        "inspection",
        "1440x900",
        "m3",
    );
    assert!(shows_text(&tree, "Check your sample"), "{tree}");
    assert!(element(&tree, "review-run").is_none());
    let sample = Project::load(&path).unwrap();
    assert_eq!(
        (sample.approvals[0].sent, sample.approvals[0].confirmed),
        (1, 1)
    );
    let settings = std::fs::read(sandbox.config_dir().join("settings.json")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&settings).unwrap()["routine_samples"]["M3"]["simulated/sauto"],
        "printed"
    );
    (path, verify, project)
}

#[test]
#[cfg(target_os = "linux")]
fn a_restored_needed_sample_advances_to_printed_after_one_settled_copy() {
    let sandbox = Sandbox::new();
    print_first_m3_sample(
        &sandbox,
        serde_json::json!({"M3": {"simulated/sauto": "needed"}}),
    );
}

/// A first sample remains due even if optional samples are off. Restarting preserves both
/// the count and the inspection step; only the operator can accept the physical label.
#[test]
#[cfg(target_os = "linux")]
fn the_m3_sample_survives_restart_and_releases_the_remaining_batch() {
    let sandbox = Sandbox::new();
    let (path, verify, project) = print_first_m3_sample(
        &sandbox,
        serde_json::json!({"M3": {"other": "accepted"}, "B1": {"sauto":"accepted"}}),
    );
    wait_for_m3_action(
        &sandbox,
        &format!(
            r#"[{verify},{{"t":3.0,"key":"accept-sample"}},{{"t":3.3,"key":"review-run"}},{{"t":3.6,"key":"confirm"}}]"#
        ),
        "m3",
        "complete",
    );
    let settings = std::fs::read(sandbox.config_dir().join("settings.json")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&settings).unwrap()["routine_samples"]["M3"]["simulated/sauto"],
        "accepted"
    );
    let saved = Project::load(&path).unwrap();
    let proof = &saved.approvals[0];
    // The first sample is a test label, so the batch still printed all three.
    assert_eq!((proof.sent, proof.confirmed), (4, 4));
    assert_eq!((proof.good(), proof.test_labels()), (3, 1));
    assert_eq!(proof.segments.len(), 2);
    assert_eq!(proof.mask, project.approvals[0].mask);
}

#[test]
fn an_interrupted_m3_sample_needs_a_count_before_another_print() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.width_mm = 50.0;
    project.master.height_mm = 30.0;
    project.variants[0].quantity = 3;
    project.approve(0).unwrap();
    let path = sandbox.save("interrupted-sample.peelwell", &project);
    let tree = sandbox.run_mode(&format!(r#"[{},{{"t":3.0,"type":"key","name":"Escape"}},{{"t":3.3,"key":"print-sample"}},{{"t":3.6,"key":"confirm"}},{{"t":8.2,"type":"mark","name":"count"}}]"#,verify_in_press(&path,false)), "count","1440x900","m3-disconnect");
    assert!(element(&tree, "reconcile").is_some());
    assert!(element(&tree, "accept-sample").is_none());
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        (saved.approvals[0].sent, saved.approvals[0].confirmed),
        (1, 0)
    );
    let settings = std::fs::read(sandbox.config_dir().join("settings.json")).unwrap();
    assert!(
        serde_json::from_slice::<Value>(&settings)
            .unwrap()
            .get("routine_samples")
            .is_none()
    );
}

#[test]
fn recording_the_readings_saves_the_winning_density_and_keeps_the_swatch() {
    use peelwell::profiles::{MediaProfile, Offset};
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let source = sandbox.save("reading.peelwell", &project);
    let initial = std::fs::read(&source).unwrap();
    let v = &project.variants[0];
    let folder = sandbox.config_dir().join("media-profiles");
    MediaProfile {
        printer: "M3".into(),
        stock: v.stock,
        ribbon: v.ribbon,
        density: 5,
        offset: Offset { x: 2, y: -1 },
        note: "Existing swatch".into(),
        photo: Some("roll.png".into()),
        measurement: None,
    }
    .save(&folder)
    .unwrap();
    let mut events = vec![open(&source)];
    for (t, key) in [
        (1.2, "press"),
        (1.5, "printer-chip"),
        (1.8, "open-calibration"),
        (2.2, "quality-record"),
        (2.9, "save-reading"),
    ] {
        events.push(format!(r#"{{"t":{t},"key":"{key}"}}"#));
    }
    for (i, (name, value)) in [
        ("density", "2"),
        ("x-ink", "2"),
        ("x-gap", "3"),
        ("y-ink", "4"),
        ("y-gap", "5"),
        ("stock", "Stock A"),
        ("ribbon", "Ribbon B"),
    ]
    .into_iter()
    .enumerate()
    {
        let t = 3.5 + i as f64 * 0.4;
        events.push(format!(
            r#"{{"t":{t},"key":"field-reading-{name}"}},{{"t":{},"type":"type","text":"{value}"}}"#,
            t + 0.15
        ));
    }
    events.push(r#"{"t":6.5,"key":"reading-y"},{"t":6.8,"key":"save-reading"},{"t":7.3,"type":"mark","name":"saved"}"#.into());
    let tree = sandbox.run_sized(&format!("[{}]", events.join(",")), "saved", "1440x900");
    assert!(shows_text(&tree, "Using M3"));
    let saved = MediaProfile::load(&folder, "M3", v.stock, v.ribbon)
        .unwrap()
        .unwrap();
    assert_eq!(saved.density, 2);
    assert_eq!(
        (saved.offset, saved.note.as_str(), saved.photo.as_deref()),
        (Offset { x: 2, y: -1 }, "Existing swatch", Some("roll.png"))
    );
    let m = saved.measurement.unwrap();
    assert_eq!([m.x_ink, m.x_gap, m.y_ink, m.y_gap], [2, 3, 4, 5]);
    assert_eq!(m.spread, peelwell::KnockoutSpread::Y);
    assert_eq!(
        (m.stock_id.as_str(), m.ribbon_id.as_str()),
        ("Stock A", "Ribbon B")
    );
    assert_eq!(std::fs::read(source).unwrap(), initial);
}

#[test]
fn density_chart_opens_separately_and_leaves_the_production_file_untouched() {
    let sandbox = Sandbox::new();
    let source = sandbox.save("source.peelwell", &Project::demo());
    let before = std::fs::read(&source).unwrap();
    let tree = sandbox.run_sized(&format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"open-calibration"}},{{"t":2.1,"key":"density-chart"}},{{"t":3.3,"type":"mark","name":"chart"}}]"#,open(&source)),"chart","1440x900");
    assert!(shows_text(&tree, "Density chart opened"));
    assert!(shows_text(&tree, "D5"));
    assert_eq!(std::fs::read(source).unwrap(), before);
}
