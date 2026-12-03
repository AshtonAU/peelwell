use super::*;

#[test]
fn a_library_tile_keeps_its_actions_behind_its_menu() {
    let sandbox = Sandbox::new();
    let mut project = with_identity(Project::demo(), "cccccccccccccccc");
    project.approve(0).unwrap();
    let path = sandbox.save("tiles.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"library"}},{{"t":1.8,"key":"tile-more-cccccccccccccccc"}},{{"t":2.2,"type":"mark","name":"menu"}}]"#,
            open(&path)
        ),
        "menu",
    );
    for action in [
        "Pin",
        "Show in folder",
        "Move…",
        "Rename…",
        "Duplicate…",
        "Remove from library…",
    ] {
        assert!(shows_text(&tree, action), "the tile menu offers {action}");
    }
    assert!(
        shows_text(&tree, "1 approved"),
        "the tile shows its approval"
    );
}

#[test]
fn right_clicks_open_the_same_actions_as_the_more_menus() {
    let sandbox = Sandbox::new();
    let project = with_identity(Project::demo(), "cccccccccccccccc");
    let path = sandbox.save("context.peelwell", &project);
    let tile = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"library"}},{{"t":1.8,"type":"secondary-click","key":"card-0"}},{{"t":2.2,"type":"mark","name":"menu"}}]"#,
            open(&path)
        ),
        "menu",
    );
    assert!(element(&tile, "tile-menu").is_some(), "a tile's menu opens");
    assert_eq!(focused(&tile).as_deref(), Some("tile-first"));
    let row = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"library"}},{{"t":1.6,"key":"g-unfiled"}},{{"t":1.8,"type":"secondary-click","key":"d-cccccccccccccccc"}},{{"t":2.2,"type":"key","name":"Escape"}},{{"t":2.5,"type":"mark","name":"closed"}}]"#,
            open(&path)
        ),
        "closed",
    );
    assert!(element(&row, "tile-menu").is_none(), "Escape closes it");
    assert_eq!(
        focused(&row).as_deref(),
        Some("d-cccccccccccccccc"),
        "focus returns to the row it opened on"
    );
    let add = r#"{"t":1.0,"key":"show-layers"},{"t":1.2,"key":"add-artwork"},{"t":1.5,"key":"add-rectangle"}"#;
    for target in ["layer-0", "canvas-layer-0"] {
        let tree = sandbox.run(
            &format!(
                r#"[{},{add},{{"t":1.9,"type":"secondary-click","key":"{target}"}},{{"t":2.3,"type":"mark","name":"menu"}}]"#,
                open(&path)
            ),
            "menu",
        );
        assert!(
            element(&tree, "layer-actions").is_some() && shows_text(&tree, "Duplicate"),
            "{target} offers its layer's actions"
        );
        assert!(
            focused(&tree).is_some_and(|k| k.starts_with("layer-")),
            "focus starts in the menu"
        );
    }
}

#[test]
fn library_filing_works_from_tiles_and_rows_and_can_be_undone_or_cancelled() {
    let sandbox = Sandbox::new();
    let path = sandbox.save(
        "spices.peelwell",
        &with_identity(Project::demo(), "cccccccccccccccc"),
    );
    let state = sandbox.state_dir();
    std::fs::create_dir_all(&state).unwrap();
    let catalogue = state.join("catalogue.json");
    std::fs::write(
        &catalogue,
        r#"{"version":3,"groups":[{"id":"one","name":"Pantry"},{"id":"two","name":"Shop"}]}"#,
    )
    .unwrap();
    let start = format!(r#"{},{{"t":1.2,"key":"library"}}"#, open(&path));
    let moved = sandbox.run(&format!(r#"[{start},
        {{"t":1.6,"type":"down","key":"card-0/open"}},{{"t":1.8,"type":"move","key":"g-one"}},{{"t":2.1,"type":"up","key":"g-one"}},
        {{"t":2.5,"type":"down","key":"d-cccccccccccccccc"}},{{"t":2.8,"type":"move","key":"g-two"}},{{"t":3.1,"type":"up","key":"g-two"}},
        {{"t":3.5,"type":"mark","name":"end"}}]"#),"end");
    assert!(text_at(&moved, "notice").ends_with("to Shop"));
    let group = || {
        serde_json::from_slice::<Value>(&std::fs::read(&catalogue).unwrap()).unwrap()["projects"][0]
            ["group"]
            .clone()
    };
    assert_eq!(group(), "two");
    let undone = sandbox.run(&format!(r#"[{start},
        {{"t":1.6,"type":"down","key":"d-cccccccccccccccc"}},{{"t":1.9,"type":"move","key":"g-unfiled"}},{{"t":2.2,"type":"up","key":"g-unfiled"}},
        {{"t":2.6,"key":"undo-filing"}},{{"t":3,"type":"mark","name":"end"}}]"#),"end");
    assert_eq!(text_at(&undone, "notice"), "Move undone.");
    assert_eq!(group(), "two");
    let cancelled = sandbox.run(&format!(r#"[{start},
        {{"t":1.6,"type":"down","key":"card-0/open"}},{{"t":1.9,"type":"move","key":"g-one"}},{{"t":2.2,"type":"key","name":"Escape"}},{{"t":2.5,"type":"up","key":"g-one"}},
        {{"t":3,"type":"mark","name":"end"}}]"#),"end");
    assert!(element(&cancelled, "filing-ghost").is_none());
    assert_eq!(group(), "two");
}

#[test]
fn tile_actions_rename_duplicate_and_remove_while_keeping_the_file() {
    let sandbox = Sandbox::new();
    let mut project = with_identity(Project::demo(), "cccccccccccccccc");
    project.approve(0).unwrap();
    let path = sandbox.save("spices.peelwell", &project);
    let copy = sandbox.path("copy.peelwell");
    let steps = format!(
        r#"[{},{{"t":1.2,"key":"library"}},{{"t":1.6,"key":"tile-more-cccccccccccccccc"}},{{"t":1.9,"key":"tile-rename"}},
        {{"t":2.2,"key":"field-design-name"}},{{"t":2.5,"type":"key","name":"a","cmd":true}},{{"t":2.7,"type":"type","text":"Pantry"}},{{"t":3.2,"key":"confirm"}},
        {{"t":3.6,"key":"tile-more-cccccccccccccccc"}},{{"t":4,"key":"tile-duplicate"}},{{"t":4.3,"type":"file-dialog","path":{:?}}},
        {{"t":4.8,"key":"tile-more-cccccccccccccccc"}},{{"t":5.2,"key":"tile-remove"}},{{"t":5.6,"key":"confirm"}},{{"t":6,"type":"mark","name":"end"}}]"#,
        open(&path),
        copy.to_str().unwrap()
    );
    let before = std::fs::read(&path).unwrap();
    let refused = sandbox.run(&format!(r#"[{},{{"t":1.2,"key":"library"}},{{"t":1.5,"key":"tile-more-cccccccccccccccc"}},{{"t":1.8,"key":"tile-duplicate"}},{{"t":2.1,"type":"file-dialog","path":{:?}}},{{"t":2.6,"type":"mark","name":"end"}}]"#,open(&path),path.to_str().unwrap()),"end");
    assert!(text_at(&refused, "notice").contains("already exists"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let tree = sandbox.run(&steps, "end");
    assert!(element(&tree, "tile-more-cccccccccccccccc").is_none());
    let source = Project::load(&path).unwrap();
    assert_eq!(source.title, "Pantry");
    assert_eq!(source.approvals, project.approvals);
    let duplicate = Project::load(copy).unwrap();
    assert_eq!(duplicate.title, "Pantry copy");
    assert_ne!(duplicate.identity, source.identity);
    assert!(duplicate.approvals.is_empty());
}

#[test]
fn a_tile_menu_closes_when_searching_moves_its_tile() {
    // Each run starts from an empty library, since pinning is saved in it.
    let fresh = || {
        let sandbox = Sandbox::new();
        let mut alpha = with_identity(Project::demo(), "aaaaaaaaaaaaaaaa");
        alpha.title = "Alpha jars".into();
        let mut beta = with_identity(Project::demo(), "bbbbbbbbbbbbbbbb");
        beta.title = "Beta jars".into();
        let alpha = sandbox.save("alpha.peelwell", &alpha);
        let beta = sandbox.save("beta.peelwell", &beta);
        // Both designs join the library and Alpha is pinned, so it leads and Beta's tile is
        // second. Then Beta's menu opens.
        let steps = format!(
            r#"{},{{"t":1.2,"key":"library"}},{{"t":1.5,"key":"open"}},{{"t":1.8,"type":"file-dialog","path":{:?}}},{{"t":2.4,"key":"library"}},{{"t":2.8,"key":"tile-more-aaaaaaaaaaaaaaaa"}},{{"t":3.1,"key":"tile-first"}},{{"t":3.5,"key":"tile-more-bbbbbbbbbbbbbbbb"}},{{"t":3.8,"type":"mark","name":"open"}}"#,
            open(&alpha),
            beta.to_str().unwrap()
        );
        (sandbox, steps)
    };
    let (sandbox, steps) = fresh();
    let before = sandbox.run(&format!("[{steps}]"), "open");
    assert!(
        element(&before, "card-1/tile-more-bbbbbbbbbbbbbbbb").is_some(),
        "Beta's tile is second"
    );
    assert_eq!(
        element(&before, "tile-menu").expect("a tile menu")["label"],
        "Actions for Beta jars"
    );
    // Searching for Beta brings its tile to the front, where Alpha's was.
    let (sandbox, steps) = fresh();
    let after = sandbox.run(
        &format!(
            r#"[{steps},{{"t":4.0,"type":"key","name":"k","cmd":true}},{{"t":4.3,"type":"type","text":"beta"}},{{"t":5.0,"type":"mark","name":"search"}}]"#
        ),
        "search",
    );
    assert!(
        element(&after, "card-0/tile-more-bbbbbbbbbbbbbbbb").is_some(),
        "the search moved Beta's tile"
    );
    assert!(
        element(&after, "tile-menu").is_none(),
        "the menu closed rather than act from a moved tile"
    );
}

#[test]
fn opening_a_quick_label_from_a_search_selects_the_matched_variant() {
    let sandbox = Sandbox::new();
    let quick = sandbox.save(
        "quick.peelwell",
        &with_identity(Project::demo(), "dddddddddddddddd"),
    );
    let mut trees = Project::demo();
    trees.title = "Trees".into();
    for (v, name) in trees.variants.iter_mut().zip(["Oak", "Elm", "Ash"]) {
        v.name = name.into();
        v.detail = String::new();
    }
    let trees = sandbox.save("trees.peelwell", &trees);
    // The quick label joins the library, then another design takes the bench.
    let search = format!(
        r#"{},{{"t":1.2,"key":"library"}},{{"t":1.5,"key":"open"}},{{"t":1.8,"type":"file-dialog","path":{:?}}},{{"t":2.4,"key":"library"}},{{"t":2.7,"key":"library-query"}},{{"t":2.8,"type":"type","text":"basalt"}}"#,
        open(&quick),
        trees.to_str().unwrap()
    );
    let listed = sandbox.run(
        &format!(r#"[{search},{{"t":3.4,"type":"mark","name":"listed"}}]"#),
        "listed",
    );
    let row = element(&listed, "unfiled-tree/v-dddddddddddddddd-1")
        .expect("the quick label's variant rows");
    assert_eq!(
        row["label"],
        "Open Field collection at variant Basalt · SPECIMEN 02"
    );
    assert_eq!(
        row["focusable"], true,
        "the variant row is keyboard-operable"
    );

    let opened = sandbox.run(
        &format!(
            r#"[{search},{{"t":3.4,"key":"card-0/open"}},{{"t":4.2,"type":"mark","name":"opened"}}]"#
        ),
        "opened",
    );
    assert!(
        shows_text(&opened, "quick.peelwell — Peelwell"),
        "the quick label opened"
    );
    assert_eq!(
        text_at(&opened, "field-name"),
        "Basalt",
        "at the matched variant"
    );
}

#[test]
fn opening_a_synced_design_names_its_conflict_copy() {
    let home = Sandbox::new();
    let path = home.save("Batch.peelwell", &Project::demo());
    let copy = home.path("Batch (conflicted copy 2026-11-19 093612).peelwell");
    std::fs::copy(&path, &copy).unwrap();
    let tree = home.run(
        &format!(
            r#"[{},{{"t":1.4,"type":"mark","name":"end"}}]"#,
            open(&path)
        ),
        "end",
    );
    assert!(
        text_at(&tree, "toast/notice-body/notice")
            .contains(copy.file_name().unwrap().to_str().unwrap())
    );
    assert_eq!(std::fs::read(path).unwrap(), std::fs::read(copy).unwrap());
}

#[test]
fn library_backup_restore_defaults_to_cancel_and_can_be_retried() {
    use serde_json::json;
    let sandbox = Sandbox::new();
    let path = sandbox.path("Labels.zip");
    let mut events = vec![
        json!({"t":0.4,"key":"open-settings"}),
        json!({"t":0.8,"key":"settings-library"}),
        json!({"t":1.2,"key":"backup-save"}),
        json!({"t":1.6,"type":"file-dialog","path":path}),
        json!({"t":2.0,"key":"backup-restore"}),
        json!({"t":2.4,"type":"file-dialog","path":path}),
        json!({"t":2.8,"type":"mark","name":"confirm"}),
    ];
    let tree = sandbox.run(&serde_json::to_string(&events).unwrap(), "confirm");
    assert!(path.is_file());
    assert_eq!(focused(&tree).as_deref(), Some("cancel"));
    events.extend([
        json!({"t":3.2,"key":"cancel"}),
        json!({"t":3.6,"key":"backup-restore"}),
        json!({"t":4.0,"type":"file-dialog","path":path}),
        json!({"t":4.4,"key":"confirm-restore"}),
        json!({"t":4.8,"type":"mark","name":"restored"}),
    ]);
    let tree = sandbox.run_mode(
        &serde_json::to_string(&events).unwrap(),
        "restored",
        "1100x720",
        "ok",
    );
    let save = element(&tree, "backup-save").unwrap();
    let restore = element(&tree, "backup-restore").unwrap();
    let setup = element(&tree, "open-welcome").unwrap();
    assert_eq!(save["rect"][1], restore["rect"][1]);
    let right =
        |e: &serde_json::Value| e["rect"][0].as_f64().unwrap() + e["rect"][2].as_f64().unwrap();
    assert!(right(&save) < restore["rect"][0].as_f64().unwrap());
    assert!((right(&restore) - right(&setup)).abs() < 1.0);
    assert!(shows_text(&tree, "Library restored."));
    assert!(element(&tree, "confirm-restore").is_none());
}
