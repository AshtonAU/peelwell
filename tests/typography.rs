//! Label type through the public model: a specimen of every bundled family at label sizes, at
//! 203 and 300 dpi, held to recorded ink counts so a change to how type turns into dots shows
//! up here; and the text settings as a design file stores and draws them.
//!
//! Set `PEELWELL_SPECIMEN_DIR` to also write the specimens as PNGs, one pixel per dot.

use peelwell::{Layer, LayerKind, Mask, Project, Wrap, fonts};

const MM_PER_INCH: f32 = 25.4;

fn dots(mm: f32, dpi: u16) -> f32 {
    mm * f32::from(dpi) / MM_PER_INCH
}

/// A free-form design `width_mm` by `height_mm` at `dpi` with `layers`, in millimetres.
fn design(width_mm: f32, height_mm: f32, dpi: u16, layers: Vec<Layer>) -> Project {
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.width_mm = width_mm;
    p.master.height_mm = height_mm;
    p.master.dpi = dpi;
    p.master.printer = Some(if dpi == 203 { "D110" } else { "M3" }.into());
    p.master.layers = layers;
    p
}

fn text_layer(name: &str, x: f32, y: f32, w: f32, h: f32, value: &str, size: f32) -> Layer {
    Layer::placed(
        name.into(),
        [x, y, w, h],
        LayerKind::text(value, size, false, "left"),
    )
}

fn set(layer: &mut Layer, f: impl FnOnce(&mut LayerKind)) {
    f(&mut layer.kind);
}

/// Points as dots at `dpi`.
fn pt(points: f32, dpi: u16) -> f32 {
    points / 72. * f32::from(dpi)
}

/// One block per bundled family: its name at 9 pt bold, a pangram at 12 pt, and a line of
/// small print at 8, 7 and 6 pt. Each block is 19 mm tall.
fn specimen(dpi: u16) -> (Project, Vec<(String, [f32; 4])>) {
    let block = dots(19., dpi);
    let margin = dots(3., dpi);
    let width = dots(72., dpi) - 2. * margin;
    let mut layers = Vec::new();
    let mut blocks = Vec::new();
    for (i, family) in fonts::BUNDLED.iter().enumerate() {
        let top = margin + i as f32 * block;
        let lines: [(&str, f32, bool, f32); 5] = [
            (family.name, 9., true, 0.),
            ("Hamburgefonstiv 0123", 12., false, dots(3.6, dpi)),
            (
                "8 pt Lot 2026-11 · Exp 04/27 · 10 mg/mL",
                8.,
                false,
                dots(9.4, dpi),
            ),
            (
                "7 pt Store below 25 °C. Keep sealed.",
                7.,
                false,
                dots(12.6, dpi),
            ),
            (
                "6 pt KEEP REFRIGERATED — not for resale",
                6.,
                false,
                dots(15.4, dpi),
            ),
        ];
        for (j, (value, points, bold, offset)) in lines.into_iter().enumerate() {
            let size = pt(points, dpi);
            let mut l = text_layer(
                &format!("{} {j}", family.name),
                margin,
                top + offset,
                width,
                (size * 1.3).ceil(),
                value,
                size,
            );
            set(&mut l, |k| {
                if let LayerKind::Text {
                    font,
                    bold: b,
                    valign,
                    ..
                } = k
                {
                    *font = family.name.into();
                    *b = bold;
                    *valign = "top".into();
                }
            });
            layers.push(l);
        }
        blocks.push((
            family.name.to_string(),
            [0., top, dots(72., dpi), top + block],
        ));
    }
    let height = 3. + fonts::BUNDLED.len() as f32 * 19. + 3.;
    (design(72., height, dpi, layers), blocks)
}

/// Ink dots and the inked box inside `[left, top, right, bottom)`.
fn ink_in(mask: &Mask, area: [f32; 4]) -> (usize, Option<[u32; 4]>) {
    let [l, t, r, b] = area.map(|v| v.round().max(0.) as u32);
    let mut count = 0;
    let mut bounds: Option<[u32; 4]> = None;
    for y in t..b.min(mask.height) {
        for x in l..r.min(mask.width) {
            if mask.ink(x, y) {
                count += 1;
                bounds = Some(match bounds {
                    None => [x, y, x, y],
                    Some([bl, bt, br, bb]) => [bl.min(x), bt.min(y), br.max(x), bb.max(y)],
                });
            }
        }
    }
    (count, bounds)
}

#[test]
fn the_specimen_keeps_its_dots() {
    let mut got = Vec::new();
    for dpi in [203, 300] {
        let (mut project, blocks) = specimen(dpi);
        project.master.renderer = peelwell::RendererRevision::Original;
        assert_eq!(project.master.missing_fonts(), Vec::<String>::new());
        let mask = project.render(0).unwrap();
        if let Some(dir) = std::env::var_os("PEELWELL_SPECIMEN_DIR") {
            mask.save_png(std::path::Path::new(&dir).join(format!("specimen-{dpi}.png")))
                .unwrap();
        }
        for (family, area) in blocks {
            let (count, bounds) = ink_in(&mask, area);
            let [l, t, r, b] = bounds.unwrap_or_else(|| panic!("{family} at {dpi} dpi is blank"));
            got.push(format!(
                "{family} | {dpi} | {count} | {l} {} {r} {}",
                t - area[1].round() as u32,
                b - area[1].round() as u32
            ));
        }
    }
    let expected: Vec<&str> = include_str!("fixtures/specimen-ink.txt")
        .lines()
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(got, expected, "the specimen now draws:\n{}", got.join("\n"));
}

/// The rows of `mask` with ink, grouped into bands of consecutive rows: one per line of text.
fn line_bands(mask: &Mask) -> usize {
    let mut bands = 0;
    let mut inked = false;
    for y in 0..mask.height {
        let row = (0..mask.width).any(|x| mask.ink(x, y));
        if row && !inked {
            bands += 1;
        }
        inked = row;
    }
    bands
}

#[test]
fn wrapped_text_draws_several_lines_inside_its_box() {
    let dpi = 300;
    let mut l = text_layer(
        "Care",
        dots(2., dpi),
        dots(2., dpi),
        dots(36., dpi),
        dots(16., dpi),
        "Keep refrigerated after opening and use within six weeks",
        pt(12., dpi),
    );
    let one_line = design(40., 20., dpi, vec![l.clone()]).render(0).unwrap();
    assert_eq!(line_bands(&one_line), 1);
    for mode in [Wrap::Wrap, Wrap::Fit] {
        set(&mut l, |k| {
            if let LayerKind::Text { wrap, .. } = k {
                *wrap = mode;
            }
        });
        let mask = design(40., 20., dpi, vec![l.clone()]).render(0).unwrap();
        assert!(line_bands(&mask) >= 2, "{mode:?}");
        let [left, top, right, bottom] = mask.ink_bounds().unwrap();
        assert!(left as f32 >= l.x - 1. && right as f32 <= l.x + l.width + 1.);
        assert!(top as f32 >= l.y - 1. && bottom as f32 <= l.y + l.height + 1.);
    }
    // Explicit line breaks draw as lines in every mode.
    set(&mut l, |k| {
        if let LayerKind::Text { value, wrap, .. } = k {
            *value = "Lot 12\nExp 04/27\nKeep cool".into();
            *wrap = Wrap::Shrink;
        }
    });
    assert_eq!(
        line_bands(&design(40., 20., dpi, vec![l]).render(0).unwrap()),
        3
    );
}

#[test]
fn letter_spacing_spreads_the_ink() {
    let dpi = 300;
    let mut l = text_layer("Code", 10., 10., 600., 60., "BATCH 42", 40.);
    set(&mut l, |k| {
        if let LayerKind::Text { wrap, .. } = k {
            *wrap = Wrap::Wrap;
        }
    });
    let width = |l: &Layer| {
        let [left, _, right, _] = design(60., 10., dpi, vec![l.clone()])
            .render(0)
            .unwrap()
            .ink_bounds()
            .unwrap();
        right - left
    };
    let plain = width(&l);
    set(&mut l, |k| {
        if let LayerKind::Text { letter_spacing, .. } = k {
            *letter_spacing = 5.;
        }
    });
    // Seven gaps between eight characters, five dots each, give or take rounding.
    let spaced = width(&l);
    assert!(
        (spaced as i64 - plain as i64 - 35).abs() <= 1,
        "{plain} → {spaced}"
    );
}

#[test]
fn a_missing_installed_font_draws_in_the_default_family() {
    let dpi = 300;
    let mut l = text_layer("Name", 10., 10., 400., 60., "Lot 42", 40.);
    let default = design(40., 10., dpi, vec![l.clone()]).render(0).unwrap();
    set(&mut l, |k| {
        if let LayerKind::Text { font, .. } = k {
            *font = "Fictional Grotesk Pro".into();
        }
    });
    let project = design(40., 10., dpi, vec![l]);
    assert_eq!(project.master.missing_fonts(), ["Fictional Grotesk Pro"]);
    assert!(
        project
            .master
            .missing_fonts_warning()
            .unwrap()
            .contains("drawn in Barlow Semi Condensed")
    );
    // The design still opens and draws, in the stated fallback.
    assert_eq!(project.render(0).unwrap().bits, default.bits);
    // It can't be approved until the font is back or replaced.
    let mut project = project;
    let e = project.approve(0).unwrap_err();
    assert!(e.contains("Fictional Grotesk Pro"), "{e}");
}

#[test]
fn text_settings_survive_a_save_and_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("type.peelwell");
    let mut l = text_layer("Care", 10., 10., 400., 120., "Line one\nLine two", 30.);
    set(&mut l, |k| {
        if let LayerKind::Text {
            font,
            weight,
            italic,
            align,
            letter_spacing,
            line_height,
            wrap,
            uppercase,
            stacked,
            ..
        } = k
        {
            *font = "Source Serif 4".into();
            *weight = Some(600);
            *italic = true;
            *align = "justify".into();
            *letter_spacing = -1.5;
            *line_height = Some(1.25);
            *wrap = Wrap::Fit;
            *uppercase = true;
            *stacked = false;
        }
    });
    let mut project = design(40., 15., 300, vec![l]);
    project.master.label_font = "Oswald".into();
    project.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    for field in [
        "\"font\":\"Source Serif 4\"",
        "\"weight\":600",
        "\"letter_spacing\":-1.5",
        "\"line_height\":1.25",
        "\"wrap\":\"fit\"",
        "\"uppercase\":true",
        "\"kerning\":true",
        "\"label_font\":\"Oswald\"",
    ] {
        assert!(text.contains(field), "{field} in {text}");
    }
    assert!(
        !text.contains("\"stacked\""),
        "defaults stay out of the file"
    );
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded.master, project.master);
    assert_eq!(loaded.render(0).unwrap(), project.render(0).unwrap());
}

#[test]
fn decorated_ink_keeps_the_frozen_proof() {
    let layer = text_layer("Effects", 12., 12., 230., 100., "M M", 52.);
    let mut project = design(40., 18., 300, vec![layer]);
    project.approve(0).unwrap();
    let original = project.approvals[0].mask.clone();
    let mut proofs = vec![original.bits.clone()];
    for (u, s, w, h) in [
        (true, false, 0, false),
        (false, true, 0, false),
        (false, false, 2, false),
        (false, false, 2, true),
    ] {
        if let LayerKind::Text {
            underline,
            strikethrough,
            outline_dots,
            hollow,
            ..
        } = &mut project.master.layers[0].kind
        {
            (*underline, *strikethrough, *outline_dots, *hollow) = (u, s, w, h);
        }
        let dots = project.render(0).unwrap().bits;
        assert!(!proofs.contains(&dots));
        proofs.push(dots);
    }
    // Solid outlines contain both the original and the hollow perimeter.
    for ((base, solid), ring) in proofs[0].iter().zip(&proofs[3]).zip(&proofs[4]) {
        assert_eq!(base | ring, *solid);
    }
    let path = tempfile::tempdir().unwrap();
    let file = path.path().join("effects.peelwell");
    project.save(&file).unwrap();
    let reopened = Project::load(file).unwrap();
    assert_eq!(reopened.approvals[0].mask, original);
    assert_eq!(reopened.render(0).unwrap().bits, proofs[4]);
}

#[test]
fn each_span_setting_changes_ink_and_clearing_it_restores_the_label() {
    use peelwell::TextSpan;
    let layer = text_layer("Roast", 4., 4., 310., 95., "Café Reserve", 37.);
    let mut project = design(45., 15., 300, vec![layer]);
    let plain = project.render(0).unwrap().bits;
    let range = TextSpan {
        start: 5,
        end: 12,
        ..TextSpan::default()
    };
    for styled in [
        TextSpan {
            weight: Some(700),
            ..range
        },
        TextSpan {
            italic: Some(true),
            ..range
        },
        TextSpan {
            font_size: Some(26.),
            ..range
        },
        TextSpan {
            underline: Some(true),
            ..range
        },
    ] {
        let LayerKind::Text { spans, .. } = &mut project.master.layers[0].kind else {
            unreachable!()
        };
        *spans = vec![styled];
        assert_ne!(project.render(0).unwrap().bits, plain, "{styled:?}");
    }
    let LayerKind::Text { spans, .. } = &mut project.master.layers[0].kind else {
        unreachable!()
    };
    spans.clear();
    assert_eq!(project.render(0).unwrap().bits, plain);
}

/// The same label at two pitches. Matching pairs exercise the same glyph stamps in both
/// polarities. The last pair shrinks a line with a separate weight on the slash.
fn small_specimen(dpi: u16, renderer: peelwell::RendererRevision) -> Project {
    let w = dots(40., dpi).round();
    let band = dots(4., dpi).round();
    let mut layers = Vec::new();
    for (row, (value, bold, italic, em)) in [
        ("HHHH Ilmn B8O0e", false, false, 2.),
        ("SAMPLE 0808", true, false, 1.5),
        ("SUNRISE / TYPE", true, true, 1.5),
        ("Gardening implements / 25 g", true, true, 5.),
    ]
    .into_iter()
    .enumerate()
    {
        for invert in [false, true] {
            let mut l = text_layer(
                "Type",
                0.,
                (2 * row + usize::from(invert)) as f32 * band,
                w,
                band,
                value,
                dots(em, dpi),
            );
            if let LayerKind::Text {
                bold: b,
                italic: i,
                invert: rev,
                spans,
                ..
            } = &mut l.kind
            {
                *b = bold;
                *i = italic;
                *rev = invert;
                if row == 3 {
                    spans.push(
                        serde_json::from_value(
                            serde_json::json!({"start":21,"end":22,"weight":600}),
                        )
                        .unwrap(),
                    );
                }
            }
            layers.push(l);
        }
    }
    let mut p = design(40., 8. * band * MM_PER_INCH / f32::from(dpi), dpi, layers);
    p.master.renderer = renderer;
    p
}

#[test]
fn small_type_packed_golden_images() {
    use peelwell::RendererRevision::{Crisp, Original};
    for (renderer, revision) in [(Original, "original"), (Crisp, "crisp")] {
        for dpi in [203, 300] {
            let mask = small_specimen(dpi, renderer).render(0).unwrap();
            let band = mask.height / 8;
            for pair in 0..4 {
                for y in pair * 2 * band..(pair * 2 + 1) * band {
                    for x in 0..mask.width {
                        assert_ne!(
                            mask.ink(x, y),
                            mask.ink(x, y + band),
                            "{x},{y} at {dpi} dpi ({revision})"
                        );
                    }
                }
            }
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("tests/fixtures/type-{revision}-{dpi}.png"));
            let image = image::open(path).unwrap().into_luma8();
            assert_eq!(image.dimensions(), (mask.width, mask.height));
            for (x, y, pixel) in image.enumerate_pixels() {
                assert_eq!(
                    pixel[0],
                    if mask.ink(x, y) { 0 } else { 255 },
                    "{x},{y} at {dpi} dpi ({revision})"
                );
            }
        }
    }
}

#[test]
fn lowercase_stems_stay_even_at_203_dpi_in_both_polarities() {
    use peelwell::RendererRevision::{Crisp, Original};
    for revision in [Original, Crisp] {
        let mask = small_specimen(203, revision).render(0).unwrap();
        for invert in [false, true] {
            let offset = if invert { mask.height / 8 } else { 0 };
            for y in 17..=20 {
                for (box_x, expected) in [(47..58, &[2, 2, 2][..]), (59..66, &[2, 2][..])] {
                    let row: Vec<_> = box_x.map(|x| mask.ink(x, y + offset) != invert).collect();
                    let widths: Vec<_> = row
                        .split(|&on| !on)
                        .filter(|s| !s.is_empty())
                        .map(<[bool]>::len)
                        .collect();
                    assert_eq!(widths, expected, "{revision:?} at y={y}, inverted={invert}");
                }
            }
        }
    }
}

#[test]
fn small_italic_capitals_keep_their_stems_and_open_counter() {
    use peelwell::RendererRevision::{Crisp, Original};
    let dpi = 203;
    for revision in [Original, Crisp] {
        for invert in [false, true] {
            for letter in ["T", "L", "P"] {
                let mut layer = text_layer("Type", 0., 0., 32., 24., letter, 12.18);
                if let LayerKind::Text {
                    font,
                    weight,
                    italic,
                    invert: reverse,
                    ..
                } = &mut layer.kind
                {
                    *font = "Barlow".into();
                    *weight = Some(700);
                    *italic = true;
                    *reverse = invert;
                }
                let mut p = design(
                    32. * MM_PER_INCH / 203.,
                    24. * MM_PER_INCH / 203.,
                    dpi,
                    vec![layer],
                );
                p.master.renderer = revision;
                let m = p.render(0).unwrap();
                let rows: Vec<Vec<bool>> = (0..m.height)
                    .map(|y| {
                        (0..m.width)
                            .map(|x| m.ink(x, y) != invert)
                            .collect::<Vec<_>>()
                    })
                    .filter(|row| row.iter().any(|&dot| dot))
                    .collect();
                let widths: Vec<_> = rows
                    .iter()
                    .map(|row| row.iter().filter(|&&dot| dot).count())
                    .collect();
                match letter {
                    "T" => assert_eq!(&widths[2..], &[2, 2, 2, 2, 1, 2, 2]),
                    "L" => assert_eq!(&widths[..7], &[1, 2, 2, 2, 2, 2, 2]),
                    _ => {
                        let counter: usize = rows
                            .iter()
                            .map(|row| {
                                let first = row.iter().position(|&dot| dot).unwrap();
                                let last = row.iter().rposition(|&dot| dot).unwrap();
                                row[first..=last].iter().filter(|&&dot| !dot).count()
                            })
                            .sum();
                        assert_eq!(counter, if revision == Original { 4 } else { 5 });
                    }
                }
            }
        }
    }
}
