//! Designs saved before codes and images gained options load, save and print exactly as they
//! did. The fixture was written by the release before those options, with the dots it rendered
//! recorded as hashes.
use peelwell::{CodeKind, LayerKind, Project};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/elements-v1.peelwell"
);

/// Width, height and BLAKE3 of the bits each variant rendered to before.
const RENDERED: [(u32, u32, &str); 3] = [
    (
        472,
        236,
        "2b244a439368a1ab39e1eee79416be17bdb77e8ad36cfd8891d545065d487f1e",
    ),
    (
        472,
        236,
        "9e0047a1902901a4ed1603ca89a5ebe7a991034edc1fe9746415f40a83737ee7",
    ),
    (
        472,
        236,
        "438cd050b979136713fe6615ca68ba51480bbb577386bb826f3632fe1fdc0005",
    ),
];

#[test]
fn older_codes_and_images_render_the_same_dots() {
    let project = Project::load(FIXTURE).unwrap();
    for (i, (w, h, hash)) in RENDERED.iter().enumerate() {
        let mask = project.render(i).unwrap();
        assert_eq!((mask.width, mask.height), (*w, *h));
        assert_eq!(
            blake3::hash(&mask.bits).to_hex().as_str(),
            *hash,
            "variant {i}"
        );
    }
}

#[test]
fn new_options_are_written_only_when_set_and_read_back() {
    let mut code = LayerKind::code("590123412345", CodeKind::Ean13);
    assert_eq!(
        serde_json::to_value(&code).unwrap(),
        serde_json::json!({"type": "code", "value": "590123412345", "code": "ean13"})
    );
    if let LayerKind::Code { readable, .. } = &mut code {
        *readable = true;
    }
    let json = serde_json::to_value(&code).unwrap();
    assert_eq!(json["readable"], true);
    assert_eq!(serde_json::from_value::<LayerKind>(json).unwrap(), code);

    let qr = LayerKind::Code {
        value: "WIFI:T:WPA;S:{name};P:x;;".into(),
        code: CodeKind::Qr,
        readable: false,
        check: false,
        ecc: peelwell::QrEcc::High,
        qr: Some(peelwell::QrContent::Wifi {
            ssid: "{name}".into(),
            password: "x".into(),
            security: peelwell::WifiSecurity::Wpa,
            hidden: false,
        }),
    };
    let json = serde_json::to_value(&qr).unwrap();
    assert_eq!(json["ecc"], "high");
    assert_eq!(
        json["qr"],
        serde_json::json!({"kind": "wifi", "ssid": "{name}", "password": "x", "security": "wpa"})
    );
    assert_eq!(serde_json::from_value::<LayerKind>(json).unwrap(), qr);
}

#[test]
fn logo_assets_from_before_sources_still_load() {
    let saved = r#"{"version":1,"id":"0123456789abcdef0123456789abcdef","name":"Mark","created":1,"content":{"kind":"logo","logo":{"width":8,"height":1,"bits":"8A=="}}}"#;
    let asset: peelwell::assets::Asset = serde_json::from_str(saved).unwrap();
    assert!(matches!(
        asset.content,
        peelwell::assets::Content::Logo { source: None, .. }
    ));
    assert_eq!(serde_json::to_string(&asset).unwrap(), saved);
}

#[test]
fn older_codes_and_images_load_with_defaults_and_save_unchanged() {
    let project = Project::load(FIXTURE).unwrap();
    let layers = &project.master.layers;
    assert!(matches!(
        &layers[0].kind,
        LayerKind::Code {
            code: CodeKind::Qr,
            readable: false,
            check: false,
            ecc: peelwell::QrEcc::Medium,
            qr: None,
            ..
        }
    ));
    assert!(matches!(
        &layers[1].kind,
        LayerKind::Code {
            code: CodeKind::Code128,
            readable: false,
            ..
        }
    ));
    assert!(matches!(
        &layers[2].kind,
        LayerKind::Image { source: None, .. }
    ));
    assert!(project.master.logo.is_some() && project.master.logo_source.is_none());

    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("copy.peelwell");
    project.save(&copy).unwrap();
    assert_eq!(
        std::fs::read_to_string(&copy).unwrap(),
        std::fs::read_to_string(FIXTURE).unwrap(),
        "a design with no new options saves byte for byte as before"
    );
}

#[test]
fn barcode_captions_follow_the_label_font_and_approvals_keep_the_original_dots() {
    let mut p = Project::load(FIXTURE).unwrap();
    p.master.layers.remove(0);
    p.master.layers.truncate(1);
    let original = p.render(0).unwrap();
    p.master.label_font = "Oswald".into();
    assert_eq!(original, p.render(0).unwrap());
    if let LayerKind::Code { readable, .. } = &mut p.master.layers[0].kind {
        *readable = true;
    }
    assert_eq!(p.master.font_families(), vec!["Oswald"]);
    let captioned = p.render(0).unwrap();
    p.approve(0).unwrap();
    p.master.label_font.clear();
    assert_ne!(captioned, p.render(0).unwrap());
    assert_eq!(p.approvals[0].mask, captioned);
}

#[test]
fn failed_redithering_leaves_printer_geometry_and_dots_together() {
    let mut project = Project::load(FIXTURE).unwrap();
    let LayerKind::Image { logo, source, .. } = &mut project.master.layers[2].kind else {
        panic!("fixture requires an image");
    };
    let mut damaged = peelwell::ImageSource::from_logo(logo).unwrap();
    damaged.png = Default::default();
    *source = Some(damaged);
    let before = project.master.clone();
    let printer = peelwell::printers::named("D11").unwrap();
    assert!(project.master.retarget(&printer).is_err());
    assert_eq!(project.master, before);
}

#[test]
fn resizing_the_label_rebuilds_the_logo_at_its_printed_size() {
    let mut project = Project::load(FIXTURE).unwrap();
    let m = &mut project.master;
    let source = peelwell::ImageSource::from_logo(m.logo.as_ref().unwrap()).unwrap();
    m.set_logo_source(source.clone()).unwrap();
    m.set_size(80., 40.).unwrap();
    let (w, h) = m.size_dots().unwrap();
    assert_eq!(m.logo.as_ref(), Some(&source.dots(w / 5, h / 3).unwrap()));
    let before = m.clone();
    assert!(m.set_size(-1., 40.).is_err());
    assert_eq!(*m, before);
}
