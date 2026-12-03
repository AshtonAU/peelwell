//! Every symbology must scan: these tests render codes to printer dots and read them back with
//! an independent decoder.
use super::*;
use crate::units::mm_to_dots;
use rxing::{BarcodeFormat, DecodeHints};

/// Decodes a mask as a scanner would see it: ink black on white paper with a margin around.
fn scan(mask: &Mask, format: BarcodeFormat) -> Result<String, String> {
    const MARGIN: u32 = 24;
    let (w, h) = (mask.width + 2 * MARGIN, mask.height + 2 * MARGIN);
    let mut luma = vec![255u8; (w * h) as usize];
    for y in 0..mask.height {
        for x in 0..mask.width {
            if mask.ink(x, y) {
                luma[((y + MARGIN) * w + x + MARGIN) as usize] = 0;
            }
        }
    }
    let mut hints = DecodeHints {
        TryHarder: Some(true),
        AssumeGs1: Some(true),
        ..DecodeHints::default()
    };
    rxing::helpers::detect_in_luma_with_hints(luma, w, h, Some(format), &mut hints)
        .map(|r| {
            if let Some(rxing::RXingResultMetadataValue::SymbologyIdentifier(id)) = r
                .getRXingResultMetadata()
                .get(&rxing::RXingResultMetadataType::SYMBOLOGY_IDENTIFIER)
                && id == "]d2"
            {
                return format!("{id}{}", r.getText());
            }
            r.getText().to_string()
        })
        .map_err(|e| format!("{format:?} didn't decode: {e}"))
}

/// Values for each symbology and what a scanner reads back from them.
fn cases() -> Vec<(CodeKind, &'static str, bool, &'static str)> {
    vec![
        (
            CodeKind::Qr,
            "https://example.com/jar?id=42",
            false,
            "https://example.com/jar?id=42",
        ),
        (
            CodeKind::DataMatrix,
            "LOT 2026-11 · 500 mg",
            false,
            "LOT 2026-11 · 500 mg",
        ),
        (
            CodeKind::Pdf417,
            "Batch 12, expires 2027-05-01",
            false,
            "Batch 12, expires 2027-05-01",
        ),
        (CodeKind::Aztec, "Façade 山", false, "Façade 山"),
        (
            CodeKind::Gs1_128,
            "(01)09501101530003(10)ABC(17)261231",
            false,
            "]C1010950110153000310ABC\x1d17261231",
        ),
        (
            CodeKind::Gs1DataMatrix,
            "(01)09501101530003(10)ABC(17)261231",
            false,
            "]d2010950110153000310ABC\x1d17261231",
        ),
        (CodeKind::Code128, "LABEL-0042", false, "LABEL-0042"),
        (CodeKind::Ean13, "590123412345", false, "5901234123457"),
        (CodeKind::Ean13, "9780306406157", false, "9780306406157"),
        (CodeKind::Ean8, "9638507", false, "96385074"),
        (CodeKind::UpcA, "03600029145", false, "036000291452"),
        (CodeKind::UpcE, "0425261", false, "04252614"),
        (CodeKind::UpcE, "1234565", false, "12345656"),
        (CodeKind::Code39, "LABEL-01", false, "LABEL-01"),
        // Code 39's mod-43 check character for "CODE39" is W; scanners return it with the data.
        (CodeKind::Code39, "CODE39", true, "CODE39W"),
        (CodeKind::Code93, "LABEL-01 $/+%.", false, "LABEL-01 $/+%."),
        (CodeKind::Itf14, "1001234500001", false, "10012345000017"),
        (CodeKind::Itf, "12345678", false, "12345678"),
        (CodeKind::Itf, "1234567", true, "12345670"),
        (CodeKind::Codabar, "A40156B", false, "40156"),
        (CodeKind::Codabar, "31117013206375", false, "31117013206375"),
    ]
}

/// The layer box for a symbology on a label, in millimetres.
fn box_mm(kind: CodeKind) -> (f32, f32) {
    match kind {
        CodeKind::Qr | CodeKind::DataMatrix | CodeKind::Aztec => (22.0, 22.0),
        CodeKind::Gs1DataMatrix => (48., 24.),
        CodeKind::Gs1_128 => (60., 16.),
        CodeKind::Pdf417 => (46.0, 16.0),
        CodeKind::Itf14 | CodeKind::Codabar | CodeKind::Code39 | CodeKind::Code93 => (60.0, 16.0),
        _ => (40.0, 16.0),
    }
}

#[test]
fn every_symbology_scans_at_203_and_300_dpi() {
    for dpi in [203u16, 300] {
        for (kind, value, check, expected) in cases() {
            for readable in [false, true] {
                if readable && !kind.supports_caption() {
                    continue;
                }
                let (w, h) = box_mm(kind);
                let mut project = crate::Project::demo();
                project.master.dpi = dpi;
                project.master.width_mm = w;
                project.master.height_mm = h;
                project.master.set_built_in_layout(false).unwrap();
                project.master.layers.push(crate::Layer {
                    hidden: false,
                    locked: false,
                    group: None,
                    name: kind.title().into(),
                    x: 0.,
                    y: 0.,
                    width: mm_to_dots(w, dpi) as f32,
                    height: mm_to_dots(h, dpi) as f32,
                    rotation: 0.,
                    kind: LayerKind::Code {
                        value: value.into(),
                        code: kind,
                        readable,
                        check,
                        ecc: QrEcc::Medium,
                        qr: None,
                    },
                });
                let mask = project
                    .render(0)
                    .unwrap_or_else(|e| panic!("{kind:?} {value} at {dpi} dpi: {e}"));
                let read = scan(&mask, scan_format(kind))
                    .unwrap_or_else(|e| panic!("{kind:?} {value} at {dpi} dpi: {e}"));
                assert_eq!(read, expected, "{kind:?} at {dpi} dpi, readable {readable}");
            }
        }
    }
}

#[test]
fn every_character_and_check_value_scans() {
    let read = |kind: CodeKind, value: &str, check: bool| {
        let spec = CodeSpec {
            renderer: crate::RendererRevision::Original,
            family: "",
            value,
            kind,
            readable: false,
            check,
            ecc: QrEcc::Medium,
        };
        scan(&code_mask(&spec, 1200, 120).unwrap(), scan_format(kind)).unwrap()
    };
    let all = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
    assert_eq!(read(CodeKind::Code39, all, false), all);
    assert_eq!(read(CodeKind::Code93, all, false), all);
    assert_eq!(
        read(CodeKind::Codabar, "B0123456789-$:/.+C", false),
        "0123456789-$:/.+"
    );
    // Sweep values so Code 93's two check characters and Code 39's take every value, shifts
    // included, and every EAN digit lands in every position.
    let chars: Vec<char> = all.chars().collect();
    for i in 0..60usize {
        let value: String = (0..5)
            .map(|j| chars[(i * 7 + j * 13 + i / 3) % 43])
            .collect();
        assert_eq!(read(CodeKind::Code93, &value, false), value);
        let checked = read(CodeKind::Code39, &value, true);
        assert_eq!(&checked[..5], value);
        let digits: String = (0..13)
            .map(|j| char::from(b'0' + ((i + j * 3) % 10) as u8))
            .collect();
        assert_eq!(
            read(CodeKind::Ean13, &digits[..12], false)[..12],
            digits[..12]
        );
        assert_eq!(
            read(CodeKind::Itf14, &digits[..13], false)[..13],
            digits[..13]
        );
        assert_eq!(read(CodeKind::Ean8, &digits[..7], false)[..7], digits[..7]);
        assert_eq!(
            read(CodeKind::UpcA, &digits[..11], false)[..11],
            digits[..11]
        );
    }
}

#[test]
fn every_qr_error_correction_level_scans() {
    for ecc in QrEcc::ALL {
        for dpi in [203u16, 300] {
            let spec = CodeSpec {
                renderer: crate::RendererRevision::Original,
                family: "",
                value: "WIFI:T:WPA;S:Workshop;P:correct horse;;",
                kind: CodeKind::Qr,
                readable: false,
                check: false,
                ecc,
            };
            let side = mm_to_dots(24.0, dpi);
            let mask = code_mask(&spec, side, side).unwrap();
            assert_eq!(
                scan(&mask, BarcodeFormat::QR_CODE).unwrap(),
                "WIFI:T:WPA;S:Workshop;P:correct horse;;"
            );
        }
    }
    // Higher levels need more modules for the same text.
    let modules = |ecc: QrEcc| {
        QrCode::encode_text(&"x".repeat(60), ecc.level())
            .unwrap()
            .size()
    };
    assert!(modules(QrEcc::High) > modules(QrEcc::Low));
}

#[test]
fn bars_are_whole_dots_wide_and_keep_their_quiet_zones() {
    for (kind, value, check, _) in cases() {
        if !kind.is_linear() {
            continue;
        }
        let symbol = linear::encode(kind, value, check).unwrap();
        let total = symbol.quiet.0 + symbol.modules.len() as u32 + symbol.quiet.1;
        for scale in [1, 2, 3] {
            let width = total * scale + 7;
            let mask = code_mask(
                &CodeSpec {
                    renderer: crate::RendererRevision::Original,
                    family: "",
                    value,
                    kind,
                    readable: false,
                    check,
                    ecc: QrEcc::Medium,
                },
                width,
                60,
            )
            .unwrap();
            // Read one row in the middle: every run of ink or paper is a multiple of the scale.
            let row: Vec<bool> = (0..width).map(|x| mask.ink(x, 30)).collect();
            let first = row.iter().position(|&b| b).unwrap() as u32;
            let last = row.iter().rposition(|&b| b).unwrap() as u32;
            let left = (width - total * scale) / 2;
            // Code 128's encoder counts its quiet zones as blank modules.
            let lead = symbol.modules.iter().position(|&b| b).unwrap() as u32;
            let tail = symbol.modules.iter().rposition(|&b| b).unwrap() as u32 + 1;
            assert_eq!(
                first,
                left + (symbol.quiet.0 + lead) * scale,
                "{kind:?} left quiet zone"
            );
            assert_eq!(
                last + 1,
                left + (symbol.quiet.0 + tail) * scale,
                "{kind:?} right edge"
            );
            assert!(
                symbol.quiet.0 + lead >= 7
                    && symbol.quiet.1 + symbol.modules.len() as u32 - tail >= 7
            );
            let mut run = 1;
            for x in first as usize + 1..=last as usize + 1 {
                if x <= last as usize && row[x] == row[x - 1] {
                    run += 1;
                } else {
                    assert_eq!(run % scale, 0, "{kind:?} at scale {scale}");
                    run = 1;
                }
            }
        }
        let too_narrow = code_mask(
            &CodeSpec {
                renderer: crate::RendererRevision::Original,
                family: "",
                value,
                kind,
                readable: false,
                check,
                ecc: QrEcc::Medium,
            },
            total - 1,
            60,
        )
        .err()
        .unwrap();
        assert!(too_narrow.contains("needs at least"), "{too_narrow}");
    }
}

/// Code 128 as Peelwell drew it before other symbologies existed.
fn code128_as_before(value: &str, width: u32, height: u32) -> Mask {
    let code = code128::Code128::encode(value.as_bytes());
    let modules = code.len() as u32;
    let scale = width / modules;
    let mut mask = Mask::blank(width, height);
    let x0 = (width - modules * scale) / 2;
    for bar in code.bar_coordinates() {
        mask.rect(
            (x0 + bar.x * scale) as i32,
            0,
            (u32::from(bar.width) * scale) as i32,
            height as i32,
            true,
        );
    }
    mask
}

#[test]
fn code_128_without_text_draws_exactly_as_before() {
    for (value, width, height) in [
        ("LABEL01", 260, 60),
        ("jar:{x}", 417, 33),
        ("12345678", 99, 5),
    ] {
        let spec = CodeSpec {
            renderer: crate::RendererRevision::Original,
            family: "",
            value,
            kind: CodeKind::Code128,
            readable: false,
            check: false,
            ecc: QrEcc::Medium,
        };
        assert_eq!(
            code_mask(&spec, width, height).unwrap(),
            code128_as_before(value, width, height)
        );
    }
}

#[test]
fn readable_text_sits_under_the_bars_with_long_guards() {
    let spec = |readable| CodeSpec {
        renderer: crate::RendererRevision::Original,
        family: "",
        value: "590123412345",
        kind: CodeKind::Ean13,
        readable,
        check: false,
        ecc: QrEcc::Medium,
    };
    let plain = code_mask(&spec(false), 240, 80).unwrap();
    let text = code_mask(&spec(true), 240, 80).unwrap();
    // Bars alone run the full height; with text, the bottom band holds digits and guards.
    let [_, _, _, plain_bottom] = plain.ink_bounds().unwrap();
    assert_eq!(plain_bottom, 79);
    let scale = 240 / 113;
    let x0 = (240 - 113 * scale) / 2 + 11 * scale;
    let band = text_band(scale, 80);
    let guard_x = x0; // The first start-guard bar.
    let data_x = (x0..x0 + 20 * scale)
        .find(|&x| text.ink(x, 10) && x > x0 + 3 * scale)
        .unwrap();
    assert!(
        text.ink(guard_x, 80 - band + band / 2 - 1),
        "guard runs into the text band"
    );
    assert!(
        !text.ink(data_x, 80 - band),
        "data bars stop above the text"
    );
    // The leading digit is drawn in the left quiet zone.
    assert!((0..x0).any(|x| (80 - band..80).any(|y| text.ink(x, y))));
    let short = code_mask(&spec(true), 240, 18).err().unwrap();
    assert!(short.contains("too short"), "{short}");
}

#[test]
fn itf14_carries_bearer_bars() {
    let spec = CodeSpec {
        renderer: crate::RendererRevision::Original,
        family: "",
        value: "1001234500001",
        kind: CodeKind::Itf14,
        readable: false,
        check: false,
        ecc: QrEcc::Medium,
    };
    let mask = code_mask(&spec, 400, 80).unwrap();
    let scale = 400 / (135 + 20);
    let left = (400 - 155 * scale) / 2;
    // Across the top, the bearer covers the quiet zones too.
    assert!((left..left + 155 * scale).all(|x| mask.ink(x, 0) && mask.ink(x, 79)));
    assert!(
        !mask.ink(left + 2, 40),
        "quiet zone stays clear between the bearers"
    );
}

#[test]
fn a_qr_helper_builds_each_variants_payload() {
    let kind = LayerKind::Code {
        value: String::new(),
        code: CodeKind::Qr,
        readable: false,
        check: false,
        ecc: QrEcc::High,
        qr: Some(QrContent::Wifi {
            ssid: "{name}".into(),
            password: "{detail}".into(),
            security: WifiSecurity::Wpa,
            hidden: false,
        }),
    };
    let variant = crate::Variant {
        calibration: None,
        stock_product: None,
        id: 0,
        stock: Default::default(),
        ribbon: Default::default(),
        name: "Bench; 2".into(),
        fields: Default::default(),
        counter: Default::default(),
        detail: "s3cret".into(),
        quantity: 1,
    };
    assert_eq!(
        layer_payload(&kind, &variant).unwrap(),
        r"WIFI:T:WPA;S:Bench\; 2;P:s3cret;;"
    );
    let raster = layer_mask(
        &kind,
        &layer_payload(&kind, &variant).unwrap(),
        240,
        240,
        "",
        crate::RendererRevision::Original,
        None,
    )
    .unwrap();
    let mask = raster.mask;
    assert_eq!(
        scan(&mask, BarcodeFormat::QR_CODE).unwrap(),
        r"WIFI:T:WPA;S:Bench\; 2;P:s3cret;;"
    );
}

#[test]
fn symbologies_parse_by_key_and_alias() {
    for kind in CodeKind::ALL {
        assert_eq!(CodeKind::parse(kind.key()), Some(kind));
        let json = serde_json::to_value(kind).unwrap();
        assert_eq!(
            json,
            kind.key(),
            "serialized symbology name matches its key"
        );
        let mask = code_mask(
            &CodeSpec {
                renderer: crate::RendererRevision::Original,
                family: "",
                value: kind.sample(),
                kind,
                readable: kind.is_linear(),
                check: false,
                ecc: QrEcc::Medium,
            },
            600,
            200,
        );
        assert!(mask.is_ok(), "{kind:?} sample: {mask:?}");
    }
    assert_eq!(CodeKind::parse("EAN-13"), Some(CodeKind::Ean13));
    assert_eq!(CodeKind::parse("UPC_A"), Some(CodeKind::UpcA));
    assert_eq!(CodeKind::parse("barcode"), Some(CodeKind::Code128));
    assert_eq!(CodeKind::parse("Data Matrix"), Some(CodeKind::DataMatrix));
    assert_eq!(CodeKind::parse("GS1-128"), Some(CodeKind::Gs1_128));
}

#[test]
fn geo_and_mecard_helpers_scan_at_both_resolutions() {
    let location = QrContent::Geo {
        latitude: "-33.86".into(),
        longitude: "151.21".into(),
    };
    let contact = QrContent::Mecard {
        name: "Dispatch; East".into(),
        phone: "+1 555 0100".into(),
        email: "desk@example.org".into(),
    };
    for (helper, expected) in [
        (location, "geo:-33.86,151.21"),
        (
            contact,
            r"MECARD:N:Dispatch\; East;TEL:+15550100;EMAIL:desk@example.org;;",
        ),
    ] {
        let payload = helper.payload().unwrap();
        assert_eq!(payload, expected);
        for dpi in [203, 300] {
            let side = mm_to_dots(22., dpi);
            let (mask, _) = qr_mask(&payload, QrEcc::Medium, side, side, None).unwrap();
            assert_eq!(scan(&mask, BarcodeFormat::QR_CODE).unwrap(), expected);
        }
    }
    for (lat, lon) in [
        ("91", "0"),
        ("090", "0"),
        ("90.00000000000000000001", "0"),
        ("0", "180.01"),
        ("1e1", "0"),
        ("NaN", "0"),
    ] {
        assert!(
            QrContent::Geo {
                latitude: lat.into(),
                longitude: lon.into()
            }
            .payload()
            .is_err()
        );
    }
}

#[test]
fn numbered_preflight_decodes_every_static_code_with_its_checks_and_caption() {
    for (kind, value, check, expected) in cases() {
        let (w, h) = box_mm(kind);
        let mut project = crate::Project::demo();
        project.master.width_mm = w;
        project.master.height_mm = h + 8.;
        project.master.set_built_in_layout(false).unwrap();
        project.master.dynamic_fields = true;
        let w = mm_to_dots(w, project.master.dpi) as f32;
        let h = mm_to_dots(h, project.master.dpi) as f32;
        let layer = crate::Layer {
            hidden: false,
            locked: false,
            group: None,
            name: kind.title().into(),
            x: 0.,
            y: 0.,
            width: w,
            height: h,
            rotation: 0.,
            kind: LayerKind::Code {
                value: value.into(),
                code: kind,
                readable: kind.is_linear(),
                check,
                ecc: QrEcc::Quartile,
                qr: None,
            },
        };
        project.master.layers.push(crate::Layer {
            name: "Serial".into(),
            y: h,
            height: 40.,
            kind: LayerKind::text("{serial}", 20., false, "left"),
            ..layer.clone()
        });
        project.master.layers.push(layer);
        assert_eq!(scan_text(kind, value, check).unwrap(), expected);
        project
            .approve(0)
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        project.approvals[0]
            .numbered
            .as_ref()
            .unwrap()
            .mask(2)
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
    }
}

#[test]
fn qr_helper_fields_freeze_the_rendered_payload_and_allocate_their_own_series() {
    let mut p = crate::Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.dynamic_fields = true;
    p.variants[0].fields.insert("lot".into(), "A;3".into());
    let ctx = crate::fields::Context::now(&p.variants[0]);
    let stamp = ctx.stamp.format("%Y%m%d").to_string();
    let kind = LayerKind::Code {
        value: "{serial:00000001}".into(),
        code: CodeKind::Qr,
        check: false,
        readable: false,
        ecc: QrEcc::High,
        qr: Some(QrContent::Wifi {
            ssid: "{lot}-{serial:0001}".into(),
            password: "{date:%Y%m%d}".into(),
            security: WifiSecurity::Wpa,
            hidden: false,
        }),
    };
    let (w, h) = p.master.size_dots().unwrap();
    p.master.layers.push(crate::Layer {
        name: "Network".into(),
        x: 0.,
        y: 0.,
        width: w as f32,
        height: h as f32,
        locked: false,
        hidden: false,
        group: None,
        rotation: 0.,
        kind,
    });
    let id = p.approve_at(0, ctx).unwrap();
    let template = p.approvals[0].numbered.as_ref().unwrap();
    assert_eq!(
        scan(&template.mask(2).unwrap(), BarcodeFormat::QR_CODE).unwrap(),
        format!("WIFI:T:WPA;S:A\\;3-0002;P:{stamp};;")
    );
    p.record_sent(id, 1).unwrap();
    p.record_confirmed(id, 1).unwrap();
    let copy = p.duplicate_variant(0).unwrap();
    p.approve_at(copy, ctx).unwrap();
    let next = |p: &crate::Project| {
        p.next_range(p.approvals.last().unwrap(), 1)
            .unwrap()
            .unwrap()
            .first
    };
    assert_eq!(next(&p), 2, "the same Wi-Fi payload shares spent numbers");
    p.master.layers[0].kind = LayerKind::code("{serial:0001}", CodeKind::Qr);
    p.approve_at(copy, ctx).unwrap();
    assert_eq!(
        next(&p),
        2,
        "changing the QR payload keeps the same counter"
    );
}

#[test]
fn frozen_qr_pins_the_encoders_actual_correction_level() {
    // A one-byte payload gets stronger correction without increasing the chosen version.
    let pin = qr_layout("a", QrEcc::Low).unwrap();
    assert_eq!(pin.version, 1);
    assert_eq!(pin.correction, QrCodeEcc::High as u8);
    let longer = "abcdefghijklm";
    assert_eq!(encode_qr(longer, QrEcc::Low).unwrap().version().value(), 1);
    assert!(
        qr_mask(longer, QrEcc::Low, 128, 128, Some(pin))
            .unwrap_err()
            .contains("approved QR")
    );
}

#[test]
fn changing_captions_and_unpinned_matrix_sizes_require_a_different_serial_layer() {
    let mut project = crate::Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    project.master.dynamic_fields = true;
    let mut layer = crate::Layer {
        name: "Batch".into(),
        locked: false,
        hidden: false,
        group: None,
        x: 0.,
        y: 0.,
        width: 320.,
        height: 140.,
        rotation: 0.,
        kind: LayerKind::code("{serial}", CodeKind::Qr),
    };
    for code in [CodeKind::Code128, CodeKind::DataMatrix, CodeKind::Pdf417] {
        layer.kind = LayerKind::Code {
            value: "{serial}".into(),
            code,
            readable: code.is_linear(),
            check: false,
            ecc: QrEcc::Medium,
            qr: None,
        };
        project.master.layers = vec![layer.clone()];
        assert!(
            project
                .approve(0)
                .unwrap_err()
                .contains("fixed code layout"),
            "{code:?}"
        );
        assert!(project.approvals.is_empty());
    }
}

#[test]
fn numbered_linear_bars_keep_the_approved_module_grid() {
    let dir = tempfile::tempdir().unwrap();
    for (start, padding, changes) in [
        (9, 0, false),
        (99, 0, true),
        (9999, 0, true),
        (99, 4, false),
        (9999, 6, false),
    ] {
        let mut project = crate::Project::demo();
        project.master.set_built_in_layout(false).unwrap();
        project.master.dynamic_fields = true;
        project.variants[0].counter.start = start;
        project.variants[0].counter.padding = padding;
        project.variants[0].quantity = 2;
        project.master.layers.push(crate::Layer {
            name: "Serial bars".into(),
            hidden: false,
            locked: false,
            group: None,
            x: 0.,
            y: 0.,
            width: 180.,
            height: 60.,
            rotation: 0.,
            kind: LayerKind::code("{serial}", CodeKind::Code128),
        });
        let id = project.approve(0).unwrap();
        let proof = &project.approvals[0];
        let template = proof.numbered.as_ref().unwrap();
        assert!(matches!(
            template.layout.as_ref().unwrap().get(&0),
            Some(crate::raster::FrozenLayer::Linear(_))
        ));
        let approved = proof.mask.clone();
        for legacy in [false, true] {
            let mut copy = project.clone();
            if legacy {
                copy.approvals[0]
                    .numbered
                    .as_mut()
                    .unwrap()
                    .layout
                    .as_mut()
                    .unwrap()
                    .clear();
            }
            let path = dir
                .path()
                .join(format!("{start}-{padding}-{legacy}.peelwell"));
            copy.save(&path).unwrap();
            let mut loaded = crate::Project::load(&path).unwrap();
            let proof = &loaded.approvals[0];
            let template = proof.numbered.as_ref().unwrap();
            assert_eq!(template.mask(start).unwrap(), approved);
            if changes {
                let err = loaded.record_sent(id, 2).unwrap_err();
                assert!(
                    err.contains(&format!("serial {}", start + 1)) && err.contains("barcode width"),
                    "{err}"
                );
                assert_eq!(loaded.approvals[0].sent, 0);
                assert!(loaded.approvals[0].segments.is_empty());
            } else {
                let next = template.mask(start + 1).unwrap();
                let span = |mask: &Mask| {
                    let mut ink = (0..180).filter(|&x| mask.ink(x, 30));
                    (ink.next().unwrap(), ink.next_back().unwrap())
                };
                assert_eq!(span(&next), span(&approved));
                assert_eq!(
                    scan(&next, BarcodeFormat::CODE_128).unwrap(),
                    format!("{:0width$}", start + 1, width = usize::from(padding))
                );
                loaded.record_sent(id, 2).unwrap();
            }
        }
    }
}
