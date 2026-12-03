use super::*;

/// A saved design for an experimental Phomemo printer, with one approved proof.
fn phomemo_job(sandbox: &Sandbox, model: &str, quantity: u32) -> PathBuf {
    sandbox.allow_experimental();
    let mut project = Project::demo();
    project
        .master
        .retarget(&printers::named(model).unwrap())
        .unwrap();
    project.master.width_mm = 40.0;
    project.master.height_mm = 24.0;
    project.variants[0].quantity = quantity;
    project.approve(0).unwrap();
    sandbox.save("labels.peelwell", &project)
}

/// Open the design, choose the simulated Phomemo printer in Press and verify it.
fn select_phomemo(path: &Path, model: &str) -> String {
    format!(
        r#"{},{{"t":1.2,"key":"press"}},{{"t":1.4,"key":"printer-chip"}},{{"t":1.6,"key":"scan"}},{{"t":2.0,"key":"printer-phomemo:simulated:{model}"}},{{"t":2.7,"key":"verify"}},{{"t":3.1,"type":"key","name":"Escape"}}"#,
        open(path)
    )
}

#[test]
fn press_finds_verifies_and_counts_a_phomemo_print() {
    let sandbox = Sandbox::new();
    let path = phomemo_job(&sandbox, "M110", 2);
    let start = select_phomemo(&path, "M110");
    let tree = sandbox.run_mode(
        &format!(
            r#"[{start},{{"t":3.3,"key":"print-sample"}},{{"t":3.6,"key":"confirm"}},{{"t":5.0,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
        "phomemo",
    );
    assert!(shows_text(&tree, "Phomemo M110"));
    // The sample is a test label: it printed, and the run still has both labels to print.
    assert!(
        shows_text(
            &tree,
            "Test label printed and recorded as a misprint. The labels still to print haven’t changed."
        ),
        "{tree}"
    );
    assert!(element(&tree, "mode-speed").is_none());
    let proof = &Project::load(path).unwrap().approvals[0];
    assert_eq!((proof.sent, proof.confirmed), (1, 1));
    assert_eq!((proof.test_labels(), proof.remaining()), (1, 2));
}

#[test]
fn shipping_labels_print_only_after_the_stock_is_confirmed() {
    let sandbox = Sandbox::new();
    let path = phomemo_job(&sandbox, "PM-241-BT", 2);
    let sample = format!(
        r#"{},{{"t":3.3,"key":"print-sample"}}"#,
        select_phomemo(&path, "PM-241-BT")
    );
    let tree = sandbox.run_mode(
        &format!(
            r#"[{sample},{{"t":3.6,"key":"confirm"}},{{"t":3.9,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
        "phomemo",
    );
    assert!(
        shows_text(&tree, "I loaded 40 × 24 mm labels with gaps"),
        "{tree}"
    );
    assert_eq!(element(&tree, "confirm").unwrap()["focusable"], false);
    assert_eq!(Project::load(&path).unwrap().approvals[0].sent, 0);
    sandbox.allow_experimental();
    sandbox.run_mode(
        &format!(
            r#"[{sample},{{"t":3.6,"key":"stock-loaded"}},{{"t":3.9,"key":"confirm"}},{{"t":5.5,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
        "phomemo",
    );
    let proof = &Project::load(path).unwrap().approvals[0];
    assert_eq!((proof.sent, proof.confirmed), (1, 1));
}

#[test]
fn an_interrupted_phomemo_run_reports_confirmed_copies_and_keeps_the_whole_reservation() {
    let sandbox = Sandbox::new();
    let path = phomemo_job(&sandbox, "M110", 2);
    let start = select_phomemo(&path, "M110");
    let tree = sandbox.run_mode(
        &format!(
            r#"[{start},{{"t":3.3,"type":"key","name":"p","cmd":true}},{{"t":3.6,"key":"confirm"}},{{"t":5.2,"type":"mark","name":"end"}}]"#
        ),
        "end",
        "1440x900",
        "phomemo-lid-after-one",
    );
    assert!(shows_text(&tree, "confirmed 1 of 2"), "{tree}");
    assert!(shows_text(&tree, "Count the labels that came out"));
    let proof = &Project::load(path).unwrap().approvals[0];
    assert_eq!((proof.sent, proof.confirmed), (2, 0));
}
