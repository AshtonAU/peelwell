//! Persisted changes from the selected artwork inspector.
use super::{Path, PathBuf, Project, Sandbox, element, open, shows_text};
use peelwell::{CodeKind, Dither, ImageSource, Layer, LayerKind};

fn run(sandbox: &Sandbox, path: &Path, events: &str) -> Project {
    sandbox.run_sized(&format!(
        r#"[{},{{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-0"}},{events},{{"t":4.2,"type":"key","name":"s","cmd":true}},{{"t":4.6,"type":"mark","name":"saved"}}]"#,open(path)
    ),"saved","1280x1700");
    Project::load(path).unwrap()
}

fn design(sandbox: &Sandbox, layer: Layer) -> PathBuf {
    let mut project = Project::demo();
    project.master.imported = Some(Vec::new());
    project.master.layers = vec![layer];
    sandbox.save("artwork.peelwell", &project)
}

#[test]
fn a_barcode_changes_symbology_and_options() {
    let sandbox = Sandbox::new();
    let path = design(
        &sandbox,
        Layer::placed(
            "Code".into(),
            [20., 20., 400., 120.],
            LayerKind::code("LABEL-01", CodeKind::Code128),
        ),
    );
    let saved = run(
        &sandbox,
        &path,
        r#"{"t":1.6,"type":"click","key":"symbology-toggle"},{"t":2.0,"type":"click","key":"code-code39"},{"t":2.5,"type":"click","key":"check"},{"t":2.9,"type":"click","key":"readable"}"#,
    );
    match &saved.master.layers[0].kind {
        LayerKind::Code {
            value,
            code,
            readable,
            check,
            ..
        } => {
            assert_eq!((value.as_str(), *code), ("LABEL-01", CodeKind::Code39));
            assert!(*check && *readable);
        }
        other => panic!("not a code: {other:?}"),
    }
    saved.render(0).unwrap();
}

#[test]
fn a_qr_code_takes_a_wifi_helper_and_error_correction() {
    let sandbox = Sandbox::new();
    let path = design(
        &sandbox,
        Layer::placed(
            "QR".into(),
            [20., 20., 200., 200.],
            LayerKind::code("https://example.com", CodeKind::Qr),
        ),
    );
    let saved = run(
        &sandbox,
        &path,
        r#"{"t":1.6,"type":"click","key":"qr-wifi"},{"t":2.0,"type":"click","key":"qr-field-ssid-input"},{"t":2.1,"type":"type","text":"{name}-{serial}"},{"t":3.1,"type":"click","key":"qr-field-password-input"},{"t":3.2,"type":"type","text":"hunter2"},{"t":3.8,"type":"click","key":"ecc-H"}"#,
    );
    match &saved.master.layers[0].kind {
        LayerKind::Code { value, ecc, qr, .. } => {
            assert_eq!(*ecc, peelwell::QrEcc::High);
            assert_eq!(value, "WIFI:T:WPA;S:{name}-{serial};P:hunter2;;");
            assert!(saved.master.dynamic_fields);
            let variant = &saved.variants[0];
            let context = peelwell::fields::Context {
                number: 12,
                ..peelwell::fields::Context::now(variant)
            };
            assert_eq!(
                peelwell::layer_payload_at(
                    &saved.master.layers[0].kind,
                    variant,
                    saved.master.dynamic_fields,
                    &context
                )
                .unwrap(),
                format!("WIFI:T:WPA;S:{}-12;P:hunter2;;", variant.name)
            );
            assert!(matches!(qr, Some(peelwell::QrContent::Wifi { .. })));
        }
        other => panic!("not a code: {other:?}"),
    }
    saved.render(0).unwrap();
}

#[test]
fn an_image_is_dithered_again_from_its_kept_source() {
    let sandbox = Sandbox::new();
    let picture = sandbox.path("ramp.png");
    image::GrayImage::from_fn(300, 150, |x, _| image::Luma([(x * 255 / 299) as u8]))
        .save(&picture)
        .unwrap();
    let source = ImageSource::decode(&std::fs::read(&picture).unwrap()).unwrap();
    let (kind, width, height) = peelwell::image_prep::new_image(source, 400., 200.).unwrap();
    let path = design(
        &sandbox,
        Layer::placed("Ramp".into(), [10., 10., width, height], kind),
    );
    let before = Project::load(&path).unwrap();
    let saved = run(
        &sandbox,
        &path,
        r#"{"t":1.6,"type":"click","key":"dither-atkinson"},{"t":2.1,"type":"click","key":"image-flip-x"}"#,
    );
    let (LayerKind::Image { logo: old, .. }, LayerKind::Image { logo, source, .. }) =
        (&before.master.layers[0].kind, &saved.master.layers[0].kind)
    else {
        panic!("not images");
    };
    let source = source.as_ref().unwrap();
    assert_eq!(source.adjust.dither, Dither::Atkinson);
    assert!(source.adjust.flip_x);
    assert_eq!((logo.width, logo.height), (old.width, old.height));
    assert_ne!(logo.bits, old.bits);
    // Flipped, the dark end of the ramp is on the right.
    assert!(logo.bits[0] & 0x80 == 0);
}

#[test]
fn pasting_a_picture_on_the_canvas_keeps_the_source_after_save() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("pasted.peelwell", &Project::demo());
    let picture = sandbox.path("scan.png");
    image::GrayImage::from_fn(80, 40, |x, _| image::Luma([(3 * x) as u8]))
        .save(&picture)
        .unwrap();
    sandbox.run(&format!(
        r#"[{},{{"t":1.0,"key":"show-layers"}},{{"t":1.3,"type":"paste","png":{:?}}},{{"t":1.8,"type":"key","name":"s","cmd":true}},{{"t":2.2,"type":"mark","name":"saved"}}]"#,
        open(&path), picture.to_str().unwrap()
    ), "saved");
    let saved = Project::load(path).unwrap();
    let LayerKind::Image {
        source: Some(source),
        logo,
        ..
    } = &saved.master.layers.last().unwrap().kind
    else {
        panic!("Expected a pasted image with its greyscale source");
    };
    assert_eq!((source.width, source.height), (80, 40));
    assert!(!logo.bits.is_empty());
}

#[test]
fn a_failed_image_import_reports_the_format_and_preserves_the_layers() {
    let sandbox = Sandbox::new();
    let project = Project::demo();
    let path = sandbox.save("spice-rack.peelwell", &project);
    let broken = sandbox.path("damaged.bmp");
    std::fs::write(&broken, b"damaged artwork").unwrap();
    let tree = sandbox.run(&format!(
        r#"[{},{{"t":1.1,"key":"show-layers"}},{{"t":1.3,"key":"add-artwork"}},{{"t":1.5,"key":"add-image"}},{{"t":1.7,"type":"file-dialog","path":{:?}}},{{"t":2.3,"type":"mark","name":"failed"}}]"#,
        open(&path), broken.to_str().unwrap()), "failed");
    assert!(shows_text(&tree, "an image Peelwell reads"));
    assert!(element(&tree, "template-name").is_some());
    assert_eq!(
        Project::load(path).unwrap().master.layers,
        project.master.layers
    );
}

#[test]
fn the_builtin_header_logo_can_be_dithered_in_design() {
    let sandbox = Sandbox::new();
    let picture = sandbox.path("logo.png");
    image::GrayImage::from_fn(80, 40, |x, _| image::Luma([(3 * x) as u8]))
        .save(&picture)
        .unwrap();
    let mut project = Project::demo();
    let mut source = ImageSource::decode(&std::fs::read(picture).unwrap()).unwrap();
    // A gradient opens dithered; start from the threshold to see the change.
    source.adjust.dither = Dither::Threshold;
    project.master.set_logo_source(source).unwrap();
    let path = sandbox.save("logo.peelwell", &project);
    sandbox.run_sized(&format!(
        r#"[{},{{"t":1.1,"key":"master-scope"}},{{"t":1.5,"key":"logo-dither-atkinson"}},{{"t":1.8,"type":"key","name":"s","cmd":true}},{{"t":2.2,"type":"mark","name":"saved"}}]"#, open(&path)), "saved", "1280x2300");
    let saved = Project::load(path).unwrap().master;
    assert_eq!(saved.logo_source.unwrap().adjust.dither, Dither::Atkinson);
    assert_ne!(saved.logo.unwrap().bits, project.master.logo.unwrap().bits);
}

#[test]
fn dropping_an_svg_on_the_canvas_keeps_its_editable_vectors() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("spices.peelwell", &Project::demo());
    let picture = sandbox.path("leaf.svg");
    std::fs::write(&picture, r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="20"><ellipse cx="15" cy="10" rx="12" ry="6"/></svg>"#).unwrap();
    sandbox.run(&format!(
        r#"[{},{{"t":1.2,"drop_files":{{"paths":[{:?}],"key":"stage-area"}}}},{{"t":1.8,"type":"key","name":"s","cmd":true}},{{"t":2.2,"type":"mark","name":"saved"}}]"#,
        open(&path), picture.to_str().unwrap()), "saved");
    let saved = Project::load(path).unwrap();
    let LayerKind::Svg { artwork } = &saved.master.layers.last().unwrap().kind else {
        panic!("Expected a vector layer from the dropped SVG");
    };
    assert!(artwork.svg.contains("<ellipse"));
    assert!(saved.render(0).unwrap().ink_bounds().is_some());
}

fn code_layer(kind: CodeKind) -> Layer {
    Layer::placed(
        kind.title().into(),
        [10., 10., 200., 200.],
        LayerKind::code(kind.sample(), kind),
    )
}

#[test]
fn geographic_coordinates_survive_canvas_edits() {
    let sandbox = Sandbox::new();
    let path = design(&sandbox, code_layer(CodeKind::Qr));
    let saved = run(
        &sandbox,
        &path,
        r#"{"t":1.6,"key":"qr-geo"},{"t":1.9,"key":"qr-field-latitude-input"},{"t":2.1,"type":"type","text":"-33.86"},{"t":2.3,"key":"qr-field-longitude-input"},{"t":2.5,"type":"type","text":"151.21"}"#,
    );
    let dots = saved.render(0).unwrap();
    assert!(dots.ink_bounds().is_some());
    assert_eq!(
        peelwell::layer_payload(&saved.master.layers[0].kind, &saved.variants[0]).unwrap(),
        "geo:-33.86,151.21"
    );
}

#[test]
fn application_identifiers_survive_a_symbology_change() {
    let sandbox = Sandbox::new();
    let path = design(&sandbox, code_layer(CodeKind::Aztec));
    let saved = run(
        &sandbox,
        &path,
        r#"{"t":1.6,"key":"symbology-toggle"},{"t":1.9,"key":"code-gs1_datamatrix"}"#,
    );
    assert_eq!(
        saved.master.layers[0].kind,
        LayerKind::code(CodeKind::Gs1DataMatrix.sample(), CodeKind::Gs1DataMatrix)
    );
    saved.render(0).unwrap();
}

#[test]
fn blue_noise_and_gamma_reopen_from_the_picture_inspector() {
    let sandbox = Sandbox::new();
    let picture = sandbox.path("ramp.png");
    image::GrayImage::from_fn(64, 32, |x, _| image::Luma([(4 * x) as u8]))
        .save(&picture)
        .unwrap();
    let (kind, width, height) =
        peelwell::image_prep::new_image(ImageSource::open(&picture).unwrap(), 192., 96.).unwrap();
    let path = design(
        &sandbox,
        Layer::placed("Gradient".into(), [10., 10., width, height], kind),
    );
    let saved = run(
        &sandbox,
        &path,
        r#"{"t":1.6,"key":"dither-blue_noise"},{"t":2.0,"key":"image-field-7-input"},{"t":2.2,"type":"key","name":"a","cmd":true},{"t":2.4,"type":"type","text":"160"}"#,
    );
    let LayerKind::Image {
        source: Some(source),
        logo,
        ..
    } = &saved.master.layers[0].kind
    else {
        panic!("missing retained picture")
    };
    assert_eq!(
        (source.adjust.gamma_percent, source.adjust.dither),
        (160, Dither::BlueNoise)
    );
    assert_eq!(*logo, source.dots(logo.width, logo.height).unwrap());
}

#[test]
fn foreground_threshold_and_restoration_survive_save_and_undo() {
    let sandbox = Sandbox::new();
    let black = peelwell::Logo {
        width: 8,
        height: 8,
        bits: vec![0xff; 8].into(),
    };
    let original = ImageSource::from_logo(&black).unwrap();
    let mut masked = original.clone();
    let confidence = sandbox.path("confidence.png");
    image::GrayImage::from_fn(8, 8, |x, _| {
        image::Luma([[0, 64, 160, 255][x as usize / 2]])
    })
    .save(&confidence)
    .unwrap();
    masked.mask_png = std::fs::read(confidence).unwrap().into();
    let (kind, width, height) = peelwell::image_prep::new_image(masked.clone(), 8., 8.).unwrap();
    let path = design(
        &sandbox,
        Layer::placed("Masked picture".into(), [10., 10., width, height], kind),
    );
    fn picture(project: &Project) -> (&peelwell::Logo, &ImageSource) {
        match &project.master.layers[0].kind {
            LayerKind::Image {
                logo,
                source: Some(source),
                ..
            } => (logo, source),
            _ => panic!("Expected a picture with a retained source"),
        }
    }
    let initial = Project::load(&path).unwrap();
    assert_eq!(picture(&initial).0.bits.as_ref(), [0x0f; 8]);

    let tuned = run(
        &sandbox,
        &path,
        r#"{"t":1.6,"key":"image-field-8-input"},{"t":1.8,"type":"key","name":"a","cmd":true},{"t":2.0,"type":"type","text":"200"}"#,
    );
    masked.adjust.mask_threshold = 200;
    assert_eq!(picture(&tuned).0.bits.as_ref(), [0x03; 8]);
    assert_eq!(picture(&tuned).1, &masked);

    let undone = sandbox.path("undone.peelwell");
    sandbox.run_sized(
        &format!(
            r#"[{},{{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-0"}},{{"t":1.6,"key":"clear-foreground"}},
                   {{"t":1.9,"type":"key","name":"s","cmd":true}},{{"t":2.3,"type":"key","name":"z","cmd":true}},
                   {{"t":2.7,"type":"key","name":"s","cmd":true,"shift":true}},{{"t":3.0,"type":"file-dialog","path":{:?}}},
                   {{"t":3.5,"type":"mark","name":"saved"}}]"#,
            open(&path), undone.to_str().unwrap()
        ),
        "saved",
        "1280x1700",
    );
    assert_eq!(picture(&Project::load(&path).unwrap()), (&black, &original));
    assert_eq!(picture(&Project::load(&undone).unwrap()), picture(&tuned));
}

#[test]
fn blocked_artwork_remains_selectable_and_new_shapes_find_space() {
    let sandbox = Sandbox::new();
    let mut design: Project =
        serde_json::from_slice(include_bytes!("../fixtures/elements-v1.peelwell")).unwrap();
    let path = sandbox.save("elements.peelwell", &design);
    let events = format!(
        r#"[{},{{"t":1,"key":"show-layers"}},{{"t":1.2,"key":"add-artwork"}},{{"t":1.5,"key":"add-rounded-rectangle"}},{{"t":1.9,"type":"drag","key":"canvas-layer-3","dx":-3,"dy":0,"dur":0.12}},{{"t":2.3,"type":"key","name":"s","cmd":true}},{{"t":2.8,"type":"mark","name":"end"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "end");
    assert!(element(&tree, "canvas-layer-3").is_some());
    assert!(element(&tree, "select-conflict").is_none());
    design = Project::load(path).unwrap();
    assert_eq!(design.master.layers[3].name, "Rounded rectangle 1");
    design.render(0).unwrap();
    design.approve(0).unwrap();
    let approved = design.approvals[0].mask.clone();
    design.master.layers[3].x = 30.;
    design.master.layers[3].y = 160.;
    let proof = design
        .editing_proof_at(0, &peelwell::fields::Context::now(&design.variants[0]))
        .unwrap();
    assert!(proof.mask.bits.iter().any(|&b| b != 0));
    assert_eq!(proof.layer, Some(3));
    assert!(design.approve(0).is_err());
    assert_eq!(design.approvals[0].mask, approved);
    let sandbox = Sandbox::new();
    let path = sandbox.save("conflict.peelwell", &design);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":2.5,"key":"select-conflict"}},{{"t":3.5,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    assert!(element(&tree, "artwork-conflict").is_some());
    assert!(element(&tree, "canvas-handles").is_some());
}

#[test]
fn edit_template_text_on_canvas_then_convert_the_variant_fields() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("template.peelwell", &Project::demo());
    let events = format!(
        r#"[{},{{"t":1.2,"type":"double-click","key":"canvas-template-name"}},{{"t":1.8,"type":"type","text":"!"}},{{"t":2.1,"type":"key","name":"Enter"}},{{"t":2.4,"key":"show-layers"}},{{"t":2.7,"key":"convert-template"}},{{"t":3.0,"type":"key","name":"s","cmd":true}},{{"t":3.5,"type":"mark","name":"end"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "end");
    let saved = Project::load(&path).unwrap();
    assert!(saved.variants[0].name.ends_with('!'));
    assert!(!saved.master.built_in_layout());
    assert!(element(&tree, "canvas-template-name").is_none());
    assert!(
        saved
            .master
            .layers
            .iter()
            .any(|l| matches!(&l.kind,LayerKind::Text{value,..} if value=="{name}"))
    );
}

#[test]
fn serial_barcode_inspector_explains_fixed_width_padding() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.dynamic_fields = true;
    project.master.layers = vec![Layer::placed(
        "Serial bars".into(),
        [0., 0., 180., 60.],
        LayerKind::code("{serial}", CodeKind::Code128),
    )];
    let path = sandbox.save("numbered.peelwell", &project);
    let tree=sandbox.run_sized(&format!(r#"[{},{{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-0"}},{{"t":2.0,"type":"mark","name":"inspector"}}]"#,open(&path)),"inspector","1440x900");
    assert!(shows_text(&tree, "Pad the serial for the whole run"));
}
