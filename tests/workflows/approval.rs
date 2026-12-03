use super::*;

#[test]
fn a_saved_design_reopens_with_its_variants_and_approval() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.title = "Field collection".into();
    project.approve(0).unwrap();
    let path = sandbox.save("field.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"type":"mark","name":"open"}}]"#,
            open(&path)
        ),
        "open",
    );
    assert!(
        shows_text(&tree, "field.peelwell — Peelwell"),
        "window title"
    );
    for variant in &project.variants {
        assert!(
            shows_text(&tree, &variant.name),
            "variant {} is listed",
            variant.name
        );
    }
    assert!(
        shows_text(&tree, "Approved proof #1"),
        "the approval is current"
    );
}

#[test]
fn approving_a_proof_saves_it_with_its_printer_and_media() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("jars.peelwell", &Project::demo());
    sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"approve"}},{{"t":2.2,"type":"mark","name":"approved"}}]"#,
            open(&path)
        ),
        "approved",
    );
    let saved = Project::load(&path).unwrap();
    assert_eq!(
        saved.approvals.len(),
        1,
        "the approval was written to the file"
    );
    let approval = &saved.approvals[0];
    assert_eq!(approval.printer_name(), "M3");
    assert_eq!(approval.mask.dpi, 300);
}

#[test]
fn a_variant_without_approval_offers_to_approve_it() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("pending.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"variant-1"}},{{"t":1.6,"key":"variant-more"}},{{"t":2.0,"type":"mark","name":"pending"}}]"#,
            open(&path)
        ),
        "pending",
    );
    assert!(
        shows_text(&tree, "Approve proof"),
        "the top bar offers approval"
    );
    assert!(shows_text(&tree, "Not approved yet"), "the card says why");
    for action in ["Duplicate variant", "Remove variant…"] {
        assert!(
            shows_text(&tree, action),
            "the variant menu offers {action}"
        );
    }
}

#[test]
fn press_exports_the_selected_proofs_frozen_artwork() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    project.approve(1).unwrap();
    // The live artwork of the proof's variant has moved on since it was approved.
    project.variants[1].detail = "SPECIMEN 99".into();
    let frozen = project.approvals[1].mask.clone();
    let path = sandbox.save("export.peelwell", &project);
    let out = sandbox.path("exported.png");
    sandbox.run(
        &format!(
            r#"[{},{{"t":1.3,"key":"variant-0"}},{{"t":1.5,"key":"press"}},{{"t":1.8,"key":"proof-2"}},{{"t":2.0,"key":"mast-more"}},{{"t":2.3,"key":"export-png"}},{{"t":2.6,"type":"file-dialog","path":{:?}}},{{"t":3.0,"type":"mark","name":"exported"}}]"#,
            open(&path),
            out.to_str().unwrap()
        ),
        "exported",
    );
    let expected = sandbox.path("expected.png");
    frozen.save_png(&expected).unwrap();
    assert_eq!(
        std::fs::read(&out).expect("the export was written"),
        std::fs::read(&expected).unwrap(),
        "the export is proof #2's frozen mask, not the Design selection or its live artwork"
    );
}

#[test]
fn press_names_an_old_proof_by_what_it_froze() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.variants[0].detail = "Lot A".into();
    project.approve(0).unwrap();
    project.variants[0].detail = "Lot B".into();
    let path = sandbox.save("lots.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.7,"key":"proof-1"}},{{"t":2.0,"type":"mark","name":"proof"}}]"#,
            open(&path)
        ),
        "proof",
    );
    assert_eq!(text_at(&tree, "run/name"), "Sandstone");
    assert_eq!(
        text_at(&tree, "run/lede"),
        "100 labels",
        "the header shows the approval's own quantity, not the variant's new detail"
    );
}

#[test]
fn press_counts_only_runs_it_can_print() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    for i in 0..3 {
        project.approve(i).unwrap();
    }
    // Sandstone's run is complete; Basalt's was interrupted and awaits a count.
    let quantity = project.approvals[0].quantity;
    project.approvals[0].sent = quantity;
    project.approvals[0].confirmed = quantity;
    project.approvals[1].sent = 20;
    project.approvals[1].confirmed = 12;
    let path = sandbox.save("runs.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.8,"type":"mark","name":"press"}}]"#,
            open(&path)
        ),
        "press",
    );
    assert_eq!(text_at(&tree, "queue/head/count"), "1", "only Quartzite");
    assert_eq!(text_at(&tree, "queue/head/awaiting"), "1 to count");
    assert_eq!(
        text_at(&tree, "navigation/press/badge"),
        "1",
        "the tab agrees"
    );
    assert_eq!(
        element(&tree, "navigation/press").unwrap()["label"],
        "Press, 1 approved proof ready, 1 run to count"
    );
}
