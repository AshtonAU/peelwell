//! Rich and multilingual label layout using the same Unicode analysis and shaping as Rune.
use super::Spec;
use crate::fonts::{self, Loaded};
use crate::{TextSpan, Wrap};
use rune::text::parley::{
    Alignment, AlignmentOptions, FontContext, FontFamilyName, FontFeature, FontStyle, FontWeight,
    Layout, LayoutContext, LineHeight, OverflowWrap, PositionedLayoutItem, StyleProperty,
    TextWrapMode,
};
use std::cell::RefCell;
use std::sync::{Arc, LazyLock, Mutex};

pub(crate) struct RichGlyph {
    pub font: Arc<Loaded>,
    pub size: f32,
    pub id: u16,
    pub pen: f32,
    pub baseline: f32,
    pub advance: f32,
    pub underline: Option<bool>,
}

struct Context {
    fonts: FontContext,
    layout: LayoutContext<Option<bool>>,
    installed: Vec<String>,
}

static CONTEXT: LazyLock<Mutex<Context>> = LazyLock::new(|| {
    let mut fonts = FontContext::new();
    let mut installed = fonts
        .collection
        .family_names()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    installed.sort_unstable();
    fonts::register_label_fonts(&mut fonts.collection);
    Mutex::new(Context {
        fonts,
        layout: LayoutContext::new(),
        installed,
    })
});

struct Paragraph<'a> {
    text: &'a str,
    spans: &'a [TextSpan],
    offsets: Vec<usize>,
    family: &'a str,
    weight: u16,
    italic: bool,
}

impl<'a> Paragraph<'a> {
    fn new(
        text: &'a str,
        spans: &'a [TextSpan],
        family: &'a str,
        weight: u16,
        italic: bool,
    ) -> Self {
        Self {
            text,
            spans,
            family,
            weight,
            italic,
            offsets: text
                .char_indices()
                .map(|(i, _)| i)
                .chain([text.len()])
                .collect(),
        }
    }

    fn layout(
        &self,
        cx: &mut Context,
        spec: &Spec,
        width: f32,
        scale: f32,
        exhaustive: bool,
    ) -> Layout<Option<bool>> {
        let family = if self.family.is_empty() {
            fonts::DEFAULT_FAMILY
        } else {
            self.family
        };
        let mut stack = vec![FontFamilyName::Named(family.into())];
        stack.extend(
            fonts::BUNDLED
                .iter()
                .filter(|f| f.name != family)
                .map(|f| FontFamilyName::Named(f.name.into())),
        );
        // Prefer the platform's script-specific fallback. If it left holes, try every
        // installed family, including specialist fonts outside the system fallback list.
        if exhaustive {
            stack.extend(
                cx.installed
                    .iter()
                    .map(|s| FontFamilyName::Named(s.as_str().into())),
            );
        }
        let mut b = cx
            .layout
            .ranged_builder(&mut cx.fonts, self.text, 1., false);
        b.push_default(stack.as_slice());
        b.push_default(StyleProperty::FontSize(
            (spec.size * scale).clamp(1., spec.max_size),
        ));
        b.push_default(StyleProperty::FontWeight(FontWeight::new(
            self.weight.into(),
        )));
        b.push_default(StyleProperty::FontStyle(slant(self.italic)));
        b.push_default(StyleProperty::LetterSpacing(spec.letter_spacing));
        if !spec.kerning {
            let features = [b"kern", b"liga", b"clig"]
                .map(|tag| FontFeature::new(rune::text::parley::setting::Tag::new(tag), 0));
            b.push_default(StyleProperty::FontFeatures(features.as_slice().into()));
        }
        if let Some(height) = spec.line_height {
            b.push_default(LineHeight::FontSizeRelative(height));
        }
        if spec.wrap == Wrap::Shrink {
            b.push_default(StyleProperty::TextWrapMode(TextWrapMode::NoWrap));
        } else if spec.wrap == Wrap::Wrap {
            b.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        }
        for span in self.spans {
            let Some((&start, &end)) = self.offsets.get(span.start).zip(self.offsets.get(span.end))
            else {
                continue;
            };
            if let Some(w) = span.weight {
                b.push(
                    StyleProperty::FontWeight(FontWeight::new(w.into())),
                    start..end,
                );
            }
            if let Some(i) = span.italic {
                b.push(StyleProperty::FontStyle(slant(i)), start..end);
            }
            if let Some(s) = span.font_size {
                b.push(
                    StyleProperty::FontSize((s * scale).clamp(1., spec.max_size)),
                    start..end,
                );
            }
            if span.underline.is_some() {
                b.push(StyleProperty::Brush(span.underline), start..end);
            }
        }
        let mut layout = b.build(self.text);
        layout.break_all_lines(Some(width));
        layout
    }
}

fn slant(italic: bool) -> FontStyle {
    if italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    }
}

fn missing(layout: &Layout<Option<bool>>, text: &str) -> Vec<char> {
    let mut missing = Vec::new();
    for line in layout.lines() {
        for run in line.runs() {
            let font = fonts::layout_font(run.font());
            for cluster in run.clusters() {
                let letters = &text[cluster.text_range()];
                // A system colour/bitmap face can map a character without providing an
                // outline the printer can draw. Ignore layout-only glyphs with zero advance.
                let undrawable = cluster.glyphs().any(|g| {
                    g.id == 0
                        || font.as_ref().is_none_or(|f| {
                            g.advance != 0. && f.metrics_indexed(g.id as u16, 32.).width == 0
                        })
                });
                if undrawable {
                    for c in letters
                        .chars()
                        .filter(|c| !c.is_control() && !c.is_whitespace())
                    {
                        if !missing.contains(&c) {
                            missing.push(c);
                        }
                    }
                }
            }
        }
    }
    missing
}

// The inspector asks on every redraw. Retain only its last query so an uncovered glyph
// needs one exhaustive search while scrolling or editing unrelated controls.
#[derive(Default)]
struct Coverage {
    family: String,
    weight: u16,
    italic: bool,
    text: String,
    missing: Vec<char>,
}
thread_local! { static COVERAGE: RefCell<Coverage> = RefCell::default(); }

pub(crate) fn missing_characters(family: &str, weight: u16, italic: bool, text: &str) -> Vec<char> {
    COVERAGE.with_borrow_mut(|last| {
        if last.weight != weight
            || last.family != family
            || last.italic != italic
            || last.text != text
        {
            last.missing = inspect_coverage(family, weight, italic, text);
            last.family.clear();
            last.family.push_str(family);
            last.weight = weight;
            last.italic = italic;
            last.text.clear();
            last.text.push_str(text);
        }
        last.missing.clone()
    })
}

fn inspect_coverage(family: &str, weight: u16, italic: bool, text: &str) -> Vec<char> {
    let face = fonts::face(family, weight, italic);
    if text.is_ascii()
        && text.chars().all(|c| {
            c.is_ascii_whitespace()
                || (face.font.lookup_glyph_index(c) != 0 && face.font.metrics(c, 32.).width != 0)
        })
    {
        return Vec::new();
    }
    let spec = Spec {
        font: &face.font,
        size: 20.,
        slanted: italic,
        kerning: true,
        letter_spacing: 0.,
        line_height: None,
        wrap: Wrap::Shrink,
        align: "left",
        valign: "top",
        renderer: crate::RendererRevision::Original,
        dropout: false,
        max_size: super::MAX_SIZE,
    };
    let paragraph = Paragraph::new(text, &[], family, weight, italic);
    let mut cx = CONTEXT.lock().unwrap_or_else(|p| p.into_inner());
    let layout = paragraph.layout(&mut cx, &spec, 8192., 1., false);
    if missing(&layout, text).is_empty() {
        Vec::new()
    } else {
        missing(&paragraph.layout(&mut cx, &spec, 8192., 1., true), text)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn set(
    spec: &Spec,
    family: &str,
    weight: u16,
    italic: bool,
    text: &str,
    spans: &[TextSpan],
    w: i32,
    h: i32,
    metrics: Option<&mut crate::raster::TextMetrics>,
) -> Vec<RichGlyph> {
    let paragraph = Paragraph::new(text, spans, family, weight, italic);
    let mut cx = CONTEXT.lock().unwrap_or_else(|p| p.into_inner());
    let mut layout = paragraph.layout(&mut cx, spec, w as f32, 1., false);
    let exhaustive = !missing(&layout, text).is_empty();
    if exhaustive {
        layout = paragraph.layout(&mut cx, spec, w as f32, 1., true);
    }
    let fits =
        |l: &Layout<Option<bool>>| l.width() <= w as f32 + 0.01 && l.height() <= h as f32 + 0.01;
    let mut scale = 1.;
    if spec.wrap != Wrap::Wrap && !fits(&layout) {
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..14 {
            let mid = (lo + hi) * 0.5;
            let trial = paragraph.layout(&mut cx, spec, w as f32, mid, exhaustive);
            if fits(&trial) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        scale = lo;
        layout = paragraph.layout(&mut cx, spec, w as f32, lo, exhaustive);
    }
    if let Some(m) = metrics {
        m.size_dots = (spec.size * scale).clamp(1., spec.max_size);
        m.scale = scale;
        m.lines = layout
            .lines()
            .map(|line| {
                text[line.text_range()]
                    .trim_end_matches(['\n', '\r'])
                    .to_owned()
            })
            .collect();
    }
    drop(cx);
    let extra = h as f32 - layout.height();
    let top = match spec.valign {
        "top" => 0.,
        "bottom" => extra,
        _ => extra / 2.,
    };
    layout.align(
        match spec.align {
            "right" => Alignment::Right,
            "center" => Alignment::Center,
            "justify" => Alignment::Justify,
            _ => Alignment::Left,
        },
        AlignmentOptions::default(),
    );
    let mut result = Vec::new();
    for line in layout.lines() {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                continue;
            };
            let font = fonts::layout_font(run.run().font());
            let unavailable = font.is_none();
            let font = font.unwrap_or_else(|| fonts::face("", weight, italic).font);
            result.extend(run.positioned_glyphs().map(|g| RichGlyph {
                font: font.clone(),
                size: run.run().font_size(),
                id: if unavailable { 0 } else { g.id as u16 },
                pen: g.x,
                baseline: g.y + top,
                advance: g.advance,
                underline: run.style().brush,
            }));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(font: &Loaded) -> Spec<'_> {
        Spec {
            font,
            size: 24.,
            slanted: false,
            kerning: true,
            letter_spacing: 0.,
            line_height: None,
            wrap: Wrap::Wrap,
            align: "left",
            valign: "top",
            renderer: crate::RendererRevision::Original,
            dropout: false,
            max_size: crate::typeset::MAX_SIZE,
        }
    }

    #[test]
    fn scripts_follow_visual_order_and_break_at_unicode_boundaries() {
        let face = fonts::face("", 400, false);
        let spec = spec(&face.font);
        let mut cx = CONTEXT.lock().unwrap_or_else(|p| p.into_inner());
        for text in ["سلام", "שלום"] {
            let paragraph = Paragraph::new(text, &[], "", 400, false);
            let layout = paragraph.layout(&mut cx, &spec, 600., 1., false);
            assert!(layout.is_rtl(), "{text}");
            let starts: Vec<_> = layout
                .lines()
                .flat_map(|l| {
                    l.runs()
                        .flat_map(|r| r.visual_clusters().map(|c| c.text_range().start))
                })
                .collect();
            assert!(
                starts.len() > 1 && starts.windows(2).all(|s| s[0] > s[1]),
                "{text}: {starts:?}"
            );
        }
        for text in ["保存在陰涼處。避免陽光。", "冷暗所に保存。開封後は冷蔵。"]
        {
            let paragraph = Paragraph::new(text, &[], "", 400, false);
            let layout = paragraph.layout(&mut cx, &spec, 100., 1., false);
            let lines: Vec<_> = layout.lines().map(|l| &text[l.text_range()]).collect();
            assert!(
                lines.len() > 1 && lines.iter().all(|l| !l.starts_with('。')),
                "{lines:?}"
            );
            assert_eq!(lines.concat(), text);
        }
    }

    #[test]
    fn fallback_draws_installed_scripts_and_names_uncovered_characters() {
        let face = fonts::face("", 400, false);
        let spec = spec(&face.font);
        for (text, candidates) in [
            ("سلام", ["Noto Naskh Arabic", "DejaVu Sans"]),
            ("שלום", ["Noto Sans Hebrew", "Liberation Sans"]),
            ("保存", ["Noto Sans CJK SC", "Noto Sans CJK JP"]),
            ("ラベル", ["Noto Sans CJK JP", "Noto Sans CJK SC"]),
        ] {
            let holes = missing_characters("", 400, false, text);
            if candidates.iter().any(|s| fonts::available(s)) {
                assert!(holes.is_empty(), "{text}: {holes:?}");
            }
            if holes.is_empty() {
                let drawn = set(&spec, "", 400, false, text, &[], 500, 100, None);
                assert!(!drawn.is_empty());
                assert!(
                    drawn
                        .iter()
                        .all(|g| g.id != 0 && g.font.metrics_indexed(g.id, g.size).width > 0),
                    "{text}"
                );
            }
        }
        assert_eq!(
            missing_characters("", 400, false, "A\u{10ffff}A"),
            ['\u{10ffff}']
        );
    }

    #[test]
    fn scalar_ranges_choose_distinct_faces_sizes_and_decoration() {
        let face = fonts::face("", 400, false);
        let spec = spec(&face.font);
        let spans = [TextSpan {
            start: 1,
            end: 2,
            weight: Some(700),
            italic: Some(true),
            font_size: Some(32.),
            underline: Some(true),
        }];
        let g = set(&spec, "", 400, false, "éAB", &spans, 500, 100, None);
        assert_eq!(g.len(), 3);
        assert_eq!((g[0].size, g[1].size, g[2].size), (24., 32., 24.));
        assert_eq!(
            (g[0].underline, g[1].underline, g[2].underline),
            (None, Some(true), None)
        );
        assert!(Arc::ptr_eq(&g[0].font, &g[2].font));
        assert!(!Arc::ptr_eq(&g[0].font, &g[1].font));
    }
}
