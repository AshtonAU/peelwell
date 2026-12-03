use super::*;

#[test]
fn dragging_the_arc_radius_changes_only_the_circular_guide() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.layers = vec![
        serde_json::from_value(serde_json::json!({
            "name":"Circular title","x":10.,"y":10.,"width":120.,"height":110.,
            "rotation":0.,"kind":{"type":"text","value":"FIELD NOTES","font_size":14.,
            "bold":true,"align":"left","valign":"middle","invert":false,"arc":{"radius":28.}}
        }))
        .unwrap(),
    ];
    let path = sandbox.save("curve.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-0"}},
        {{"t":1.6,"type":"drag","key":"arc-radius-handle","dx":0,"dy":-12,"dur":0.12}},
        {{"t":2.1,"key":"save"}},{{"t":2.5,"type":"mark","name":"curve"}}]"#,
            open(&path)
        ),
        "curve",
    );
    assert!(element(&tree, "arc-radius-handle").is_some());
    let saved = Project::load(path).unwrap();
    let layer = &saved.master.layers[0];
    let peelwell::LayerKind::Text {
        arc: Some(path), ..
    } = layer.kind
    else {
        panic!("missing arc");
    };
    assert!(path.radius > 28.);
    assert_eq!(
        (layer.x, layer.y, layer.width, layer.height),
        (10., 10., 120., 110.)
    );
}

#[test]
fn inline_selection_keeps_formatting_in_the_saved_layer() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.layers = vec![peelwell::Layer::placed(
        "Product".into(),
        [8., 16., 166., 54.],
        peelwell::LayerKind::text("Tea 茶", 32., false, "left"),
    )];
    let path = sandbox.save("type.peelwell", &project);
    sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.3,"type":"double-click","key":"canvas-layer-0"}},
        {{"t":1.5,"type":"key","name":"End"}},
        {{"t":1.6,"type":"key","name":"Left","shift":true}},
        {{"t":2.0,"type":"key","name":"b","cmd":true}},
        {{"t":2.2,"type":"key","name":"u","cmd":true}},
        {{"t":2.4,"key":"span-larger"}},
        {{"t":2.5,"type":"key","name":"Enter"}},
        {{"t":2.8,"type":"key","name":"s","cmd":true}},
        {{"t":3.1,"type":"mark","name":"saved"}}]"#,
            open(&path)
        ),
        "saved",
    );
    let saved = Project::load(path).unwrap();
    let peelwell::LayerKind::Text { value, spans, .. } = &saved.master.layers[0].kind else {
        panic!("expected text")
    };
    assert_eq!(value, "Tea 茶");
    assert_eq!(
        spans.as_slice(),
        &[peelwell::TextSpan {
            start: 4,
            end: 5,
            weight: Some(700),
            font_size: Some(32. + f32::from(project.master.dpi) / 72.),
            underline: Some(true),
            ..Default::default()
        }]
    );
}

#[test]
fn text_effect_controls_save_the_selected_layer() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.layers = vec![peelwell::Layer::placed(
        "Title".into(),
        [8., 8., 120., 32.],
        peelwell::LayerKind::text("Coffee", 24., true, "left"),
    )];
    let path = sandbox.save("effects.peelwell", &project);
    sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-0"}},
        {{"t":1.4,"key":"underline"}},{{"t":1.6,"key":"strike"}},
        {{"t":1.8,"key":"outline-more"}},{{"t":2,"key":"hollow"}},
        {{"t":2.2,"key":"multilingual"}},{{"t":2.5,"key":"save"}},
        {{"t":2.9,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    let project = Project::load(path).unwrap();
    assert!(matches!(
        project.master.layers[0].kind,
        peelwell::LayerKind::Text {
            underline: true,
            strikethrough: true,
            outline_dots: 1,
            hollow: true,
            multilingual: false,
            ..
        }
    ));
}

#[test]
fn upgrading_a_partly_printed_series_keeps_counts_and_reserved_serials() {
    let sandbox = Sandbox::new();
    let path = sandbox.path("original.peelwell");
    std::fs::write(&path, include_bytes!("../fixtures/legacy-series.peelwell")).unwrap();
    let mut original = Project::load(&path).unwrap();
    let id = original.approve(0).unwrap();
    original.record_sent(id, 4).unwrap();
    original.record_confirmed(id, 2).unwrap();
    original.save(&path).unwrap();
    let events = format!(
        r#"[{},{{"t":1.0,"key":"design"}},{{"t":1.3,"key":"master-scope"}},{{"t":1.7,"key":"upgrade-renderer"}},{{"t":2.0,"key":"confirm"}},{{"t":2.3,"type":"key","name":"s","cmd":true}},{{"t":2.8,"type":"mark","name":"saved"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "saved");
    assert!(element(&tree, "upgrade-renderer").is_none());
    let mut saved = Project::load(&path).unwrap();
    assert_eq!(saved.version, 11);
    let wire: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(wire["master"]["renderer"], "crisp");
    assert_eq!(saved.approvals, original.approvals);
    assert!(saved.current_approval(0).is_none());
    let fresh_id = saved.approve(0).unwrap();
    let fresh = saved.current_approval(0).unwrap();
    assert_ne!(fresh_id, id);
    assert_eq!(
        (fresh.quantity, fresh.sent, fresh.confirmed),
        (original.variants[0].quantity, 0, 0)
    );
    assert!(fresh.segments.is_empty());
    let outstanding = saved.check_numbered_balance(fresh).unwrap_err();
    assert_eq!(saved.record_sent(fresh_id, 1), Err(outstanding));
    let old = saved.approvals.iter().find(|a| a.id == id).unwrap();
    assert_eq!(old, original.approvals.iter().find(|a| a.id == id).unwrap());
    assert_eq!(
        (old.sent, old.confirmed, old.segments[0].pending()),
        (4, 2, 2)
    );
    saved.release_unsuccessful(id, 2).unwrap();
    let old = saved.approvals.iter().find(|a| a.id == id).unwrap();
    assert_eq!(
        (old.sent, old.confirmed, old.segments[0].released),
        (2, 2, 2)
    );
    let fresh = saved.current_approval(0).unwrap();
    saved.check_numbered_balance(fresh).unwrap();
    assert_eq!(saved.next_range(fresh, 1).unwrap().unwrap().first, 5);
}

#[test]
fn upgrading_refreshes_both_rail_checks_and_press_before_save_and_undo_restores_them() {
    let sandbox = Sandbox::new();
    let mut project = Project::load("tests/fixtures/pantry-jars.peelwell").unwrap();
    project.approve(0).unwrap();
    let path = sandbox.save("two-approved.peelwell", &project);
    let steps = format!(
        r#"[{},{{"t":1.2,"key":"master-scope"}},{{"t":1.5,"key":"upgrade-renderer"}},
        {{"t":1.8,"type":"key","name":"Escape"}},{{"t":2.1,"type":"mark","name":"cancelled"}},
        {{"t":2.4,"key":"upgrade-renderer"}},{{"t":2.7,"key":"confirm"}},
        {{"t":3.1,"type":"mark","name":"changed"}},{{"t":3.4,"type":"key","name":"z","cmd":true}},
        {{"t":3.8,"type":"mark","name":"restored"}}]"#,
        open(&path)
    );
    for (at, approved) in [("cancelled", true), ("changed", false), ("restored", true)] {
        let tree = sandbox.run(&steps, at);
        for row in ["variant-0", "variant-1"] {
            assert_eq!(
                element(&tree, row).unwrap()["label"]
                    .as_str()
                    .unwrap()
                    .ends_with(", approved"),
                approved,
                "{row} at {at}"
            );
        }
        let press = element(&tree, "navigation/press").unwrap();
        assert_eq!(
            press["label"],
            if approved {
                "Press, 2 approved proofs ready"
            } else {
                "Press"
            }
        );
    }
    assert_eq!(Project::load(&path).unwrap().approvals, project.approvals);
}

#[test]
fn spread_control_compares_and_saves_the_reversed_layer() {
    let sandbox = Sandbox::new();
    let mut p = Project::demo();
    let mut kind = peelwell::LayerKind::text("Coffee", 28., true, "left");
    if let peelwell::LayerKind::Text { invert, .. } = &mut kind {
        *invert = true;
    }
    p.master.layers = vec![peelwell::Layer::placed(
        "Roast".into(),
        [10., 12., 150., 40.],
        kind,
    )];
    let file = sandbox.save("roast.peelwell", &p);
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-0"}},
        {{"t":1.6,"key":"spread-X"}},{{"t":2.1,"key":"save"}},
        {{"t":2.6,"type":"mark","name":"end"}}]"#,
            open(&file)
        ),
        "end",
    );
    assert!(element(&tree, "spread-difference").is_some());
    let changed = Project::load(file).unwrap();
    assert_ne!(changed.render(0).unwrap(), p.render(0).unwrap());
    assert!(matches!(
        changed.master.layers[0].kind,
        peelwell::LayerKind::Text {
            knockout_spread: peelwell::KnockoutSpread::X,
            ..
        }
    ));
}
