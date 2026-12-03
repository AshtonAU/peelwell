use super::*;

#[test]
fn moving_and_resizing_on_the_proof_updates_the_saved_layer() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.layers = vec![
        serde_json::from_value(serde_json::json!({
            "name": "Batch number", "x": 40., "y": 60., "width": 90., "height": 48.,
            "rotation": 0., "kind": {"type":"text","value":"LOT 24","font_size":24.,
            "bold":false,"align":"left","valign":"middle","invert":false}
        }))
        .unwrap(),
    ];
    let path = sandbox.save("batch.peelwell", &project);
    let steps = format!(
        r#"[{},
        {{"t":1.4,"hold":"alt"}},
        {{"t":1.6,"type":"drag","key":"canvas-layer-0","dx":32,"dy":18,"dur":0.12}},
        {{"t":2.0,"type":"drag","key":"resize-1-1","dx":16,"dy":12,"dur":0.12}},
        {{"t":2.3,"hold":""}},
        {{"t":2.5,"key":"save"}},
        {{"t":2.8,"key":"canvas-zoom-in"}},
        {{"t":3.1,"key":"canvas-rulers"}},
        {{"t":3.3,"type":"mark","name":"edited"}}]"#,
        open(&path)
    );
    let fit = sandbox.run(
        &format!(
            r#"[{},{{"t":1.2,"type":"mark","name":"fit"}}]"#,
            open(&path)
        ),
        "fit",
    );
    let tree = sandbox.run(&steps, "edited");
    let doc = Project::load(path).unwrap();
    let l = &doc.master.layers[0];
    assert!(l.x > 40. && l.y > 60., "drag should move both axes: {l:?}");
    assert!(
        l.width > 90. && l.height > 48.,
        "corner should resize both axes: {l:?}"
    );
    assert!(element(&tree, "canvas-handles").is_some());
    let percent = |tree: &str| {
        element(tree, "canvas-zoom-fit").unwrap()["label"]
            .as_str()
            .unwrap()
            .trim_end_matches('%')
            .parse::<u32>()
            .unwrap()
    };
    assert!(percent(&tree) > percent(&fit));
    assert!(element(&tree, "ruler-unit").is_some());
}

#[test]
fn artwork_can_be_aligned_grouped_locked_and_hidden_before_approval() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    for (name, x, y) in [("Lot", 12., 14.), ("Date", 48., 60.)] {
        project.master.layers.push(peelwell::Layer::placed(
            name.into(),
            [x, y, 32., 24.],
            peelwell::LayerKind::text(name, 14., false, "left"),
        ));
    }
    let path = sandbox.save("artwork.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.0,"key":"show-layers"}},
        {{"t":1.2,"key":"layer-0"}},
        {{"t":1.32,"hold":"shift"}},
        {{"t":1.4,"key":"layer-1"}},
        {{"t":1.53,"hold":""}},
        {{"t":1.6,"key":"arrange-Left"}},
        {{"t":1.8,"key":"group-layers"}},
        {{"t":1.99,"key":"layer-lock-0"}},
        {{"t":2.12,"key":"layer-lock-1"}},
        {{"t":2.27,"key":"layer-eye-0"}},
        {{"t":2.4,"key":"layer-eye-1"}},
        {{"t":2.6,"type":"key","name":"s","cmd":true}},
        {{"t":3.0,"key":"approve"}},
        {{"t":3.4,"type":"mark","name":"warning"}}]"#,
            open(&path)
        ),
        "warning",
    );
    assert!(
        shows_text(&tree, "Approve visible artwork?"),
        "missing hidden-artwork warning"
    );
    let saved = Project::load(&path).unwrap();
    let layers = &saved.master.layers;
    assert_eq!(layers[0].x, 12.);
    assert_eq!(layers[1].x, layers[0].x);
    assert!(layers[0].group.is_some());
    assert_eq!(layers[0].group, layers[1].group);
    assert!(layers.iter().all(|l| l.locked && l.hidden));
    assert!(saved.approvals.is_empty());
}

#[test]
fn adding_a_polygon_and_editing_its_contour_persists_on_save() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("polygon.peelwell", &Project::demo());
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"show-layers"}},
        {{"t":1.35,"key":"add-artwork"}},
        {{"t":1.5,"key":"add-polygon"}},
        {{"t":1.8,"key":"sides-more"}},
        {{"t":2.1,"key":"dashed"}},
        {{"t":2.4,"type":"key","name":"s","cmd":true}},
        {{"t":3.0,"type":"mark","name":"saved"}}]"#,
            open(&path)
        ),
        "saved",
    );
    assert!(element(&tree, "shape-properties").is_some());
    let saved = Project::load(path).unwrap();
    let peelwell::LayerKind::Shape { shape, options, .. } =
        &saved.master.layers.last().unwrap().kind
    else {
        panic!("expected polygon");
    };
    assert_eq!(shape, "polygon");
    assert_eq!(options.sides, Some(7));
    assert_eq!(options.pattern, peelwell::shapes::StrokePattern::Dashed);
}

#[test]
fn clipboard_and_document_history_share_the_saved_artwork() {
    let sandbox = Sandbox::new();
    let mut original = Project::demo();
    original.approve(0).unwrap();
    let path = sandbox.save("clipboard.peelwell", &original);
    let events = format!(
        r#"[{},{{"t":1.0,"key":"show-layers"}},{{"t":1.2,"paste":"Shelf B"}},{{"t":1.4,"type":"key","name":"c","cmd":true}},{{"t":1.6,"key":"paste-artwork"}},{{"t":1.8,"type":"key","name":"Right"}},{{"t":2.0,"type":"key","name":"Delete"}},{{"t":2.2,"type":"key","name":"z","cmd":true}},{{"t":2.4,"type":"key","name":"z","cmd":true,"shift":true}},{{"t":2.6,"type":"key","name":"z","cmd":true}},{{"t":2.8,"type":"key","name":"s","cmd":true}},{{"t":3.2,"type":"mark","name":"end"}}]"#,
        open(&path)
    );
    sandbox.run(&events, "end");
    let saved = Project::load(&path).unwrap();
    assert_eq!(saved.approvals, original.approvals);
    let [first, second] = saved.master.layers.as_slice() else {
        panic!(
            "Expected original and copied layer, got {}",
            saved.master.layers.len()
        )
    };
    assert_eq!(first.kind, second.kind);
    assert_eq!(second.x, first.x + 5.);
    assert_eq!(second.y, first.y + 4.);
}

#[test]
fn inline_text_and_keyboard_nudges_keep_locked_artwork_in_place() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    let layer = peelwell::Layer::placed(
        "Lot".into(),
        [32., 40., 96., 32.],
        peelwell::LayerKind::text("LOT ", 22., true, "left"),
    );
    project.master.layers = vec![
        layer.clone(),
        peelwell::Layer {
            name: "Seal".into(),
            y: 80.,
            locked: true,
            ..layer.clone()
        },
        peelwell::Layer {
            name: "Draft".into(),
            y: 120.,
            hidden: true,
            ..layer
        },
    ];
    let path = sandbox.save("lot.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.3,"type":"double-click","key":"canvas-layer-0"}},
        {{"t":1.8,"type":"key","name":"End"}},
        {{"t":1.9,"type":"type","text":"08"}},
        {{"t":2.3,"type":"key","name":"Enter"}},
        {{"t":2.6,"type":"key","name":"Right"}},
        {{"t":2.9,"type":"key","name":"Down","shift":true}},
        {{"t":3.2,"type":"key","name":"s","cmd":true}},
        {{"t":3.6,"type":"mark","name":"saved"}}]"#,
            open(&path)
        ),
        "saved",
    );
    assert!(element(&tree, "canvas-layer-1").is_none());
    assert!(element(&tree, "canvas-layer-2").is_none());
    let saved = Project::load(path).unwrap();
    let l = &saved.master.layers[0];
    assert!(matches!(&l.kind,peelwell::LayerKind::Text {value,..} if value=="LOT 08"));
    assert_eq!(l.x, 33.);
    assert!((l.y - 40. - f32::from(saved.master.dpi) / 25.4).abs() < 0.001);
    assert_eq!(saved.master.layers[1..], project.master.layers[1..]);
}

#[test]
fn the_layers_command_opens_the_main_workspace_on_the_requested_variant() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("pantry.peelwell", &Project::demo());
    let script = sandbox.path("launch.json");
    let tree = sandbox.path("launch-tree.json");
    std::fs::write(&script, r#"[{"t":0.5,"type":"mark","name":"end"}]"#).unwrap();
    let out = common::command(env!("CARGO_BIN_EXE_peelwell-layers"), sandbox.dir.path())
        .args(["--script"])
        .arg(script)
        .arg("--tree")
        .arg(&tree)
        .args(["--at", "mark:end", "--size", "1100x720"])
        .arg(path)
        .arg("1")
        .env("PEELWELL_SIMULATED_PRINTER", "ok")
        .timed_output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = std::fs::read_to_string(tree).unwrap();
    assert!(element(&tree, "layers-panel").is_some());
    assert!(element(&tree, "stage-area").is_some());
    assert!(shows_text(&tree, "Basalt"));
}

#[test]
fn undo_crosses_master_variant_and_layer_edits_from_a_focused_field() {
    let sandbox = Sandbox::new();
    let mut original = Project::demo();
    original.approve(0).unwrap();
    let path = sandbox.save("history.peelwell", &original);
    let events = format!(
        r#"[{},{{"t":1.0,"key":"field-name"}},{{"t":1.1,"type":"key","name":"End"}},{{"t":1.2,"type":"type","text":"!"}},{{"t":1.4,"key":"master-scope"}},{{"t":1.6,"key":"layout-open"}},{{"t":1.8,"key":"show-layers"}},{{"t":2.0,"key":"add-text"}},{{"t":2.2,"key":"value-0"}},{{"t":2.3,"type":"key","name":"z","cmd":true}},{{"t":2.5,"type":"key","name":"z","cmd":true}},{{"t":2.7,"type":"key","name":"z","cmd":true}},{{"t":2.9,"type":"key","name":"z","cmd":true,"shift":true}},{{"t":3.1,"type":"key","name":"s","cmd":true}},{{"t":3.4,"type":"mark","name":"end"}}]"#,
        open(&path)
    );
    sandbox.run(&events, "end");
    let saved = Project::load(&path).unwrap();
    assert_eq!(saved.approvals, original.approvals);
    assert_eq!(saved.master, original.master);
    assert_eq!(saved.variants[0].name, "Sandstone!");
    assert_eq!(saved.variant_of(&saved.approvals[0]), Some(0));
}

#[test]
fn undo_after_typing_leaves_the_previous_word_and_frozen_proof() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("words.peelwell", &project);
    let events = format!(
        r#"[{},
        {{"t":1.0,"key":"field-name"}},{{"t":1.1,"type":"key","name":"End"}},
        {{"t":1.2,"type":"type","text":" "}},{{"t":1.3,"type":"type","text":"o"}},
        {{"t":1.4,"type":"type","text":"a"}},{{"t":1.5,"type":"type","text":"k"}},
        {{"t":1.7,"type":"key","name":"z","cmd":true}},
        {{"t":1.9,"type":"key","name":"s","cmd":true}},
        {{"t":2.2,"type":"mark","name":"end"}}]"#,
        open(&path)
    );
    sandbox.run(&events, "end");
    let saved = Project::load(path).unwrap();
    assert_eq!(
        saved.variants[0].name,
        format!("{} ", project.variants[0].name)
    );
    assert_eq!(saved.approvals, project.approvals);
}

#[test]
fn rulers_follow_the_magnified_proof_while_both_scales_stay_on_screen() {
    let sandbox = Sandbox::new();
    let project = Project::demo();
    let path = sandbox.save("measure.peelwell", &project);
    let steps = format!(
        r#"[{},
        {{"t":1.1,"key":"canvas-zoom-fit"}},{{"t":1.4,"key":"zoom-200"}},
        {{"t":1.7,"key":"canvas-zoom-in"}},{{"t":2.0,"key":"canvas-rulers"}},
        {{"t":2.3,"type":"mark","name":"zoomed"}},
        {{"t":2.6,"type":"wheel","key":"stage-area","dx":56,"dy":40}},
        {{"t":3.0,"type":"mark","name":"panned"}}]"#,
        open(&path)
    );
    let initial = sandbox.run_sized(&steps, "zoomed", "1100x720");
    let panned = sandbox.run_sized(&steps, "panned", "1100x720");
    let rect = |tree: &str, key: &str| -> [f64; 4] {
        let node = element(tree, key).unwrap();
        std::array::from_fn(|i| node["rect"][i].as_f64().unwrap())
    };
    let stage = rect(&initial, "stage-area");
    let proof = rect(&initial, "canvas-proof-pixels");
    let dots = project.master.size_dots().unwrap().0;
    let mm = proof[2] * f64::from(project.master.dpi) / (f64::from(dots) * 25.4);
    assert_eq!(
        element(&initial, "canvas-zoom-fit").unwrap()["label"],
        "400%"
    );
    for (tree, pan) in [(&initial, [0., 0.]), (&panned, [56., 40.])] {
        let dump: Value = serde_json::from_str(tree).unwrap();
        for axis in 0..2 {
            let strip = rect(tree, &format!("ruler-{axis}"));
            assert_eq!(strip, rect(&initial, &format!("ruler-{axis}")));
            let mut count = 0;
            for label in dump["elements"].as_array().unwrap() {
                let prefix = format!("mm-{axis}-");
                let Some(index) = label["key"].as_str().and_then(|k| k.strip_prefix(&prefix))
                else {
                    continue;
                };
                let tick = rect(tree, &format!("tick-{axis}-{index}"))[axis];
                let value: f64 = label["text"].as_str().unwrap().parse().unwrap();
                assert!(tick >= stage[axis] && tick <= stage[axis] + stage[axis + 2]);
                let expected = proof[axis] + pan[axis] + value * mm;
                assert!(
                    (tick - expected).abs() <= 0.5,
                    "axis {axis} {value} mm at {tick}, expected {expected}"
                );
                count += 1;
            }
            assert!(
                count >= 2,
                "both rulers must show legible values at minimum size"
            );
        }
    }
}

#[test]
fn adding_a_barcode_selects_the_centred_layer_and_grid_spacing_survives_toggling() {
    let sandbox = Sandbox::new();
    let mut blank = Project::demo();
    blank.master.set_built_in_layout(false).unwrap();
    let path = sandbox.save("barcode.peelwell", &blank);
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.1,"key":"show-layers"}},
        {{"t":1.3,"key":"add-artwork"}},
        {{"t":1.5,"key":"add-barcode"}},
        {{"t":1.7,"key":"code-qr"}},
        {{"t":1.9,"type":"key","name":"s","cmd":true}},
        {{"t":2.1,"key":"canvas-zoom-fit"}},
        {{"t":2.3,"key":"zoom-200"}},
        {{"t":2.5,"key":"grid-step"}},
        {{"t":2.7,"key":"grid-5"}},
        {{"t":2.9,"key":"canvas-grid"}},
        {{"t":3.1,"key":"canvas-grid"}},
        {{"t":3.4,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    let project = Project::load(path).unwrap();
    let layer = project.master.layers.last().unwrap();
    assert!(matches!(
        layer.kind,
        peelwell::LayerKind::Code {
            code: peelwell::CodeKind::Qr,
            ..
        }
    ));
    let (width, height) = project.master.size_dots().unwrap();
    assert!((layer.x + layer.width / 2. - width as f32 / 2.).abs() <= 0.5);
    assert!((layer.y + layer.height / 2. - height as f32 / 2.).abs() <= 0.5);
    assert!(element(&tree, "canvas-handles").is_some());
    assert_eq!(element(&tree, "canvas-zoom-fit").unwrap()["label"], "200%");
    let tick = element(&tree, "grid-0-1").unwrap()["rect"][0]
        .as_f64()
        .unwrap();
    let origin = element(&tree, "canvas-proof-pixels").unwrap()["rect"][0]
        .as_f64()
        .unwrap();
    let proof_width = element(&tree, "canvas-proof-pixels").unwrap()["rect"][2]
        .as_f64()
        .unwrap();
    let step = proof_width / f64::from(width) * f64::from(project.master.dpi) * 5. / 25.4;
    assert!((tick - origin - step).abs() < 1.);
}

/// Text is edited where it sits: a double-click takes the word under the pointer, a
/// triple-click all of it, Tab the next line of text.
#[test]
fn clicks_on_canvas_text_select_a_word_then_everything() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    for (name, value, y) in [("Care", "Handle with care", 20.), ("Lot", "Lot 7", 200.)] {
        project.master.layers.push(peelwell::Layer::placed(
            name.into(),
            [20., y, 360., 60.],
            peelwell::LayerKind::text(value, 40., false, "left"),
        ));
    }
    let path = sandbox.save("text.peelwell", &project);
    let selection = |events: &str| {
        let tree = sandbox.run(&format!("[{},{events}]", open(&path)), "end");
        let e = element(&tree, "canvas-inline").expect("the editor is open");
        (e["selection"].clone(), e["text"].clone())
    };
    let (word, text) = selection(
        r#"{"t":1.2,"type":"double-click","key":"canvas-layer-0"},{"t":1.8,"type":"mark","name":"end"}"#,
    );
    assert_eq!(text, "Handle with care");
    assert_eq!(word, serde_json::json!([7, 11]), "the middle word");
    let (all, _) = selection(
        r#"{"t":1.2,"type":"triple-click","key":"canvas-layer-0"},{"t":1.9,"type":"mark","name":"end"}"#,
    );
    assert_eq!(all, serde_json::json!([0, 16]));
    let (next, text) = selection(
        r#"{"t":1.2,"type":"triple-click","key":"canvas-layer-0"},{"t":1.9,"type":"key","name":"Tab"},{"t":2.2,"type":"mark","name":"end"}"#,
    );
    assert_eq!((next, text), (serde_json::json!([0, 5]), "Lot 7".into()));
}

/// The canvas works from the keyboard alone: Tab reaches a layer, the arrows move it, Ctrl
/// with the arrows resizes it and the bracket keys turn it.
#[test]
fn a_canvas_layer_is_moved_resized_and_turned_from_the_keyboard() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    project.master.layers.push(peelwell::Layer::placed(
        "Box".into(),
        [40., 40., 100., 60.],
        peelwell::LayerKind::shape("rect", 2.),
    ));
    let path = sandbox.save("keys.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"stage-area"}},
        {{"t":1.4,"type":"key","name":"Tab"}},
        {{"t":1.6,"type":"mark","name":"tabbed"}},
        {{"t":1.7,"type":"key","name":"Right"}},
        {{"t":1.8,"type":"key","name":"Right"}},
        {{"t":1.9,"type":"key","name":"Down","ctrl":true}},
        {{"t":2.0,"type":"key","name":"]"}},
        {{"t":2.2,"type":"key","name":"s","cmd":true}},
        {{"t":2.6,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "tabbed",
    );
    assert_eq!(focused(&tree).as_deref(), Some("canvas-layer-0"));
    let named = element(&tree, "canvas-layer-0").unwrap();
    assert_eq!(named["label"], "Box, shape");
    sandbox.run(
        &format!(
            r#"[{},
        {{"t":1.2,"key":"stage-area"}},
        {{"t":1.4,"type":"key","name":"Tab"}},
        {{"t":1.7,"type":"key","name":"Right"}},
        {{"t":1.8,"type":"key","name":"Right"}},
        {{"t":1.9,"type":"key","name":"Down","ctrl":true}},
        {{"t":2.0,"type":"key","name":"]"}},
        {{"t":2.2,"type":"key","name":"s","cmd":true}},
        {{"t":2.6,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    let saved = Project::load(&path).unwrap();
    let l = &saved.master.layers[0];
    assert_eq!((l.x, l.y), (42., 40.), "two dots right");
    assert_eq!((l.width, l.height), (100., 61.), "a dot taller");
    assert_eq!(l.rotation, 15.);
}

#[test]
fn dragging_a_partly_locked_group_preserves_geometry_approval_and_history() {
    let mut project = Project::demo();
    for (i, name) in ["Selected", "Unlocked member", "Locked member"]
        .into_iter()
        .enumerate()
    {
        let mut layer = peelwell::Layer::placed(
            name.into(),
            [40. + 100. * i as f32, 60., 64., 40.],
            peelwell::LayerKind::text("X", 20., false, "left"),
        );
        layer.group = (i > 0).then_some(1);
        layer.locked = i == 2;
        project.master.layers.push(layer);
    }
    project.approve(0).unwrap();
    for redo in [false, true] {
        let sandbox = Sandbox::new();
        let path = sandbox.save("group.peelwell", &project);
        let history = if redo {
            r#"{"t":2.4,"type":"key","name":"z","cmd":true,"shift":true},"#
        } else {
            ""
        };
        let tree = sandbox.run(
            &format!(
                r#"[{},
            {{"t":1.0,"key":"canvas-layer-0"}},
            {{"t":1.2,"type":"key","name":"Right"}},
            {{"t":1.4,"type":"key","name":"z","cmd":true}},
            {{"t":1.8,"type":"drag","key":"canvas-layer-1","dx":32,"dy":24,"dur":0.15}},
            {history}{{"t":2.8,"type":"key","name":"s","cmd":true}},
            {{"t":3.2,"type":"mark","name":"saved"}}]"#,
                open(&path)
            ),
            "saved",
        );
        let saved = Project::load(path).unwrap();
        let mut expected = project.master.layers.clone();
        // The nudge that was undone before the blocked drag must still be available to redo.
        if redo {
            expected[0].x += 1.;
        }
        assert_eq!(saved.master.layers, expected);
        assert_eq!(saved.approvals, project.approvals);
        assert_eq!(saved.current_approval(0).is_some(), !redo);
        assert_eq!(
            element(&tree, "navigation/press").unwrap()["label"],
            if redo {
                "Press"
            } else {
                "Press, 1 approved proof ready"
            }
        );
    }
}

#[test]
fn looking_around_leaves_the_design_saved_and_writes_no_recovery_copy() {
    let sandbox = Sandbox::new();
    let project: Project =
        serde_json::from_str(include_str!("../fixtures/knockout.peelwell")).unwrap();
    let path = sandbox.save("packet.peelwell", &project);
    let recovery = sandbox.state_dir().join("recovery");
    let copies = || {
        std::fs::read_dir(&recovery)
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    // Select a variant, type a letter into its name and take it out again, select layers,
    // zoom and pan, open Dots and Refine, visit Press and come back, then hold the pointer
    // on a layer without moving it, long enough for a recovery copy to be due.
    let looking = format!(
        r#"[{},
        {{"t":1.2,"key":"variant-1"}},
        {{"t":1.4,"type":"click","key":"field-name"}},
        {{"t":1.5,"type":"key","name":"End"}},
        {{"t":1.6,"type":"type","text":"x"}},
        {{"t":1.8,"type":"key","name":"Backspace"}},
        {{"t":2.0,"type":"click","key":"canvas-layer-1"}},
        {{"t":2.2,"type":"click","key":"layer-0"}},
        {{"t":2.4,"key":"canvas-zoom-in"}},
        {{"t":2.6,"type":"wheel","key":"stage-area","dx":30,"dy":20}},
        {{"t":2.8,"key":"dot-check"}},
        {{"t":3.2,"key":"refine-scope"}},
        {{"t":3.6,"key":"press"}},
        {{"t":3.9,"key":"design"}},
        {{"t":4.4,"type":"down","key":"canvas-layer-1"}},
        {{"t":11.0,"type":"mark","name":"looked"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&looking, "looked");
    let title = serde_json::from_str::<Value>(&tree).unwrap()["title"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!title.starts_with('•'), "{title}");
    assert_eq!(copies(), 0);
    // A real edit is still unsaved work, kept in a recovery copy.
    let editing = format!(
        r#"[{},
        {{"t":1.2,"type":"click","key":"field-name"}},
        {{"t":1.3,"type":"key","name":"End"}},
        {{"t":1.4,"type":"type","text":"x"}},
        {{"t":8.0,"type":"mark","name":"edited"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&editing, "edited");
    assert!(
        serde_json::from_str::<Value>(&tree).unwrap()["title"]
            .as_str()
            .unwrap()
            .starts_with('•')
    );
    assert!(copies() > 0);
}
