use super::*;

/// A free-form design whose only layer is a picture with a pinhole in its solid shape and a
/// loose speck beside it, one picture pixel to a printer dot.
fn speckled_picture() -> Project {
    let (w, h) = (60u32, 60u32);
    let stride = w.div_ceil(8) as usize;
    let mut bits = vec![0u8; stride * h as usize];
    let mut ink = |x: u32, y: u32, on: bool| {
        let byte = &mut bits[y as usize * stride + x as usize / 8];
        let flag = 0x80 >> (x % 8);
        if on { *byte |= flag } else { *byte &= !flag }
    };
    for y in 5..45 {
        for x in 5..45 {
            ink(x, y, true);
        }
    }
    ink(25, 25, false);
    ink(54, 54, true);
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    project.master.layers = vec![peelwell::Layer::placed(
        "Downsampled logo".into(),
        [100., 50., w as f32, h as f32],
        peelwell::LayerKind::Image {
            binding: None,
            logo: peelwell::Logo {
                width: w,
                height: h,
                bits: bits.into(),
            },
            source: None,
        },
    )];
    project
}

#[test]
fn the_dot_check_reports_a_picture_s_problems_under_the_label() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("logo.peelwell", &speckled_picture());
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.6,"type":"mark","name":"checked"}}]"#,
            open(&path)
        ),
        "checked",
    );
    let line = element(&tree, "dot-check").expect("the dot check line");
    assert_eq!(line["label"], "Dot check: 2 warnings", "{line}");
    assert_eq!(text_at(&tree, "dot-check/facts"), "2 warnings");
    // Approval stays open, and its card points at the warnings.
    let card = element(&tree, "dot-warnings").expect("the approval card mentions them");
    assert_eq!(card["label"], "2 dot check warnings to review");
    assert!(element(&tree, "approve-sample").is_some());

    // The list names the layer and what's wrong, and leads to the layer.
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.6,"key":"dot-check"}},
        {{"t":2.0,"type":"mark","name":"open"}}]"#,
            open(&path)
        ),
        "open",
    );
    assert!(
        element(&tree, "dot-check-list").is_some(),
        "the list opened"
    );
    assert_eq!(text_at(&tree, "finding-0/words/what"), "Loose speck");
    assert_eq!(
        text_at(&tree, "finding-1/words/what"),
        "Pinhole in solid ink"
    );
    // A row names its layer; where each finding sits shows on the label instead.
    assert_eq!(text_at(&tree, "finding-1/words/where"), "Downsampled logo");
    assert_eq!(focused(&tree).as_deref(), Some("select-0"));
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.6,"key":"dot-check"}},
        {{"t":2.1,"key":"select-1"}},
        {{"t":2.5,"type":"mark","name":"selected"}}]"#,
            open(&path)
        ),
        "selected",
    );
    assert!(
        element(&tree, "dot-check-list").is_none(),
        "the list closed"
    );
    assert_eq!(
        focused(&tree).as_deref(),
        Some("layer-0"),
        "the layer is selected"
    );
}

#[test]
fn a_clean_label_says_so() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("clean.peelwell", &Project::demo());
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.6,"type":"mark","name":"checked"}}]"#,
            open(&path)
        ),
        "checked",
    );
    assert_eq!(text_at(&tree, "dot-check/facts"), "no problems found");
    assert!(element(&tree, "dot-warnings").is_none());
}

#[test]
fn refine_shows_the_module_width_of_the_selected_variant() {
    let sandbox = Sandbox::new();
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.layers = vec![peelwell::Layer::placed(
        "Scan label".into(),
        [30., 30., 87., 87.],
        peelwell::LayerKind::code("12", peelwell::CodeKind::Qr),
    )];
    let path = sandbox.save("code.peelwell", &p);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.2,"key":"refine-scope"}},{{"t":2.3,"type":"mark","name":"measured"}}]"#,
            open(&path)
        ),
        "measured",
    );
    assert!(element(&tree, "quality-checks").is_some());
    assert!(shows_text(&tree, "QR cells are 3 dots. Use at least 4."));
}

#[test]
fn using_a_material_reading_refreshes_refine_without_editing_artwork() {
    let sandbox = Sandbox::new();
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.layers = vec![peelwell::Layer::placed(
        "Vertical stroke".into(),
        [40., 40., 2., 16.],
        peelwell::LayerKind::Shape {
            shape: "rect".into(),
            filled: true,
            stroke: 1.,
            options: Default::default(),
        },
    )];
    let profile = peelwell::profiles::MediaProfile {
        printer: p.master.printer_name().into(),
        stock: p.variants[0].stock,
        ribbon: p.variants[0].ribbon,
        density: 3,
        offset: Default::default(),
        note: String::new(),
        photo: None,
        measurement: Some(peelwell::profiles::QualityMeasurement {
            density: 3,
            mode: Default::default(),
            date: chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            x_ink: 3,
            x_gap: 1,
            y_ink: 1,
            y_gap: 1,
            stock_id: "Test roll".into(),
            ribbon_id: String::new(),
            spread: Default::default(),
        }),
    };
    profile
        .save(&sandbox.config_dir().join("media-profiles"))
        .unwrap();
    let path = sandbox.save("stock.peelwell", &p);
    let before = std::fs::read(&path).unwrap();
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"refine-scope"}},{{"t":1.6,"key":"press"}},
        {{"t":1.9,"key":"printer-chip"}},{{"t":2.1,"key":"open-calibration"}},
        {{"t":2.3,"key":"quality-profile"}},{{"t":2.6,"key":"use-profile"}},
        {{"t":2.9,"type":"key","name":"Escape"}},{{"t":3.1,"key":"design"}},
        {{"t":3.6,"type":"mark","name":"ready"}}]"#,
            open(&path)
        ),
        "ready",
    );
    assert!(element(&tree, "quality-checks").is_some());
    assert!(shows_text(&tree, "X ink ≤2 · min 3 dots"));
    assert!(shows_text(&tree, "Test roll"));
    assert_eq!(std::fs::read(path).unwrap(), before);
}
