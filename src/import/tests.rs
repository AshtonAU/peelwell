use super::*;
use std::io::Write;

#[test]
fn compressed_artwork_preserves_size_order_and_unsupported_xml() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spools.glabels");
    let mut writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    writer
        .write_all(include_bytes!("../../tests/fixtures/import/spools.glabels"))
        .unwrap();
    std::fs::write(&path, writer.finish().unwrap()).unwrap();
    let mut p = read(&path).unwrap();
    assert_eq!((p.master.width_mm, p.master.height_mm), (40., 20.));
    assert_eq!(p.master.layers.len(), 6);
    assert_eq!(p.master.layers[0].x, 2. * DOTS);
    let line = &p.master.layers[2];
    assert_eq!(line.rotation, 0.);
    assert!(matches!(&line.kind, LayerKind::Shape { options, .. }
        if options.endpoints.is_some_and(|[x0,y0,x1,y1]| x1 > x0 && y1 > y0)));
    assert!(matches!(
        p.master.layers[5].kind,
        LayerKind::Code {
            code: CodeKind::Qr,
            ..
        }
    ));
    assert!(
        p.master.imported.as_ref().unwrap()[0]["xml"]
            .as_str()
            .unwrap()
            .contains("Mixed")
    );
    assert_eq!(
        p.master.imported.as_ref().unwrap()[0]["reason_key"],
        "layers.unsupported.reason.text_styles"
    );
    assert_eq!(
        p.approve(0).unwrap_err(),
        crate::diag!("validation.unsupported")
    );
    // Unnamed objects take the Add menu's names, numbered by kind.
    let names: Vec<&str> = p.master.layers.iter().map(|l| l.name.as_str()).collect();
    assert!(
        names.contains(&"Line 1") && names.contains(&"QR 1"),
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .all(|n| n.chars().next().is_some_and(char::is_uppercase)),
        "{names:?}"
    );
    p.save(dir.path().join("copy.peelwell")).unwrap();
    assert_eq!(
        p.master,
        Project::load(dir.path().join("copy.peelwell"))
            .unwrap()
            .master
    );
}

#[test]
fn inch_and_twip_files_import_at_the_same_scale() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("bins.label");
    let new = dir.path().join("bins.dymo");
    std::fs::write(&old,r#"<DieCutLabel Units="twips"><PaperOrientation>Landscape</PaperOrientation><DrawCommands><RoundRectangle Width="1440" Height="2880"/></DrawCommands><ObjectInfo><TextObject><StyledText><Element><String>Bins</String><Attributes><Font Size="9"/></Attributes></Element></StyledText></TextObject><Bounds X="144" Y="144" Width="1440" Height="720"/></ObjectInfo></DieCutLabel>"#).unwrap();
    std::fs::write(&new,r#"<DesktopLabel><DYMOLabel><DYMORect><Size><Width>2</Width><Height>1</Height></Size></DYMORect><DynamicLayoutManager><LabelObjects><TextObject><FormattedText><LineTextSpan><TextSpan><Text>Bins</Text><FontInfo><FontSize>9</FontSize></FontInfo></TextSpan></LineTextSpan></FormattedText><ObjectLayout><DYMOPoint><X>0.1</X><Y>0.1</Y></DYMOPoint><Size><Width>1</Width><Height>0.5</Height></Size></ObjectLayout></TextObject></LabelObjects></DynamicLayoutManager></DYMOLabel></DesktopLabel>"#).unwrap();
    let a = read(&old).unwrap();
    let b = read(&new).unwrap();
    assert!((a.master.width_mm - 50.8).abs() < 0.0001);
    assert_eq!(a.master.layers.len(), 1);
    assert_eq!(b.master.layers.len(), 1);
    assert_eq!(a.render(0).unwrap(), b.render(0).unwrap());
}

#[test]
fn archive_uses_its_embedded_png_and_keeps_unknown_objects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("icons.lbx");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opt = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    z.start_file("label.xml", opt).unwrap();
    z.write_all(br#"<pt:document xmlns:pt="urn:pt" xmlns:s="urn:style" xmlns:i="urn:image"><pt:body><s:sheet><s:paper width="48pt" height="96pt" orientation="landscape"/><pt:objects><i:image><pt:objectStyle x="1pt" y="2pt" width="10pt" height="6pt"/><i:imageStyle fileName="art.png"/></i:image><pt:table/></pt:objects></s:sheet></pt:body></pt:document>"#).unwrap();
    z.start_file("art.png", opt).unwrap();
    z.write_all(&Project::demo().render(0).unwrap().png().unwrap())
        .unwrap();
    z.finish().unwrap();
    let p = read(&path).unwrap();
    assert_eq!(p.master.width_mm, 96. * PT);
    assert!(matches!(
        p.master.layers[0].kind,
        LayerKind::Image {
            source: Some(_),
            ..
        }
    ));
    assert_eq!(p.master.imported.as_ref().unwrap().len(), 1);
}

#[test]
fn multiline_address_keeps_each_line_and_the_stock_margins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("parts.dymo");
    let xml = r#"<DesktopLabel><DYMOLabel><LabelName>Address</LabelName><DYMORect><DYMOPoint><X>0.2</X><Y>0.05</Y></DYMOPoint><Size><Width>3.21</Width><Height>1</Height></Size></DYMORect><LabelObjects><AddressObject><FormattedText><LineTextSpan><TextSpan><Text>Hardware</Text></TextSpan></LineTextSpan><LineTextSpan><TextSpan><Text>Bin 07</Text></TextSpan></LineTextSpan></FormattedText><ObjectLayout><DYMOPoint><X>0.25</X><Y>0.2</Y></DYMOPoint><Size><Width>2</Width><Height>0.7</Height></Size></ObjectLayout></AddressObject></LabelObjects></DYMOLabel></DesktopLabel>"#;
    std::fs::write(&path, xml).unwrap();
    let p = read(&path).unwrap();
    assert_eq!(p.master.width_mm, 3.5 * 25.4);
    let [address] = p.master.layers.as_slice() else {
        panic!("expected one multiline address")
    };
    assert_eq!(address.x, 75.0);
    assert!(matches!(&address.kind, LayerKind::Text { value, .. } if value == "Hardware\nBin 07"));
    assert!(warning(&p).is_none());
}

#[test]
fn embedded_bitmap_and_jpeg_keep_pixels_at_the_threshold() {
    use ::image::{ImageFormat, Rgb, RgbImage};
    let stripes = RgbImage::from_fn(16, 8, |x, _| {
        if x < 8 {
            Rgb([12, 12, 12])
        } else {
            Rgb([244, 244, 244])
        }
    });
    for format in [ImageFormat::Bmp, ImageFormat::Jpeg] {
        let mut encoded = Cursor::new(Vec::new());
        stripes.write_to(&mut encoded, format).unwrap();
        let source = image(encoded.get_ref()).unwrap();
        let logo = source.dots(source.width, source.height).unwrap();
        assert_eq!((logo.width, logo.height), (16, 8));
        assert_eq!(logo.bits.as_ref(), [255, 0].repeat(8));
    }
    let mut bad = Cursor::new(Vec::new());
    RgbImage::new(4097, 1)
        .write_to(&mut bad, ImageFormat::Bmp)
        .unwrap();
    assert!(image(bad.get_ref()).is_err());
}

#[test]
fn glabels_preserves_line_breaks_face_and_weight() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("styled.glabels");
    let xml = r#"<Glabels-document><Template><Label-rectangle id="0" width="40mm" height="20mm"/></Template><Objects id="0"><Object-text x="0" y="0" w="100" h="40" justify="Right" valign="Center"><Span font_family="inter" font_weight="Semi-Bold" font_italic="True">Row one<NL/>Row two</Span></Object-text></Objects></Glabels-document>"#;
    std::fs::write(&path, xml).unwrap();
    let p = read(&path).unwrap();
    assert!(warning(&p).is_none());
    assert!(matches!(&p.master.layers[0].kind,
        LayerKind::Text { value, font, weight: Some(600), italic: true, align, valign, wrap: Wrap::Wrap, .. }
        if value == "Row one\nRow two" && font == "Inter" && align == "right" && valign == "middle"));
}

#[test]
fn dymo_generations_share_family_and_multiline_fit() {
    let legacy = r#"<TextObject><HorizontalAlignment>Center</HorizontalAlignment><VerticalAlignment>Bottom</VerticalAlignment><WordWrap>True</WordWrap><TextFitMode>ShrinkToFit</TextFitMode><StyledText><Element><String>Row one&#10;Row two</String><Attributes><Font Family="JetBrains Mono" Size="9" Bold="True" Italic="True" Underline="True" Strikeout="True"/></Attributes></Element></StyledText></TextObject>"#;
    let connect = r#"<TextObject><HorizontalAlignment>Center</HorizontalAlignment><VerticalAlignment>Bottom</VerticalAlignment><FitMode>AlwaysFit</FitMode><FormattedText><LineTextSpan><TextSpan><Text>Row one&#10;Row two</Text><FontInfo><FontFamily>jetbrains mono</FontFamily><IsBold>True</IsBold><IsItalic>True</IsItalic><IsUnderlined>True</IsUnderlined><IsStrikethrough>True</IsStrikethrough><FontSize>9</FontSize></FontInfo></TextSpan></LineTextSpan></FormattedText></TextObject>"#;
    for (ext, xml, root) in [
        ("label", legacy, "DieCutLabel"),
        ("dymo", connect, "DesktopLabel"),
    ] {
        let doc = match ext {
            "label" => format!("<{root}><DrawCommands><RoundRectangle Width=\"1440\" Height=\"2880\"/></DrawCommands><ObjectInfo>{xml}<Bounds X=\"0\" Y=\"0\" Width=\"1000\" Height=\"800\"/></ObjectInfo></{root}>"),
            _ => format!("<{root}><DYMORect><Width>2</Width><Height>1</Height></DYMORect><LabelObjects>{}</LabelObjects></{root}>", xml.replace("</TextObject>", "<ObjectLayout><X>0</X><Y>0</Y><Width>1</Width><Height>0.8</Height></ObjectLayout></TextObject>")),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("type.{ext}"));
        std::fs::write(&path, doc).unwrap();
        let p = read(&path).unwrap();
        assert!(matches!(&p.master.layers[0].kind,
            LayerKind::Text { value, font, weight: Some(700), italic: true, underline: true, strikethrough: true, align, valign, wrap: Wrap::Fit, .. }
            if value == "Row one\nRow two" && font == "JetBrains Mono" && align == "center" && valign == "bottom"));
    }
}

#[test]
fn archived_unknown_family_uses_normal_missing_font_flow() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("type.lbx");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file("label.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(br#"<document><body><sheet><paper width="120pt" height="60pt"/><objects><text><objectStyle x="0" y="0" width="100" height="40"/><textControl autoLF="true" shrink="false"/><textAlign horizontalAlignment="CENTER" verticalAlignment="BOTTOM"/><stringItem><logFont name="Absent Label Fixture" weight="550" italic="true"/><fontExt size="9pt"/></stringItem><data>One&#10;Two</data></text></objects></sheet></body></document>"#).unwrap();
    zip.finish().unwrap();
    let mut p = read(&path).unwrap();
    assert!(warning(&p).is_none());
    assert!(
        matches!(&p.master.layers[0].kind, LayerKind::Text { value, font, weight: Some(550), italic: true, align, valign, wrap: Wrap::Wrap, .. }
        if value == "One\nTwo" && font == "Absent Label Fixture" && align == "center" && valign == "bottom")
    );
    assert_eq!(p.master.missing_fonts(), ["Absent Label Fixture"]);
    assert!(p.approve(0).unwrap_err().contains("Absent Label Fixture"));
}

#[test]
fn archived_polygons_and_lines_keep_their_editable_geometry() {
    let object = |name, shape, points| {
        format!(
            r#"<poly><objectStyle x="0" y="0" width="20" height="20"><expanded objectName="{name}"/><pen widthX="1"/><brush style="SOLID"/></objectStyle><polyStyle shape="{shape}"><polyOrgPos x="0" y="0" width="20" height="20"/><polyLinePoints points="{points}"/></polyStyle></poly>"#
        )
    };
    let xml = format!(
        r#"<document><body><sheet><paper width="90" height="50"/><objects>{}{}{}</objects></sheet></body></document>"#,
        object("Square", "POLYGON", "2,2 18,2 18,18 2,18 2,2"),
        object("Slant", "LINE", "15,2 3,10"),
        object("Uneven", "POLYGON", "2,3 18,2 18,18 2,18")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("paths.lbx");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zip.start_file("label.xml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap();
    let project = read(&path).unwrap();
    let [polygon, line] = &project.master.layers[..] else {
        panic!("expected two editable shapes")
    };
    assert_eq!(polygon.name, "Square");
    assert!(
        matches!(&polygon.kind, LayerKind::Shape {shape, filled: true, options, ..} if shape == "polygon" && options.sides == Some(4))
    );
    assert!((polygon.rotation + 45.).abs() < 0.001);
    let LayerKind::Shape { options, .. } = &line.kind else {
        panic!("expected line")
    };
    let [x1, y1, x2, y2] = options.endpoints.unwrap();
    for (actual, expected) in [
        (line.x + line.width * x1, 15.),
        (line.y + line.height * y1, 2.),
        (line.x + line.width * x2, 3.),
        (line.y + line.height * y2, 10.),
    ] {
        assert!((actual - expected * PT * DOTS).abs() < 0.001);
    }
    let skipped = project.master.imported.unwrap();
    assert_eq!(skipped.len(), 1);
    assert!(skipped[0]["xml"].as_str().unwrap().contains("Uneven"));
}

#[test]
fn rounded_corners_and_vertical_lines_keep_their_shape_options() {
    let object = |shape| {
        format!(
            r#"<ObjectInfo><ShapeObject><ShapeType>{shape}</ShapeType><CornerRadius>2mm</CornerRadius><LineWidth>20</LineWidth></ShapeObject><Bounds X="10" Y="20" Width="140" Height="100"/></ObjectInfo>"#
        )
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("marks.label");
    let xml = format!(
        r#"<DieCutLabel><DrawCommands><RoundRectangle Width="1440" Height="720"/></DrawCommands>{}{}</DieCutLabel>"#,
        object("RoundedRectangle"),
        object("VerticalLine")
    );
    std::fs::write(&path, xml).unwrap();
    let project = read(&path).unwrap();
    let [rounded, vertical] = &project.master.layers[..] else {
        panic!("expected two editable shapes")
    };
    assert!(
        matches!(&rounded.kind, LayerKind::Shape {shape,options,..} if shape == "rounded_rect" && options.radius == Some(2.*DOTS))
    );
    assert!(
        matches!(&vertical.kind, LayerKind::Shape {options,..} if options.endpoints == Some([0.5,0.,0.5,1.]))
    );
    assert_eq!(vertical.rotation, 0.);
    assert!(!vertical.locked && !vertical.hidden && vertical.group.is_none());
}

#[test]
fn paragraph_runs_keep_underline_overrides_and_strikethrough() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("styles.glabels");
    std::fs::write(&path, r#"<Glabels-document><Template><Label-rectangle id="0" width="40mm" height="20mm"/></Template><Objects id="0"><Object-text x="0" y="0" w="100" h="40" font_underline="True" font_strikethrough="True"><Span>箱</Span><NL/><Span font_underline="False" font_italic="True" font_size="10">bin</Span></Object-text></Objects></Glabels-document>"#).unwrap();
    let project = read(&path).unwrap();
    let LayerKind::Text {
        value,
        underline,
        strikethrough,
        spans,
        ..
    } = &project.master.layers[0].kind
    else {
        panic!()
    };
    assert_eq!(value, "箱\nbin");
    assert!(*underline && *strikethrough);
    assert_eq!(
        spans,
        &[crate::TextSpan {
            start: 2,
            end: 5,
            underline: Some(false),
            italic: Some(true),
            font_size: Some(10. * PT * DOTS),
            ..Default::default()
        }]
    );
}

#[test]
fn archive_styled_lengths_cover_whole_characters() {
    let dir = tempfile::tempdir().unwrap();
    for (name, length, valid) in [("ok", 2, true), ("split", 1, false)] {
        let path = dir.path().join(format!("{name}.lbx"));
        let xml = format!(
            r#"<document><body><sheet><paper width="120" height="60"/><objects><text><objectStyle x="0" y="0" width="100" height="40"/><stringItem charLen="{length}"><logFont strikeOut="true"/></stringItem><stringItem charLen="1"><logFont strikeOut="true" underline="true"/></stringItem><data>🧵A</data></text></objects></sheet></body></document>"#
        );
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("label.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.finish().unwrap();
        let project = read(&path).unwrap();
        if valid {
            let LayerKind::Text {
                strikethrough,
                spans,
                ..
            } = &project.master.layers[0].kind
            else {
                panic!()
            };
            assert!(strikethrough);
            assert_eq!(
                spans,
                &[crate::TextSpan {
                    start: 1,
                    end: 2,
                    underline: Some(true),
                    ..Default::default()
                }]
            );
        } else {
            assert!(project.master.layers.is_empty());
            assert!(warning(&project).is_some());
        }
    }
}

#[test]
fn imported_symbologies_preserve_their_kind_and_data() {
    for kind in CodeKind::ALL {
        let layer = code(kind.title(), kind.sample()).unwrap();
        assert_eq!(layer, LayerKind::code(kind.sample(), kind));
    }
    assert!(code("EAN-13+5", "123").is_err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("retail.glabels");
    let xml = include_str!("../../tests/fixtures/import/spools.glabels").replace(
        r#"style="CODE128" data="A1""#,
        r#"style="EAN-13" data="590123412345""#,
    );
    std::fs::write(&path, xml).unwrap();
    assert_eq!(
        read(&path).unwrap().master.layers[4].kind,
        LayerKind::code("590123412345", CodeKind::Ean13)
    );
}

#[test]
fn incomplete_xml_documents_are_refused_without_partial_artwork() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("incomplete.glabels");
    let complete = include_str!("../../tests/fixtures/import/spools.glabels").trim_end();
    for end in (0..complete.len()).step_by(7) {
        std::fs::write(&file, &complete.as_bytes()[..end]).unwrap();
        assert!(
            read(&file).is_err(),
            "accepted a truncated label at byte {end}"
        );
    }
}

#[test]
fn old_unconverted_records_retain_their_original_shape_and_proof() {
    let mut p = Project::demo();
    let record = json!({"type":"Unknown", "reason":"Unsupported artwork.", "xml":"<Unknown/>"});
    p.master.imported = Some(vec![record.clone()]);
    let expected = p.render(0).unwrap();
    let restored: Project = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
    assert_eq!(restored.render(0).unwrap(), expected);
    let stored = &restored.master.imported.as_ref().unwrap()[0];
    assert_eq!(stored, &record);
    assert_eq!(
        crate::i18n::names::import_reason(stored),
        "Unsupported artwork."
    );
}
