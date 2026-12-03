//! Draw an outline on the final printer grid, with its origin relative to the shaped pen.
use crate::{RendererRevision, fonts::Loaded};
use skrifa::{
    GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, HintingInstance, OutlinePen, Target},
};
use zeno::{Command, Origin, PathBuilder};

use std::{cell::RefCell, collections::HashMap};

#[derive(Clone)]
pub(super) struct Stamp {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub dots: Vec<bool>,
}

impl Stamp {
    fn original(face: &Loaded, id: u16, size: f32, dropout: bool) -> Self {
        let (m, coverage) = face.rasterize_indexed(id, size);
        Self {
            left: m.xmin,
            top: m.ymin + m.height as i32,
            width: m.width,
            height: m.height,
            dots: super::glyph_dots(&coverage, m.width, m.height, dropout, super::INK_COVERAGE),
        }
    }

    /// Scan from the first occupied slice so padding introduced by grid fitting is ignored.
    fn slices(&self, transpose: bool) -> Vec<Vec<std::ops::Range<usize>>> {
        let (length, lines, step, stride) = if transpose {
            (self.height, self.width, self.width, 1)
        } else {
            (self.width, self.height, 1, self.width)
        };
        let mut slices = Vec::with_capacity(lines);
        for line in 0..lines {
            let mut spans = Vec::new();
            let mut start = None;
            for pos in 0..=length {
                if pos < length && self.dots[line * stride + pos * step] {
                    start.get_or_insert(pos);
                } else if let Some(first) = start.take() {
                    spans.push(first..pos);
                }
            }
            if !spans.is_empty() || !slices.is_empty() {
                slices.push(spans);
            }
        }
        slices
    }

    fn stem_imbalance(&self, transpose: bool) -> [usize; 2] {
        let mut peak = 0;
        let mut total = 0;
        let slices = self.slices(transpose);
        for rows in slices.windows(3) {
            let runs = rows[0].len();
            if runs < 2 || rows[1].len() != runs || rows[2].len() != runs {
                continue;
            }
            for i in 1..runs {
                let pair = |r: usize| &rows[r][i - 1..=i];
                let follows = |a: usize, b: usize| {
                    pair(a).iter().zip(pair(b)).all(|(above, below)| {
                        above.start.abs_diff(below.start) <= 1 && above.end.abs_diff(below.end) <= 1
                    })
                };
                if !follows(0, 1) || !follows(1, 2) {
                    continue;
                }
                let [a, b, c] =
                    [0, 1, 2].map(|j| rows[j][i - 1].len() as isize - rows[j][i].len() as isize);
                // Count only an imbalance sustained on the same side in all three slices.
                let spread = if a > 0 && b > 0 && c > 0 {
                    a.min(b).min(c) as usize
                } else if a < 0 && b < 0 && c < 0 {
                    a.max(b).max(c).unsigned_abs()
                } else {
                    continue;
                };
                peak = peak.max(spread);
                total += spread;
            }
        }
        [peak, total]
    }

    fn less_even_than(&self, original: &Stamp) -> bool {
        let scores = |s: &Stamp| [false, true].map(|axis| s.stem_imbalance(axis));
        scores(self)
            .into_iter()
            .flatten()
            .zip(scores(original).into_iter().flatten())
            .any(|(hinted, old)| hinted > old)
    }

    /// Match each run in two successive slices against the same straight stretch of outline.
    /// The fine widths are in quarter dots. Taper or a junction ends the comparison.
    fn thins_stem(&self, original: &Stamp, fine: &Stamp) -> bool {
        for transpose in [false, true] {
            let old = original.slices(transpose);
            let new = self.slices(transpose);
            let outline = fine.slices(transpose);
            for (y, (old, new)) in old.windows(2).zip(new.windows(2)).enumerate() {
                let Some(reference) = outline.get(4 * y + 2..=4 * y + 6) else {
                    break;
                };
                let count = old[0].len();
                if old
                    .iter()
                    .chain(new)
                    .chain(reference)
                    .any(|row| row.len() != count)
                {
                    continue;
                }
                for i in 0..count {
                    let widths = [0, 1].map(|r| (old[r][i].len(), new[r][i].len()));
                    if widths.iter().any(|&(a, b)| b >= a) {
                        continue;
                    }
                    if !straight_section(&outline, 4 * y + 2, i) {
                        continue;
                    }
                    if widths.iter().enumerate().all(|(k, &(before, after))| {
                        let row = &reference[k * 4];
                        let width = row[i].len();
                        // Fractional-width parallel stems can round to their existing peer's
                        // thickness. Two stems that both get thinner have no such peer.
                        width > 4 * after
                            && width.abs_diff(4 * before) <= width.abs_diff(4 * after)
                            && !(width < 4 * (after + 1)
                                && (0..count).any(|j| {
                                    old[k][j].len() == after
                                        && new[k][j].len() == after
                                        && row[j].len().abs_diff(width) <= 1
                                }))
                    }) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn topology(&self) -> (usize, usize) {
        crate::dotcheck::glyph_topology(&self.dots, [self.width, self.height])
    }
}

// A straight section spans at least three device dots and twice its own thickness.
// This excludes a short, nearly level portion of a bowl. Allow one fine pixel of
// edge quantization around a line between the endpoints, including an italic slope.
fn straight_section(outline: &[Vec<std::ops::Range<usize>>], first: usize, i: usize) -> bool {
    let width = outline[first][i].len();
    let parallel = |row: &&Vec<std::ops::Range<usize>>| {
        row.len() == outline[first].len() && row[i].len().abs_diff(width) <= 1
    };
    let before = outline[..first].iter().rev().take_while(parallel).count();
    let after = outline[first..].iter().take_while(parallel).count();
    if after < 5 || before + after < (2 * width).max(12) {
        return false;
    }
    let span = &outline[first - before..first + after];
    let start = span[0][i].start as isize;
    let length = span.len() as isize - 1;
    let delta = span[span.len() - 1][i].start as isize - start;
    span.iter().enumerate().all(|(k, row)| {
        ((row[i].start as isize - start) * length - k as isize * delta).abs() <= length
    })
}

struct PrintSize {
    font: [u8; 32],
    ppem: f32,
    hints: HintingInstance,
    dropout: bool,
}

#[derive(Default)]
struct PrintCache {
    size: Option<PrintSize>,
    // A line can alternate faces, and a label can contain several sizes of the same face.
    stamps: HashMap<([u8; 32], u32, u16, bool), Stamp>,
}

// A worker keeps one hinting instance and at most 128 stamps of 4096 dots apiece.
thread_local! { static PRINT_CACHE: RefCell<PrintCache> = RefCell::default(); }

pub(super) fn stamp(
    face: &Loaded,
    id: u16,
    size: f32,
    dropout: bool,
    renderer: RendererRevision,
) -> Result<Stamp, String> {
    // At larger sizes the outline already has enough dots for its stems and counters.
    if renderer == RendererRevision::Original || size > 64. {
        return Ok(Stamp::original(face, id, size, dropout));
    }
    let fingerprint = face.fingerprint();
    let key = (fingerprint, size.to_bits(), id, dropout);
    PRINT_CACHE.with_borrow_mut(|cached| {
        if let Some(stamp) = cached.stamps.get(&key) {
            return Ok(stamp.clone());
        }
        let font = face.outline_font()?;
        let outlines = font.outline_glyphs();
        let current = match &mut cached.size {
            Some(item) if item.font == fingerprint && item.ppem == size => item,
            entry => {
                let hints = HintingInstance::new(
                    &outlines,
                    Size::new(size),
                    LocationRef::default(),
                    Target::Mono,
                )
                .map_err(|e| crate::diag!("glyph.fit_failed", detail = e))?;
                use skrifa::string::StringId;
                let family = [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
                    .into_iter()
                    .find_map(|id| font.localized_strings(id).english_or_first())
                    .map_or_else(String::new, |name| name.to_string());
                let weight = font.attributes().weight.value() as u16;
                entry.insert(PrintSize {
                    dropout: crate::fonts::needs_dropout(&family, weight),
                    font: fingerprint,
                    ppem: size,
                    hints,
                })
            }
        };
        let path = Path::draw(&outlines, id, DrawSettings::hinted(&current.hints, false))?;
        let mut raster = zeno::Mask::new(&path.0);
        let mut area = 0;
        raster.origin(Origin::BottomLeft).inspect(|_, w, h| {
            area = u64::from(w) * u64::from(h);
        });
        if area > u64::from(crate::units::MAX_DOTS) {
            return Err(crate::diag!("glyph.size_limit").into());
        }
        let (coverage, m) = raster.render();
        let (w, h) = (m.width as usize, m.height as usize);
        // Linear area coverage. This cutoff keeps small counters open in either polarity.
        let hinted = Stamp {
            left: m.left,
            top: m.top,
            width: w,
            height: h,
            dots: super::glyph_dots(&coverage, w, h, current.dropout, 145),
        };
        let original = Stamp::original(face, id, size, dropout);
        let stamp = preserve_shape(face, id, size, hinted, original);
        if stamp.dots.len() <= 4096 {
            if cached.stamps.len() == 128 {
                cached.stamps.clear();
            }
            cached.stamps.insert(key, stamp.clone());
        }
        Ok(stamp)
    })
}

// Keep the native pen and baseline. The finer outline only decides between the two stamps.
fn preserve_shape(face: &Loaded, id: u16, size: f32, hinted: Stamp, original: Stamp) -> Stamp {
    if original.width == hinted.width && original.dots == hinted.dots {
        return hinted;
    }
    if hinted.less_even_than(&original) {
        return original;
    }
    let fine = size * 4.;
    let m = face.metrics_indexed(id, fine);
    if m.width.saturating_mul(m.height) > crate::units::MAX_DOTS as usize {
        return original;
    }
    let (_, coverage) = face.rasterize_indexed(id, fine);
    let reference = Stamp {
        width: m.width,
        height: m.height,
        left: m.xmin,
        top: m.ymin + m.height as i32,
        dots: coverage.into_iter().map(|c| c >= 128).collect(),
    };
    let shape = hinted.topology();
    if !hinted.thins_stem(&original, &reference)
        && (shape == original.topology() || shape == reference.topology())
    {
        hinted
    } else {
        original
    }
}

/// Keep native stamps byte-identical. At Artwork sizes a single unhinted glyph can be
/// larger than a whole layer tile. Render its outline on the same glyph grid, clipping
/// to the visible window in pen-relative, y-down coordinates before allocating.
pub(super) fn window_stamp(
    face: &Loaded,
    id: u16,
    size: f32,
    dropout: bool,
    renderer: RendererRevision,
    radius: usize,
    window: impl FnOnce() -> [i32; 4],
) -> Result<Stamp, String> {
    if size <= crate::typeset::MAX_SIZE || renderer != RendererRevision::Original {
        return stamp(face, id, size, dropout, renderer);
    }
    let m = face.metrics_indexed(id, size);
    let area = |w: usize, h: usize| (w + 2 * radius) as u64 * (h + 2 * radius) as u64;
    let [l, t, r, b] = window();
    let halo = radius as i32 + 1;
    let top = -m.ymin - m.height as i32;
    let left = (l - halo).max(m.xmin - 1);
    let top_edge = (t - halo).max(top - 1);
    let right = (r + halo).min(m.xmin + m.width as i32 + 1);
    let bottom = (b + halo).min(-m.ymin + 1);
    if left >= right || top_edge >= bottom {
        return Ok(Stamp {
            left: 0,
            top: 0,
            width: 0,
            height: 0,
            dots: Vec::new(),
        });
    }
    if area(m.width, m.height) <= super::artwork::LAYER_PIXELS {
        return stamp(face, id, size, dropout, renderer);
    }
    let (width, height) = ((right - left) as usize, (bottom - top_edge) as usize);
    if area(width, height) > super::artwork::LAYER_PIXELS {
        return Err(crate::diag!("glyph.size_limit").into());
    }
    let outlines = face.outline_font()?.outline_glyphs();
    let path = Path::draw(
        &outlines,
        id,
        DrawSettings::unhinted(Size::new(size), LocationRef::default()),
    )?;
    let (coverage, _) = zeno::Mask::new(&path.0)
        .origin(Origin::BottomLeft)
        .size(width as u32, height as u32)
        .offset([-left as f32, bottom as f32])
        .render();
    // At these sizes the unhinted outline is resolved many times per printer dot.
    // The coverage threshold has no neighbours and therefore cannot create a tile seam.
    Ok(Stamp {
        left,
        top: -top_edge,
        width,
        height,
        dots: coverage
            .into_iter()
            .map(|v| v >= super::INK_COVERAGE)
            .collect(),
    })
}

struct Path(Vec<Command>);

impl Path {
    fn draw(
        outlines: &skrifa::outline::OutlineGlyphCollection<'_>,
        id: u16,
        settings: DrawSettings<'_>,
    ) -> Result<Self, String> {
        let glyph = outlines
            .get(GlyphId::from(id))
            .ok_or_else(|| crate::diag!("glyph.missing_outline", id = id))?;
        let mut path = Self(Vec::new());
        glyph
            .draw(settings, &mut path)
            .map_err(|e| crate::diag!("glyph.draw_failed", id = id, detail = e))?;
        Ok(path)
    }
}

impl OutlinePen for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((x, y));
    }
    fn quad_to(&mut self, x0: f32, y0: f32, x: f32, y: f32) {
        self.0.quad_to((x0, y0), (x, y));
    }
    fn curve_to(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.curve_to((x0, y0), (x1, y1), (x, y));
    }
    fn close(&mut self) {
        self.0.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_type_across_bundled_faces_preserves_stems_strokes_and_counters() {
        for family in crate::fonts::bundled() {
            for weight in family.weights {
                for italic in [false, true] {
                    let face = crate::fonts::face(&family.name, weight, italic);
                    if face.weight != weight || face.italic != italic {
                        continue; // This family substitutes another face for the requested style.
                    }
                    for dpi in [203., 300.] {
                        for pt in 5..=12 {
                            let size = pt as f32 / 72. * dpi;
                            for c in ('A'..='Z').chain('a'..='z').chain('0'..='9') {
                                let id = face.font.lookup_glyph_index(c);
                                let render = |revision| {
                                    stamp(&face.font, id, size, face.dropout_control(), revision)
                                        .unwrap()
                                };
                                let old = render(RendererRevision::Original);
                                let new = render(RendererRevision::Crisp);
                                if old.width == new.width && old.dots == new.dots {
                                    continue;
                                }
                                let location = || {
                                    format!(
                                        "{} {weight}, italic={italic}, {pt} pt, {dpi} dpi, {c}",
                                        family.name
                                    )
                                };
                                assert!(
                                    !new.less_even_than(&old),
                                    "Stem imbalance at {}",
                                    location()
                                );
                                let (a, b) = (old.topology(), new.topology());
                                let (m, coverage) = face.font.rasterize_indexed(id, 4. * size);
                                let outline = Stamp {
                                    width: m.width,
                                    height: m.height,
                                    left: m.xmin,
                                    top: m.ymin + m.height as i32,
                                    dots: coverage.into_iter().map(|v| v >= 128).collect(),
                                };
                                assert!(
                                    !new.thins_stem(&old, &outline),
                                    "Narrowed stem at {}",
                                    location()
                                );
                                if a != b {
                                    let reference = outline.topology();
                                    assert!(
                                        b.0.abs_diff(reference.0) <= a.0.abs_diff(reference.0)
                                            && b.1.abs_diff(reference.1)
                                                <= a.1.abs_diff(reference.1),
                                        "Shape at {}: {a:?} → {b:?}, reference {reference:?}",
                                        location()
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn two_equally_narrowed_stems_still_lose_weight() {
        let paired = |side: usize, stroke: usize| Stamp {
            left: 0,
            top: side as i32,
            width: side,
            height: side,
            dots: (0..side * side).map(|i| i % (side / 2) < stroke).collect(),
        };
        let old = paired(8, 2);
        let narrow = paired(8, 1);
        assert!(!narrow.less_even_than(&old));
        assert!(narrow.thins_stem(&old, &paired(32, 7)));
        assert!(!narrow.thins_stem(&old, &paired(32, 4)));
        let mut tapered = paired(32, 0);
        for (y, row) in tapered.dots.chunks_mut(32).enumerate() {
            for (x, ink) in row.iter_mut().enumerate() {
                *ink = x % 16 < 12 - y / 3;
            }
        }
        assert!(!narrow.thins_stem(&old, &tapered));
    }

    #[test]
    fn missing_glyph_reports_its_number_in_french() {
        // The active language belongs to the process. Exercise the failure in a fresh one
        // so the other tests can keep checking their English diagnostics concurrently.
        const CHILD: &str = "PEELWELL_TEST_FRENCH_GLYPH";
        if std::env::var_os(CHILD).is_none() {
            let home = tempfile::tempdir().unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "raster::glyph::tests::missing_glyph_reports_its_number_in_french",
                ])
                .env(CHILD, "1")
                .env("HOME", home.path())
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("XDG_STATE_HOME")
                .env_remove("XDG_DATA_HOME")
                .env("PEELWELL_SIMULATED_PRINTER", "ok")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stdout)
            );
            return;
        }
        crate::i18n::apply(Some("fr"));
        let face = crate::fonts::face("", 400, false);
        let error = stamp(&face.font, u16::MAX, 18., false, RendererRevision::Crisp)
            .err()
            .expect("an absent glyph must fail explicitly");
        assert_eq!(error, "Le contour du glyphe 65535 est manquant.");
    }
}
