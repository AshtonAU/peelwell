use super::*;

fn nested_elements(tag: &str, count: usize, content: &str) -> String {
    format!(
        "{}{content}{}",
        format!("<{tag}>").repeat(count),
        format!("</{tag}>").repeat(count)
    )
}

#[test]
fn xml_depth_counts_elements_only_and_checks_empty_elements() {
    let data = r#"<leaf attr='> / >'><!-- <x> --><?note <x>?><![CDATA[<x>]]></leaf>"#;
    assert!(check_depth(&nested_elements("g", 255, data)).is_ok());
    assert!(
        check_depth(&nested_elements("g", 256, "<leaf/>"))
            .unwrap_err()
            .contains("256")
    );
    assert!(
        check_depth(&nested_elements("g", 20_000, ""))
            .unwrap_err()
            .contains("256")
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested.dymo");
    std::fs::write(&path, nested_elements("g", 20_000, "")).unwrap();
    assert!(read(&path).unwrap_err().contains("256"));
}

fn import_text_object(text: &str, name: &str) -> Project {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("parts.dymo");
    let xml = format!(
        "<DesktopLabel><DYMORect><Width>2</Width><Height>1</Height></DYMORect><LabelObjects><TextObject><Name>{name}</Name>{text}<ObjectLayout><X>0</X><Y>0</Y><Width>1</Width><Height>1</Height></ObjectLayout></TextObject></LabelObjects></DesktopLabel>"
    );
    std::fs::write(&path, xml).unwrap();
    read(&path).unwrap()
}

#[test]
fn nested_lines_and_text_spans_each_contribute_text_once() {
    let a = nested_elements("TextSpan", 90, "<Text>first</Text>");
    let b = "<LineTextSpan><TextSpan><Text>second</Text></TextSpan></LineTextSpan>";
    let p = import_text_object(
        &format!("{}{b}", nested_elements("LineTextSpan", 90, &a)),
        "Parts",
    );
    assert!(
        matches!(&p.master.layers[..], [l] if matches!(&l.kind, LayerKind::Text {value, ..} if value == "first\nsecond"))
    );
    assert!(warning(&p).is_none());
}

#[test]
fn text_limit_counts_bytes_across_spans_and_lines_before_combining() {
    let value = "🧵".repeat(crate::layer_limits::MAX_TEXT_CHARS / 2);
    let run = format!("<TextSpan><Text>{value}</Text></TextSpan>");
    let line = nested_elements("LineTextSpan", 1, &run);
    for body in [
        format!("{run}{run}<TextSpan><Text>X</Text></TextSpan>"),
        format!("{line}{line}"),
    ] {
        let p = import_text_object(&body, "parts");
        assert!(p.master.layers.is_empty());
        assert_eq!(
            p.master.imported.unwrap()[0]["reason_key"],
            "layers.unsupported.reason.text_length"
        );
    }
}

#[test]
fn imported_names_are_bounded_and_legacy_names_still_render() {
    let text = "<TextSpan><Text>Parts</Text></TextSpan>";
    let long_name = format!("Spool&#10;{}", "🧵".repeat(100));
    let p = import_text_object(text, &long_name);
    let layer = &p.master.layers[0];
    assert_eq!(layer.name, format!("Spool{}", "🧵".repeat(75)));
    for invalid in ["long".repeat(21), "line\nbreak".into()] {
        let mut l = layer.clone();
        l.name = invalid;
        assert!(l.validate().is_err());
    }

    let expected = p.render(0).unwrap();
    let mut legacy = serde_json::to_value(&p).unwrap();
    legacy["master"]["layers"][0]["name"] = serde_json::json!("🧵".repeat(100));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("legacy.peelwell");
    std::fs::write(&file, legacy.to_string()).unwrap();
    let loaded = Project::load(file).unwrap();
    assert_eq!(loaded.master.layers[0].name.chars().count(), 80);
    assert_eq!(loaded.render(0).unwrap(), expected);
}

#[test]
fn multiline_styled_runs_use_character_indices_across_lines() {
    let project = import_text_object(
        "<Verticalized>True</Verticalized><LineTextSpan><TextSpan><Text>茶🧵</Text></TextSpan></LineTextSpan><LineTextSpan><TextSpan><Text>É</Text><IsBold>True</IsBold><IsUnderlined>True</IsUnderlined></TextSpan><TextSpan><Text>.</Text></TextSpan></LineTextSpan>",
        "Type",
    );
    let LayerKind::Text {
        value,
        stacked,
        spans,
        ..
    } = &project.master.layers[0].kind
    else {
        panic!()
    };
    assert_eq!(value, "茶🧵\nÉ.");
    assert!(stacked);
    assert_eq!(
        spans,
        &[crate::TextSpan {
            start: 3,
            end: 4,
            weight: Some(700),
            underline: Some(true),
            ..Default::default()
        }]
    );
    assert!(warning(&project).is_none());
}
