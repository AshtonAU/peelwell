use super::*;

#[test]
fn gallery_opens_a_searched_template_and_saves_a_new_identity() {
    let sandbox = Sandbox::new();
    let path = sandbox.path("pantry.peelwell");
    let steps = format!(
        r#"[{{"t":0.4,"key":"create"}},{{"t":0.8,"key":"gallery-search"}},{{"t":1.1,"type":"type","text":"pantry jar"}},{{"t":2.0,"key":"template-pantry"}},{{"t":2.7,"type":"key","name":"s","cmd":true}},{{"t":3.1,"type":"file-dialog","path":{:?}}},{{"t":3.7,"type":"mark","name":"saved"}}]"#,
        path.to_str().unwrap()
    );
    let tree = sandbox.run(&steps, "saved");
    assert!(element(&tree, "template-grid").is_none());
    let p = Project::load(path).unwrap();
    assert_eq!(p.title, "Pantry jar");
    assert!(p.identity.is_some() && p.approvals.is_empty() && p.versions.is_empty());
    assert!(p.render(0).unwrap().bits.iter().any(|&b| b != 0));
}

#[test]
fn gallery_rows_and_proofs_fit_inside_the_scroll_view_at_every_window_size() {
    let sandbox = Sandbox::new();
    let steps = r#"[{"t":0.4,"key":"create"},{"t":2.2,"type":"mark","name":"gallery"}]"#;
    for (size, last_tile) in [
        ("1100x720", "template-jam"),
        ("1280x800", "template-spice"),
        ("1440x900", "template-spice"),
    ] {
        let tree = sandbox.run_sized(steps, "gallery", size);
        let horizontal = |path: &str| {
            let e = element(&tree, path).unwrap();
            let left = e["rect"][0].as_f64().unwrap();
            (left, left + e["rect"][2].as_f64().unwrap())
        };
        let (left, right) = horizontal("results");
        let (first, _) = horizontal("row-0/template-pantry/plate");
        let (plate_l, plate_r) = horizontal(&format!("row-0/{last_tile}/plate"));
        let (proof_l, proof_r) = horizontal(&format!("row-0/{last_tile}/plate/proof"));
        assert!((first - left).abs() < 0.1, "{size}");
        assert!(
            (right - plate_r - 8.0).abs() < 0.1,
            "{size}: {right}, {plate_r}"
        );
        assert!(
            proof_l - plate_l >= 15.9 && plate_r - proof_r >= 15.9,
            "{size}"
        );
    }
}

#[test]
fn new_design_from_the_canvas_keeps_its_selected_printer() {
    let sandbox = Sandbox::new();
    let mut original = Project::demo();
    original
        .master
        .retarget(&peelwell::printers::named("D11").unwrap())
        .unwrap();
    let path = sandbox.save("narrow-roll.peelwell", &original);
    let blank = sandbox.path("blank.peelwell");
    let enter = format!(
        r#"{},{{"t":1.1,"type":"key","name":"n","cmd":true}}"#,
        open(&path)
    );
    let tree = sandbox.run(
        &format!(r#"[{enter},{{"t":2.0,"type":"mark","name":"browse"}}]"#),
        "browse",
    );
    assert!(shows_text(&tree, "D11 · Sizes that fit"));
    let steps = format!(
        r#"[{enter},{{"t":2.0,"key":"template-blank"}},{{"t":2.6,"type":"key","name":"s","cmd":true}},{{"t":3.0,"type":"file-dialog","path":{:?}}},{{"t":3.6,"type":"mark","name":"saved"}}]"#,
        blank.to_str().unwrap()
    );
    sandbox.run(&steps, "saved");
    let project = Project::load(blank).unwrap();
    assert_eq!(project.master.printer_name(), "D11");
    assert!(project.identity.is_some() && project.approvals.is_empty());
    assert!(project.render(0).unwrap().bits.iter().all(|b| *b == 0));
}

#[test]
fn blank_gallery_design_saves_the_chosen_printer_and_roll() {
    let sandbox = Sandbox::new();
    let path = sandbox.path("chosen.peelwell");
    let steps = format!(
        r#"[{{"t":0.3,"key":"create"}},{{"t":0.8,"key":"gallery-printer"}},{{"t":1.2,"key":"choose-D11"}},{{"t":1.6,"key":"gallery-size"}},{{"t":2.0,"key":"choose-size-1"}},{{"t":2.4,"key":"template-blank"}},{{"t":3.0,"type":"key","name":"s","cmd":true}},{{"t":3.4,"type":"file-dialog","path":{:?}}},{{"t":4.0,"type":"mark","name":"saved"}}]"#,
        path.to_str().unwrap()
    );
    sandbox.run_sized(&steps, "saved", "1100x720");
    let project = Project::load(path).unwrap();
    assert_eq!(project.title, "Untitled design");
    assert_eq!(project.master.printer_name(), "D11");
    let printer = printers::named("D11").unwrap();
    let sizes = peelwell::labels::presets(&printer, peelwell::Media::Gap);
    let expected = sizes
        .iter()
        .filter(|p| {
            peelwell::labels::fits(&printer, p.across_mm)
                && peelwell::labels::feeds(&printer, p.along_mm)
        })
        .nth(1)
        .unwrap();
    assert_eq!(
        (project.master.width_mm, project.master.height_mm),
        peelwell::labels::design_size(&printer, expected.across_mm, expected.along_mm)
    );
}

#[test]
fn a_size_picker_row_lists_both_plain_and_cable_stock_with_that_face() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project
        .master
        .retarget(&peelwell::printers::named("B1").unwrap())
        .unwrap();
    let path = sandbox.save("roll-variants.peelwell", &project);
    let steps = format!(
        r#"[{},{{"t":1.2,"key":"master-scope"}},{{"t":1.6,"key":"label-sizes"}},{{"t":2.5,"type":"mark","name":"sizes"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&steps, "sizes");
    assert!(shows_text(
        &tree,
        "30 × 25 mm, Die-cut · B series  /  Die-cut cable flag · 45 mm tail · B series"
    ));
}

#[test]
fn fresh_welcome_selects_a_roll_and_opens_templates() {
    let sandbox = Sandbox::fresh();
    let tree=sandbox.run(r#"[{"t":0.4,"key":"setup-printer-M3"},{"t":0.8,"key":"setup-product-m2-brushed-silver-40x20"},{"t":1.2,"key":"setup-template"},{"t":1.8,"type":"mark","name":"end"}]"#,"end");
    assert!(element(&tree, "gallery-search").is_some());
    let settings: Value =
        serde_json::from_slice(&std::fs::read(sandbox.config_dir().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(settings["printer_model"], "M3");
    let reopened = sandbox.run(r#"[{"t":0.4,"type":"mark","name":"end"}]"#, "end");
    assert!(element(&reopened, "library-root").is_some());
    assert!(element(&reopened, "setup-skip").is_none());
}
