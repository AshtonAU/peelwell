//! Native density targets, each approved and counted like a production label.
use crate::{
    KnockoutSpread, Layer, LayerKind, Logo, Mask, Master, PrintMode, Project, RendererRevision,
    Variant,
    fields::{Context, ImageBinding},
    printers::{Direction, Model, Vendor},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub density: u8,
    pub mode: PrintMode,
    // Bind the legend to the original target and native dots. Editing the image or its
    // placement must not create an apparently valid measurement of a different grid.
    signature: String,
}

fn signature(model: &Model, mask: &Mask, density: u8, mode: PrintMode) -> String {
    let mut h = blake3::Hasher::new();
    h.update(model.name.as_bytes());
    h.update(mode.name().as_bytes());
    h.update(&[density]);
    h.update(&mask.width.to_le_bytes());
    h.update(&mask.height.to_le_bytes());
    h.update(&mask.dpi.to_le_bytes());
    h.update(&mask.bits);
    h.finalize().to_hex().to_string()
}

impl Sample {
    pub(crate) fn check(&self, model: &Model, mask: &Mask, mode: PrintMode) -> Result<(), String> {
        model.check_density(self.density)?;
        if self.mode != mode || self.signature != signature(model, mask, self.density, mode) {
            return Err(crate::diag!("validation.chart_changed").into());
        }
        Ok(())
    }
}

fn legend_file(density: u8) -> String {
    format!("D{density}.png")
}

/// The legend image a chart row prints: always the one naming its own density.
pub(crate) fn legend_name(v: &Variant) -> Result<String, String> {
    v.calibration
        .as_ref()
        .map(|sample| legend_file(sample.density))
        .ok_or_else(|| crate::diag!("validation.chart_row").into())
}

/// Whether `master` draws a density chart's legend.
pub(crate) fn draws_legend(master: &Master) -> bool {
    master
        .layers
        .iter()
        .any(|l| matches!(&l.kind, LayerKind::Image { binding: Some(b), .. } if b.calibration))
}

/// Every row of a density chart carries the density its legend names and its job is sent at.
/// Rows added, imported or replaced without one are refused.
pub(crate) fn check_rows(master: &Master, variants: &[Variant]) -> Result<(), String> {
    let chart = draws_legend(master) || variants.iter().any(|v| v.calibration.is_some());
    if chart && variants.iter().any(|v| v.calibration.is_none()) {
        return Err(crate::diag!("validation.chart_row").into());
    }
    Ok(())
}

/// A separate design with one named sample for every density supported by this printer.
pub fn density_sweep(
    source: &Project,
    variant: usize,
    selected_layer: Option<usize>,
    mode: PrintMode,
) -> Result<Project, String> {
    let master = &source.master;
    let model = master
        .printer_model()
        .ok_or(crate::diag!("validation.chart_printer"))?;
    if model.vendor != Vendor::Niimbot
        || !model.printable(true)
        || !model.has_geometry()
        || model.dpi != master.dpi
    {
        return Err(crate::diag!("validation.chart_printer").into());
    }
    mode.check(&model, true)?;
    let (w, h) = master.size_dots()?;
    crate::device::check_fit(&model, w, h).map_err(|e| e.to_string())?;
    let v = source
        .variants
        .get(variant)
        .ok_or(crate::diag!("validation.no_variant"))?;
    let layout = Layout::fit(w, h, model.dpi)?;
    let ctx = Context::now(v);
    let specimens = if let Some(index) = selected_layer {
        let layer = master.layers.get(index).ok_or("Unknown layer.")?;
        if let LayerKind::Text {
            invert: true,
            value,
            ..
        } = &layer.kind
        {
            let mask = source.knockout_letters(variant, index, &ctx)?;
            let text = crate::fields::resolve_layer(value, v, &ctx, master)?;
            selected_specimens(&mask, &text, layout)?
        } else {
            builtin_specimens(layout)?
        }
    } else {
        builtin_specimens(layout)?
    };
    let body = layout.body(model.direction, &specimens)?;
    let (cw, ch) = (body.width, body.height);
    let origin = [(w - cw) / 2, (h - ch) / 2];
    let mut project = Project::demo();
    project.title = format!(
        "{} · {} × {} mm · D{}–{}",
        model.name, master.width_mm, master.height_mm, model.density_min, model.density_max
    );
    project.master.width_mm = master.width_mm;
    project.master.height_mm = master.height_mm;
    project.master.printer = master.printer.clone();
    project.master.dpi = master.dpi;
    project.master.media = master.media;
    project.master.imported = Some(Vec::new());
    project.master.brand = "A".into();
    project.master.footer.clear();
    project.variants.clear();
    let mut headers = std::collections::BTreeMap::new();
    for density in model.density_min..=model.density_max {
        let name = format!("D{density}");
        let header = layout.header(&model, density, mode);
        headers.insert(legend_file(density), logo(header));
        project.variants.push(Variant {
            name,
            calibration: Some(Sample {
                density,
                mode,
                signature: String::new(),
            }),
            stock: v.stock,
            stock_product: v.stock_product.clone(),
            ribbon: v.ribbon,
            ..Default::default()
        });
    }
    let first = headers
        .values()
        .next()
        .ok_or(crate::diag!("validation.chart_printer"))?
        .clone();
    project.master.layers = vec![
        image_layer("1–6 · Pe8 · 0 X Y XY", origin, logo(body), None),
        image_layer(
            "D",
            origin,
            first,
            Some(ImageBinding {
                pattern: "D{density}.png".into(),
                images: headers,
                calibration: true,
            }),
        ),
    ];
    for index in 0..project.variants.len() {
        let mask = project.render_variant(&project.variants[index], &ctx)?;
        if let Some(sample) = &mut project.variants[index].calibration {
            sample.signature = signature(&model, &mask, sample.density, mode);
        }
    }
    project.validate()?;
    Ok(project)
}

fn logo(mask: Mask) -> Logo {
    Logo {
        width: mask.width,
        height: mask.height,
        bits: mask.bits.into(),
    }
}

fn image_layer(name: &str, [x, y]: [u32; 2], logo: Logo, binding: Option<ImageBinding>) -> Layer {
    let mut layer = Layer::placed(
        name.into(),
        [x as f32, y as f32, logo.width as f32, logo.height as f32],
        LayerKind::Image {
            source: None,
            binding,
            logo,
        },
    );
    layer.locked = true;
    layer
}

#[derive(Clone, Copy)]
enum Layout {
    Full,
    Compact,
    FullTall,
    CompactTall,
}
impl Layout {
    fn fit(w: u32, h: u32, dpi: u16) -> Result<Self, String> {
        if dpi >= 300 && w >= 472 && h >= 236 {
            Ok(Self::Full)
        } else if dpi >= 300 && w >= 236 && h >= 320 {
            Ok(Self::FullTall)
        } else if w >= 320 && h >= 160 {
            Ok(Self::Compact)
        } else if w >= 160 && h >= 236 {
            Ok(Self::CompactTall)
        } else {
            Err(crate::diag!("validation.chart_fit").into())
        }
    }
    fn dots(self, full: i32, compact: i32) -> i32 {
        match self {
            Self::Full | Self::FullTall => full,
            Self::Compact | Self::CompactTall => compact,
        }
    }
    fn size(self) -> (u32, u32) {
        match self {
            Self::Full => (472, 236),
            Self::Compact => (320, 160),
            Self::FullTall => (236, 320),
            Self::CompactTall => (160, 236),
        }
    }
    fn header(self, model: &Model, density: u8, mode: PrintMode) -> Mask {
        let mut mask = Mask::blank(self.size().0, self.dots(25, 18) as u32);
        let arrow = match model.direction {
            Direction::Top => 'v',
            Direction::Left => '>',
            Direction::Right => '<',
        };
        let mode = match mode {
            PrintMode::Quality => "BEST",
            PrintMode::Speed => "FAST",
        };
        let mag = if matches!(self, Self::Full) { 2 } else { 1 };
        legend(
            &mut mask,
            [self.dots(12, 8), self.dots(8, 5)],
            mag,
            &format!("A D{density} {mode} {} FEED {arrow}", model.dpi),
        );
        mask
    }

    fn body(self, direction: Direction, specimens: &[Mask]) -> Result<Mask, String> {
        let (w, h) = self.size();
        let mut mask = Mask::blank(w, h);
        let mag = self.dots(2, 1);
        let cell_h = self.dots(18, 12);
        // On a narrow roll, group the lettering and tiles below the type ladder.
        // The glyphs and feed axis keep their production orientation.
        let (cell_x, pitch, cell_w, panel_x, panel_dy) = match self {
            Self::Full => (98, 60, 48, 236, 0),
            Self::Compact => (66, 40, 32, 160, 0),
            Self::FullTall => (80, 25, 21, 8, 92),
            Self::CompactTall => (46, 18, 15, 4, 68),
        };
        for width in crate::units::CHART_WIDTHS {
            let k = i32::from(width);
            let x = cell_x + pitch * (k - 1);
            legend(
                &mut mask,
                [x + (cell_w - 5 * mag) / 2, self.dots(27, 19)],
                mag,
                &k.to_string(),
            );
            for (r, row) in ["X INK", "X GAP", "Y INK", "Y GAP"].into_iter().enumerate() {
                let y = self.dots(46, 31) + self.dots(22, 15) * r as i32;
                if k == 1 {
                    legend(
                        &mut mask,
                        [self.dots(12, 8), y + (cell_h - 7 * mag) / 2],
                        mag,
                        row,
                    );
                }
                let gap = r % 2 == 1;
                if gap {
                    mask.rect(x, y, cell_w, cell_h, true);
                }
                let (width, height) = if (r < 2) != direction.sideways() {
                    (k, self.dots(14, 10))
                } else {
                    (self.dots(36, 24).min(cell_w - 4), k)
                };
                mask.rect(
                    x + (cell_w - width) / 2,
                    y + (cell_h - height) / 2,
                    width,
                    height,
                    !gap,
                );
            }
        }
        let heading_y = self.dots(134, 91);
        for (i, size) in [self.dots(16, 11), self.dots(22, 15), self.dots(28, 19)]
            .into_iter()
            .enumerate()
        {
            let x = self.dots(12, 8) + self.dots(73, 50) * i as i32;
            let width = self.dots(68, 46);
            let h = self.dots(33, 23);
            legend(
                &mut mask,
                [x + (width - 11 * mag) / 2, heading_y],
                mag,
                &size.to_string(),
            );
            let text = type_sample("Pe8", size)?;
            for (y, ink) in [(self.dots(151, 102), true), (self.dots(189, 129), false)] {
                if !ink {
                    mask.rect(x, y, width, h, true);
                }
                stamp(
                    &mut mask,
                    &text,
                    x + (width - text.width as i32) / 2,
                    y + (h - text.height as i32) / 2,
                    ink,
                );
            }
        }
        for (i, (spread, name)) in [
            (KnockoutSpread::None, "0"),
            (KnockoutSpread::X, "X"),
            (KnockoutSpread::Y, "Y"),
            (KnockoutSpread::Xy, "XY"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = panel_x + self.dots(56, 38) * i as i32;
            let y = panel_dy + self.dots(150, 102);
            let (pw, ph) = (self.dots(52, 36), self.dots(44, 30));
            legend(
                &mut mask,
                [
                    x + (pw - (6 * name.len() as i32 - 1) * mag) / 2,
                    heading_y + panel_dy,
                ],
                mag,
                name,
            );
            mask.rect(x, y, pw, ph, true);
            let mut clear = Mask::blank(pw as u32, ph as u32);
            for (j, g) in specimens.iter().enumerate() {
                let slot = self.dots(24, 16);
                let dx = self.dots(4, 2) + j as i32 * slot;
                let dy = ((ph - g.height as i32) / 2).min(self.dots(9, 6));
                stamp(&mut clear, g, dx, dy, true);
            }
            spread.apply(&mut clear, 1);
            stamp(&mut mask, &clear, x, y, false);
            let tile_y = panel_dy + self.dots(198, 136);
            for dy in 0..self.dots(24, 16) {
                for dx in 0..self.dots(32, 22) {
                    let across = if direction.sideways() { dy } else { dx };
                    let along = if direction.sideways() { dx } else { dy };
                    let ink = match i {
                        0 => true,
                        1 => (dx + dy) % 2 == 0,
                        2 => across % 8 < 4,
                        _ => along % 8 < 4,
                    };
                    mask.set(x + dx, tile_y + dy, ink);
                }
            }
        }
        Ok(mask)
    }
}

fn stamp(dest: &mut Mask, source: &Mask, x: i32, y: i32, ink: bool) {
    for b in 0..source.height {
        for a in 0..source.width {
            if source.ink(a, b) {
                dest.set(x + a as i32, y + b as i32, ink);
            }
        }
    }
}

// Draw with room for bearings, then centre the actual ink. A fit-to-panel pass would
// silently change the ppem printed above the specimen.
fn type_sample(text: &str, size: i32) -> Result<Mask, String> {
    let face = crate::fonts::face("Barlow", 700, true);
    let spec = crate::typeset::Spec {
        font: &face.font,
        size: size as f32,
        slanted: true,
        kerning: true,
        letter_spacing: 0.,
        line_height: None,
        wrap: crate::Wrap::Wrap,
        align: "center",
        valign: "middle",
        dropout: face.dropout_control(),
        renderer: RendererRevision::Crisp,
        max_size: crate::typeset::MAX_SIZE,
    };
    let mut mask = Mask::blank(160, 96);
    mask.drawing()
        .text(&[text.chars().collect()], &spec, 0, 0, 160, 96, true)?;
    let [l, t, r, b] = mask.ink_bounds().ok_or("The specimen contains no ink.")?;
    let mut cropped = Mask::blank(r - l + 1, b - t + 1);
    stamp(&mut cropped, &mask, -(l as i32), -(t as i32), true);
    Ok(cropped)
}

fn builtin_specimens(layout: Layout) -> Result<Vec<Mask>, String> {
    ["e", "o"]
        .map(|s| type_sample(s, layout.dots(40, 26)))
        .into_iter()
        .collect()
}

fn selected_specimens(mask: &Mask, text: &str, layout: Layout) -> Result<Vec<Mask>, String> {
    let cells = crate::dotcheck::unpack(mask);
    let mut parts = crate::dotcheck::pieces(
        &cells,
        [mask.width as usize, mask.height as usize],
        true,
        true,
        (layout.dots(23, 16) * layout.dots(42, 28)) as usize,
    );
    parts.sort_by_key(|p| p.bounds[0]);
    let letters: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut choices = Vec::new();
    // Prefer the first e and o when present. For other lettering, keep two native
    // connected strokes with room for a dot of spread, without shrinking them.
    for i in ['e', 'o']
        .into_iter()
        .filter_map(|c| letters.iter().position(|ch| *ch == c))
        .chain(0..parts.len())
    {
        if choices.contains(&i) {
            continue;
        }
        if let Some(part) = parts.get(i) {
            let [l, t, r, b] = part.bounds;
            if (r - l + 1) as i32 <= layout.dots(23, 16)
                && (b - t + 1) as i32 <= layout.dots(42, 28)
            {
                choices.push(i);
                if choices.len() == 2 {
                    break;
                }
            }
        }
    }
    if choices.is_empty() {
        return Err(crate::diag!("validation.chart_specimen").into());
    }
    Ok(choices
        .into_iter()
        .map(|i| {
            let part = &parts[i];
            let [l, t, r, b] = part.bounds;
            let mut glyph = Mask::blank(r - l + 1, b - t + 1);
            for &dot in &part.dots {
                glyph.set(
                    (dot as u32 % mask.width - l) as i32,
                    (dot as u32 / mask.width - t) as i32,
                    true,
                );
            }
            glyph
        })
        .collect())
}

// A small upright dot alphabet keeps thermal legends legible without shaping or antialiasing.
fn legend(mask: &mut Mask, [mut x, y]: [i32; 2], mag: i32, text: &str) {
    for ch in text.chars() {
        let rows = match ch {
            '0' => [14, 17, 19, 21, 25, 17, 14],
            '1' => [4, 12, 4, 4, 4, 4, 14],
            '2' => [14, 17, 1, 2, 4, 8, 31],
            '3' => [30, 1, 1, 14, 1, 1, 30],
            '4' => [2, 6, 10, 18, 31, 2, 2],
            '5' => [31, 16, 16, 30, 1, 1, 30],
            '6' => [14, 16, 16, 30, 17, 17, 14],
            '7' => [31, 1, 2, 4, 8, 8, 8],
            '8' => [14, 17, 17, 14, 17, 17, 14],
            '9' => [14, 17, 17, 15, 1, 1, 14],
            'A' => [14, 17, 17, 31, 17, 17, 17],
            'B' => [30, 17, 17, 30, 17, 17, 30],
            'D' => [30, 17, 17, 17, 17, 17, 30],
            'E' => [31, 16, 16, 30, 16, 16, 31],
            'F' => [31, 16, 16, 30, 16, 16, 16],
            'G' => [14, 17, 16, 23, 17, 17, 14],
            'I' => [14, 4, 4, 4, 4, 4, 14],
            'K' => [17, 18, 20, 24, 20, 18, 17],
            'N' => [17, 25, 25, 21, 19, 19, 17],
            'P' => [30, 17, 17, 30, 16, 16, 16],
            'S' => [15, 16, 16, 14, 1, 1, 30],
            'T' => [31, 4, 4, 4, 4, 4, 4],
            'X' => [17, 17, 10, 4, 10, 17, 17],
            'Y' => [17, 17, 10, 4, 4, 4, 4],
            'v' => [4, 4, 4, 4, 21, 14, 4],
            '>' => [0, 4, 2, 31, 2, 4, 0],
            '<' => [0, 4, 8, 31, 8, 4, 0],
            ' ' => [0; 7],
            _ => unreachable!("the chart uses a fixed legend alphabet"),
        };
        for (dy, row) in rows.into_iter().enumerate() {
            for dx in 0..5 {
                if row & (16 >> dx) != 0 {
                    mask.rect(x + dx * mag, y + dy as i32 * mag, mag, mag, true);
                }
            }
        }
        x += 6 * mag;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::niimbot::{
        session::{Routine, Session},
        simulated::SimulatedPrinter,
    };

    #[test]
    fn ladders_keep_native_widths_and_tiles_at_each_resolution() {
        for (printer, w, h, x0, pitch, cw, y0, row_step, ch) in [
            ("M3", 472, 236, 98, 60, 48, 46, 22, 18),
            ("B21S", 320, 160, 66, 40, 32, 31, 15, 12),
        ] {
            let mut source = Project::demo();
            source
                .master
                .retarget(&crate::printers::named(printer).unwrap())
                .unwrap();
            let chart = density_sweep(&source, 0, None, PrintMode::Quality).unwrap();
            let m = chart.render(0).unwrap();
            assert_eq!((m.width, m.height), (w, h));
            for k in 1..=6 {
                let left = x0 + (k - 1) * pitch;
                for row in 0..4 {
                    let top = y0 + row * row_step;
                    let ink = row % 2 == 0;
                    let hits = if row < 2 {
                        (left..left + cw)
                            .filter(|&x| m.ink(x, top + ch / 2) == ink)
                            .count()
                    } else {
                        (top..top + ch)
                            .filter(|&y| m.ink(left + cw / 2, y) == ink)
                            .count()
                    };
                    assert_eq!(hits, k as usize, "{printer} row {row} at {k} dots");
                }
            }
            for i in 1..chart.variants.len() {
                let m2 = chart.render(i).unwrap();
                let from = (y0 - 2) * w.div_ceil(8);
                assert_ne!(&m.bits[..from as usize], &m2.bits[..from as usize]);
                assert_eq!(&m.bits[from as usize..], &m2.bits[from as usize..]);
            }
        }
    }

    #[test]
    fn selected_letters_keep_their_native_dots_in_all_four_columns() {
        let mut source = Project::demo();
        let mut text = LayerKind::text("L", 20., true, "center");
        if let LayerKind::Text { invert, .. } = &mut text {
            *invert = true;
        }
        source.master.layers = vec![Layer::placed("Specimen".into(), [0., 0., 55., 36.], text)];
        let ctx = Context::now(&source.variants[0]);
        let letters = source.knockout_letters(0, 0, &ctx).unwrap();
        let [left, top, right, bottom] = letters.ink_bounds().unwrap();
        let sheet = density_sweep(&source, 0, Some(0), PrintMode::Quality)
            .unwrap()
            .render(0)
            .unwrap();
        for (panel, dx, dy) in [(236, 0, 0), (292, 1, 0), (348, 0, 1), (404, 1, 1)] {
            for y in 0..44 {
                for x in 0..52 {
                    let clear = (0..=dy).any(|sy| {
                        (0..=dx).any(|sx| {
                            let gx = left as i32 + x - 4 - sx;
                            let gy = top as i32 + y - 9 - sy;
                            gx >= left as i32
                                && gx <= right as i32
                                && gy >= top as i32
                                && gy <= bottom as i32
                                && letters.ink(gx as u32, gy as u32)
                        })
                    });
                    assert_eq!(
                        !sheet.ink(panel + x as u32, 150 + y as u32),
                        clear,
                        "column {panel} at {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn tall_charts_stack_specimens_without_rotating_them_off_the_feed_axis() {
        let mut source = Project::demo();
        source.master.width_mm = 20.;
        source.master.height_mm = 40.;
        let portrait = density_sweep(&source, 0, None, PrintMode::Quality)
            .unwrap()
            .render(0)
            .unwrap();
        // The 236 × 320 chart sits centrally on the 236 × 472 label. The X
        // one-dot stem remains vertical, and the uncompensated tile is below Pe8.
        assert_eq!((portrait.width, portrait.height), (236, 472));
        let mid = 76 + 46 + 9;
        assert_eq!((80..101).filter(|&x| portrait.ink(x, mid)).count(), 1);
        assert!(portrait.ink(8, 76 + 198 + 92));
        let sideways = Layout::CompactTall
            .body(
                Direction::Left,
                &builtin_specimens(Layout::CompactTall).unwrap(),
            )
            .unwrap();
        let y = 31 + 12 / 2;
        assert!(sideways.ink(53, y - 1));
        assert_eq!((31..43).filter(|&r| sideways.ink(53, r)).count(), 1);
        assert_eq!((46..61).filter(|&x| sideways.ink(x, y - 1)).count(), 11);
    }

    #[tokio::test(start_paused = true)]
    async fn each_legend_reaches_the_printer_even_with_a_matching_material_profile() {
        use crate::profiles::{AppliedProfile, MediaProfile, Offset};
        let source = Project::demo();
        let mut p = density_sweep(&source, 0, None, PrintMode::Quality).unwrap();
        // Names are only labels: each legend and job follow the row's own density.
        for (i, v) in p.variants.iter_mut().enumerate() {
            v.name = format!("D{}", 5 - i);
        }
        let profile = MediaProfile {
            printer: "M3".into(),
            stock: source.variants[0].stock,
            ribbon: source.variants[0].ribbon,
            density: 5,
            offset: Offset::default(),
            note: String::new(),
            photo: None,
            measurement: None,
        };
        let model = p.master.printer_model().unwrap();
        let settings =
            AppliedProfile::for_printer(&model, &Default::default(), Some(&profile), Some(4));
        assert_eq!(settings.density, 5);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("comparison.peelwell");
        for density in 1..=5 {
            let id = p.approve(usize::from(density - 1)).unwrap();
            p.reserve_segment(id, 1, None, settings.clone()).unwrap();
            p.save(&path).unwrap();
            let saved = Project::load(&path).unwrap();
            let proof = saved.approvals.last().unwrap();
            assert_eq!(
                (
                    proof.sent,
                    proof.unconfirmed(),
                    proof.segments[0].settings.density
                ),
                (1, 1, density)
            );
            let job = proof.segment_job(1, &settings, false).unwrap();
            let mut session = Session::new(SimulatedPrinter::new("M3", Routine::SelfDescribed));
            crate::device::print_in_session(&mut session, &job, None)
                .await
                .unwrap();
            let wire = session.into_wire();
            assert_eq!(wire.density, Some(density));
            assert_eq!(wire.label_type, Some(1));
            assert!(wire.violations.is_empty(), "{:?}", wire.violations);
            assert_eq!(wire.pages.len(), 1);
            // Read the doubled legend digit back from the decoded wire page.
            let expected = [
                [4, 12, 4, 4, 4, 4, 14],
                [14, 17, 1, 2, 4, 8, 31],
                [30, 1, 1, 14, 1, 1, 30],
                [2, 6, 10, 18, 31, 2, 2],
                [31, 16, 16, 30, 1, 1, 30],
            ][usize::from(density - 1)];
            for (dy, row) in expected.iter().enumerate() {
                for dx in 0..5 {
                    let x = 48 + 2 * dx;
                    assert_eq!(
                        wire.pages[0].rows[8 + 2 * dy][x / 8] & (0x80 >> (x % 8)) != 0,
                        row & (16 >> dx) != 0
                    );
                }
            }
            p.record_confirmed(id, 1).unwrap();
        }
    }

    #[test]
    fn chart_rows_cannot_be_added_or_imported_without_their_own_density() {
        let refused: String = crate::diag!("validation.chart_row").into();
        let mut chart = density_sweep(&Project::demo(), 0, None, PrintMode::Quality).unwrap();
        let before = chart.clone();
        assert_eq!(chart.add_variant("D1".into()), Err(refused.clone()));
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("rows.csv");
        std::fs::write(&csv, "name\nD1\nD2\nD3\nD4\nD5\n").unwrap();
        let mapping = std::collections::BTreeMap::new();
        for replace in [true, false] {
            assert_eq!(
                crate::batch::import_mapped_csv(&mut chart, &csv, &mapping, replace),
                Err(refused.clone())
            );
        }
        assert_eq!(chart, before);

        // A copy keeps the density its legend names.
        let copy = chart.duplicate_variant(0).unwrap();
        let id = chart.approve(copy).unwrap();
        let proof = chart.approvals.iter().find(|a| a.id == id).unwrap();
        assert_eq!(proof.calibration_density, Some(1));
        assert_eq!(proof.mask, chart.render(0).unwrap());

        // A row that lost its identity can't be approved, even when every other row has one.
        let mut stripped = before.clone();
        stripped.variants[0].calibration = None;
        assert_eq!(stripped.approve(1), Err(refused.clone()));
        assert!(stripped.render(0).unwrap_err().contains(&refused));
        stripped
            .variants
            .iter_mut()
            .for_each(|v| v.calibration = None);
        assert_eq!(stripped.approve(0), Err(refused));
    }

    #[test]
    fn edited_chart_or_mode_needs_a_new_target_and_old_designs_have_no_density_override() {
        let mut p = Project::demo();
        let old_id = p.approve(0).unwrap();
        let old = serde_json::to_value(&p).unwrap();
        assert!(old["variants"][0].get("calibration").is_none());
        assert!(old["approvals"][0].get("calibration_density").is_none());
        let copy: Project = serde_json::from_value(old).unwrap();
        assert_eq!(copy.current_approval(0).unwrap().id, old_id);
        assert_eq!(
            copy.approvals[0]
                .job(1, Some(2), Default::default(), false)
                .unwrap()
                .density,
            2
        );
        let mut chart = density_sweep(&p, 0, None, PrintMode::Quality).unwrap();
        assert!(chart.approve_with_mode(0, PrintMode::Speed, true).is_err());
        chart.approve(0).unwrap();
        chart.approvals[0].print_mode = PrintMode::Speed;
        assert!(chart.current_approval(0).is_none());
        chart.master.layers[1].hidden = true;
        assert!(chart.approve(0).is_err());
        p.master.width_mm = 10.;
        assert!(density_sweep(&p, 0, None, PrintMode::Quality).is_err());
    }
}
