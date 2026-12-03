use super::*;

#[test]
fn repeated_sources_decode_once_including_failures() {
    let mut images = Images::default();
    let logo = Logo {
        width: 1,
        height: 1,
        bits: vec![0x80].into(),
    };
    let source = ImageSource::from_logo(&logo).unwrap();
    let bytes = source.png.len() + 1;
    let first = images.resolve("art", || Ok(source)).unwrap();
    let second = images.resolve("art", || panic!("decoded twice")).unwrap();
    assert_eq!(first, second);
    assert_eq!(images.object_bytes, 2 * bytes);
    assert!(images.resolve("bad", || Err("invalid".into())).is_err());
    assert_eq!(
        images
            .resolve("bad", || panic!("retried invalid source"))
            .unwrap_err()
            .render(true),
        "invalid"
    );
}

#[test]
fn rejected_geometry_still_consumes_the_shared_image_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.glabels");
    let png = crate::Mask::blank(1024, 1024).png().unwrap();
    let grey_bytes = image(&png).unwrap().png.len();
    let source = STANDARD.encode(png);
    let entry = r#"<Object-image src="one" x="0" y="0" w="-1" h="1"/>"#;
    let at_limit = LIMIT / (1024 * 1024 / 8 + grey_bytes);
    let xml = |n| {
        format!(
            r#"<Glabels-document><Label-rectangle id="0" width="40mm" height="20mm"/><File name="one">{source}</File><Objects id="0">{}</Objects></Glabels-document>"#,
            entry.repeat(n)
        )
    };
    std::fs::write(&path, xml(at_limit)).unwrap();
    let project = read(&path).unwrap();
    assert!(project.master.layers.is_empty());
    assert_eq!(project.master.imported.unwrap().len(), at_limit);
    std::fs::write(&path, xml(at_limit + 1)).unwrap();
    assert!(read(&path).unwrap_err().contains("Embedded images exceed"));
}
