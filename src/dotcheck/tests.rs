use super::*;
use crate::{CodeKind, Layer, Logo, Project};

fn check_mask(mask: &Mask) -> Report {
    analyse(mask, &Drawn::plain(mask, "Artwork", Role::Artwork))
}

fn kinds(report: &Report) -> Vec<(Kind, Severity, usize)> {
    report
        .findings
        .iter()
        .map(|f| (f.kind, f.severity, f.count))
        .collect()
}

/// A 300 dpi mask with ink in each `[x, y, w, h]` box.
fn mask_with(w: u32, h: u32, boxes: &[[i32; 4]]) -> Mask {
    let mut mask = Mask::blank(w, h);
    for &[x, y, bw, bh] in boxes {
        mask.rect(x, y, bw, bh, true);
    }
    mask
}

fn free_form(layers: Vec<Layer>) -> Project {
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    project.master.layers = layers;
    project
}

fn layer(name: &str, [x, y, w, h]: [f32; 4], kind: LayerKind) -> Layer {
    Layer {
        locked: false,
        hidden: false,
        group: None,
        name: name.into(),
        x,
        y,
        width: w,
        height: h,
        rotation: 0.,
        kind,
    }
}

fn run(project: &Project) -> Report {
    let v = &project.variants[0];
    project.dot_check(0, &Context::now(v)).unwrap()
}

/// Bold italic text in `family`, `size` dots, in a box that holds one line.
fn bold_italic(family: &str, value: &str, size: f32) -> Layer {
    let mut kind = LayerKind::text(value, size, true, "left");
    if let LayerKind::Text { italic, font, .. } = &mut kind {
        *italic = true;
        *font = family.into();
    }
    layer("Supplements", [20., 20., 420., (size * 1.3).round()], kind)
}

#[test]
fn limits_grow_with_the_resolution() {
    assert_eq!(Limits::at(203), Limits { island: 4, run: 3 });
    assert_eq!(Limits::at(300), Limits { island: 9, run: 4 });
    assert_eq!(Limits::at(600), Limits { island: 35, run: 9 });
    // Six dots is a speck at 300 dpi and too big to be one at 203 dpi.
    let mut mask = mask_with(60, 40, &[[20, 20, 3, 2]]);
    assert_eq!(
        kinds(&check_mask(&mask)),
        [(Kind::Speck, Severity::Warning, 1)]
    );
    mask.dpi = 203;
    assert!(check_mask(&mask).findings.is_empty());
}

#[test]
fn a_loose_speck_is_a_warning() {
    let mask = mask_with(80, 60, &[[10, 10, 30, 30], [60, 20, 2, 2]]);
    let report = check_mask(&mask);
    assert_eq!(kinds(&report), [(Kind::Speck, Severity::Warning, 1)]);
    assert_eq!(report.findings[0].bounds, [60, 20, 2, 2]);
    assert_eq!(report.findings[0].layer_name, "Artwork");
    assert_eq!(report.summary(), "1 warning");
}

#[test]
fn a_pinhole_in_solid_ink_is_a_warning() {
    let mut mask = mask_with(80, 60, &[[10, 10, 30, 30]]);
    mask.set(20, 25, false);
    let report = check_mask(&mask);
    assert_eq!(kinds(&report), [(Kind::Pinhole, Severity::Warning, 1)]);
    assert_eq!(report.findings[0].bounds, [20, 25, 1, 1]);
    // A hole bigger than the limit is meant to be there.
    let mut window = mask_with(80, 60, &[[10, 10, 30, 30]]);
    window.rect(15, 15, 4, 3, false);
    assert!(check_mask(&window).findings.is_empty());
}

#[test]
fn a_one_dot_gap_between_ink_is_a_warning() {
    let mask = mask_with(80, 60, &[[10, 10, 20, 20], [31, 10, 20, 20]]);
    let report = check_mask(&mask);
    assert_eq!(kinds(&report), [(Kind::HairlineGap, Severity::Warning, 1)]);
    assert_eq!(report.findings[0].bounds, [30, 10, 1, 20]);
    // Across as well as down.
    let across = mask_with(80, 60, &[[10, 10, 30, 10], [10, 21, 30, 10]]);
    assert_eq!(
        kinds(&check_mask(&across)),
        [(Kind::HairlineGap, Severity::Warning, 1)]
    );
    // Two dots apart is clear, and so is a notch shorter than a run.
    let wider = mask_with(80, 60, &[[10, 10, 20, 20], [32, 10, 20, 20]]);
    assert!(check_mask(&wider).findings.is_empty());
    let mut notch = mask_with(80, 60, &[[10, 10, 30, 30]]);
    notch.rect(20, 10, 1, 2, false);
    assert!(check_mask(&notch).findings.is_empty());
}

#[test]
fn a_one_dot_stroke_is_a_note() {
    let mask = mask_with(80, 60, &[[10, 30, 40, 1]]);
    let report = check_mask(&mask);
    assert_eq!(kinds(&report), [(Kind::HairlineStroke, Severity::Info, 1)]);
    assert_eq!(report.findings[0].bounds, [10, 30, 40, 1]);
    assert_eq!(report.summary(), "1 note");
    let diagonal = {
        let mut m = Mask::blank(80, 60);
        for i in 0..20 {
            m.set(10 + i, 10 + i, true);
        }
        m
    };
    assert_eq!(
        kinds(&check_mask(&diagonal)),
        [(Kind::HairlineStroke, Severity::Info, 1)]
    );
    let two = mask_with(80, 60, &[[10, 30, 40, 2]]);
    assert!(check_mask(&two).findings.is_empty());
}

#[test]
fn many_findings_of_a_kind_come_back_as_one_group() {
    let specks: Vec<[i32; 4]> = (0..40)
        .map(|i| [4 + i % 10 * 8, 4 + i / 10 * 8, 1, 1])
        .collect();
    let mut mask = mask_with(100, 60, &specks);
    mask.rect(0, 50, 100, 10, true);
    mask.set(50, 55, false);
    let report = check_mask(&mask);
    assert_eq!(
        kinds(&report),
        [
            (Kind::Speck, Severity::Warning, 40),
            (Kind::Pinhole, Severity::Warning, 1)
        ]
    );
    let group = &report.findings[0];
    assert_eq!(group.bounds, [4, 4, 73, 25]);
    assert_eq!(group.spots.len(), 24, "a group keeps 24 places");
    assert_eq!(group.spots[0].bounds, [4, 4, 1, 1]);
    assert_eq!(group.describe(), "40 loose specks of ink.");
    // Three stay apart.
    let few = mask_with(100, 60, &specks[..3]);
    assert_eq!(check_mask(&few).findings.len(), 3);
}

#[test]
fn an_empty_label_has_nothing_to_report() {
    let report = check_mask(&Mask::blank(200, 100));
    assert!(report.findings.is_empty());
    assert_eq!(report.summary(), "No problems found");
}

#[test]
fn a_clean_label_has_no_findings() {
    let mut name = LayerKind::text("Rosemary", 60., true, "left");
    if let LayerKind::Text { font, .. } = &mut name {
        *font = "Inter".into();
    }
    let detail = LayerKind::text("Harvested 12.03 · lot 4", 36., false, "left");
    let project = free_form(vec![
        layer("Name", [24., 20., 300., 70.], name),
        layer("Detail", [24., 100., 300., 44.], detail),
        layer(
            "Frame",
            [8., 8., 456., 220.],
            LayerKind::Shape {
                shape: "rect".into(),
                filled: false,
                stroke: 4.,
                options: Default::default(),
            },
        ),
        layer(
            "Badge",
            [340., 150., 100., 60.],
            LayerKind::Shape {
                shape: "ellipse".into(),
                filled: true,
                stroke: 4.,
                options: Default::default(),
            },
        ),
    ]);
    let report = run(&project);
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
    // The built-in layout of the demo design is clean too.
    assert!(run(&Project::demo()).findings.is_empty());
}

#[test]
fn a_small_bold_italic_counter_that_fills_in_is_reported_with_its_letter() {
    // Playfair Display's bold italic P at about 1 mm cap height at 300 dpi: the hairline
    // closing its bowl is thinner than a dot, so the counter is lost.
    let specimen = |size| {
        let mut p = free_form(vec![bold_italic("Playfair Display", "SUPPLEMENTS", size)]);
        p.master.renderer = crate::RendererRevision::Original;
        p
    };
    let small = specimen(13.);
    let v = &small.variants[0];
    let mask = small.render_at(0, &Context::now(v)).unwrap();
    let [_, top, _, bottom] = mask.ink_bounds().unwrap();
    let cap_mm = crate::units::dots_to_mm(bottom - top + 1, mask.dpi);
    assert!((0.9..=1.1).contains(&cap_mm), "cap height {cap_mm} mm");
    let report = run(&small);
    let counters: Vec<&Finding> = report
        .findings
        .iter()
        .filter(|f| f.kind == Kind::ClosedCounter)
        .collect();
    let letters: Vec<Character> = counters
        .iter()
        .flat_map(|f| f.spots.iter().filter_map(|s| s.character))
        .collect();
    assert_eq!(
        letters,
        [
            Character { index: 2, ch: 'P' },
            Character { index: 3, ch: 'P' }
        ]
    );
    let first = counters[0];
    assert_eq!(first.severity, Severity::Warning);
    assert_eq!(
        (first.layer, first.layer_name.as_str()),
        (Some(0), "Supplements")
    );
    assert_eq!(
        first.describe(),
        "The counter of \"P\" (character 3) doesn't survive in the dots."
    );
    // The place lies inside the line's ink, where the P prints.
    let [x, y, w, h] = first.bounds;
    assert!(
        x >= 20 && y >= top && x + w <= 440 && y + h <= bottom + 1,
        "{:?}",
        first.bounds
    );

    // The same type larger keeps its counters.
    for size in [36., 48.] {
        let large = specimen(size);
        let report = run(&large);
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.kind != Kind::ClosedCounter),
            "{size}: {:#?}",
            report.findings
        );
    }
}

#[test]
fn small_type_keeps_its_full_stops_and_dots() {
    let mut kind = LayerKind::text("i.j: 1.5 ä", 22., false, "left");
    if let LayerKind::Text { font, .. } = &mut kind {
        *font = "Inter".into();
    }
    let project = free_form(vec![layer("Small", [20., 20., 300., 30.], kind)]);
    let report = run(&project);
    assert!(
        report.findings.iter().all(|f| f.kind != Kind::Speck),
        "{:#?}",
        report.findings
    );
}

#[test]
fn a_picture_with_a_pinhole_and_a_speck_names_its_layer() {
    let mut art = mask_with(60, 60, &[[5, 5, 40, 40]]);
    art.set(25, 25, false);
    art.set(54, 54, true);
    let logo = Logo {
        width: art.width,
        height: art.height,
        bits: art.bits.clone().into(),
    };
    let image = LayerKind::Image {
        binding: None,
        logo,
        source: None,
    };
    let project = free_form(vec![layer(
        "Downsampled logo",
        [100., 50., 60., 60.],
        image,
    )]);
    let report = run(&project);
    assert_eq!(
        kinds(&report),
        [
            (Kind::Speck, Severity::Warning, 1),
            (Kind::Pinhole, Severity::Warning, 1)
        ]
    );
    for f in &report.findings {
        assert_eq!(f.layer, Some(0));
        assert_eq!(f.layer_name, "Downsampled logo");
    }
    assert_eq!(report.findings[0].bounds, [154, 104, 1, 1]);
    assert_eq!(report.findings[1].bounds, [125, 75, 1, 1]);
    let json = report.to_json();
    assert_eq!(json["warnings"], 2);
    assert_eq!(json["findings"][1]["kind"], "pinhole");
    assert_eq!(json["findings"][1]["bounds"]["x_dots"], 125);
    assert_eq!(json["findings"][1]["bounds"]["x_mm"], 10.58);
}

#[test]
fn a_turned_layer_reports_where_its_dots_land() {
    let mut art = mask_with(60, 40, &[[0, 0, 60, 40]]);
    art.set(10, 5, false);
    let image = LayerKind::Image {
        binding: None,
        logo: Logo {
            width: 60,
            height: 40,
            bits: art.bits.into(),
        },
        source: None,
    };
    let mut turned = layer("Turned", [100., 50., 60., 40.], image);
    turned.rotation = 90.;
    let report = run(&free_form(vec![turned]));
    assert_eq!(kinds(&report), [(Kind::Pinhole, Severity::Warning, 1)]);
    // A quarter turn about the box's centre (130, 70) carries the hole at (110.5, 55.5)
    // to (144.5, 50.5).
    assert_eq!(report.findings[0].bounds, [144, 50, 1, 1]);
}

#[test]
fn codes_and_dithered_pictures_are_left_alone() {
    let code = LayerKind::code("https://example.com/lot/42", CodeKind::Qr);
    let mut dithered = Mask::blank(60, 60);
    for y in 0..60 {
        for x in 0..60 {
            if (x * 7 + y * 3) % 11 == 0 {
                dithered.set(x, y, true);
            }
        }
    }
    let logo = Logo {
        width: 60,
        height: 60,
        bits: dithered.bits.into(),
    };
    let mut source = crate::ImageSource::from_logo(&logo).unwrap();
    source.adjust.dither = Dither::Atkinson;
    let picture = LayerKind::Image {
        binding: None,
        logo,
        source: Some(source),
    };
    let project = free_form(vec![
        layer("Code", [20., 20., 80., 80.], code),
        layer("Photo", [200., 20., 60., 60.], picture),
    ]);
    let report = run(&project);
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
}

#[test]
fn the_traced_proof_is_the_editing_proof() {
    let mut project = Project::demo();
    project.master.layers = vec![bold_italic("Inter", "Lot 42", 30.)];
    let v = &project.variants[0];
    let ctx = Context::now(v);
    let (traced, trace) = raster::traced(&project.master, v, &ctx).unwrap();
    assert_eq!(traced, project.editing_proof_at(0, &ctx).unwrap().mask);
    assert_eq!(trace.texts.len(), 1);
    // The built-in layout owns its own dots; the layer owns the dots it drew.
    let owners: std::collections::BTreeSet<u16> = trace.owners.iter().copied().collect();
    assert!(owners.contains(&0) && owners.contains(&1));
}

#[test]
fn a_report_reads_in_plain_words() {
    let f = |kind, severity| Finding {
        profile: None,
        kind,
        severity,
        layer: None,
        layer_name: "Label".into(),
        in_text: false,
        count: 1,
        bounds: [0, 0, 1, 1],
        spots: vec![Spot {
            bounds: [0, 0, 1, 1],
            character: None,
        }],
    };
    let report = Report {
        barcodes: Vec::new(),
        dpi: 203,
        findings: vec![
            f(Kind::Speck, Severity::Warning),
            f(Kind::Pinhole, Severity::Warning),
            f(Kind::HairlineStroke, Severity::Info),
        ],
    };
    assert_eq!(report.summary(), "2 warnings, 1 note");
    assert_eq!(
        f(Kind::ClosedCounter, Severity::Warning).describe(),
        "A letter's counter doesn't survive in the dots."
    );
    for kind in Kind::ALL {
        assert_ne!(kind.advice(true), "");
        assert_ne!(kind.advice(false), "");
        assert!(!kind.key().is_empty());
    }
}

#[test]
fn measured_polarities_use_head_axes_and_require_a_sustained_span() {
    let mut mask = mask_with(
        80,
        50,
        &[
            [4, 4, 2, 18],
            [12, 12, 16, 2],
            [40, 4, 24, 26],
            [4, 32, 7, 7],
        ],
    );
    mask.rect(44, 9, 2, 13, false);
    mask.rect(49, 22, 10, 2, false);
    // Two rows of a pointed cap and a full stop are shorter than the sustained span.
    mask.rect(6, 30, 2, 2, true);
    mask.rect(23, 35, 2, 2, true);
    let drawn = Drawn::plain(&mask, "Ladder", Role::Artwork);
    let findings = measured::features(&mask, &drawn, [3, 3, 2, 2], crate::printers::Direction::Top);
    let summarize = |r: &[Raw]| r.iter().map(|r| (r.kind, r.bounds)).collect::<Vec<_>>();
    assert_eq!(
        summarize(&findings),
        vec![
            (
                Kind::Measured(Feature {
                    axis: Axis::X,
                    ink: true,
                    width: 2,
                    minimum: 3
                }),
                [4, 4, 5, 21]
            ),
            (
                Kind::Measured(Feature {
                    axis: Axis::X,
                    ink: false,
                    width: 2,
                    minimum: 3
                }),
                [44, 9, 45, 21]
            ),
        ]
    );
    let sideways = measured::features(
        &mask,
        &drawn,
        [3, 3, 2, 2],
        crate::printers::Direction::Left,
    );
    assert!(sideways.iter().any(|f| f.bounds == [12, 12, 27, 13]));
    assert!(sideways.iter().any(|f| f.bounds == [49, 22, 58, 23]));
    assert!(!sideways.iter().any(|f| f.bounds == [4, 4, 5, 21]));
}

#[test]
fn a_sustained_diagonal_survives_axis_separation_and_is_warning_only() {
    let mut mask = Mask::blank(16, 16);
    for i in 2..12 {
        mask.set(i, i, true);
    }
    let drawn = Drawn::plain(&mask, "Slash", Role::Artwork);
    let measured = measured::features(&mask, &drawn, [2; 4], crate::printers::Direction::Top);
    assert_eq!(measured.len(), 2);
    assert!(
        measured
            .iter()
            .all(|r| r.severity == Severity::Warning && r.bounds == [2, 2, 11, 11])
    );
    assert!(
        check_mask(&mask)
            .findings
            .iter()
            .any(|f| f.kind == Kind::HairlineStroke)
    );
}

#[test]
fn qr_and_retail_advice_uses_the_grid_that_was_drawn() {
    let matrix = |kind, value: &str, side: f32, dpi| {
        let mut project = free_form(vec![layer(
            "Checkout",
            [10., 10., side, side],
            LayerKind::code(value, kind),
        )]);
        project.master.dpi = dpi;
        run(&project).barcodes
    };
    assert!(matrix(CodeKind::Qr, "12", 116., 300).is_empty());
    assert_eq!(
        matrix(CodeKind::Qr, "12", 87., 300)[0].warning,
        CodeWarning::QrModule { minimum: 4 }
    );
    for (dpi, min, target, max) in [(203, 4, 4, 7), (300, 5, 6, 11)] {
        let adv = matrix(CodeKind::Gs1DataMatrix, "(01)09501101530003", 72., dpi);
        assert!(
            adv.iter().any(|f| f.warning
                == CodeWarning::RetailModule {
                    minimum: min,
                    target,
                    maximum: max
                }),
            "{adv:?}"
        );
    }
    assert!(crate::codes::retail_payload(
        CodeKind::Qr,
        "https://example.org/01/09501101530003?lot=a"
    ));
    assert!(!crate::codes::retail_payload(
        CodeKind::Qr,
        "https://example.org/shop?next=/01/09501101530003"
    ));
}

#[test]
fn quiet_zone_warnings_follow_rotated_composed_dots() {
    let mut qr = layer(
        "Code",
        [24., 24., 116., 116.],
        LayerKind::code("12", CodeKind::Qr),
    );
    qr.rotation = 90.;
    let mark = layer(
        "Ink",
        [31., 31., 5., 10.],
        LayerKind::Shape {
            shape: "rect".into(),
            filled: true,
            stroke: 1.,
            options: Default::default(),
        },
    );
    assert!(
        run(&free_form(vec![mark.clone(), qr.clone()]))
            .barcodes
            .is_empty()
    );
    let touched = run(&free_form(vec![qr.clone(), mark]));
    assert_eq!(
        touched.barcodes[0].warning,
        CodeWarning::QuietZone {
            required_modules: [4, 4, 4, 4]
        }
    );
    qr.x = -4.;
    let clipped = run(&free_form(vec![qr]));
    assert_eq!(
        clipped.barcodes[0].warning,
        CodeWarning::QuietZone {
            required_modules: [4, 4, 4, 4]
        }
    );
}

#[test]
fn linear_advice_uses_each_symbologys_quiet_margins() {
    for (code, value, wide, quiet) in [
        (CodeKind::Ean13, "590123412345", 113., [11, 0, 7, 0]),
        (CodeKind::Ean8, "9638507", 81., [7, 0, 7, 0]),
        (CodeKind::Gs1_128, "(10)A", 100., [10, 0, 10, 0]),
    ] {
        let bars = layer(
            "Linear",
            [30., 30., wide, 40.],
            LayerKind::code(value, code),
        );
        // The centre of the left required clear margin is covered by later artwork.
        let mark = layer(
            "Black mark",
            [30., 35., 18., 8.],
            LayerKind::Shape {
                shape: "rect".into(),
                filled: true,
                stroke: 1.,
                options: Default::default(),
            },
        );
        let report = run(&free_form(vec![bars, mark]));
        assert!(
            report.barcodes.iter().any(|f| f.warning
                == CodeWarning::QuietZone {
                    required_modules: quiet
                }),
            "{code:?} {:?}",
            report.barcodes
        );
    }
}
