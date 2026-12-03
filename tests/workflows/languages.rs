//! The interface in another language: the key screens render translated text, with no message
//! falling back to a key name, and the choice is saved.

use super::*;

/// Every text the tree shows.
fn texts(tree: &str) -> Vec<String> {
    let tree: Value = serde_json::from_str(tree).unwrap();
    tree["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["text"].as_str().map(str::to_string))
        .filter(|t| !t.is_empty())
        .collect()
}

/// A text that reads like a catalogue key (`press.review.title`) rather than a message.
fn looks_like_a_key(text: &str) -> bool {
    let mut parts = text.split('.');
    let segment = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    text.contains('.') && parts.all(segment) && !text.ends_with(".peelwell")
}

fn in_language(language: &str) -> (Sandbox, PathBuf) {
    let sandbox = Sandbox::new();
    let config = sandbox.config_dir();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.json"),
        format!(r#"{{"version":1,"language":"{language}"}}"#),
    )
    .unwrap();
    let path = sandbox.save("jam.peelwell", &Project::demo());
    (sandbox, path)
}

/// The library, the Design workspace, Press and Settings, each checked for `expected` texts
/// (by element path) and for no untranslated key names.
fn check_screens(language: &str, expected: &[(&str, &str, &str)]) {
    let (sandbox, path) = in_language(language);
    let screens = [
        (
            "library",
            r#"[{"t":1.2,"type":"mark","name":"library"}]"#.to_string(),
        ),
        (
            "design",
            format!(
                r#"[{},{{"t":1.4,"type":"mark","name":"design"}}]"#,
                open(&path)
            ),
        ),
        (
            "press",
            format!(
                r#"[{},{{"t":1.4,"key":"press"}},{{"t":1.9,"type":"mark","name":"press"}}]"#,
                open(&path)
            ),
        ),
        (
            "settings",
            r#"[{"t":0.4,"key":"open-settings"},{"t":0.9,"type":"mark","name":"settings"}]"#
                .to_string(),
        ),
    ];
    for (screen, events) in screens {
        let tree = sandbox.run_sized(&events, screen, "1100x720");
        if screen == "design" {
            let bounds = |key: &str| {
                let node = element(&tree, key).unwrap();
                let left = node["rect"][0].as_f64().unwrap();
                (left, left + node["rect"][2].as_f64().unwrap())
            };
            let (left, right) = bounds("toolbar-lane");
            let (start, end) = bounds("stage-tools");
            assert!(
                start >= left && end <= right,
                "{language} canvas toolbar must fit between the side panels"
            );
        }
        let keys: Vec<String> = texts(&tree)
            .into_iter()
            .filter(|t| looks_like_a_key(t))
            .collect();
        assert!(
            keys.is_empty(),
            "{language} {screen} shows key names: {keys:?}"
        );
        for (at, path, words) in expected {
            if *at == screen {
                assert_eq!(text_at(&tree, path), *words, "{language} {screen} {path}");
            }
        }
    }
}

#[test]
fn the_key_screens_speak_german() {
    check_screens(
        "de",
        &[
            ("settings", "settings-nav/heading", "Einstellungen"),
            ("settings", "settings-appearance/name", "Darstellung"),
        ],
    );
}

#[test]
fn the_key_screens_speak_japanese() {
    check_screens(
        "ja",
        &[
            ("settings", "settings-nav/heading", "設定"),
            ("settings", "settings-appearance/name", "外観"),
        ],
    );
}

#[test]
fn choosing_a_language_applies_at_once_and_is_saved() {
    let sandbox = Sandbox::new();
    let tree = sandbox.run(
        r#"[{"t":0.4,"key":"open-settings"},{"t":0.8,"key":"language-fr"},{"t":1.4,"type":"mark","name":"french"}]"#,
        "french",
    );
    assert_ne!(
        text_at(&tree, "settings-nav/heading"),
        "Settings",
        "applied without a restart"
    );
    assert_eq!(text_at(&tree, "language-fr/name"), "Français");
    let saved = std::fs::read_to_string(sandbox.config_dir().join("settings.json")).unwrap();
    assert!(saved.contains(r#""language": "fr""#), "{saved}");

    let back = sandbox.run(
        r#"[{"t":0.4,"key":"open-settings"},{"t":0.8,"key":"language-system"},{"t":1.4,"type":"mark","name":"system"}]"#,
        "system",
    );
    assert_eq!(
        text_at(&back, "settings-nav/heading"),
        "Settings",
        "System follows LANGUAGE=en"
    );
    let saved = std::fs::read_to_string(sandbox.config_dir().join("settings.json")).unwrap();
    assert!(!saved.contains("language"), "{saved}");
}

#[test]
fn german_press_translates_connection_warnings_and_the_roll_refusal() {
    let (sandbox, path) = in_language("de");
    let mut design = Project::load(&path).unwrap();
    design.approve(0).unwrap();
    design.save(&path).unwrap();
    let events = format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.5,"key":"printer-chip"}},{{"t":1.8,"key":"scan"}},{{"t":2.1,"key":"verify"}},{{"t":2.4,"type":"key","name":"Escape"}},{{"t":2.8,"type":"mark","name":"verified"}}]"#,
        open(&path)
    );
    let pairing = sandbox.run_mode(&events, "verified", "1100x720", "pairing-changed");
    assert!(shows_text(
        &pairing,
        "Der Drucker wurde während der Verbindung gekoppelt."
    ));
    assert!(!shows_text(&pairing, "Bluetooth pairing warning"));
    let wrong_roll = sandbox.run_mode(&events, "verified", "1100x720", "wrong-roll");
    let body = text_at(&wrong_roll, "roll-size/text/body");
    assert!(
        body.contains("40 × 20 mm") && body.contains("Rolle"),
        "{body}"
    );
}

#[test]
fn the_german_roll_picker_translates_both_sizes_and_special_formats() {
    let (sandbox, path) = in_language("de");
    let events = format!(
        r#"[{},{{"t":1.2,"key":"master-scope"}},{{"t":1.6,"key":"label-sizes"}},{{"t":2.5,"type":"mark","name":"sizes"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "sizes");
    assert!(shows_text(&tree, "Gestanzt · Serie M"));
    assert!(shows_text(&tree, "Selbstlaminierend · 25.25 mm Lasche"));
    assert!(!shows_text(&tree, "Die-cut"));
    assert!(!shows_text(&tree, " mm tail"));
}

#[test]
fn german_layers_explain_why_an_imported_object_is_missing() {
    let (sandbox, _) = in_language("de");
    let source = sandbox.path("spools.glabels");
    std::fs::write(&source, include_bytes!("../fixtures/import/spools.glabels")).unwrap();
    let events = serde_json::json!([
        {"t":0.4,"key":"import-design"},
        {"t":0.7,"type":"file-dialog","path":source},
        {"t":1.5,"key":"show-layers"},
        {"t":1.9,"type":"mark","name":"layers"}
    ]);
    let tree = sandbox.run_sized(&events.to_string(), "layers", "1100x720");
    let row = element(&tree, "unsupported-0").unwrap();
    let help = row["help"].as_str().unwrap();
    assert!(help.contains("Mehrere Schriftfamilien"), "{help}");
    assert!(!help.contains("Mixed font families"));
}

#[test]
fn german_export_warns_when_a_label_exceeds_the_sheet_margins() {
    let (sandbox, _) = in_language("de");
    let mut project = Project::demo();
    project.master.width_mm = 200.0;
    let path = sandbox.save("wide.peelwell", &project);
    let output = sandbox.path("sheet.pdf");
    let tree = sandbox.run(
        &format!(
            r#"[{},{{"t":1.4,"key":"mast-more"}},{{"t":1.6,"key":"export-pages"}},{{"t":1.9,"key":"a4"}},{{"t":2.2,"key":"wide"}},{{"t":2.5,"key":"confirm"}},{{"t":2.8,"type":"file-dialog","path":{:?}}},{{"t":4.0,"type":"mark","name":"end"}}]"#,
            open(&path), output.to_str().unwrap()
        ),
        "end",
    );
    assert!(text_at(&tree, "notice").contains("passt nicht in den Druckbereich"));
    assert!(!output.exists());
}

#[test]
fn german_series_dialog_explains_a_collision_with_existing_labels() {
    let (sandbox, _) = in_language("de");
    let mut project = Project::demo();
    project.master.dynamic_fields = true;
    project.variants[0].counter.prefix = "LOT-".into();
    let layer = project.master.layers.len();
    project.master.layers.push(peelwell::Layer::placed(
        "Los".into(),
        [8., 8., 245., 44.],
        peelwell::LayerKind::text("{serial}", 20., true, "left"),
    ));
    let approval = project.approve(0).unwrap();
    project.record_sent(approval, 1).unwrap();
    project.record_confirmed(approval, 1).unwrap();
    let path = sandbox.save("numbers.peelwell", &project);
    let tree = sandbox.run_sized(&format!(
        r#"[{},{{"t":1.0,"key":"show-layers"}},{{"t":1.2,"key":"layer-{layer}"}},{{"t":1.5,"key":"field-menu"}},{{"t":1.8,"key":"serial-tab"}},{{"t":2.1,"key":"counter-new-series"}},{{"t":2.6,"key":"confirm-series"}},{{"t":3.2,"type":"mark","name":"end"}}]"#,
        open(&path)
    ), "end", "1440x900");
    assert!(
        text_at(&tree, "series-error").contains("Frühere Etiketten könnten denselben Inhalt haben")
    );
}

#[test]
fn german_csv_preview_explains_missing_mappings_and_invalid_rows() {
    let (sandbox, design) = in_language("de");
    let csv = sandbox.path("order.csv");
    std::fs::write(
        &csv,
        "Produkt,quantity,ribbon\nTee,0,Black\nHonig,1,Purple\n",
    )
    .unwrap();
    let steps = format!(
        r#"[{},{{"t":1.2,"key":"import-csv"}},{{"t":1.5,"type":"file-dialog","path":{:?}}},{{"t":2.5,"type":"mark","name":"unmapped"}},{{"t":2.7,"key":"map-0"}},{{"t":3,"key":"map-option-name"}},{{"t":4,"type":"mark","name":"invalid"}}]"#,
        open(&design),
        csv.to_str().unwrap()
    );
    let unmapped = sandbox.run_sized(&steps, "unmapped", "1440x900");
    assert!(shows_text(&unmapped, "Ordne eine Spalte dem Namen zu."));
    let invalid = sandbox.run_sized(&steps, "invalid", "1440x900");
    assert_eq!(
        text_at(&invalid, "issue-0"),
        "Bestellzeile 2: Die Menge muss zwischen 1 und 1.000.000 liegen."
    );
    assert_eq!(
        text_at(&invalid, "issue-1"),
        r#"Bestellzeile 3: Unbekanntes Farbband "Purple". Verwende einen dieser Werte in der Datei: Black, Green, Gold, Blue, Red, White, Black+Red."#
    );
    assert_eq!(
        element(&invalid, "commit-import").unwrap()["focusable"],
        false
    );
}

#[test]
fn german_reprint_refuses_a_serial_that_was_never_reserved() {
    let (sandbox, _) = in_language("de");
    let mut project = Project::demo();
    project.master.dynamic_fields = true;
    project.master.layers.push(peelwell::Layer::placed(
        "Los".into(),
        [8., 8., 245., 44.],
        peelwell::LayerKind::text("LOT-{serial}", 20., true, "left"),
    ));
    let approval = project.approve(0).unwrap();
    project.record_sent(approval, 1).unwrap();
    project.record_confirmed(approval, 1).unwrap();
    let path = sandbox.save("reprint.peelwell", &project);
    let events = format!(
        r#"[{},{{"t":1.2,"key":"press"}},{{"t":1.6,"key":"field-reprint-number"}},{{"t":1.8,"type":"type","text":"999"}},{{"t":2.1,"key":"numbered-reprint"}},{{"t":2.7,"type":"mark","name":"end"}}]"#,
        open(&path)
    );
    for size in ["1440x900", "1100x720"] {
        let tree = sandbox.run_sized(&events, "end", size);
        assert_eq!(
            text_at(&tree, "notice"),
            "Diese Seriennummer wurde für diesen Abzug nie reserviert."
        );
    }
    assert_eq!(Project::load(&path).unwrap().approvals, project.approvals);
}

#[test]
fn a_missing_variant_name_has_a_german_diagnostic() {
    let (sandbox, path) = in_language("de");
    let events = format!(
        r#"[{},
        {{"t":1.0,"key":"field-name"}},{{"t":1.1,"type":"key","name":"a","cmd":true}},
        {{"t":1.2,"type":"key","name":"Backspace"}},{{"t":1.4,"type":"mark","name":"empty"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "empty");
    assert!(
        shows_text(&tree, "Der Variantenname fehlt."),
        "{}",
        texts(&tree).join(" / ")
    );
    assert!(!shows_text(&tree, "Variant name is empty."));
}

#[test]
fn an_invalid_variant_name_explains_the_field_rule_in_german() {
    let (sandbox, path) = in_language("de");
    let mut project = Project::load(&path).unwrap();
    project.variants[0].name = "x".repeat(160);
    project.save(&path).unwrap();
    let events = format!(
        r#"[{},
        {{"t":1.0,"key":"field-name"}},{{"t":1.1,"type":"key","name":"End"}},
        {{"t":1.2,"type":"type","text":"x"}},{{"t":1.4,"type":"mark","name":"long"}}]"#,
        open(&path)
    );
    let tree = sandbox.run(&events, "long");
    assert!(shows_text(
        &tree,
        "Variantenname muss in eine Zeile mit höchstens 160 Zeichen passen."
    ));
    assert!(!shows_text(&tree, "Fehlerdetails: Fehlerdetails:"));
}

#[test]
fn german_stock_explains_an_unsupported_inventory_version() {
    let (sandbox, _) = in_language("de");
    let mut inventory = serde_json::to_value(peelwell::stock::Stock::default()).unwrap();
    inventory["version"] = 73.into();
    let state = sandbox.state_dir();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("stock.json"),
        serde_json::to_vec(&inventory).unwrap(),
    )
    .unwrap();
    let tree = sandbox.run(
        r#"[{"t":0.4,"key":"nav-stock"},{"t":1.2,"type":"mark","name":"stock"}]"#,
        "stock",
    );
    assert_eq!(
        text_at(&tree, "stock-error"),
        "Die Bestandsdateiversion 73 wird nicht unterstützt."
    );
}

#[test]
fn german_stock_shows_localised_ribbon_colours() {
    let (sandbox, _) = in_language("de");
    let mut inventory = peelwell::stock::Stock::default();
    let id = inventory.add_ribbon("M3", "Green").unwrap();
    let state = sandbox.state_dir();
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("stock.json"),
        serde_json::to_vec(&inventory).unwrap(),
    )
    .unwrap();
    let tree = sandbox.run(
        r#"[{"t":0.4,"key":"nav-stock"},{"t":1.2,"type":"mark","name":"stock"}]"#,
        "stock",
    );
    assert_eq!(
        text_at(&tree, &format!("ribbon-{id}/identity/label")),
        "Grün · M3"
    );
}

#[test]
fn the_gallery_finds_the_translated_name_on_the_tile() {
    let (sandbox, _) = in_language("de");
    let tree = sandbox.run(r#"[{"t":0.4,"key":"create"},{"t":0.8,"key":"gallery-search"},{"t":1.2,"type":"type","text":"Gewürz"},{"t":2.0,"type":"mark","name":"end"}]"#, "end");
    assert!(element(&tree, "template-spice").is_some());
    assert!(element(&tree, "template-jam").is_none());
}

#[test]
fn about_shows_the_licence_and_trademark_notice_in_the_chosen_language() {
    let steps = r#"[{"t":0.4,"key":"open-settings"},{"t":0.8,"key":"settings-about"},{"t":1.2,"type":"mark","name":"about"}]"#;
    let english = Sandbox::new().run(steps, "about");
    assert!(shows_text(
        &english,
        "GNU General Public License, version 3 or later"
    ));
    assert!(shows_text(
        &english,
        "Peelwell is independent and not affiliated with or endorsed by NIIMBOT."
    ));
    let (sandbox, _) = in_language("de");
    let german = sandbox.run(steps, "about");
    assert!(shows_text(&german, "GNU General Public License, Version 3"));
    assert!(shows_text(
        &german,
        "NIIMBOT ist eine Marke ihres Inhabers."
    ));
}
