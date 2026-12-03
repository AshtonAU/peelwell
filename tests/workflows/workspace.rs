use super::*;

#[test]
fn the_top_bar_menu_keeps_every_document_action() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("menu.peelwell", &project);
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"mast-more"}},{{"t":1.8,"type":"mark","name":"menu"}}]"#,
            open(&path)
        ),
        "menu",
    );
    for action in [
        "Save as…",
        "Duplicate design",
        "Export PNG…",
        "Choose project…",
    ] {
        assert!(shows_text(&tree, action), "the menu offers {action}");
    }
    assert!(
        shows_text(&tree, "Open in Press"),
        "an approved variant's primary action opens Press"
    );
}

#[test]
fn the_appearance_setting_draws_light_or_dark_and_saves() {
    let sandbox = Sandbox::new();
    let config = sandbox.config_dir();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"version":1,"appearance":"light"}"#,
    )
    .unwrap();
    let light = sandbox.run(r#"[{"t":0.5,"type":"mark","name":"light"}]"#, "light");
    assert!(light.contains(r##""fill": "#f5f5f5ff""##), "a light desk");
    assert!(light.contains(r##""color": "#0a0a0aff""##), "black text");
    assert!(
        !light.contains(r##""fill": "#141414ff""##),
        "no dark sheets"
    );

    let dark = sandbox.run(
        r#"[{"t":0.4,"key":"open-settings"},{"t":0.8,"key":"appearance-dark"},{"t":2.4,"type":"mark","name":"dark"}]"#,
        "dark",
    );
    assert!(
        dark.contains(r##""fill": "#0a0a0aff""##),
        "a near-black desk"
    );
    assert!(dark.contains(r##""color": "#edededff""##), "light text");
    let saved = std::fs::read_to_string(config.join("settings.json")).unwrap();
    assert!(saved.contains(r#""appearance": "dark""#), "{saved}");
}

#[test]
fn changing_the_appearance_keeps_a_design_edit() {
    let sandbox = Sandbox::new();
    let path = sandbox.save("size.peelwell", &Project::demo());
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.3,"key":"master-scope"}},{{"t":1.5,"key":"field-width"}},{{"t":1.6,"type":"key","name":"End"}},{{"t":1.7,"type":"type","text":"x"}},{{"t":2.0,"type":"key","name":",","cmd":true}},{{"t":2.4,"key":"appearance-light"}},{{"t":2.8,"type":"key","name":",","cmd":true}},{{"t":3.2,"type":"mark","name":"back"}}]"#,
            open(&path)
        ),
        "back",
    );
    assert_eq!(
        text_at(&tree, "field-width"),
        "40x",
        "the entry being corrected is still there"
    );
    assert!(
        shows_text(&tree, "Width must be a number"),
        "with the error that explains it"
    );
    let saved = std::fs::read_to_string(sandbox.config_dir().join("settings.json")).unwrap();
    assert!(saved.contains(r#""appearance": "light""#), "{saved}");
}

#[test]
fn menus_open_with_focus_on_an_item_that_can_take_it() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    let first = project.variants[0].clone();
    project.variants = (0..1000)
        .map(|i| {
            let mut v = first.clone();
            v.name = format!("Jar {i}");
            v
        })
        .collect();
    // Approved and first in the order, so Approve and Move up can't be used either.
    project.approve(0).unwrap();
    let path = sandbox.save("full.peelwell", &project);
    let open_menu = format!(r#"{},{{"t":1.6,"key":"variant-more"}}"#, open(&path));
    let tree = sandbox.run(
        &format!(r#"[{open_menu},{{"t":2.0,"type":"mark","name":"menu"}}]"#),
        "menu",
    );
    assert_eq!(
        focused(&tree).as_deref(),
        Some("variant-down"),
        "Approve and Move up are unavailable, so focus starts on Move down"
    );
    let closed = sandbox.run(
        &format!(
            r#"[{open_menu},{{"t":2.0,"type":"key","name":"Escape"}},{{"t":2.4,"type":"mark","name":"closed"}}]"#
        ),
        "closed",
    );
    assert!(
        element(&closed, "variant-menu").is_none(),
        "Escape closed the menu"
    );
    assert_eq!(focused(&closed).as_deref(), Some("variant-more"));

    // At its lowest density the printer panel's Decrease is disabled.
    let mut low = Project::demo();
    low.approve(0).unwrap();
    let low = sandbox.save("low.peelwell", &low);
    let config = sandbox.config_dir();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.json"),
        r#"{"version":1,"density":1,"printer_model":"M3"}"#,
    )
    .unwrap();
    // A taller window keeps the density link on screen to press.
    let panel = sandbox.run_sized(
        &format!(
            r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.8,"key":"density-link"}},{{"t":2.2,"type":"mark","name":"panel"}}]"#,
            open(&low)
        ),
        "panel",
        "1240x1100",
    );
    assert_eq!(text_at(&panel, "density-value/value"), "1");
    assert_eq!(
        element(&panel, "density-value").unwrap()["label"],
        "Print density"
    );
    assert_eq!(focused(&panel).as_deref(), Some("density-value"));
}

#[test]
fn unreadable_preferences_require_the_explicit_backup_action() {
    let sandbox = Sandbox::new();
    let dir = sandbox.config_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    std::fs::write(&path, b"damaged preferences").unwrap();
    let tree = sandbox.run(r#"[{"t":0.4,"key":"settings-warning-open"},{"t":0.8,"key":"appearance-dark"},{"t":1.3,"type":"mark","name":"paused"}]"#, "paused");
    assert!(shows_text(&tree, "Back up original and save settings"));
    assert_eq!(std::fs::read(&path).unwrap(), b"damaged preferences");
    let tree = sandbox.run(r#"[{"t":0.4,"key":"settings-warning-open"},{"t":0.8,"key":"replace-settings"},{"t":1.3,"type":"mark","name":"saved"}]"#, "saved");
    assert!(!shows_text(&tree, "Back up original and save settings"));
    let backups: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(Result::unwrap)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("settings-unreadable-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        std::fs::read(backups[0].path()).unwrap(),
        b"damaged preferences"
    );
}

#[test]
fn idle_artwork_reopens_as_a_copy_without_changing_the_saved_counts() {
    let sandbox = Sandbox::new();
    let mut project = Project::demo();
    project.approve(0).unwrap();
    let path = sandbox.save("stock.peelwell", &project);
    let original = std::fs::read(&path).unwrap();
    let queued = sandbox.run(&format!(r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"queue-order-all"}},{{"t":2.0,"type":"mark","name":"queued"}}]"#, open(&path)), "queued");
    assert!(element(&queued, "entry-0").is_some());
    let queue_path = sandbox.state_dir().join("queue.json");
    let waiting = std::fs::read(&queue_path).unwrap();
    sandbox.run(&format!(r#"[{},{{"t":1.0,"key":"field-name"}},{{"t":1.1,"type":"key","name":"End"}},{{"t":1.2,"type":"type","text":" Unsaved"}},{{"t":8.0,"type":"mark","name":"idle"}}]"#,open(&path)), "idle");
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.3,"key":"restore"}},{{"t":1.8,"type":"mark","name":"restored"}}]"#,
            open(&path)
        ),
        "restored",
    );
    assert!(shows_text(&tree, " Unsaved"));
    assert_eq!(std::fs::read(path).unwrap(), original);
    assert_eq!(std::fs::read(queue_path).unwrap(), waiting);
}
