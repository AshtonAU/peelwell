use super::*;

#[test]
fn filling_a_shape_sets_its_visible_and_accessible_checkmark() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("shape.peelwell", &Project::demo());
    let tree = sandbox.run(&format!(
        r#"[{},{{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"add-artwork"}},{{"t":1.5,"key":"add-rounded-rectangle"}},{{"t":1.8,"key":"fill"}},{{"t":2.1,"key":"save"}},{{"t":2.5,"type":"mark","name":"filled"}}]"#,
        open(&path)
    ), "filled");
    assert!(element(&tree, "fill/mark/tick").is_some());
    let tree: Value = serde_json::from_str(&tree).unwrap();
    fn fill_checkbox(node: &Value) -> Option<&Value> {
        if node["key"] == "fill" && node["role"] == "check-box" {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(fill_checkbox)
    }
    let control = fill_checkbox(&tree["accessibility"]).expect("Fill shape checkbox");
    assert!(
        control["states"]
            .as_array()
            .unwrap()
            .iter()
            .any(|state| state == "checked")
    );
    let saved = Project::load(&path).unwrap();
    assert!(matches!(
        saved.master.layers.last().unwrap().kind,
        peelwell::LayerKind::Shape { filled: true, .. }
    ));
}

#[test]
fn export_svg_sheet_from_document_menu() {
    let home = Sandbox::new();
    let file = home.save("pantry.peelwell", &Project::demo());
    let dest = home.path("pantry.svg");
    let events = format!(
        r#"[{},{{"t":1.4,"key":"mast-more"}},{{"t":1.6,"key":"export-pages"}},{{"t":1.8,"key":"svg"}},{{"t":2.0,"key":"all"}},{{"t":2.2,"key":"letter"}},{{"t":2.4,"key":"on"}},{{"t":2.6,"key":"confirm"}},{{"t":3.0,"type":"file-dialog","path":{:?}}},{{"t":4.3,"type":"mark","name":"done"}}]"#,
        open(&file),
        dest.to_str().unwrap()
    );
    home.run(&events, "done");
    let svg = std::fs::read_to_string(dest).unwrap();
    assert!(svg.contains("215.9mm"));
    assert!(svg.contains("<path"));
    assert_eq!(
        svg.matches("<image ").count(),
        Project::demo().variants.len()
    );
}

#[test]
fn library_import_opens_editable_artwork_and_reports_unconverted_objects() {
    let sandbox = Sandbox::new();
    let path = sandbox.path("spools.glabels");
    std::fs::write(&path, include_bytes!("../fixtures/import/spools.glabels")).unwrap();
    let events = serde_json::json!([
        {"t":0.4,"key":"import-design"},
        {"t":0.7,"type":"file-dialog","path":path},
        {"t":1.5,"type":"mark","name":"imported"}
    ]);
    let tree = sandbox.run(&events.to_string(), "imported");
    assert!(shows_text(&tree, "1 object couldn’t be converted"));
    assert!(shows_text(&tree, "Approval blocked"));
    assert!(shows_text(&tree, "spools"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_pending_import_keeps_the_window_responsive_and_preserves_a_newer_document() {
    use rustix::fs::{CWD, Mode, mkfifoat};
    use std::io::Write;
    use std::time::{Duration, Instant};

    let sandbox = Sandbox::new();
    let pending = sandbox.path("pending.glabels");
    mkfifoat(CWD, &pending, Mode::RUSR | Mode::WUSR).unwrap();
    let mut pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&pending)
        .unwrap();
    let newer = sandbox.save("newer.peelwell", &Project::demo());
    let settings = sandbox.config_dir().join("settings.json");
    let release = std::thread::spawn(move || {
        // Hold the import open until the window has processed the second file picker.
        // The deadline also releases a regressed, blocking window so the test can fail.
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if std::fs::read_to_string(&settings).is_ok_and(|s| s.contains("newer.peelwell")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        pipe.write_all(include_bytes!("../fixtures/import/spools.glabels"))
            .unwrap();
    });
    let events = serde_json::json!([
        {"t":0.4,"key":"import-design"},
        {"t":0.7,"type":"file-dialog","path":pending},
        {"t":1.0,"key":"open"},
        {"t":1.3,"type":"file-dialog","path":newer},
        {"t":2.4,"type":"mark","name":"end"}
    ]);
    let tree = sandbox.run(&events.to_string(), "end");
    release.join().unwrap();
    assert!(shows_text(&tree, "newer.peelwell"));
    assert!(shows_text(
        &tree,
        "The open design changed. Choose the label file again."
    ));
}

#[test]
fn adding_an_svg_places_a_portable_vector_layer_with_flip_controls() {
    let sandbox = Sandbox::new();
    let mut blank = Project::demo();
    blank.master.set_built_in_layout(false).unwrap();
    let path = sandbox.save("vector.peelwell", &blank);
    let drawing = sandbox.path("corner.svg");
    let xml = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 20"><path d="M0 0h15v8H0Z"/></svg>"#;
    std::fs::write(&drawing, xml).unwrap();
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.1,"key":"show-layers"}},
        {{"t":1.3,"key":"add-artwork"}},
        {{"t":1.5,"key":"add-image"}},
        {{"t":1.7,"type":"file-dialog","path":{:?}}},
        {{"t":2.1,"key":"svg-flip-horizontal"}},
        {{"t":2.4,"type":"key","name":"s","cmd":true}},
        {{"t":2.7,"type":"mark","name":"end"}}]"#,
            open(&path),
            drawing.to_str().unwrap()
        ),
        "end",
    );
    std::fs::remove_file(drawing).unwrap();
    let project = Project::load(path).unwrap();
    let layer = project.master.layers.last().unwrap();
    let peelwell::LayerKind::Svg { artwork } = &layer.kind else {
        panic!("expected vector artwork")
    };
    assert_eq!(artwork.svg.as_ref(), xml);
    assert!(artwork.flip_horizontal);
    let (w, h) = project.master.size_dots().unwrap();
    assert!((layer.x + layer.width / 2. - w as f32 / 2.).abs() <= 0.5);
    assert!((layer.y + layer.height / 2. - h as f32 / 2.).abs() <= 0.5);
    assert!(element(&tree, "canvas-handles").is_some());
}

#[test]
fn the_canvas_switches_between_artwork_and_print_and_exports_the_artwork() {
    let sandbox = Sandbox::new();
    let project = artwork_design();
    let path = sandbox.save("honey.peelwell", &project);
    let preview = sandbox.path("preview.png");
    let sheet = sandbox.path("sheet.png");
    let proof = "workbench/stage-area/proof-frame/proof";
    let label = |tree: &str| {
        element(tree, proof).unwrap()["label"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let selected = |tree: &str, key: &str| {
        element(tree, &format!("proof-view/{key}")).unwrap()["itemSelected"] == true
    };
    let steps = format!(
        r#"{},{{"t":1.3,"key":"view-artwork"}},{{"t":1.8,"type":"mark","name":"artwork"}},
        {{"t":2.0,"type":"key","name":"y","cmd":true}},{{"t":2.4,"type":"mark","name":"print"}},
        {{"t":2.6,"key":"view-dots"}},{{"t":2.8,"type":"key","name":"y","cmd":true}},{{"t":3.2,"type":"mark","name":"back"}},
        {{"t":3.4,"type":"key","name":"y","cmd":true}},{{"t":3.8,"type":"mark","name":"dots"}},
        {{"t":4.0,"type":"key","name":"y","cmd":true}},
        {{"t":4.4,"key":"mast-more"}},{{"t":4.7,"key":"export-artwork"}},{{"t":5.0,"type":"file-dialog","path":{:?}}},
        {{"t":5.6,"key":"mast-more"}},{{"t":5.9,"key":"export-artwork-sheet"}},{{"t":6.2,"type":"file-dialog","path":{:?}}},
        {{"t":7.0,"type":"mark","name":"exported"}}"#,
        open(&path),
        preview,
        sheet
    );
    let at = |mark: &str| sandbox.run(&format!("[{steps}]"), mark);

    let tree = at("artwork");
    assert!(label(&tree).starts_with("Artwork of"), "{}", label(&tree));
    assert!(selected(&tree, "view-artwork"));
    assert!(text_at(&tree, "proof-status/fit/facts").contains("smooth artwork"));

    // Ctrl+Y goes to the dots in the label's colours, and back to the dots last shown.
    let tree = at("print");
    assert!(
        label(&tree).ends_with("material preview"),
        "{}",
        label(&tree)
    );
    assert!(selected(&tree, "view-material"));
    let tree = at("back");
    assert!(selected(&tree, "view-artwork"));
    let tree = at("dots");
    assert!(selected(&tree, "view-dots"));
    assert!(label(&tree).ends_with("print dots"), "{}", label(&tree));

    let tree = at("exported");
    assert!(
        shows_text(&tree, "Exported sheet.png"),
        "the sheet export was reported"
    );
    let (w, h) = project.master.size_dots().unwrap();
    let saved = image::open(&preview).expect("the preview was written");
    assert_eq!(
        (saved.width(), saved.height()),
        (
            w * peelwell::artwork::EXPORT_SCALE,
            h * peelwell::artwork::EXPORT_SCALE
        )
    );
    let saved = image::open(&sheet).expect("the contact sheet was written");
    assert!(saved.width() > w * 2 && saved.height() > h);

    // The view is kept for the next session, and nothing touched the design.
    let settings = std::fs::read_to_string(sandbox.config_dir().join("settings.json")).unwrap();
    assert!(
        settings.contains(r#""proof_view": "artwork""#),
        "{settings}"
    );
    assert_eq!(Project::load(&path).unwrap().master, project.master);
    let reopened = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"type":"mark","name":"open"}}]"#,
            open(&path)
        ),
        "open",
    );
    assert!(label(&reopened).starts_with("Artwork of"));
}

#[test]
fn refinement_applies_the_shared_type_size_in_one_undo_step() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.variants.truncate(2);
    project.variants[0].name = "Zinc".into();
    project.variants[1].name = "Magnesium bisglycinate".into();
    project.master.layers=vec![serde_json::from_value(serde_json::json!({
        "name":"Product","x":80.0,"y":60.0,"width":180.0,"height":62.0,"rotation":0.0,
        "kind":{"type":"text","value":"{name}","font_size":46.0,"align":"center","valign":"middle","bold":true,"invert":false}
    })).unwrap()];
    let path = sandbox.save("names.peelwell", &project);
    let events = format!(
        r#"[{},{{"t":1.1,"key":"refine-scope"}},{{"t":1.6,"key":"refine-uniform-0"}},{{"t":2.1,"type":"key","name":"s","cmd":true}},"#,
        open(&path)
    );
    let tree = sandbox.run(
        &format!(r#"{events}{{"t":2.4,"type":"mark","name":"fixed"}}]"#),
        "fixed",
    );
    assert!(element(&tree, "refine-uniform-0").is_none());
    let fixed = Project::load(&path).unwrap();
    assert!(matches!(
        fixed.master.layers[0].kind,
        peelwell::LayerKind::Text {
            uniform_size: true,
            ..
        }
    ));
    project.save(sandbox.path("before.peelwell")).unwrap();
    let other = sandbox.path("before.peelwell");
    sandbox.run(&format!(r#"[{},{{"t":1.1,"key":"refine-scope"}},{{"t":1.6,"key":"refine-uniform-0"}},{{"t":2.0,"type":"key","name":"z","cmd":true}},{{"t":2.3,"type":"key","name":"s","cmd":true}},{{"t":2.6,"type":"mark","name":"undone"}}]"#,open(&other)),"undone");
    assert_eq!(
        Project::load(other).unwrap().master.layers,
        project.master.layers
    );
}

#[test]
fn refine_fits_clipped_text_and_keeps_the_knockout_clear() {
    let sandbox = Sandbox::new();
    let mut project: Project =
        serde_json::from_str(include_str!("../fixtures/knockout.peelwell")).unwrap();
    project.variants.truncate(1);
    project.master.layers.push(
        serde_json::from_value(serde_json::json!({
            "name":"Caption", "x":56, "y":158, "width":360, "height":12, "rotation":0,
            "kind":{"type":"text","value":"KEEP REFRIGERATED","font_size":28.35,
                    "align":"left","valign":"top","bold":false,"invert":false,"wrap":"wrap"}
        }))
        .unwrap(),
    );
    let path = sandbox.save("packet.peelwell", &project);
    let start = format!(r#"[{},{{"t":1.1,"key":"refine-scope"}},"#, open(&path));
    let findings = sandbox.run(
        &format!(r#"{start}{{"t":1.6,"type":"mark","name":"findings"}}]"#),
        "findings",
    );
    assert!(element(&findings, "refine-fit-0").is_some());
    assert!(!shows_text(&findings, "Ink overlaps"));
    let fixed = sandbox.run(&format!(r#"{start}{{"t":1.6,"key":"refine-fit-0"}},{{"t":2.1,"type":"key","name":"s","cmd":true}},{{"t":2.6,"type":"mark","name":"fixed"}}]"#), "fixed");
    assert!(element(&fixed, "refine-fit-0").is_none());
    let saved = Project::load(path).unwrap();
    assert!(matches!(
        saved.master.layers[2].kind,
        peelwell::LayerKind::Text {
            wrap: peelwell::Wrap::Fit,
            ..
        }
    ));
    assert!(
        peelwell::refine::check_layout(&saved, 2)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn settled_artwork_matches_the_source_at_each_inspection_zoom() {
    let mut project = Project::demo();
    project.master.width_mm = 8.;
    project.master.height_mm = 8.;
    project.master.imported = Some(Vec::new());
    project.master.layers = vec![peelwell::Layer::placed(
        "Seal".into(),
        [14., 13., 57., 55.],
        peelwell::LayerKind::shape("ellipse", 2.),
    )];
    let variant = &project.variants[0];
    for (zoom, dpr) in [(1, 1.), (2, 1.5), (4, 2.)] {
        let sandbox = Sandbox::new();
        let file = sandbox.save("seal.peelwell", &project);
        let extra = if zoom == 4 {
            r#",{"t":2.4,"key":"canvas-zoom-in"}"#
        } else {
            ""
        };
        let steps = format!(
            r#"[{},{{"t":1.2,"key":"view-artwork"}},{{"t":1.4,"key":"edge-guide"}},{{"t":1.7,"key":"canvas-zoom-fit"}},{{"t":2.0,"key":"zoom-{}"}}{extra},{{"t":3,"type":"mark","name":"settled"}}]"#,
            open(&file),
            100 * zoom.min(2),
        );
        let (tree, frame) = sandbox.capture(&steps, "settled", "1240x820", dpr);
        let rect = &element(&tree, "artwork-image").unwrap()["rect"];
        let coord = |i: usize| (rect[i].as_f64().unwrap() * f64::from(dpr)).round() as u32;
        let reference = project.artwork(0, zoom).unwrap();
        assert_eq!((coord(2), coord(3)), (reference.width, reference.height));
        assert!(reference.coverage.iter().any(|&v| v > 0 && v < 255));
        let rgba = reference.colourize(variant.paper_rgb(), variant.ribbon.rgb());
        // The rounded sheet edge and its shadow are outside this comparison.
        for y in 8..reference.height - 8 {
            for x in 8..reference.width - 8 {
                let offset = ((y * reference.width + x) * 4) as usize;
                let actual = frame.get_pixel(coord(0) + x, coord(1) + y);
                assert_eq!(
                    actual.0,
                    rgba[offset..offset + 3],
                    "{zoom}x pixel at {x},{y}"
                );
            }
        }
    }
}

#[test]
fn the_first_artwork_frame_replaces_the_printed_label_while_drawing() {
    let sandbox = Sandbox::new();
    std::fs::write(
        sandbox.config_dir().join("settings.json"),
        r#"{"version":1,"welcome_seen":true,"appearance":"light","proof_view":"finish"}"#,
    )
    .unwrap();
    let project = Project::load("tests/fixtures/pantry-jars.peelwell").unwrap();
    let file = sandbox.save("jars.peelwell", &project);
    // Rune's scripted click releases five 60-Hz frames after pointer down. The next
    // poll draws synchronously in a headless run, so inspect the release frame itself.
    let steps = format!(
        r#"[{},{{"t":1.5,"key":"view-artwork"}},{{"t":1.583333,"type":"mark","name":"pending"}}]"#,
        open(&file)
    );
    let (tree, screen) = sandbox.capture(&steps, "pending", "1440x900", 1.);
    let status = element(&tree, "artwork-status").unwrap();
    assert_eq!(status["text"], "Drawing artwork…");
    assert_eq!(status["opacity"].as_f64(), Some(1.));
    assert!(element(&tree, "artwork-image").is_none());

    let mask = project.render(0).unwrap();
    let code = project
        .master
        .layers
        .iter()
        .find(|l| matches!(l.kind, peelwell::LayerKind::Code { .. }))
        .unwrap();
    let rect = &element(&tree, "canvas-proof-pixels").unwrap()["rect"];
    let k = rect[2].as_f64().unwrap() / f64::from(mask.width);
    let mut previously_inked = 0;
    for y in code.y.ceil() as u32 + 4..(code.y + code.height).floor() as u32 - 4 {
        for x in code.x.ceil() as u32 + 4..(code.x + code.width).floor() as u32 - 4 {
            if mask.ink(x, y) {
                let screen_x =
                    (rect[0].as_f64().unwrap() + (f64::from(x) + 0.5) * k).floor() as u32;
                let screen_y =
                    (rect[1].as_f64().unwrap() + (f64::from(y) + 0.5) * k).floor() as u32;
                assert_eq!(
                    screen.get_pixel(screen_x, screen_y).0,
                    [255; 3],
                    "previous print at {x},{y}"
                );
                previously_inked += 1;
            }
        }
    }
    assert!(previously_inked > 100);
}

#[test]
fn reduced_artwork_averages_one_dot_rules_at_quarter_zoom_and_fractional_fit() {
    let mut p = Project::demo();
    p.master.imported = Some(Vec::new());
    p.master.dpi = 254;
    p.master.width_mm = 102.4;
    p.master.height_mm = 20.;
    let (width, height) = p.master.size_dots().unwrap();
    assert_eq!((width, height), (1024, 200));
    let bits = (0..height)
        .flat_map(|y| {
            let byte = 0x88 >> (y / 50);
            std::iter::repeat_n(byte, (width / 8) as usize)
        })
        .collect::<Vec<u8>>();
    p.master.layers = vec![peelwell::Layer::placed(
        "Rules".into(),
        [0., 0., width as f32, height as f32],
        peelwell::LayerKind::image(peelwell::Logo {
            width,
            height,
            bits: bits.into(),
        }),
    )];
    let v = &p.variants[0];
    for fit in [false, true] {
        let sandbox = Sandbox::new();
        let file = sandbox.save("rules.peelwell", &p);
        let quarter = if fit {
            ""
        } else {
            r#",{"t":1.4,"key":"canvas-zoom-fit"},{"t":1.65,"key":"zoom-100"},{"t":1.9,"key":"canvas-zoom-out"},{"t":2.2,"key":"canvas-zoom-out"},{"t":2.5,"key":"canvas-zoom-out"}"#
        };
        let steps = format!(
            r#"[{},{{"t":1.1,"key":"view-artwork"}}{quarter},{{"t":3.5,"type":"mark","name":"settled"}}]"#,
            open(&file)
        );
        let (tree, screen) = sandbox.capture(&steps, "settled", "1281x801", 1.);
        let rect = &element(&tree, "artwork-image").unwrap()["rect"];
        let pixel = |i: usize| rect[i].as_f64().unwrap().round() as u32;
        let w = pixel(2);
        if fit {
            assert!(w < width && !width.is_multiple_of(w));
        } else {
            assert_eq!(w, width / 4);
        }
        for phase in 0..4 {
            let y = pixel(1) + (2 * phase + 1) * pixel(3) / 8;
            for x in 8..w - 8 {
                let x0 = f64::from(x * width) / f64::from(w);
                let x1 = f64::from((x + 1) * width) / f64::from(w);
                let covered: f64 = (x0.floor() as u32..x1.ceil() as u32)
                    .filter(|col| col % 4 == phase)
                    .map(|col| x1.min(f64::from(col + 1)) - x0.max(f64::from(col)))
                    .sum();
                let a = (255. * covered / (x1 - x0)).round() as u32;
                let rgb = [0, 1, 2].map(|i| {
                    ((u32::from(v.paper_rgb()[i]) * (255 - a)
                        + u32::from(v.ribbon.rgb()[i]) * a
                        + 127)
                        / 255) as u8
                });
                assert_eq!(
                    screen.get_pixel(pixel(0) + x, y).0,
                    rgb,
                    "fit={fit}, phase {phase}, x={x}, w={w}"
                );
            }
        }
    }
}
