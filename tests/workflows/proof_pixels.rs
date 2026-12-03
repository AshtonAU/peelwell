use super::*;

/// The same eight-dot motifs straddle tile boundaries when enlarged. In each row group
/// they include an isolated dot, a one-dot hole, a checkerboard and stepped diagonals.
fn sampler_design() -> Project {
    let mut project = Project::demo();
    project.master.imported = Some(vec![]);
    project.master.width_mm = 14.;
    project.master.height_mm = 8.;
    project.variants.truncate(1);
    let (width, height) = project.master.size_dots().unwrap();
    let stride = width.div_ceil(8);
    let motif = [0x80, 0, 0xff, 0xfd, 0xaa, 0x55, 0x33, 0x66];
    let mut bits = (0..height)
        .flat_map(|y| (0..stride).map(move |_| motif[y as usize % motif.len()]))
        .collect::<Vec<u8>>();
    for y in [0, 1, height - 2, height - 1] {
        for x in [0, 1, width - 2, width - 1] {
            let byte = &mut bits[(y * stride + x / 8) as usize];
            let bit = 0x80 >> (x % 8);
            if (x == 0 || x == width - 1) && (y == 0 || y == height - 1) {
                *byte |= bit;
            } else {
                *byte &= !bit;
            }
        }
    }
    let dots = peelwell::Mask {
        dpi: project.master.dpi,
        width,
        height,
        bits,
    };
    place_dots(&mut project, &dots);
    let drawn = project.render(0).unwrap();
    for y in 0..height {
        for x in 0..width {
            assert_eq!(drawn.ink(x, y), dots.ink(x, y));
        }
    }
    project
}

fn place_dots(project: &mut Project, dots: &peelwell::Mask) {
    let (width, height) = (dots.width, dots.height);
    let mut source = peelwell::ImageSource::decode(&dots.png().unwrap()).unwrap();
    // The dot check leaves dithered pictures unmarked, so no warning border covers
    // the source samples. Diffusion of pure black and pure white has zero error.
    source.adjust.dither = peelwell::Dither::FloydSteinberg;
    let (image, w, h) =
        peelwell::image_prep::new_image(source, width as f32, height as f32).unwrap();
    project.master.layers = vec![peelwell::Layer::placed(
        "Dot steps".into(),
        [0., 0., w, h],
        image,
    )];
}

fn set_theme(sandbox: &Sandbox, theme: &str) {
    std::fs::write(
        sandbox.config_dir().join("settings.json"),
        serde_json::json!({"version": 1, "welcome_seen": true, "appearance": theme}).to_string(),
    )
    .unwrap();
}

fn proof_colours(project: &Project, view: &str) -> [[u8; 3]; 2] {
    if view == "dots" {
        [[255; 3], [0; 3]]
    } else {
        [
            project.variants[0].paper_rgb(),
            project.variants[0].ribbon.rgb(),
        ]
    }
}

#[test]
fn print_and_dots_sample_the_printer_mask_at_device_pixel_centres() {
    let project = sampler_design();
    let mask = project.render(0).unwrap();
    let mut cases = vec![
        ("light", "dots", 100, 1.),
        ("dark", "material", 100, 1.25),
        ("light", "material", 200, 2.),
        ("light", "dots", 400, 1.25),
        ("light", "dots", 0, 1.5),
        ("dark", "material", 0, 1.25),
    ];
    for theme in ["light", "dark"] {
        for view in ["material", "dots"] {
            for percent in [100, 200, 400] {
                cases.push((theme, view, percent, 1.5));
            }
        }
    }
    for (theme, view, percent, dpr) in cases {
        let sandbox = Sandbox::new();
        set_theme(&sandbox, theme);
        let path = sandbox.save("steps.peelwell", &project);
        let mut steps = vec![
            serde_json::json!({"t":0.4,"key":"open"}),
            serde_json::json!({"t":0.7,"type":"file-dialog","path":path}),
            serde_json::json!({"t":1.0,"key":format!("view-{view}")}),
            serde_json::json!({"t":1.2,"key":"edge-guide"}),
        ];
        if percent != 0 {
            steps.extend([
                serde_json::json!({"t":1.4,"key":"canvas-zoom-fit"}),
                serde_json::json!({"t":1.7,"key":format!("zoom-{}",percent.min(200))}),
            ]);
            if percent == 400 {
                steps.push(serde_json::json!({"t":1.9,"key":"canvas-zoom-in"}));
            }
            steps.push(
                serde_json::json!({"t":2.1,"type":"wheel","key":"stage-area","dx":11.25,"dy":6.5}),
            );
        }
        steps.push(serde_json::json!({"t":2.4,"key":"canvas-rulers"}));
        steps.push(serde_json::json!({"t":2.8,"type":"mark","name":"settled"}));
        let (tree, screen) = sandbox.capture(
            &serde_json::to_string(&steps).unwrap(),
            "settled",
            "1281x801",
            dpr,
        );
        let dpr = f64::from(dpr);
        let rect = |key: &str| {
            let node = element(&tree, key).unwrap();
            std::array::from_fn::<_, 4, _>(|i| node["rect"][i].as_f64().unwrap() * dpr)
        };
        let paper = rect("canvas-proof-pixels");
        // The image layer covers the label. Its interactive rectangle must move and
        // zoom with those dots, including after a fractional pan.
        assert_eq!(rect("canvas-layer-0"), paper);
        let [px, py, pw, ph] = paper;

        let extent = [pw.round() as u32, ph.round() as u32];
        // Rune's tree reports the presented window rectangle, including the pan.
        let origin = [(px + 0.5).floor(), (py + 0.5).floor()];
        for axis in 0..2 {
            let key = format!("tick-{axis}-10");
            let tick = rect(&key)[axis];
            let dots = [mask.width, mask.height][axis];
            let mm: f64 = text_at(&tree, &format!("mm-{axis}-10")).parse().unwrap();
            let expected = origin[axis]
                + mm * f64::from(mask.dpi) / 25.4 * f64::from(extent[axis]) / f64::from(dots);
            // A ruler line and a dot boundary both round to the device grid.
            assert!(
                (tick - expected).abs() <= 0.05,
                "{key} at {tick}, expected {expected}"
            );
        }
        if percent != 0 {
            assert_eq!(
                extent,
                [mask.width * percent / 100, mask.height * percent / 100]
            );
        }
        let colours = proof_colours(&project, view);
        assert_samples(
            &screen,
            &mask,
            origin,
            extent,
            colours,
            &format!("{theme} {view} {percent}% DPR {dpr}"),
        );
    }
}

fn assert_samples(
    screen: &image::RgbImage,
    mask: &peelwell::Mask,
    origin: [f64; 2],
    [w, h]: [u32; 2],
    colours: [[u8; 3]; 2],
    context: &str,
) {
    let mut count = [0; 2];
    for y in 0..h {
        let row = ((f64::from(y) + 0.5) * f64::from(mask.height) / f64::from(h)).floor() as u32;
        for x in 0..w {
            let col = ((f64::from(x) + 0.5) * f64::from(mask.width) / f64::from(w)).floor() as u32;
            let ink = usize::from(mask.ink(col, row));
            count[ink] += 1;
            let pixel = screen
                .get_pixel(origin[0] as u32 + x, origin[1] as u32 + y)
                .0;
            assert_eq!(
                pixel, colours[ink],
                "{context} at {x},{y}, source {col},{row}, origin {origin:?}"
            );
        }
    }
    assert!(count.iter().all(|&n| n > 1_000));
}

#[test]
fn order_samples_the_frozen_approval_from_every_design_view() {
    let mut project = sampler_design();
    let id = project.approve(0).unwrap();
    let approval = &project.approvals[0];
    for view in ["artwork", "material", "dots"] {
        let sandbox = Sandbox::new();
        let path = sandbox.save("order.peelwell", &project);
        let steps = format!(
            r#"[{},{{"t":1.0,"key":"view-{view}"}},{{"t":1.4,"key":"order"}},{{"t":1.5,"type":"mark","name":"opened"}}]"#,
            open(&path)
        );
        let (tree, screen) = sandbox.capture(&steps, "opened", "1440x900", 1.);
        assert!(shows_text(
            &tree,
            &peelwell::t!("order.inspector.approved_proof", id = id)
        ));
        let rect = element(&tree, "order-preview/pixels").unwrap();
        let [x, y, w, h] = std::array::from_fn(|i| rect["rect"][i].as_f64().unwrap().round());
        assert_samples(
            &screen,
            &approval.mask,
            [x, y],
            [w as u32, h as u32],
            [approval.paper_rgb(), approval.ribbon.rgb()],
            view,
        );
    }
}

#[test]
fn pointer_hits_start_at_the_first_painted_pixel_of_a_partial_layer() {
    for (zoom, dpr) in [
        ("fit", 1.5),
        ("panned", 1.25),
        ("narrow", 1.),
        ("rotated", 1.),
    ] {
        let mut project = Project::demo();
        project.master.imported = Some(vec![]);
        let bounds = if matches!(zoom, "narrow" | "rotated") {
            project.master.width_mm = 1.;
            project.master.height_mm = 100.;
            [0., 600., project.master.size_dots().unwrap().0 as f32, 300.]
        } else {
            project.master.width_mm = 36.;
            project.master.height_mm = 19.;
            [68., 83., 160., 60.]
        };
        project.master.layers = vec![peelwell::Layer::placed(
            "Rectangle".into(),
            bounds,
            peelwell::LayerKind::Shape {
                shape: "rect".into(),
                filled: true,
                stroke: 1.,
                options: Default::default(),
            },
        )];
        let sandbox = Sandbox::new();
        if zoom == "rotated" {
            project.master.layers[0].rotation = 15.;
        }
        let path = sandbox.save("pointer.peelwell", &project);
        let mut setup = format!(
            r#"{},{{"t":1.0,"key":"view-dots"}},{{"t":1.2,"key":"edge-guide"}}"#,
            open(&path)
        );
        if zoom != "fit" {
            setup += r#",{"t":1.4,"key":"canvas-zoom-fit"},{"t":1.6,"key":"zoom-100"}"#;
        }
        if matches!(zoom, "narrow" | "rotated") {
            for n in 0..5 {
                setup.push_str(&format!(
                    r#",{{"t":{},"key":"canvas-zoom-out"}}"#,
                    1.9 + n as f32 * 0.2
                ));
            }
        } else if zoom == "panned" {
            setup += r#",{"t":1.9,"type":"wheel","key":"stage-area","dx":11.25,"dy":6.5}"#;
        }

        // Locate the transition on the actual framebuffer, independently of the hit box.
        let (tree, screen) = sandbox.capture(
            &format!(r#"[{setup},{{"t":3.1,"type":"mark","name":"ready"}}]"#),
            "ready",
            "1281x801",
            dpr,
        );
        let paper = element(&tree, "canvas-proof-pixels").unwrap();
        let [left, top, w, h] = std::array::from_fn(|i| {
            (paper["rect"][i].as_f64().unwrap() * f64::from(dpr)).round() as u32
        });
        if matches!(zoom, "narrow" | "rotated") {
            assert_eq!([w, h], [1, 12]);
        }
        let x = left + w / 3;
        let y = (top + 1..top + h)
            .find(|y| {
                screen.get_pixel(x, *y).0 == [0; 3] && screen.get_pixel(x, *y - 1).0 == [255; 3]
            })
            .expect("first printed row");
        for (row, selected) in [(y - 1, false), (y, true)] {
            let at_x = (f64::from(x) + 0.5) / f64::from(dpr);
            let at_y = (f64::from(row) + 0.5) / f64::from(dpr);
            let script = format!(
                r#"[{setup},{{"t":3.1,"type":"click","x":{at_x},"y":{at_y}}},{{"t":3.5,"type":"mark","name":"click"}}]"#
            );
            let (tree, _) = sandbox.capture(&script, "click", "1281x801", dpr);
            assert_eq!(
                element(&tree, "canvas-handles").is_some(),
                selected,
                "{zoom} at {x},{row} (paper {left},{top} {w}x{h})"
            );
            if selected && zoom == "rotated" {
                // Project the lower right corner in dot space, independently of the handle layout.
                let paper = element(&tree, "canvas-proof-pixels").unwrap();
                let grip = element(&tree, "resize-1-1").unwrap();
                let (sin, cos) = 15_f64.to_radians().sin_cos();
                let corner = [6. + 6. * cos - 150. * sin, 750. + 6. * sin + 150. * cos];
                let dots = project.master.size_dots().unwrap();
                for axis in 0..2 {
                    let start = paper["rect"][axis].as_f64().unwrap();
                    let extent = paper["rect"][axis + 2].as_f64().unwrap();
                    let expected =
                        start + corner[axis] * extent / f64::from([dots.0, dots.1][axis]);
                    let centre = grip["rect"][axis].as_f64().unwrap()
                        + grip["rect"][axis + 2].as_f64().unwrap() / 2.;
                    assert!(
                        (centre - expected).abs() < 0.05,
                        "rotated handle axis {axis}: {centre}, expected {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn oversized_proofs_match_the_mask_to_every_visible_edge() {
    for checker in [false, true] {
        let mut project = Project::demo();
        project.master.imported = Some(vec![]);
        project.master.width_mm = 40.;
        project.master.height_mm = 30.;
        project.variants.truncate(1);
        project.variants[0].stock = peelwell::Stock::White;
        let (width, height) = project.master.size_dots().unwrap();
        let mask = peelwell::Mask {
            width,
            height,
            dpi: project.master.dpi,
            bits: (0..height)
                .flat_map(|y| {
                    let row = if checker {
                        [0xaa, 0x55][y as usize % 2]
                    } else {
                        0
                    };
                    std::iter::repeat_n(row, width.div_ceil(8) as usize)
                })
                .collect(),
        };
        place_dots(&mut project, &mask);
        let mask = project.render(0).unwrap();
        assert_eq!(
            mask.ink(width / 2, height / 2) != mask.ink(width / 2 + 1, height / 2),
            checker
        );
        for theme in ["dark", "light"] {
            for view in ["material", "dots"] {
                let sandbox = Sandbox::new();
                set_theme(&sandbox, theme);
                let path = sandbox.save("oversized.peelwell", &project);
                let script = format!(
                    r#"[{},{{"t":1.0,"key":"view-{view}"}},{{"t":1.2,"key":"edge-guide"}},{{"t":1.4,"key":"canvas-zoom-fit"}},{{"t":1.6,"key":"zoom-200"}},{{"t":1.8,"key":"canvas-zoom-in"}},{{"t":2.2,"type":"mark","name":"shown"}}]"#,
                    open(&path)
                );
                let (tree, screen) = sandbox.capture(&script, "shown", "1440x900", 1.);
                let rect = |key| {
                    let el = element(&tree, key).unwrap();
                    std::array::from_fn(|i| el["rect"][i].as_f64().unwrap().round() as i32)
                };
                let [x, y, w, h] = rect("canvas-proof-pixels");
                let [left, top, sw, sh] = rect("stage-area");
                assert_eq!([w, h], [width as i32 * 4, height as i32 * 4]);
                assert!(left >= x && top >= y && left + sw <= x + w && top + sh <= y + h);
                let colours = proof_colours(&project, view);
                for sy in top..top + sh {
                    for sx in left..left + sw {
                        let ink = mask.ink(((sx - x) / 4) as u32, ((sy - y) / 4) as u32);
                        assert_eq!(
                            screen.get_pixel(sx as u32, sy as u32).0,
                            colours[usize::from(ink)],
                            "{theme} {view} checker={checker} at {sx},{sy}"
                        );
                    }
                }
            }
        }
    }
}
