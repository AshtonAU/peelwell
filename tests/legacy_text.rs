//! Designs saved before typography settings existed must keep drawing exactly the same dots.
//! `fixtures/legacy-masks.txt` holds a hash of every variant's proof as the renderer drew it
//! before those settings were added; any difference is a regression.

use std::path::Path;

use peelwell::Project;

const FIXTURES: &[&str] = &[
    "legacy-text-300.peelwell",
    "legacy-text-203.peelwell",
    "pantry-jars.peelwell",
    "spice-rack.peelwell",
];

fn hash(mask: &peelwell::Mask) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&mask.width.to_le_bytes());
    h.update(&mask.height.to_le_bytes());
    h.update(&mask.bits);
    h.finalize().to_hex()[..32].to_string()
}

fn rendered() -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut lines = Vec::new();
    let mut demo = Project::demo();
    demo.master.renderer = peelwell::RendererRevision::Original;
    for i in 0..demo.variants.len() {
        lines.push(format!("demo {i} {}", hash(&demo.render(i).unwrap())));
    }
    for name in FIXTURES {
        let project = Project::load(dir.join(name)).unwrap();
        for i in 0..project.variants.len() {
            let mask = project.render(i).unwrap();
            lines.push(format!("{name} {i} {}", hash(&mask)));
        }
    }
    lines
}

#[test]
fn designs_from_before_typography_render_bit_for_bit() {
    let expected = include_str!("fixtures/legacy-masks.txt");
    let expected: Vec<&str> = expected.lines().filter(|l| !l.is_empty()).collect();
    let got = rendered();
    assert_eq!(
        got,
        expected,
        "proofs changed; the renderer now draws:\n{}",
        got.join("\n")
    );
}

#[test]
fn approved_fixture_proofs_still_match_their_masters() {
    // These approvals were frozen by an earlier release from the same master, so the
    // renderer must still reproduce them exactly.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for name in ["pantry-jars.peelwell", "spice-rack.peelwell"] {
        let project = Project::load(dir.join(name)).unwrap();
        for approval in &project.approvals {
            let index = project
                .variants
                .iter()
                .position(|v| v.id == approval.variant_id)
                .unwrap();
            assert_eq!(
                project.render(index).unwrap().bits,
                approval.mask.bits,
                "{name}: {}",
                approval.name
            );
        }
    }
}

#[test]
fn a_kerned_multiscript_layer_from_before_fallback_keeps_its_mask() {
    let mut project = Project::demo();
    project.master.renderer = peelwell::RendererRevision::Original;
    project.master.set_built_in_layout(false).unwrap();
    project.master.layers = vec![serde_json::from_value(serde_json::json!({
        "name":"Specimen","x":0.0,"y":0.0,"width":220.0,"height":62.0,"rotation":0.0,
        "kind":{"type":"text","value":"AV · مرحبا 日本語 שלום","font_size":38.0,"bold":false,
        "align":"left","valign":"middle","invert":false,"kerning":true,"letter_spacing":1.5,"font":"Inter"}
    })).unwrap()];
    let mask = project.render(0).unwrap();
    assert_eq!(
        blake3::hash(&mask.bits).to_hex().as_str(),
        "3567f1080d2cdfac83951b76e8020076089ac70715b90e186b7bf19b7ee963cf"
    );
}

#[test]
fn a_dated_numbered_proof_reopens_and_replays_its_original_pages() {
    use peelwell::{RendererRevision, device, numbering::SerialRange};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("series.peelwell");
    std::fs::write(&path, include_bytes!("fixtures/legacy-series.peelwell")).unwrap();
    let mut p = Project::load(&path).unwrap();
    let frozen = p.approvals.clone();
    let hashes = [
        "2e8151e6c2c5a7d9c00031637fef713c9ee8980e9df6e73554663b624efa8148",
        "160d10c8d8d36f626e050c247ec87508a63f61dcf68e46838e6f180a7cd35aa0",
    ];
    for upgrade in [false, true] {
        if upgrade {
            p.master.renderer = RendererRevision::Crisp;
        }
        p.save(&path).unwrap();
        p = Project::load(&path).unwrap();
        assert_eq!(p.approvals, frozen);
        assert_eq!(p.current_approval(0).is_some(), !upgrade);
        let wire = std::fs::read_to_string(&path).unwrap();
        assert_eq!(wire.contains("\"renderer\""), upgrade);
        assert_eq!(p.version, if upgrade { 11 } else { 6 });
        let a = &p.approvals[0];
        assert_eq!(
            blake3::hash(&a.mask.bits).to_hex().as_str(),
            "123230029e93a5193cdf0c062630a0d09f4e7b793fc87b99b202bca61f698809"
        );
        let pages = device::numbered_masks(
            &a.job(2, None, Default::default(), false).unwrap(),
            a.numbered.as_ref().unwrap(),
            SerialRange { first: 8, step: 1 },
        )
        .unwrap();
        assert_eq!(pages.len(), hashes.len());
        for (page, expected) in pages.iter().zip(hashes) {
            assert_eq!(blake3::hash(&page.bits).to_hex().as_str(), expected);
        }
    }
    p.master.renderer = RendererRevision::Original;
    p.master.layers[0].x += 2.;
    assert!(p.current_approval(0).is_none());
}

#[test]
fn crisp_declarations_require_format_eleven_at_load() {
    let mut project = Project::load("tests/fixtures/legacy-series.peelwell").unwrap();
    project.capture_version().unwrap();
    let mut wire = serde_json::to_value(&project).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("series.peelwell");
    let load = |wire: &serde_json::Value| {
        std::fs::write(&path, serde_json::to_vec(wire).unwrap()).unwrap();
        Project::load(&path)
    };
    wire["version"] = 10.into();
    load(&wire).unwrap();
    for location in [
        "/master",
        "/versions/0/master",
        "/approvals/0",
        "/approvals/0/numbered/master",
    ] {
        let mut bad = wire.clone();
        bad.pointer_mut(location).unwrap()["renderer"] = "crisp".into();
        for version in [1, 10] {
            bad["version"] = version.into();
            assert_eq!(
                load(&bad).unwrap_err(),
                "Crisp printed type requires project format 11 or later.",
                "{location}"
            );
        }
    }
    wire["version"] = 11.into();
    wire["master"]["renderer"] = "crisp".into();
    assert_eq!(
        load(&wire).unwrap().master.renderer,
        peelwell::RendererRevision::Crisp
    );
}

#[test]
fn crisp_declarations_with_knockout_spread_still_require_their_format_at_load() {
    use peelwell::{KnockoutSpread, Layer, LayerKind};
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    let mut kind = LayerKind::text("LOT", 24., true, "left");
    if let LayerKind::Text {
        invert,
        knockout_spread,
        clip_to_backing,
        ..
    } = &mut kind
    {
        *invert = true;
        *knockout_spread = KnockoutSpread::Xy;
        // Keeping the box to its backing needs a later version of its own.
        *clip_to_backing = false;
    }
    project.master.layers = vec![Layer::placed("Lot".into(), [12., 12., 240., 48.], kind)];
    let mut wire = serde_json::to_value(&project).unwrap();
    assert_eq!(wire["version"], 12);
    assert_eq!(wire["master"]["renderer"], "crisp");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lot.peelwell");
    let load = |wire: &serde_json::Value| {
        std::fs::write(&path, serde_json::to_vec(wire).unwrap()).unwrap();
        Project::load(&path)
    };
    load(&wire).unwrap();
    wire["version"] = 10.into();
    assert_eq!(
        load(&wire).unwrap_err(),
        "Crisp printed type requires project format 11 or later."
    );
}

#[test]
fn knockout_spread_requires_fresh_approval_and_numbered_pages_replay_after_edits() {
    use peelwell::{KnockoutSpread, Layer, LayerKind};
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.dynamic_fields = true;
    let mut kind = LayerKind::text("LOT {serial:0001}", 24., true, "left");
    if let LayerKind::Text {
        invert,
        clip_to_backing,
        ..
    } = &mut kind
    {
        *invert = true;
        // Keeping the box to its backing needs a later version of its own.
        *clip_to_backing = false;
    }
    p.master.layers = vec![Layer::placed("Lot".into(), [12., 12., 240., 48.], kind)];
    p.approve(0).unwrap();
    let original = p.approvals[0].clone();
    assert!(
        !serde_json::to_string(&p)
            .unwrap()
            .contains("knockout_spread")
    );
    if let LayerKind::Text {
        knockout_spread, ..
    } = &mut p.master.layers[0].kind
    {
        *knockout_spread = KnockoutSpread::Xy;
    }
    assert!(p.current_approval(0).is_none());
    p.approve(0).unwrap();
    assert_eq!(p.approvals[0], original);
    let changed = &p.approvals[1];
    assert_ne!(original.mask, changed.mask);
    let numbered = changed.numbered.as_ref().unwrap();
    let first = numbered.variant.counter.start;
    assert_eq!(numbered.mask(first).unwrap(), changed.mask);
    let next_page = numbered.mask(first + 1).unwrap();
    assert_ne!(next_page, changed.mask);
    p.master.layers.clear();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lot.peelwell");
    p.save(&path).unwrap();
    let loaded = Project::load(path).unwrap();
    assert_eq!(loaded.version, 12);
    assert_eq!(loaded.approvals[0], original);
    assert_eq!(
        loaded.approvals[1]
            .numbered
            .as_ref()
            .unwrap()
            .mask(first + 1)
            .unwrap(),
        next_page
    );
}
