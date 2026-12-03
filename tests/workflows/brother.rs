use super::*;

fn saved_brother_proof(sandbox: &Sandbox) -> PathBuf {
    sandbox.allow_experimental();
    let mut project = Project::demo();
    project
        .master
        .retarget(&printers::named("QL-800").unwrap())
        .unwrap();
    project.master.width_mm = 29.0;
    project.master.height_mm = 40.0;
    project.master.media = Some(peelwell::Media::Continuous);
    project.master.set_built_in_layout(false).unwrap();
    project.master.layers = vec![peelwell::Layer::placed(
        "Square".into(),
        [50.0, 50.0, 30.0, 30.0],
        peelwell::LayerKind::Shape {
            shape: "rect".into(),
            filled: true,
            stroke: 1.0,
            options: Default::default(),
        },
    )];
    project.approve(0).unwrap();
    sandbox.save("usb.peelwell", &project)
}

fn brother_confirmation(path: &Path) -> String {
    format!(
        r#"{},{{"t":1.1,"key":"press"}},{{"t":1.3,"key":"printer-chip"}},{{"t":1.5,"key":"scan"}},{{"t":1.8,"type":"key","name":"Escape"}},{{"t":2.1,"type":"key","name":"p","cmd":true}}"#,
        open(path)
    )
}

#[test]
fn press_counts_an_approved_brother_page_after_usb_completion() {
    let sandbox = Sandbox::new();
    let path = saved_brother_proof(&sandbox);
    let start = brother_confirmation(&path);
    let events =
        format!(r#"[{start},{{"t":2.5,"key":"confirm"}},{{"t":3.2,"type":"mark","name":"end"}}]"#);
    let tree = sandbox.run(&events, "end");
    assert!(shows_text(&tree, "Brother QL-800"));
    let log = sandbox.last_print_log();
    assert!(
        log.contains("Printer: QL-800")
            && log.contains("TX 3 bytes 1B 69 53")
            && log.contains("RX 32 bytes")
            && log.contains("[image data]")
            && log.contains("Completed."),
        "{log}"
    );
    let copied = sandbox.run(r#"[{"t":0.4,"key":"open-settings"},{"t":0.8,"key":"settings-about"},{"t":1.2,"key":"copy-print-log"},{"t":1.6,"type":"mark","name":"done"}]"#, "done");
    assert!(
        shows_text(&copied, "Print log copied."),
        "the saved session is available after restart"
    );
    let saved = Project::load(path).unwrap();
    assert!(saved.approvals[0].confirmed > 0);
    assert_eq!(saved.approvals[0].sent, saved.approvals[0].confirmed);
}

#[test]
fn a_cancelled_or_unsavable_brother_run_never_starts() {
    let sandbox = Sandbox::new();
    let path = saved_brother_proof(&sandbox);
    let start = brother_confirmation(&path);
    let events = |action: &str| {
        format!(r#"[{start},{{"t":2.5,"key":"{action}"}},{{"t":3.2,"type":"mark","name":"end"}}]"#)
    };
    let tree = sandbox.run(&events("cancel"), "end");
    assert_eq!(
        element(&tree, "density-link").unwrap()["label"],
        "Density is set by the printer. Open printer panel"
    );
    assert_eq!(Project::load(&path).unwrap().approvals[0].sent, 0);

    // A directory in place of the lock file makes reservation fail on all platforms.
    let lock = Project::lock_path(&path).unwrap();
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(lock).unwrap();
    let tree = sandbox.run(&events("confirm"), "end");
    assert!(shows_text(
        &tree,
        "Nothing was sent. Could not reserve the run"
    ));
    let approval = &Project::load(&path).unwrap().approvals[0];
    assert_eq!((approval.sent, approval.confirmed), (0, 0));
}

#[test]
fn an_interrupted_brother_run_survives_restart_and_blocks_resending() {
    let sandbox = Sandbox::new();
    let path = saved_brother_proof(&sandbox);
    let frozen = Project::load(&path).unwrap().approvals[0].mask.clone();
    let start = brother_confirmation(&path);
    let events =
        format!(r#"[{start},{{"t":2.5,"key":"confirm"}},{{"t":3.2,"type":"mark","name":"end"}}]"#);
    let tree = sandbox.run_mode(&events, "end", "1240x820", "brother-interrupted");
    assert!(shows_text(&tree, "Count the labels that came out"));
    let log = sandbox.last_print_log();
    assert!(
        log.contains("Failed:") && log.contains("RX 32 bytes") && log.contains("[image data]"),
        "{log}"
    );
    let reserved = Project::load(&path).unwrap().approvals[0].sent;
    assert!(reserved > 0);

    // A fresh, healthy receiver cannot resume or retry the reservation.
    let tree = sandbox.run(
        &format!(r#"[{start},{{"t":2.8,"type":"mark","name":"end"}}]"#),
        "end",
    );
    assert!(shows_text(&tree, "Reconcile the outstanding labels"));
    let approval = &Project::load(path).unwrap().approvals[0];
    assert_eq!((approval.sent, approval.confirmed), (reserved, 0));
    assert_eq!(approval.mask, frozen);
}
