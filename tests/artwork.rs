//! The artwork view: designs drawn smooth from their original artwork, laid out exactly as
//! their proofs, without changing a single printed dot.

use peelwell::artwork::{self, Artwork};
use peelwell::{CodeKind, ImageSource, Layer, LayerKind, Project, Stock};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

/// A five-pointed star with a hole, as a picture would arrive.
const STAR: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M50 4 61 38 97 38 68 59 79 93 50 72 21 93 32 59 3 38 39 38Z"/><circle cx="50" cy="50" r="7" fill="white"/></svg>"#;

fn layer(name: &str, [x, y, width, height]: [f32; 4], kind: LayerKind) -> Layer {
    Layer::placed(name.into(), [x, y, width, height], kind)
}

/// A free-form label with every kind of artwork: a kept picture, small and large type, a
/// turned badge, outlined text on an arc, shapes, a drawing and a QR code.
fn showcase() -> Project {
    let mut p = Project::demo();
    p.master.renderer = peelwell::RendererRevision::Original;
    p.master.width_mm = 50.0;
    p.master.height_mm = 30.0;
    p.master.imported = Some(Vec::new());
    let source = ImageSource::decode(STAR.as_bytes()).unwrap();
    let (picture, w, h) = peelwell::image_prep::new_image(source, 180., 180.).unwrap();
    let mut badge = layer(
        "Badge",
        [30., 250., 170., 54.],
        LayerKind::text("ORGANIC", 40., true, "center"),
    );
    badge.rotation = -8.;
    let mut arc = LayerKind::text("Since 1987", 26., true, "center");
    if let LayerKind::Text {
        arc: path,
        outline_dots,
        ..
    } = &mut arc
    {
        *path = Some(peelwell::TextArc {
            radius: 70.,
            start_angle: -60.,
            counterclockwise: false,
            inside: false,
        });
        *outline_dots = 2;
    }
    let mut frame = LayerKind::shape("rounded_rect", 3.);
    if let LayerKind::Shape { options, .. } = &mut frame {
        options.pattern = peelwell::shapes::StrokePattern::Dashed;
    }
    p.master.layers = vec![
        layer("Frame", [4., 4., 583., 346.], frame),
        layer("Logo", [24.5, 22.25, w, h], picture),
        layer(
            "Title",
            [230., 24., 340., 80.],
            LayerKind::text("Wildflower Honey", 70., true, "left"),
        ),
        layer(
            "Small",
            [230., 112., 340., 56.],
            LayerKind::text(
                "Raw · unfiltered · 250 g\nBest before 12/2027",
                21.,
                false,
                "left",
            ),
        ),
        layer(
            "QR",
            [440., 200., 128., 128.],
            LayerKind::code("https://example.com/honey", CodeKind::Qr),
        ),
        layer(
            "Drawing",
            [250., 200., 120., 120.],
            LayerKind::Svg {
                artwork: peelwell::svg_artwork::Artwork {
                    svg: STAR.into(),
                    flip_horizontal: false,
                    flip_vertical: false,
                },
            },
        ),
        layer("Seal", [110., 170., 160., 160.], arc),
        badge,
    ];
    p
}

/// The demo label's built-in layout with a kept logo.
fn template() -> Project {
    let mut p = Project::demo();
    p.master.renderer = peelwell::RendererRevision::Original;
    p.master
        .set_logo_source(ImageSource::decode(STAR.as_bytes()).unwrap())
        .unwrap();
    p
}

/// `project` laid out for a 203 dpi printer, keeping its physical size.
fn at_203(mut project: Project) -> Project {
    let model = peelwell::printers::named("B21").unwrap();
    assert_eq!(model.dpi, 203);
    project.master.retarget(&model).unwrap();
    project
}

fn fixture(name: &str) -> Project {
    Project::load(format!("{FIXTURES}/{name}.peelwell")).unwrap()
}

/// Every design these tests draw, by name.
fn designs() -> Vec<(&'static str, Project)> {
    vec![
        ("showcase", showcase()),
        ("showcase-203", fixture("showcase-203")),
        ("template", template()),
        ("pantry-jars", fixture("pantry-jars")),
        ("spice-rack", fixture("spice-rack")),
        ("table-panel", fixture("table-panel")),
        ("elements-v1", fixture("elements-v1")),
    ]
}

#[test]
fn retargeting_scales_outlines_without_changing_saved_designs() {
    let old = fixture("showcase-203");
    let retargeted = at_203(showcase());
    let outline = |doc: &Project| match doc
        .master
        .layers
        .iter()
        .find(|l| l.name == "Seal")
        .unwrap()
        .kind
    {
        LayerKind::Text { outline_dots, .. } => outline_dots,
        _ => unreachable!("Seal is outlined text"),
    };
    assert_eq!(outline(&old), 2);
    assert_eq!(outline(&retargeted), 1);
    assert_ne!(old.render(0).unwrap(), retargeted.render(0).unwrap());
}

/// BLAKE3 of the dots each design's variants printed before the artwork view existed,
/// recorded by the release before it.
const PRINTED: &[(&str, &[&str])] = &[
    (
        "showcase",
        &[
            "51c7975e7861522ea3b780db98d476e6ac3b959b44df430ad8625460c0595534",
            "51c7975e7861522ea3b780db98d476e6ac3b959b44df430ad8625460c0595534",
            "51c7975e7861522ea3b780db98d476e6ac3b959b44df430ad8625460c0595534",
        ],
    ),
    (
        "showcase-203",
        &[
            "9dbf1a7fcf0b3e620bb86b09372e4ad3801a537c3d4a18d96bf815c949f698e9",
            "9dbf1a7fcf0b3e620bb86b09372e4ad3801a537c3d4a18d96bf815c949f698e9",
            "9dbf1a7fcf0b3e620bb86b09372e4ad3801a537c3d4a18d96bf815c949f698e9",
        ],
    ),
    (
        "template",
        &[
            "df4b5c5008995afd268930580a33447b2f6d5c3dcdd73b1e591e7e3a42b5c381",
            "4b007835a68dcce576048bab8d4cfa7dd6c1978be193ce298e7b267c9438359d",
            "ab7254efe248566c73be01becafbfb1b8a3f7e70a2df1c6a21273cae04d8103d",
        ],
    ),
    (
        "pantry-jars",
        &[
            "a4c490f7fa49c5dac7bdff7ce072e3432392c7017851574c15db1e3d3e16a6b8",
            "23ebc6a572c28351bc9b3d23542436f3221ac6e5c1cd8dfb9c2acb476fbe7ecd",
            "c393016111272832377e0da2793b33ec44e877f5590f60b0ee76e97edbf89084",
        ],
    ),
    (
        "spice-rack",
        &[
            "0b3dd88929df82ac5299eec5dc1d84311e88831ac861e4a186034b48320c450a",
            "c00b2e63bff0c163f058a6759bebc8b45123957cab0923041accfbc6958f315e",
            "724dab397254bda16a6705cbb23c25b92f1af61516e387b2fed9b831f0447a15",
            "08f7b3c27fc3f9a1082c70af4a494d020fd98930206a34b94d40a686568454f4",
        ],
    ),
    (
        "table-panel",
        &[
            "17e5a62c59ddee1c393c6488f57edbf6b4336afd4c8921006f0ef590b79fecb8",
            "9c29474070dc1234c70c58171bf017c0625209aacbf2dc708745395290de913a",
        ],
    ),
    (
        "elements-v1",
        &[
            "2b244a439368a1ab39e1eee79416be17bdb77e8ad36cfd8891d545065d487f1e",
            "9e0047a1902901a4ed1603ca89a5ebe7a991034edc1fe9746415f40a83737ee7",
            "438cd050b979136713fe6615ca68ba51480bbb577386bb826f3632fe1fdc0005",
        ],
    ),
];

fn masks(project: &Project) -> Vec<String> {
    (0..project.variants.len())
        .map(|i| {
            blake3::hash(&project.render(i).unwrap().bits)
                .to_hex()
                .to_string()
        })
        .collect()
}

#[test]
fn print_masks_are_byte_identical_with_the_artwork_view() {
    for (name, project) in designs() {
        let before = masks(&project);
        let expected = PRINTED.iter().find(|(n, _)| *n == name).map(|(_, h)| *h);
        assert_eq!(
            Some(
                before
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .as_slice()
            ),
            expected,
            "{name}: the printed dots changed"
        );
        let original = project.clone();
        for i in 0..project.variants.len() {
            project.artwork(i, 2).unwrap();
        }
        assert_eq!(masks(&project), before, "{name}");
        assert_eq!(
            project, original,
            "{name}: drawing the artwork changed the design"
        );
    }
}

#[test]
fn approvals_freeze_the_same_dots_whichever_view_is_drawn() {
    let mut project = showcase();
    project.artwork(0, 3).unwrap();
    project.approve(0).unwrap();
    assert_eq!(project.approvals[0].mask, project.render(0).unwrap());
}

#[test]
fn artwork_is_deterministic() {
    for (name, project) in designs() {
        let first = project.artwork(0, 2).unwrap();
        assert_eq!(project.artwork(0, 2).unwrap(), first, "{name}");
        let (w, h) = project.master.size_dots().unwrap();
        assert_eq!((first.width, first.height), (w * 2, h * 2), "{name}");
        assert_eq!(first.scale, 2);
    }
}

/// The inked area, in dots, where the artwork is at least half ink.
fn artwork_bounds(art: &Artwork) -> Option<[f32; 4]> {
    let mut bounds: Option<[u32; 4]> = None;
    for y in 0..art.height {
        for x in 0..art.width {
            if art.coverage[(y * art.width + x) as usize] >= 128 {
                let b = bounds.get_or_insert([x, y, x, y]);
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
    }
    let s = art.scale as f32;
    bounds.map(|[l, t, r, b]| {
        [
            l as f32 / s,
            t as f32 / s,
            (r + 1) as f32 / s,
            (b + 1) as f32 / s,
        ]
    })
}

#[test]
fn each_layer_lines_up_with_its_dots() {
    const TOLERANCE: f32 = 1.5;
    for full in [showcase(), at_203(showcase())] {
        let dpi = full.master.dpi;
        for keep in 0..full.master.layers.len() {
            let mut one = full.clone();
            for (i, l) in one.master.layers.iter_mut().enumerate() {
                l.hidden = i != keep;
            }
            let name = &one.master.layers[keep].name;
            let [l, t, r, b] = one.render(0).unwrap().ink_bounds().unwrap();
            let printed = [l as f32, t as f32, (r + 1) as f32, (b + 1) as f32];
            let drawn = artwork_bounds(&one.artwork(0, 4).unwrap()).unwrap();
            for (edge, (p, d)) in printed.iter().zip(drawn).enumerate() {
                assert!(
                    (p - d).abs() <= TOLERANCE,
                    "{name} at {dpi} dpi, edge {edge}: dots {printed:?}, artwork {drawn:?}"
                );
            }
        }
    }
}

#[test]
fn thick_table_rules_keep_their_printed_width_in_artwork() {
    let mut project = Project::demo();
    project.master.set_built_in_layout(false).unwrap();
    project.master.width_mm = 10.;
    project.master.height_mm = 10.;
    let mut table = peelwell::tables::Table::new(1, 1).unwrap();
    table.borders.stroke = 32;
    project.master.layers = vec![layer(
        "Border",
        [0., 0., 96., 96.],
        LayerKind::Table { table },
    )];
    let proof = project.render(0).unwrap();
    let drawing = project.artwork(0, 4).unwrap();
    for x in 0..96 {
        let rule = !(32..64).contains(&x);
        assert_eq!(proof.ink(x, 48), rule);
        let pixel = (48 * drawing.width + x) * drawing.scale;
        assert_eq!(drawing.coverage[pixel as usize], if rule { 255 } else { 0 });
    }
}

/// Pixels between paper and ink: the anti-aliased edges.
fn partial(art: &Artwork) -> usize {
    art.coverage
        .iter()
        .filter(|c| (8..248).contains(*c))
        .count()
}

#[test]
fn kept_pictures_draw_smooth_and_bare_dots_draw_as_dots() {
    let mut project = showcase();
    project.master.layers.retain(|l| l.name == "Logo");
    project.master.layers[0].x = 24.;
    project.master.layers[0].y = 22.;
    let smooth = project.artwork(0, 4).unwrap();
    // The star's edge, all round, is shaded rather than stepped.
    assert!(
        partial(&smooth) > 1_000,
        "{} partial pixels",
        partial(&smooth)
    );

    if let LayerKind::Image { source, .. } = &mut project.master.layers[0].kind {
        *source = None;
    }
    let dots = project.artwork(0, 4).unwrap();
    assert_eq!(
        partial(&dots),
        0,
        "a logo kept only as dots is drawn from its dots"
    );
    assert!(project.render(0).unwrap().ink_bounds().is_some());
}

#[test]
fn type_and_vectors_draw_smooth_and_codes_keep_whole_modules() {
    let mut project = showcase();
    project
        .master
        .layers
        .retain(|l| matches!(l.name.as_str(), "Title" | "Drawing"));
    assert!(partial(&project.artwork(0, 4).unwrap()) > 2_000);

    let mut code = showcase();
    code.master.layers.retain(|l| l.name == "QR");
    let art = code.artwork(0, 4).unwrap();
    assert_eq!(partial(&art), 0);
    // Every module is a whole dot: 4 × 4 pixels of one value, where the dots say.
    let mask = code.render(0).unwrap();
    for y in 0..mask.height {
        for x in 0..mask.width {
            let ink = if mask.ink(x, y) { 255 } else { 0 };
            for (dx, dy) in [(0, 0), (3, 3)] {
                assert_eq!(
                    art.coverage[((y * 4 + dy) * art.width + x * 4 + dx) as usize],
                    ink
                );
            }
        }
    }
}

#[test]
fn colours_come_from_the_stock_and_ribbon() {
    let mut project = showcase();
    project.variants[0].stock = Stock::Silver;
    project.variants[0].stock_product = Some(peelwell::stock::Selection {
        id: "paper".into(),
        name: "Blue paper".into(),
        colour: "#6490cf".into(),
    });
    let v = &project.variants[0];
    let art = project.artwork(0, 1).unwrap();
    let rgba = art.colourize(v.paper_rgb(), v.ribbon.rgb());
    let paper = art.coverage.iter().position(|c| *c == 0).unwrap();
    let ink = art.coverage.iter().position(|c| *c == 255).unwrap();
    assert_eq!(rgba[paper * 4..paper * 4 + 3], [0x64, 0x90, 0xcf]);
    assert_eq!(rgba[ink * 4..ink * 4 + 3], v.ribbon.rgb());
}

#[test]
fn large_requests_get_fewer_pixels_to_the_dot() {
    assert_eq!(artwork::fit_scale(591, 354, 4), 4);
    let most = artwork::fit_scale(591, 354, 99);
    assert!(
        most <= artwork::MAX_SCALE
            && u64::from(591 * most) * u64::from(354 * most) <= artwork::MAX_PIXELS
    );
    let big = artwork::fit_scale(2953, 2953, 16);
    assert!(u64::from(2953 * big).pow(2) <= artwork::MAX_PIXELS && big >= 1);
    assert_eq!(artwork::fit_scale(1, 1, 0), 1);
}

#[test]
fn exports_save_a_preview_and_a_contact_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let project = showcase();
    let one = dir.path().join("one.png");
    let art = artwork::save_png(&project, 1, 3, &one).unwrap();
    let decoded = image::open(&one).unwrap().into_rgb8();
    assert_eq!(decoded.dimensions(), (art.width, art.height));
    assert_eq!((art.width, art.height), (591 * 3, 354 * 3));

    let sheet_path = dir.path().join("sheet.png");
    let sheet = artwork::save_sheet(&project, 2, &sheet_path).unwrap();
    assert_eq!(image::open(&sheet_path).unwrap().width(), sheet.width);
    // Three variants, each label at full size with room for its name.
    assert_eq!(sheet.scale, 2);
    let cells = sheet.columns * project.variants.len().div_ceil(sheet.columns as usize) as u32;
    assert!(cells >= 3);
    assert!(sheet.width >= sheet.columns * 591 * 2);

    // The same design makes the same sheet, byte for byte.
    assert_eq!(artwork::sheet(&project, 2).unwrap().rgb, sheet.rgb);
    // The header line is drawn above the first row of labels, in dark ink on the paper.
    let decoded = image::open(&sheet_path).unwrap().into_rgb8();
    // The gap is an eighth of the label's shorter side: 354 dots at 2 pixels each.
    let gap = 354 * 2 / 8;
    let header_ink = (gap..gap * 2)
        .flat_map(|y| (gap..sheet.width / 2).map(move |x| (x, y)))
        .filter(|&(x, y)| decoded.get_pixel(x, y).0[0] < 128)
        .count();
    assert!(header_ink > 50, "header ink {header_ink}");

    let mut empty = project.clone();
    empty.variants.clear();
    assert!(artwork::sheet(&empty, 2).is_err());
}

#[test]
fn incomplete_artwork_never_replaces_an_export() {
    let mut project = Project::demo();
    project.master.layers = vec![layer(
        "Serial",
        [1., 1., 2., 2.],
        LayerKind::code("0123456789012", CodeKind::Qr),
    )];
    project.master.set_built_in_layout(false).unwrap();
    let v = &project.variants[0];
    let context = peelwell::fields::Context::now(v);
    let (w, h) = project.master.size_dots().unwrap();
    // This undrawably small code is outside the second viewport: a pan onto empty
    // stock should neither allocate nor attempt to encode it.
    let empty = artwork::draw_region(
        &project.title,
        &project.master,
        v,
        &context,
        8,
        [12, 12, 20, 20],
    )
    .unwrap();
    assert!(empty.coverage.iter().all(|&p| p == 0));
    let error = artwork::draw_region(
        &project.title,
        &project.master,
        v,
        &context,
        1,
        [0, 0, w, h],
    )
    .unwrap_err();
    assert_eq!(error.matches("Serial:").count(), 1, "{error}");
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("proof.png");
    std::fs::write(&target, b"previous export").unwrap();
    assert!(artwork::save_png(&project, 0, 1, &target).is_err());
    assert!(artwork::save_sheet(&project, 1, &target).is_err());
    assert_eq!(std::fs::read(target).unwrap(), b"previous export");
}

#[test]
fn a_viewport_uses_the_same_samples_as_the_full_artwork() {
    let project = showcase();
    let v = &project.variants[0];
    let context = peelwell::fields::Context::now(v);
    let master = project.fitted_master(&context).unwrap();
    let bounds = [50, 25, 201, 99];
    for scale in [1, 2, 4] {
        let full = project.artwork_at(0, &context, scale).unwrap();
        let region =
            artwork::draw_region(&project.title, &master, v, &context, scale, bounds).unwrap();
        assert_eq!(region.width, (bounds[2] - bounds[0]) * scale);
        assert_eq!(region.height, (bounds[3] - bounds[1]) * scale);
        assert!(region.coverage.iter().any(|&v| v > 0 && v < 255));
        for (y, row) in region
            .coverage
            .chunks_exact(region.width as usize)
            .enumerate()
        {
            let offset = (y + bounds[1] as usize * scale as usize) * full.width as usize
                + (bounds[0] * scale) as usize;
            assert_eq!(row, &full.coverage[offset..offset + row.len()]);
        }
    }
}

#[test]
fn clipped_text_curves_tables_and_templates_keep_their_full_layout() {
    let mut reversed = showcase();
    let badge = reversed.master.layers.last_mut().unwrap();
    if let LayerKind::Text {
        invert,
        knockout_spread,
        ..
    } = &mut badge.kind
    {
        *invert = true;
        *knockout_spread = peelwell::KnockoutSpread::Xy;
    }
    for (project, area) in [
        (reversed, [63, 268, 122, 294]),
        (showcase(), [125, 198, 492, 278]),
        (template(), [111, 40, 258, 143]),
        (fixture("table-panel"), [56, 27, 147, 93]),
    ] {
        let v = &project.variants[0];
        let context = peelwell::fields::Context::now(v);
        let scale = 4;
        let full = project.artwork_at(0, &context, scale).unwrap();
        let master = project.fitted_master(&context).unwrap();
        let patch =
            artwork::draw_region(&project.title, &master, v, &context, scale, area).unwrap();
        let expected: Vec<_> = (area[1] * scale..area[3] * scale)
            .flat_map(|y| {
                &full.coverage[(y * full.width + area[0] * scale) as usize
                    ..(y * full.width + area[2] * scale) as usize]
            })
            .copied()
            .collect();
        assert_eq!(patch.coverage.len(), expected.len());
        assert!(partial(&patch) > 20, "the window should contain ink edges");
        for (index, (&actual, &reference)) in patch.coverage.iter().zip(&expected).enumerate() {
            assert!(
                actual.abs_diff(reference) <= 1,
                "{} at {index}: {actual} vs {reference}",
                project.title
            );
        }
    }
}

#[test]
fn an_eightfold_view_of_a_large_ellipse_matches_the_screen_resolution_curve() {
    let mut p = Project::demo();
    p.master.width_mm = 185.;
    p.master.height_mm = 115.;
    p.master.set_built_in_layout(false).unwrap();
    let mut ellipse = LayerKind::shape("ellipse", 1.);
    if let LayerKind::Shape { filled, .. } = &mut ellipse {
        *filled = true;
    }
    let mut curve = layer("Ellipse", [17.25, 25.5, 2000., 1000.], ellipse);
    for angle in [0_f64, 27.] {
        curve.rotation = angle as f32;
        p.master.layers = vec![curve.clone()];
        let (sin, cos) = angle.to_radians().sin_cos();
        let (cx, cy) = (1017.25, 525.5);
        let (dy, dx) = 34_f64.to_radians().sin_cos();
        let x = (cx + 1000. * dx * cos + 500. * dy * sin) as u32;
        let y = (cy + 1000. * dx * sin - 500. * dy * cos) as u32;
        let bounds = [x - 14, y - 10, x + 14, y + 10];
        let v = &p.variants[0];
        let art = artwork::draw_region(
            &p.title,
            &p.master,
            v,
            &peelwell::fields::Context::now(v),
            8,
            bounds,
        )
        .unwrap();
        let mut partial = 0;
        let mut errors = 0;
        for py in 0..art.height {
            for px in 0..art.width {
                // Sample the analytic ellipse on the 16-pixel-per-dot artwork grid:
                // inverse-rotate each screen sample, then test its fine-pixel centre.
                let mut hits = 0;
                for j in 0..4 {
                    for i in 0..4 {
                        let x = f64::from(bounds[0])
                            + (f64::from(px) + (f64::from(i) + 0.5) / 4.) / 8.
                            - cx;
                        let y = f64::from(bounds[1])
                            + (f64::from(py) + (f64::from(j) + 0.5) / 4.) / 8.
                            - cy;
                        let q = |coord: f64| ((coord * 16.).floor() + 0.5) / 16.;
                        let u = q(cos * x + sin * y) / 1000.;
                        let v = q(-sin * x + cos * y) / 500.;
                        hits += u32::from(u * u + v * v <= 1.);
                    }
                }
                let expected = ((hits * 255 + 8) / 16) as u8;
                let actual = art.coverage[(py * art.width + px) as usize];
                partial += usize::from((1..255).contains(&expected));
                // The compositor uses f32; a sample exactly on an edge can round either way.
                let delta = expected.abs_diff(actual);
                assert!(
                    delta <= 16,
                    "{angle}°, pixel ({px},{py}): {expected} vs {actual}"
                );
                errors += usize::from(delta != 0);
            }
        }
        assert!(partial > 60);
        assert_eq!(errors, 0, "{angle}° edge pixels");
    }
}

#[test]
fn artwork_draws_modules_and_readable_captions_from_the_selected_renderer() {
    let mut p = Project::demo();
    p.master.set_built_in_layout(false).unwrap();
    p.master.label_font = "Inter".into();
    let (w, h) = (300, 70);
    for (kind, value) in [
        (CodeKind::Code128, "Hills-2407"),
        (CodeKind::Gs1DataMatrix, "(01)09501101530003(10)Hills-2407"),
    ] {
        let mut code = LayerKind::code(value, kind);
        if let LayerKind::Code { readable, .. } = &mut code {
            *readable = true;
        }
        p.master.layers = vec![layer("Code", [0., 0., w as f32, h as f32], code)];
        let [original, crisp] = [
            peelwell::RendererRevision::Original,
            peelwell::RendererRevision::Crisp,
        ]
        .map(|revision| {
            p.master.renderer = revision;
            let v = &p.variants[0];
            let art = artwork::draw_region(
                &p.title,
                &p.master,
                v,
                &peelwell::fields::Context::now(v),
                1,
                [0, 0, w, h],
            )
            .unwrap();
            let mask = p.render(0).unwrap();
            let dots: Vec<u8> = (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .map(|(x, y)| if mask.ink(x, y) { 255 } else { 0 })
                .collect();
            assert!(
                dots[..(w * h / 2) as usize].contains(&255),
                "{kind:?} modules"
            );
            assert!(
                dots[(w * (h - 12)) as usize..].contains(&255),
                "{kind:?} caption"
            );
            assert_eq!(art.coverage, dots, "{kind:?}, {revision:?}");
            dots
        });
        assert_eq!(
            original[..(w * h / 2) as usize],
            crisp[..(w * h / 2) as usize],
            "{kind:?} modules"
        );
        assert_ne!(
            original[(w * (h - 12)) as usize..],
            crisp[(w * (h - 12)) as usize..],
            "{kind:?} caption"
        );
    }
}
