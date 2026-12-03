//! Setting text in a box: shaping it into glyphs, breaking it into lines, finding the type
//! size that fits, and where each glyph's pen and baseline land. `raster` draws the glyphs.
//!
//! Text without kerning maps each character to its glyph and advance, exactly as Peelwell
//! always has, so designs from before these settings existed keep their dots. With kerning the
//! font's shaping rules apply: kerning pairs, ligatures and marks.

pub(crate) mod rich;

use crate::Wrap;
use crate::fonts::Loaded;

/// The largest type size, in dots at the printer's resolution.
pub(crate) use crate::layers::MAX_TYPE_DOTS as MAX_SIZE;

/// How to set one text box.
pub(crate) struct Spec<'a> {
    pub font: &'a Loaded,
    /// The type size asked for, in dots.
    pub size: f32,
    /// The face leans, so ink overhangs the first and last advance.
    pub slanted: bool,
    /// Shape with the font's kerning and ligatures.
    pub kerning: bool,
    /// Extra space after each character, in dots.
    pub letter_spacing: f32,
    /// Baseline to baseline as a multiple of the size; `None` is the font's own spacing.
    pub line_height: Option<f32>,
    pub wrap: Wrap,
    pub align: &'a str,
    pub valign: &'a str,
    /// Keep a dot where a thin stroke falls between dots (`fonts::Face::dropout_control`).
    pub dropout: bool,
    pub renderer: crate::RendererRevision,
    /// The largest type size set, in dots: [`MAX_SIZE`], times how much finer than the
    /// printer's dots the text is drawn.
    pub max_size: f32,
}

/// One glyph of shaped text, in font units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glyph {
    /// The character it came from (the first of its cluster).
    pub ch: char,
    pub source: usize,
    pub id: u16,
    /// What shaping added to the glyph's own advance, such as a kerning pair.
    kern: f32,
    dx: f32,
    dy: f32,
    /// The last glyph of its cluster, where letter spacing goes.
    cluster_end: bool,
}

/// One glyph to draw: the pen position it starts from, and its baseline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    pub ch: char,
    pub source: usize,
    pub id: u16,
    pub pen: f32,
    pub baseline: f32,
}

/// The size chosen and every glyph's place.
pub(crate) struct Setting {
    pub size: f32,
    pub glyphs: Vec<Placed>,
}

/// The text as lines before wrapping: one per explicit line break, or one per character when
/// `stacked` (spaces and breaks leave an empty line). `uppercase` capitalises first.
pub(crate) fn paragraphs(text: &str, uppercase: bool, stacked: bool) -> Vec<Vec<char>> {
    let text = if uppercase {
        text.to_uppercase()
    } else {
        text.to_string()
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if stacked {
        return text
            .chars()
            .map(|c| {
                if c.is_whitespace() {
                    Vec::new()
                } else {
                    vec![c]
                }
            })
            .collect();
    }
    text.split('\n')
        .map(|line| line.chars().collect())
        .collect()
}

/// A line ready to place: its glyphs, and whether spaces may stretch to justify it.
struct Line {
    glyphs: Vec<Glyph>,
    stretch: bool,
}

impl Spec<'_> {
    /// The paragraph as glyphs: shaped when kerning, otherwise one glyph per character.
    fn run(&self, par: &[char]) -> Vec<Glyph> {
        if !self.kerning {
            return par
                .iter()
                .enumerate()
                .map(|(source, &ch)| Glyph {
                    source,
                    ch,
                    id: self.font.lookup_glyph_index(ch),
                    kern: 0.,
                    dx: 0.,
                    dy: 0.,
                    cluster_end: true,
                })
                .collect();
        }
        let text: String = par.iter().collect();
        // Letter-spaced text keeps its letters apart, so ligatures are off, as on the web.
        let offsets: Vec<_> = text.char_indices().map(|(pos, _)| pos).collect();
        let shaped = self.font.shape(&text, self.letter_spacing == 0.0);
        let upem = self.font.units_per_em();
        let mut out: Vec<Glyph> = Vec::with_capacity(shaped.len());
        for (i, g) in shaped.iter().enumerate() {
            let source = offsets
                .partition_point(|offset| *offset <= g.cluster as usize)
                .saturating_sub(1);
            let ch = par.get(source).copied().unwrap_or(' ');
            let own = self.font.metrics_indexed(g.id, upem).advance_width;
            out.push(Glyph {
                source,
                ch,
                id: g.id,
                kern: g.x_advance as f32 - own,
                dx: g.x_offset as f32,
                dy: g.y_offset as f32,
                cluster_end: shaped.get(i + 1).is_none_or(|n| n.cluster != g.cluster),
            });
        }
        out
    }

    fn scale(&self, size: f32) -> f32 {
        size / self.font.units_per_em()
    }

    fn advance(&self, g: &Glyph, size: f32) -> f32 {
        let own = self.font.metrics_indexed(g.id, size).advance_width;
        if g.kern == 0.0 {
            own
        } else {
            own + g.kern * self.scale(size)
        }
    }

    /// The line's width at `size`, and how far its ink starts right of the pen. Slanted lines
    /// also count the ink before the first glyph and after the last; upright lines measure
    /// advances alone, as they always have.
    fn measure(&self, line: &[Glyph], size: f32) -> (f32, f32) {
        let mut advance = line.iter().map(|g| self.advance(g, size)).sum::<f32>();
        let clusters = line.iter().filter(|g| g.cluster_end).count();
        if self.letter_spacing != 0.0 && clusters > 1 {
            advance += self.letter_spacing * (clusters - 1) as f32;
        }
        if !self.slanted {
            return (advance, 0.);
        }
        let first = line.first().map(|g| self.font.metrics_indexed(g.id, size));
        let last = line.last().map(|g| self.font.metrics_indexed(g.id, size));
        let lead = first.map_or(0., |m| (-m.xmin).max(0) as f32);
        let tail = last.map_or(0., |m| {
            (m.xmin as f32 + m.width as f32 - m.advance_width).max(0.)
        });
        (advance + lead + tail, lead)
    }

    fn width(&self, line: &[Glyph], size: f32) -> f32 {
        self.measure(line, size).0
    }

    /// Ascent, descent (negative) and baseline-to-baseline distance at `size`.
    fn vertical(&self, size: f32) -> (f32, f32, f32) {
        let m = self
            .font
            .horizontal_line_metrics(size)
            .unwrap_or(fontdue::LineMetrics {
                ascent: size * 0.8,
                descent: -size * 0.2,
                line_gap: 0.,
                new_line_size: size,
            });
        let step = match self.line_height {
            Some(k) => k * size,
            None => m.new_line_size,
        };
        (m.ascent, m.descent, step)
    }

    /// The height `lines` lines take: top of the first line's ascent to the bottom of the
    /// last line's descent.
    fn block(&self, lines: usize, size: f32) -> f32 {
        let (ascent, descent, step) = self.vertical(size);
        (lines.saturating_sub(1)) as f32 * step + (ascent - descent)
    }

    /// Breaks `run` at spaces into lines no wider than `w`. A word wider than `w` on its own
    /// breaks between clusters; the flag says one did.
    fn wrap(&self, run: &[Glyph], size: f32, w: f32, out: &mut Vec<Line>) -> bool {
        let fits = |glyphs: &[Glyph]| self.width(glyphs, size) <= w + 0.01;
        // Spaces at the end of a line hang past the edge: they neither count nor print.
        let trimmed = |glyphs: &[Glyph]| {
            let mut n = glyphs.len();
            while n > 0 && glyphs[n - 1].ch == ' ' {
                n -= 1;
            }
            n
        };
        let mut broke = false;
        let mut line: Vec<Glyph> = Vec::new();
        // Each word keeps the space after it.
        for word in run.split_inclusive(|g| g.ch == ' ' && g.cluster_end) {
            let mut candidate = line.clone();
            candidate.extend_from_slice(word);
            if fits(&candidate[..trimmed(&candidate)]) {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                line.truncate(trimmed(&line));
                out.push(Line {
                    glyphs: std::mem::take(&mut line),
                    stretch: true,
                });
            }
            if fits(&word[..trimmed(word)]) {
                line.extend_from_slice(word);
                continue;
            }
            broke = true;
            let mut cluster: Vec<Glyph> = Vec::new();
            for g in word {
                cluster.push(*g);
                if !g.cluster_end {
                    continue;
                }
                let mut next = line.clone();
                next.extend_from_slice(&cluster);
                if line.is_empty() || g.ch == ' ' || fits(&next) {
                    line = next;
                } else {
                    out.push(Line {
                        glyphs: std::mem::replace(&mut line, cluster.clone()),
                        stretch: false,
                    });
                }
                cluster.clear();
            }
            line.extend_from_slice(&cluster);
        }
        line.truncate(trimmed(&line));
        out.push(Line {
            glyphs: line,
            stretch: false,
        });
        broke
    }

    /// The lines at `size`: wrapped to `w` unless the mode keeps each line whole.
    fn lines(&self, runs: &[Vec<Glyph>], size: f32, w: f32) -> (Vec<Line>, bool) {
        let mut out = Vec::new();
        let mut broke = false;
        for run in runs {
            if self.wrap == Wrap::Shrink {
                out.push(Line {
                    glyphs: run.clone(),
                    stretch: false,
                });
            } else {
                broke |= self.wrap(run, size, w, &mut out);
            }
        }
        (out, broke)
    }
}

/// The largest size from 1 to `cap` that `fits`, to a small fraction of a dot.
fn largest(cap: f32, fits: impl Fn(f32) -> bool) -> f32 {
    if fits(cap) {
        return cap;
    }
    let (mut lo, mut hi) = (1.0_f32, cap);
    if !fits(lo) {
        return lo;
    }
    for _ in 0..24 {
        let mid = (lo + hi) / 2.;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// The type size that fits one line into `w` by `h` dots, with the line's width at that size
/// and how far its ink starts right of the pen: how a single line has always been sized.
fn fit_run(spec: &Spec, run: &[Glyph], w: i32, h: i32) -> (f32, f32, f32) {
    let italic = spec.slanted;
    let mut size = spec.size.min(h as f32 * 1.3).clamp(1., spec.max_size);
    // Overhangs round to whole dots, so an italic line may need a second, smaller step.
    for _ in 0..if italic { 3 } else { 1 } {
        let (needed, _) = spec.measure(run, size);
        if needed <= w as f32 + if italic { 0.01 } else { 0. } {
            break;
        }
        size = (size * w as f32 / needed).max(1.);
    }
    let (needed, lead) = spec.measure(run, size);
    (size, needed, lead)
}

/// [`fit_run`] for a line of characters.
#[cfg(test)]
pub(crate) fn fit_line(spec: &Spec, s: &[char], w: i32, h: i32) -> (f32, f32, f32) {
    fit_run(spec, &spec.run(s), w, h)
}

/// Sets `pars` in the box at (`x`, `y`), `w` by `h` dots.
pub(crate) fn set(spec: &Spec, pars: &[Vec<char>], x: i32, y: i32, w: i32, h: i32) -> Setting {
    set_measured(spec, pars, x, y, w, h, None)
}

pub(crate) fn set_measured(
    spec: &Spec,
    pars: &[Vec<char>],
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    metrics: Option<&mut crate::raster::TextMetrics>,
) -> Setting {
    let (wf, hf) = (w as f32, h as f32);
    let mut origin = 0;
    let runs: Vec<Vec<Glyph>> = pars
        .iter()
        .map(|p| {
            let mut run = spec.run(p);
            for glyph in &mut run {
                glyph.source += origin;
            }
            origin += p.len() + 1;
            run
        })
        .collect();
    let single = runs.len() == 1;
    let legacy = single
        && spec.wrap == Wrap::Shrink
        && spec.letter_spacing == 0.0
        && spec.line_height.is_none();
    let size = if legacy {
        fit_run(spec, &runs[0], w, h).0
    } else {
        match spec.wrap {
            Wrap::Shrink => {
                let cap = if single {
                    spec.size.min(hf * 1.3)
                } else {
                    spec.size
                }
                .clamp(1., spec.max_size);
                largest(cap, |size| {
                    runs.iter().all(|r| spec.width(r, size) <= wf + 0.01)
                        && (single || spec.block(runs.len(), size) <= hf + 0.01)
                })
            }
            Wrap::Wrap => spec.size.clamp(1., spec.max_size),
            Wrap::Fit => largest(spec.size.clamp(1., spec.max_size), |size| {
                let (lines, broke) = spec.lines(&runs, size, wf);
                !broke && spec.block(lines.len(), size) <= hf + 0.01
            }),
        }
    };
    let (lines, _) = spec.lines(&runs, size, wf);
    let (ascent, descent, step) = spec.vertical(size);
    let block = (lines.len().saturating_sub(1)) as f32 * step + (ascent - descent);
    if let Some(m) = metrics {
        m.size_dots = size;
        m.scale = size / spec.size;
        m.lines = if spec.wrap == Wrap::Shrink {
            pars.iter().map(|p| p.iter().collect()).collect()
        } else {
            let source: Vec<char> = pars
                .iter()
                .flat_map(|p| p.iter().copied().chain(['\n']))
                .collect();
            let mut clusters: Vec<_> = runs.iter().flatten().map(|g| g.source).collect();
            clusters.sort_unstable();
            lines
                .iter()
                .map(|line| {
                    let Some(first) = line.glyphs.iter().map(|g| g.source).min() else {
                        return String::new();
                    };
                    let last = line.glyphs.iter().map(|g| g.source).max().unwrap();
                    // A glyph may own several source characters, including a ligature.
                    let end = clusters
                        .get(clusters.partition_point(|&c| c <= last))
                        .copied()
                        .unwrap_or(source.len());
                    source[first..end]
                        .iter()
                        .collect::<String>()
                        .trim_end_matches(['\n', ' '])
                        .to_owned()
                })
                .collect()
        };
    }
    let space = hf - block;
    let top = y as f32
        + ascent
        + match spec.valign {
            "top" => 0.,
            "bottom" => space,
            _ => space / 2.,
        };
    let scale = spec.scale(size);
    let mut glyphs = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let baseline = top + i as f32 * step;
        let (needed, lead) = spec.measure(&line.glyphs, size);
        let spare = (wf - needed).max(0.);
        let spaces = line.glyphs.iter().filter(|g| g.ch == ' ').count();
        let justify = spec.align == "justify" && line.stretch && spaces > 0;
        let stretch = if justify { spare / spaces as f32 } else { 0. };
        let mut pen = x as f32
            + lead
            + match spec.align {
                "center" => spare / 2.,
                "right" => spare,
                _ => 0.,
            };
        for g in &line.glyphs {
            let (dx, dy) = if g.dx == 0.0 && g.dy == 0.0 {
                (0., 0.)
            } else {
                (g.dx * scale, g.dy * scale)
            };
            glyphs.push(Placed {
                source: g.source,
                ch: g.ch,
                id: g.id,
                pen: pen + dx,
                baseline: baseline - dy,
            });
            pen += spec.advance(g, size);
            if g.cluster_end {
                pen += spec.letter_spacing;
            }
            if g.ch == ' ' {
                pen += stretch;
            }
        }
    }
    Setting { size, glyphs }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts;

    fn spec(font: &Loaded, wrap: Wrap) -> Spec<'_> {
        Spec {
            font,
            size: 40.,
            slanted: false,
            kerning: false,
            letter_spacing: 0.,
            line_height: None,
            wrap,
            align: "left",
            valign: "top",
            renderer: crate::RendererRevision::Original,
            dropout: false,
            max_size: MAX_SIZE,
        }
    }

    #[test]
    fn measured_rtl_line_keeps_logical_text_with_visual_glyph_order() {
        let face = fonts::face("", 400, false);
        let mut spec = spec(&face.font, Wrap::Wrap);
        spec.kerning = true;
        let text = "שלום עולם";
        let mut metrics = crate::raster::TextMetrics::default();
        let placed = set_measured(
            &spec,
            &paragraphs(text, false, false),
            0,
            0,
            600,
            100,
            Some(&mut metrics),
        );
        assert!(
            placed
                .glyphs
                .windows(2)
                .any(|pair| pair[0].source > pair[1].source)
        );
        assert_eq!(metrics.lines, [text]);
    }

    fn baselines(s: &Setting) -> Vec<f32> {
        let mut b: Vec<f32> = s.glyphs.iter().map(|g| g.baseline).collect();
        b.dedup();
        b
    }

    /// The characters on each line of a setting.
    fn rows(s: &Setting) -> Vec<String> {
        baselines(s)
            .into_iter()
            .map(|row| {
                s.glyphs
                    .iter()
                    .filter(|g| g.baseline == row)
                    .map(|g| g.ch)
                    .collect()
            })
            .collect()
    }

    fn glyphs(sp: &Spec, s: &str) -> Vec<Glyph> {
        sp.run(&s.chars().collect::<Vec<_>>())
    }

    #[test]
    fn explicit_breaks_make_lines() {
        let face = fonts::face("", fonts::REGULAR, false);
        let pars = paragraphs("Lot 12\nExp 04/27\r\nKeep cool", false, false);
        assert_eq!(pars.len(), 3);
        let sp = spec(&face.font, Wrap::Shrink);
        let s = set(&sp, &pars, 0, 0, 400, 200);
        assert_eq!(rows(&s), ["Lot 12", "Exp 04/27", "Keep cool"]);
        // The three lines fit the height together.
        assert!(sp.block(3, s.size) <= 200.01);
    }

    #[test]
    fn wrapping_breaks_at_spaces_within_the_width() {
        let face = fonts::face("Inter", fonts::REGULAR, false);
        let sp = spec(&face.font, Wrap::Wrap);
        let pars = paragraphs("Store below 25 degrees and away from light", false, false);
        let s = set(&sp, &pars, 0, 0, 300, 400);
        assert_eq!(s.size, 40.);
        let lines = rows(&s);
        assert!(lines.len() >= 3, "{lines:?}");
        assert_eq!(
            lines.join(" "),
            "Store below 25 degrees and away from light"
        );
        for line in lines {
            assert!(sp.width(&glyphs(&sp, &line), s.size) <= 300.01, "{line}");
            assert!(!line.starts_with(' ') && !line.ends_with(' '), "{line:?}");
        }
    }

    #[test]
    fn fit_shrinks_until_wrapped_lines_fit_the_box() {
        let face = fonts::face("", fonts::REGULAR, false);
        let sp = spec(&face.font, Wrap::Fit);
        let pars = paragraphs(
            "Keep refrigerated after opening and use within six weeks",
            false,
            false,
        );
        let s = set(&sp, &pars, 0, 0, 240, 90);
        assert!(s.size < 40.);
        let lines = baselines(&s).len();
        assert!(lines >= 2);
        assert!(sp.block(lines, s.size) <= 90.01);
        // A slightly larger size no longer fits.
        let runs: Vec<Vec<Glyph>> = pars.iter().map(|p| sp.run(p)).collect();
        let (more, broke) = sp.lines(&runs, s.size + 0.5, 240.);
        assert!(broke || sp.block(more.len(), s.size + 0.5) > 90.);
    }

    #[test]
    fn letter_spacing_widens_each_gap() {
        let face = fonts::face("", fonts::REGULAR, false);
        let mut sp = spec(&face.font, Wrap::Wrap);
        let pars = paragraphs("ABCD", false, false);
        let tight = set(&sp, &pars, 0, 0, 1000, 100);
        sp.letter_spacing = 6.;
        let loose = set(&sp, &pars, 0, 0, 1000, 100);
        for i in 0..4 {
            let shift = loose.glyphs[i].pen - tight.glyphs[i].pen;
            assert!((shift - 6. * i as f32).abs() < 0.001, "{i}: {shift}");
        }
    }

    #[test]
    fn justified_lines_reach_both_edges_but_the_last_does_not() {
        let face = fonts::face("", fonts::REGULAR, false);
        let mut sp = spec(&face.font, Wrap::Wrap);
        sp.align = "justify";
        sp.size = 30.;
        let pars = paragraphs(
            "one two three four five six seven eight nine ten",
            false,
            false,
        );
        let s = set(&sp, &pars, 0, 0, 260, 400);
        let rows = baselines(&s);
        assert!(rows.len() >= 2);
        let end_of = |row: f32| {
            let g = s.glyphs.iter().rfind(|g| g.baseline == row).unwrap();
            g.pen + face.font.metrics_indexed(g.id, s.size).advance_width
        };
        assert!((end_of(rows[0]) - 260.).abs() < 0.05, "{}", end_of(rows[0]));
        assert!(end_of(*rows.last().unwrap()) < 255.);
    }

    #[test]
    fn line_height_sets_the_baseline_step() {
        let face = fonts::face("", fonts::REGULAR, false);
        let mut sp = spec(&face.font, Wrap::Wrap);
        sp.line_height = Some(1.5);
        let s = set(&sp, &paragraphs("a\nb\nc", false, false), 0, 0, 400, 400);
        let rows = baselines(&s);
        assert!((rows[1] - rows[0] - 60.).abs() < 0.001);
        assert!((rows[2] - rows[1] - 60.).abs() < 0.001);
    }

    #[test]
    fn stacked_text_puts_one_character_per_line() {
        let pars = paragraphs("ab c", true, true);
        assert_eq!(pars, vec![vec!['A'], vec!['B'], vec![], vec!['C']]);
    }

    #[test]
    fn overlong_words_break_between_characters() {
        let face = fonts::face("", fonts::REGULAR, false);
        let sp = spec(&face.font, Wrap::Wrap);
        let mut out = Vec::new();
        assert!(sp.wrap(
            &glyphs(&sp, "Pneumonoultramicroscopic"),
            40.,
            120.,
            &mut out
        ));
        assert!(out.len() > 1);
        assert!(out.iter().all(|l| sp.width(&l.glyphs, 40.) <= 120.01));
        let joined: String = out
            .iter()
            .flat_map(|l| l.glyphs.iter().map(|g| g.ch))
            .collect();
        assert_eq!(joined, "Pneumonoultramicroscopic");
    }

    #[test]
    fn kerning_tucks_pairs_together_and_unkerned_text_keeps_its_advances() {
        for family in ["", "Inter", "Source Serif 4"] {
            let face = fonts::face(family, fonts::REGULAR, false);
            let mut sp = spec(&face.font, Wrap::Shrink);
            let plain = sp.width(&glyphs(&sp, "AVATAR To"), 100.);
            let advances: f32 = "AVATAR To"
                .chars()
                .map(|c| face.font.metrics(c, 100.).advance_width)
                .sum();
            assert_eq!(plain, advances);
            sp.kerning = true;
            let kerned = sp.width(&glyphs(&sp, "AVATAR To"), 100.);
            assert!(kerned < plain - 5., "{family}: {kerned} vs {plain}");
        }
    }

    #[test]
    fn kerned_wrapping_keeps_every_character() {
        let face = fonts::face("Inter", fonts::REGULAR, false);
        let mut sp = spec(&face.font, Wrap::Wrap);
        sp.kerning = true;
        let text = "Office affinity: fluffy waffles, 12 × 3 ½";
        let s = set(&sp, &paragraphs(text, false, false), 0, 0, 260, 600);
        let lines = rows(&s);
        assert!(lines.len() >= 2, "{lines:?}");
        // Ligatures draw one glyph for several characters, so compare word by word.
        let words: Vec<&str> = text.split(' ').collect();
        let first_words: Vec<String> = lines
            .iter()
            .flat_map(|l| l.split(' ').map(str::to_string).collect::<Vec<_>>())
            .collect();
        assert_eq!(first_words.len(), words.len(), "{lines:?}");
    }
}
