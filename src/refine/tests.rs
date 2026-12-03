use super::*;

fn page() -> Project {
    let mut p = Project::demo();
    p.master.imported = Some(vec![]);
    p.master.dpi = 254;
    p.master.width_mm = 20.;
    p.master.height_mm = 10.;
    p.variants.truncate(1);
    p
}

fn rect(name: &str, x: f32, y: f32, w: f32, h: f32) -> Layer {
    let mut kind = LayerKind::shape("rect", 1.);
    if let LayerKind::Shape { filled, .. } = &mut kind {
        *filled = true
    }
    Layer {
        name: name.into(),
        x,
        y,
        width: w,
        height: h,
        rotation: 0.,
        locked: false,
        hidden: false,
        group: None,
        kind,
    }
}

#[test]
fn measures_exact_rotated_dots_and_mm_without_occlusion() {
    let mut p = page();
    let mut rotated = rect("Turn", 25., 20., 13.7, 6.2);
    rotated.rotation = 90.;
    p.master.layers.push(rotated);
    let rendered = p.render(0).unwrap();
    let expected = xywh(&rendered);
    p.master.layers.push(rect("Cover", 20., 15., 20., 20.));
    let view = measure_layout(&p, Some(0)).unwrap().remove(0);
    let l = &view.layers[0];
    assert_eq!(l.ink_dots, expected);
    assert_eq!(l.ink_dots, Some([29, 16, 6, 14]));
    let mm = l.ink_mm.unwrap();
    assert!((mm[0] - 2.9).abs() < 0.001);
    assert_eq!(l.edge_gaps, Some([29., 16., 165., 70.]));
    assert_eq!(l.box_center, [32., 23.]);
    assert_eq!(l.visual_center, Some([32., 23.]));
    assert_eq!(view.gaps[0].overlap_dots, 84);
}

#[test]
fn frame_clearance_and_overlapping_bounds_without_ink_collision() {
    let mut p = page();
    let mut frame = rect("Rim", 1., 1., 198., 98.);
    frame.kind = LayerKind::shape("rect", 2.);
    p.master.layers.push(frame);
    let mut text = rect("Word", 3., 3., 60., 22.);
    text.kind = LayerKind::text("Ink", 16., true, "left");
    p.master.layers.push(text);
    assert_eq!(frame_bounds(&p.master), Some([3., 3., 197., 97.]));
    let v = measure_layout(&p, Some(0)).unwrap().remove(0);
    assert_eq!(v.gaps[0].overlap_dots, 0);
    assert!(v.layers[1].text.is_some());
    let i = check_layout(&p, 6).unwrap();
    assert!(
        i.iter()
            .any(|i| i.kind == "edge_clearance" && i.names == ["Word"])
    );
    assert!(!i.iter().any(|i| i.kind == "collision"));
}

#[test]
fn reports_misalignment_collision_unequal_gaps_and_margins() {
    let mut p = page();
    p.master.layers = vec![
        rect("First", 9., 10., 20., 10.),
        rect("Second", 49., 12., 20., 10.),
        rect("Third", 167., 10., 20., 10.),
        rect("Touch", 8., 3., 9., 8.),
    ];
    let issues = check_layout(&p, 2).unwrap();
    for kind in [
        "collision",
        "near_alignment",
        "uneven_spacing",
        "inconsistent_margins",
    ] {
        assert!(
            issues.iter().any(|i| i.kind == kind),
            "missing {kind}: {issues:?}"
        );
    }
    let even = issues
        .iter()
        .find(|i| i.kind == "uneven_spacing")
        .unwrap()
        .fix
        .clone()
        .unwrap();
    even.apply(&mut p).unwrap();
    assert!(
        !check_layout(&p, 2)
            .unwrap()
            .iter()
            .any(|i| i.kind == "uneven_spacing")
    );
}

#[test]
fn centres_group_as_one_item_and_leaves_locked_group_alone() {
    let mut p = page();
    p.master.layers = vec![
        rect("First", 74., 10., 20., 10.),
        rect("Last", 114., 10., 20., 10.),
    ];
    for l in &mut p.master.layers {
        l.group = Some(3)
    }
    let check = |p: &Project| {
        check_layout(p, 2)
            .unwrap()
            .into_iter()
            .find(|i| i.kind == "off_center")
    };
    p.master.layers[0].locked = true;
    assert!(check(&p).unwrap().fix.is_none());
    p.master.layers[0].locked = false;
    check(&p).unwrap().fix.unwrap().apply(&mut p).unwrap();
    assert!(check(&p).is_none());
    assert_eq!(p.master.layers[1].x - p.master.layers[0].x, 40.);
}

#[test]
fn refine_uniform_names_converges_without_changing_an_approval() {
    let mut p = page();
    p.variants[0].name = "Ink".into();
    let mut longer = p.variants[0].clone();
    longer.name = "Extra long specimen".into();
    p.variants.push(longer);
    let mut l = rect("Name", 15., 15., 85., 30.);
    l.kind = LayerKind::text("{name}", 26., false, "center");
    p.master.layers.push(l);
    let report = refine_design(&p, 2).unwrap();
    let fix = report
        .issues
        .iter()
        .find(|i| i.kind == "varying_size")
        .unwrap()
        .fix
        .clone()
        .unwrap();
    assert_eq!(report.dots.len(), 2);
    assert_eq!(
        report.edits[0].call("example")["arguments"]["uniform_size"],
        true
    );
    let original_proof = p.render(0).unwrap();
    p.approve(0).unwrap();
    let frozen = p.approvals.clone();
    fix.apply(&mut p).unwrap();
    assert_eq!(frozen, p.approvals);
    assert_ne!(original_proof, p.render(0).unwrap());
    assert!(refine_design(&p, 2).unwrap().issues.is_empty());
}

#[test]
fn spacing_fix_requires_equal_ink_gaps_on_every_variant() {
    let mut p = page();
    let mut middle = rect("Name", 55., 15., 45., 22.);
    middle.kind = LayerKind::text("{name}", 18., false, "left");
    p.variants[0].name = "i".into();
    let mut long = p.variants[0].clone();
    long.name = "MMMM".into();
    p.variants.push(long);
    p.master.layers = vec![
        rect("Left", 10., 20., 12., 12.),
        middle,
        rect("Right", 150., 20., 12., 12.),
    ];
    let views = measure_layout(&p, None).unwrap();
    assert!(!super::checks::even_on_every_variant(
        &p.master,
        &views,
        &[0, 1, 2],
        false
    ));
}

#[test]
fn inverted_type_measures_the_holes_in_the_finished_band() {
    let mut p: Project =
        serde_json::from_str(include_str!("../../tests/fixtures/knockout.peelwell")).unwrap();
    let views = measure_layout(&p, None).unwrap();
    assert_ne!(views[0].layers[1].ink_dots, views[1].layers[1].ink_dots);
    for view in views {
        let proof = p.render(view.variant).unwrap();
        let mut band = p.clone();
        band.master.layers.pop();
        let mut holes = band.render(view.variant).unwrap();
        for (row, black) in holes.bits.iter_mut().zip(&proof.bits) {
            *row &= !black;
        }
        assert_eq!(view.layers[1].ink_dots, xywh(&holes));
        assert_eq!(
            view.gaps[0].overlap_dots,
            holes.bits.iter().map(|b| b.count_ones()).sum::<u32>()
        );
        assert!(view.gaps[0].backing_clearance_dots.unwrap() >= 2);
    }
    assert!(check_layout(&p, 2).unwrap().is_empty());
    if let LayerKind::Text { align, .. } = &mut p.master.layers[1].kind {
        *align = "left".into();
    }
    arrange::arrange_project(
        &mut p,
        &[1],
        arrange::Operation::Center,
        arrange::Target::Label,
        true,
        0,
    )
    .unwrap();
    let v = measure_layout(&p, Some(0)).unwrap().remove(0);
    assert!(
        (v.layers[1].visual_center.unwrap()[0] - p.master.size_dots().unwrap().0 as f32 / 2.).abs()
            <= 0.5
    );
}

#[test]
fn knockout_clearance_respects_the_backing_contour_and_layer_order() {
    let mut p: Project =
        serde_json::from_str(include_str!("../../tests/fixtures/knockout.peelwell")).unwrap();
    p.variants.truncate(1);
    let threshold = |p: &Project| {
        measure_layout(p, Some(0)).unwrap()[0].gaps[0]
            .backing_clearance_dots
            .unwrap()
    };
    let gap = threshold(&p) as u32;
    assert!(check_layout(&p, gap).unwrap().is_empty());
    assert!(
        check_layout(&p, gap + 1)
            .unwrap()
            .iter()
            .any(|i| i.kind == "edge_clearance" && i.layers == [0, 1])
    );
    let [x, y, w, h] = measure_layout(&p, Some(0)).unwrap()[0].layers[1]
        .ink_dots
        .unwrap();
    let band = &mut p.master.layers[0];
    band.x = x as f32;
    band.y = y as f32;
    band.width = w as f32;
    band.height = h as f32;
    if let LayerKind::Shape { options, .. } = &mut band.kind {
        options.radius = Some(h as f32 / 2.);
    }
    // Even though the rectangles coincide, the first glyph crosses the curved shoulder.
    assert_eq!(threshold(&p), -1);
    assert!(
        check_layout(&p, 0)
            .unwrap()
            .iter()
            .any(|i| i.kind == "edge_clearance")
    );
    p.master.layers.swap(0, 1);
    assert!(
        check_layout(&p, 2)
            .unwrap()
            .iter()
            .any(|i| i.kind == "collision")
    );
}

#[test]
fn text_overflow_tracks_clipped_printer_dots_and_offers_a_verified_fit() {
    let mut project = page();
    project.master.width_mm = 40.;
    let mut text = rect("Use", 10., 10., 360., 29.);
    text.kind = LayerKind::text("KEEP REFRIGERATED", 28.35, false, "left");
    let LayerKind::Text { valign, wrap, .. } = &mut text.kind else {
        unreachable!()
    };
    *valign = "top".into();
    *wrap = crate::Wrap::Wrap;
    project.master.layers = vec![text];

    let line = crate::fonts::face("", 400, false)
        .font
        .horizontal_line_metrics(28.35)
        .unwrap();
    assert!(line.ascent - line.descent > project.master.layers[0].height);
    let mut tall = project.clone();
    tall.master.layers[0].height = 60.;
    assert_eq!(project.render(0).unwrap(), tall.render(0).unwrap());
    let view = measure_layout(&project, Some(0)).unwrap().remove(0);
    assert!(!view.layers[0].text.as_ref().unwrap().overflow);
    assert!(
        !check_layout(&project, 2)
            .unwrap()
            .iter()
            .any(|i| i.kind == "text_overflow")
    );

    project.master.layers[0].height = 12.;
    assert_ne!(project.render(0).unwrap(), tall.render(0).unwrap());
    let view = measure_layout(&project, Some(0)).unwrap().remove(0);
    assert!(view.layers[0].text.as_ref().unwrap().overflow);
    let issue = check_layout(&project, 2)
        .unwrap()
        .into_iter()
        .find(|i| i.kind == "text_overflow")
        .unwrap();
    assert!(issue.actual_dots[3] > 0.);
    let fix = issue.fix.unwrap();
    assert_eq!(
        fix.call("test")["arguments"],
        json!({"path":"test","layer":0,"wrap":"fit","exact_fit":true})
    );
    fix.apply(&mut project).unwrap();
    assert!(
        !measure_layout(&project, Some(0)).unwrap()[0].layers[0]
            .text
            .as_ref()
            .unwrap()
            .overflow
    );
}

fn image_band() -> Project {
    serde_json::from_str(include_str!("../../tests/fixtures/knockout-image.peelwell")).unwrap()
}

/// The band's inverted name box is two dots taller than the band above it and one below,
/// and it predates keeping boxes to their backing: the only finding is that overhang.
fn only_the_overhang(issues: &[Issue]) -> bool {
    issues
        .iter()
        .all(|i| i.kind == "inverted_overhang" && i.actual_dots == [2.] && i.layers == [1])
}

#[test]
fn bitmap_knockouts_measure_clearance_to_ink_including_holes() {
    let mut p = image_band();
    assert!(only_the_overhang(&check_layout(&p, 2).unwrap()));
    for view in measure_layout(&p, None).unwrap() {
        assert_eq!(view.gaps[0].backing_clearance_dots, Some(12));
    }
    assert!(only_the_overhang(&check_layout(&p, 12).unwrap()));
    assert!(
        check_layout(&p, 13)
            .unwrap()
            .iter()
            .any(|i| i.kind == "edge_clearance" && i.layers == [0, 1])
    );

    // Cut a single white dot into the bitmap immediately above the first glyph,
    // then move the hole onto the glyph. The bitmap's outer bounds never move.
    p.variants.truncate(1);
    let (glyphs, _) = draw(
        &mut isolated(&p.master),
        &p.master.layers[1],
        &p.variants[0],
        &Context::now(&p.variants[0]),
    )
    .unwrap();
    let [left, y, right, _] = glyphs.ink_bounds().unwrap();
    let x = (left..=right).find(|&x| glyphs.ink(x, y)).unwrap();
    for (dy, expected_gap) in [(1, 0), (0, -1)] {
        let mut cut = p.clone();
        let band = &mut cut.master.layers[0];
        let LayerKind::Image { logo, .. } = &mut band.kind else {
            unreachable!()
        };
        let (col, row) = (x - band.x as u32, y - band.y as u32 - dy);
        let byte = (row * logo.width.div_ceil(8) + col / 8) as usize;
        std::sync::Arc::make_mut(&mut logo.bits)[byte] &= !(0x80 >> (col % 8));
        let findings = check_layout(&cut, 1).unwrap();
        assert!(
            findings.iter().any(|i| i.kind == "edge_clearance"
                && i.layers == [0, 1]
                && i.actual_dots == [expected_gap as f32]),
            "{findings:?}"
        );
    }
}

#[test]
fn adjoining_layers_back_a_knockout_across_their_seam() {
    let mut p = image_band();
    let band = &mut p.master.layers[0];
    let LayerKind::Image { logo, .. } = &mut band.kind else {
        unreachable!()
    };
    let seam = 208;
    for row in std::sync::Arc::make_mut(&mut logo.bits).chunks_mut(logo.width.div_ceil(8) as usize)
    {
        row[seam / 8..].fill(0);
    }
    let right = rect(
        "Right half",
        band.x + seam as f32,
        band.y,
        band.width - seam as f32,
        band.height,
    );
    p.master.layers.insert(1, right);
    let findings = check_layout(&p, 2).unwrap();
    assert!(
        !findings
            .iter()
            .any(|i| i.layers.contains(&2) && matches!(i.kind, "edge_clearance" | "collision")),
        "{findings:?}"
    );
    p.master.layers[1].hidden = true;
    let findings = check_layout(&p, 0).unwrap();
    assert!(
        findings
            .iter()
            .any(|i| i.kind == "edge_clearance" && i.layers.contains(&2) && i.actual_dots == [-1.])
    );
}

#[test]
fn a_later_knockout_sees_the_holes_in_an_inverted_layer() {
    let mut p = image_band();
    let mut under = p.master.layers[1].clone();
    under.name = "Underprint".into();
    under.x += 2.;
    p.master.layers.insert(1, under);
    let findings = check_layout(&p, 0).unwrap();
    assert!(
        findings
            .iter()
            .any(|i| i.kind == "edge_clearance" && i.layers.contains(&2) && i.actual_dots == [-1.]),
        "{findings:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|i| i.kind == "collision" && i.layers.contains(&2))
    );
}

#[test]
fn a_filled_table_header_backs_inverted_lettering() {
    let mut p = image_band();
    let mut table = crate::tables::Table::new(1, 1).unwrap();
    table.header = true;
    p.master.layers[0].kind = LayerKind::Table { table };
    let views = measure_layout(&p, None).unwrap();
    for view in views {
        assert_eq!(view.gaps[0].backing_clearance_dots, Some(12));
    }
    assert!(only_the_overhang(&check_layout(&p, 2).unwrap()));
}

#[test]
fn a_qr_finder_backs_a_glyph_without_waiving_print_protection() {
    let mut p = image_band();
    p.variants.truncate(1);
    let mut qr = rect("QR", 10., 10., 203., 203.);
    qr.kind = LayerKind::code("A", crate::CodeKind::Qr);
    p.master.layers = vec![qr];
    let proof = p.render(0).unwrap();
    // In a version-one QR, the central square of the first finder covers
    // modules 2..5 beyond the quiet zone. This symbol has seven dots per module.
    let [x, y, _, _] = proof.ink_bounds().unwrap();
    let mut text = rect("Mark", (x + 16) as f32, (y + 16) as f32, 12., 12.);
    text.kind = LayerKind::text("X", 8., false, "center");
    if let LayerKind::Text { invert, .. } = &mut text.kind {
        *invert = true;
    }
    p.master.layers.push(text);
    let view = measure_layout(&p, Some(0)).unwrap().remove(0);
    assert!(view.gaps[0].backing_clearance_dots.is_some_and(|n| n >= 2));
    assert!(check_layout(&p, 2).unwrap().is_empty());
    assert!(p.render(0).unwrap_err().contains("obscures a barcode"));
}

#[test]
fn fractional_boxes_distinguish_the_last_printed_row_from_a_lost_row() {
    let p: Project = serde_json::from_str(include_str!(
        "../../tests/fixtures/fractional-descenders.peelwell"
    ))
    .unwrap();
    let view = measure_layout(&p, Some(0)).unwrap().remove(0);
    for (i, bottom, overflow) in [(1, 0., false), (2, -1., true)] {
        let m = &view.layers[i];
        let text = m.text.as_ref().unwrap();
        assert_eq!(text.size_dots, 47.);
        assert_eq!(text.overflow, overflow);
        assert_eq!(m.box_gaps.unwrap()[3], bottom);
    }
    let issues = check_layout(&p, 2).unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].kind, "text_overflow");
    assert_eq!(issues[0].layers, [2]);
    assert_eq!(issues[0].actual_dots, [0., 0., 0., 1.]);

    // Fixed-size, top-aligned runs keep their baselines when given extra room.
    // The black band covers all three box sizes, so only missing glyph dots can differ.
    let proof = p.render(0).unwrap();
    let mut expanded = p.clone();
    expanded.master.layers[1].height += 4.;
    assert_eq!(expanded.render(0).unwrap(), proof);
    expanded.master.layers[2].height += 1.;
    let reference = expanded.render(0).unwrap();
    let differences: Vec<_> = (0..proof.height)
        .flat_map(|y| (0..proof.width).map(move |x| (x, y)))
        .filter(|&(x, y)| proof.ink(x, y) != reference.ink(x, y))
        .collect();
    assert_eq!(differences.len(), 2);
    assert!(
        differences
            .iter()
            .all(|&(x, y)| x > 240 && y == 172 && proof.ink(x, y))
    );
}

#[test]
fn a_rotated_descender_with_an_unsampled_tail_fits_its_printed_box() {
    let p: Project = serde_json::from_str(include_str!(
        "../../tests/fixtures/fractional-turned-descender.peelwell"
    ))
    .unwrap();
    let mut expanded = p.clone();
    let line = &mut expanded.master.layers[1];
    let (sin, cos) = line.rotation.to_radians().sin_cos();
    // Keep the top-left point fixed while the centre of rotation moves.
    line.height += 4.;
    line.x -= 2. * sin;
    line.y += 2. * (cos - 1.);
    assert_eq!(p.render(0).unwrap(), expanded.render(0).unwrap());

    let view = measure_layout(&p, Some(0)).unwrap().remove(0);
    let text = view.layers[1].text.as_ref().unwrap();
    assert_eq!(text.size_dots, 51.75);
    assert!(!text.overflow);
    assert!(
        view.layers[1]
            .box_gaps
            .unwrap()
            .iter()
            .all(|&gap| gap >= 0.)
    );
    assert!(check_layout(&p, 2).unwrap().is_empty());
}

#[test]
fn fitted_text_from_an_older_file_can_be_fitted_to_its_dots() {
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    // Measured: in a 15-dot box the metrics fit "5 mg" one dot too low.
    let dose: LayerKind = serde_json::from_value(serde_json::json!({
        "type":"text","value":"5 mg","font_size":200.,"align":"center","valign":"middle",
        "bold":false,"invert":true,"wrap":"fit","kerning":true
    }))
    .unwrap();
    p.master.layers = vec![Layer {
        name: "Dose".into(),
        x: 20.3,
        y: 30.6,
        width: 90.,
        height: 15.,
        rotation: 0.,
        locked: false,
        hidden: false,
        group: None,
        kind: dose,
    }];
    let issues = check_layout(&p, 2).unwrap();
    let overflow = issues
        .iter()
        .find(|i| i.kind == "text_overflow")
        .expect("the old fit clips the descender");
    assert_eq!(overflow.fix, Some(Fix::FitText(0)));
    assert_eq!(
        overflow.fix.as_ref().unwrap().call("dose.peelwell")["arguments"]["exact_fit"],
        true
    );
    overflow.fix.clone().unwrap().apply(&mut p).unwrap();
    assert!(matches!(
        p.master.layers[0].kind,
        LayerKind::Text {
            exact_fit: true,
            ..
        }
    ));
    assert!(
        check_layout(&p, 2)
            .unwrap()
            .iter()
            .all(|i| i.kind != "text_overflow")
    );
}
