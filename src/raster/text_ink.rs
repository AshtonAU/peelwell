//! Printer-dot glyph stamps shared by straight and curved text.
use super::{Drawing, Mask, Spec, arc, glyph};
use crate::{
    LayerKind, TextArc, Variant, Wrap,
    fonts::{self, Loaded},
    typeset,
};

pub(super) enum Pin<'a> {
    Capture(usize, &'a mut super::FrozenLayout),
    Use(usize, &'a super::FrozenLayout),
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    local: &mut Drawing<'_>,
    kind: &LayerKind,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    pin: Option<Pin>,
    serial_position: &str,
    scale: u32,
    renderer: crate::RendererRevision,
) -> Result<(), String> {
    let (w, h) = (local.width as i32, local.height as i32);
    let serial = pin.is_some()
        && matches!(kind, LayerKind::Text { value, .. } if crate::fields::uses_serial(value));
    // A numbered layout is fitted to its first serial, as it is frozen.
    let fitting = if serial {
        crate::fields::Context {
            stamp: ctx.stamp,
            number: variant.counter.start,
        }
    } else {
        *ctx
    };
    let pinned = if scale == 1 {
        exact_fit(kind, variant, master, &fitting, [w, h])?
    } else {
        None
    };
    let kind = pinned.as_ref().unwrap_or(kind);
    let LayerKind::Text {
        value,
        bold,
        italic,
        invert,
        font,
        weight,
        uppercase,
        stacked,
        underline,
        strikethrough,
        outline_dots,
        multilingual,
        arc,
        spans,
        ..
    } = kind
    else {
        unreachable!("called for a text layer")
    };
    if *invert {
        local.rect(0, 0, w, h, true);
    }
    if let Some(pin) = pin
        && crate::fields::uses_serial(value)
    {
        let resolved = crate::fields::resolve_layer(value, variant, ctx, master)?;
        let face = fonts::face(font, crate::text_weight(*bold, *weight), *italic);
        let spec = spec_of(kind, &face, scale, renderer);
        let rich = !spans.is_empty() || (*multilingual && unicode_layout_needed(&resolved, &spec));
        if rich || arc.is_some() || *outline_dots != 0 || *underline || *strikethrough {
            return Err(format!(
                "Place the serial in {serial_position} without spans, fallback shaping or text effects so its glyph positions can be frozen."
            ));
        }
        let start = crate::fields::Context {
            stamp: ctx.stamp,
            number: variant.counter.start,
        };
        let (first, digits) = crate::fields::numbered_text(value, variant, &start)?;
        let pars = typeset::paragraphs(&first, *uppercase, *stacked);
        let setting = typeset::set(&spec, &pars, 0, 0, w, h);
        let layout =
            super::TextLayout::capture(&setting, &first, &digits, *uppercase, *stacked, w)?;
        let approved = match &pin {
            Pin::Use(index, frozen) => match frozen.get(index) {
                Some(super::FrozenLayer::Text(t)) if *t == layout => t,
                _ => return Err("The approved numbered text layout changed. Approve again.".into()),
            },
            Pin::Capture(_, _) => &layout,
        };
        let (_, current) = crate::fields::numbered_text(value, variant, ctx)?;
        if *stacked
            && !current
                .iter()
                .map(|r| r.len())
                .eq(digits.iter().map(|r| r.len()))
        {
            return Err("This serial would add a line to the stacked text.".into());
        }
        let placed = approved.place(&setting, &spec, &resolved, &current, &digits, [w, h])?;
        local.draw_setting(&placed, &spec, [0, 0, w, h], !invert)?;
        if let Pin::Capture(index, capture) = pin {
            capture.insert(index, super::FrozenLayer::Text(layout));
        }
        return Ok(());
    }
    set_type(
        kind,
        variant,
        master,
        ctx,
        [w, h],
        scale,
        renderer,
        Some(&mut GlyphTarget::Proof(local)),
        None,
    )
}

/// `kind`, a text layer, with its type size and every span's multiplied by `factor`.
fn scaled_type(kind: &LayerKind, factor: f32) -> LayerKind {
    let mut scaled = kind.clone();
    if let LayerKind::Text {
        font_size, spans, ..
    } = &mut scaled
    {
        *font_size *= factor;
        for span in spans {
            if let Some(size) = &mut span.font_size {
                *size *= factor;
            }
        }
    }
    scaled
}

/// A fitted text layer that asks for an exact fit, with its type pinned to the largest size
/// whose printed dots all lie inside its `w` × `h` dot box: stamped exactly as the proof
/// stamps them, hinting, descenders, slant and rules included. `None` when the font's
/// metrics already keep every dot inside, which is almost always, or the layer doesn't ask.
///
/// The fit is always measured in printer dots under the design's drawing rules, so artwork
/// drawn finer can pin the same size before it scales the layer up.
pub(crate) fn exact_fit(
    kind: &LayerKind,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    [w, h]: [i32; 2],
) -> Result<Option<LayerKind>, String> {
    let LayerKind::Text {
        wrap: Wrap::Fit,
        exact_fit: true,
        font_size,
        ..
    } = kind
    else {
        return Ok(None);
    };
    // Whether the type at `factor` times its sizes stamps only inside the box, and the share
    // of that size the font's metrics fit.
    let inside = |factor: f32| -> Result<(bool, f32), String> {
        let trial = scaled_type(kind, factor);
        let mut target = GlyphTarget::Fits {
            size: [w, h],
            clear: true,
        };
        let mut metrics = TextMetrics::default();
        set_type(
            &trial,
            variant,
            master,
            ctx,
            [w, h],
            1,
            master.renderer,
            Some(&mut target),
            Some(&mut metrics),
        )?;
        Ok((
            matches!(target, GlyphTarget::Fits { clear: true, .. }),
            metrics.scale,
        ))
    };
    let (clear, fitted) = inside(1.)?;
    if clear {
        return Ok(None);
    }
    // `fitted` is where the metrics stop; some dot still lands outside there. The smallest
    // type the layer can have bounds the search from below.
    let (mut lo, mut hi) = ((1. / font_size).min(fitted), fitted);
    if !inside(lo)?.0 {
        return Ok(Some(scaled_type(kind, lo)));
    }
    // A twelfth halving leaves well under a hundredth of a dot between the sizes.
    for _ in 0..12 {
        let mid = (lo + hi) / 2.;
        if inside(mid)?.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(Some(scaled_type(kind, lo)))
}

/// How `kind`, a text layer, sets its type in `face`, `scale` times finer than the printer's
/// dots.
fn spec_of<'a>(
    kind: &'a LayerKind,
    face: &'a fonts::Face,
    scale: u32,
    renderer: crate::RendererRevision,
) -> Spec<'a> {
    let LayerKind::Text {
        font_size,
        align,
        valign,
        letter_spacing,
        line_height,
        wrap,
        kerning,
        ..
    } = kind
    else {
        unreachable!("called for a text layer")
    };
    Spec {
        font: &face.font,
        size: *font_size,
        // The lean of the face drawn: a family without italics draws upright.
        slanted: face.italic,
        kerning: *kerning,
        letter_spacing: *letter_spacing,
        line_height: *line_height,
        wrap: *wrap,
        align,
        valign,
        renderer,
        dropout: face.dropout_control(),
        max_size: typeset::MAX_SIZE * scale as f32,
    }
}

/// A text layer drawn `scale` times finer than the printer's dots, in a box `scale` times the
/// size of `w` × `h`: what the type would look like given enough dots. Every length in dots
/// grows with it.
pub(crate) fn reference(
    kind: &LayerKind,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    [w, h]: [u32; 2],
    scale: u32,
) -> Result<Mask, String> {
    let pinned = exact_fit(kind, variant, master, ctx, [w as i32, h as i32])?;
    let finer = super::artwork::finer(pinned.as_ref().unwrap_or(kind), scale);
    let mut local = Mask::blank(w * scale, h * scale);
    local.dpi = master.dpi.saturating_mul(scale as u16);
    render(
        &mut local.drawing(),
        &finer,
        variant,
        master,
        ctx,
        None,
        "its own straight text layer",
        scale,
        crate::RendererRevision::Original,
    )?;
    local.spread_reversed_text(kind, scale);
    Ok(local)
}

/// One character's ink box in its text layer's own box: left, top, right and bottom dots,
/// inclusive, and its place in the text, counted in characters from 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlyphBox {
    pub index: usize,
    pub ch: char,
    pub bounds: [i32; 4],
}

/// Where each character of a straight, single-face text layer prints in its `w` × `h` box.
/// Empty for text set with spans, fallback shaping or a curved baseline, whose characters
/// can't be traced back this way.
pub(crate) fn glyph_boxes(
    kind: &LayerKind,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    [w, h]: [u32; 2],
) -> Vec<GlyphBox> {
    let LayerKind::Text {
        value,
        bold,
        italic,
        font,
        weight,
        uppercase,
        stacked,
        multilingual,
        arc,
        spans,
        ..
    } = kind
    else {
        return Vec::new();
    };
    let Ok(resolved) = crate::fields::resolve_layer(value, variant, ctx, master) else {
        return Vec::new();
    };
    let Ok(pinned) = exact_fit(kind, variant, master, ctx, [w as i32, h as i32]) else {
        return Vec::new();
    };
    let face = fonts::face(font, crate::text_weight(*bold, *weight), *italic);
    let spec = spec_of(pinned.as_ref().unwrap_or(kind), &face, 1, master.renderer);
    if arc.is_some()
        || !spans.is_empty()
        || (*multilingual && unicode_layout_needed(&resolved, &spec))
    {
        return Vec::new();
    }
    let pars = typeset::paragraphs(&resolved, *uppercase, *stacked);
    let setting = typeset::set(&spec, &pars, 0, 0, w as i32, h as i32);
    setting
        .glyphs
        .iter()
        .filter_map(|g| {
            let m = spec.font.metrics_indexed(g.id, setting.size);
            let left = g.pen.round() as i32 + m.xmin;
            let top = g.baseline.round() as i32 - m.ymin - m.height as i32;
            (m.width > 0 && m.height > 0).then_some(GlyphBox {
                index: g.source,
                ch: g.ch,
                bounds: [
                    left,
                    top,
                    left + m.width as i32 - 1,
                    top + m.height as i32 - 1,
                ],
            })
        })
        .collect()
}

// Unwrapped Latin text with complete coverage keeps the established dot grid.
fn unicode_layout_needed(text: &str, spec: &Spec) -> bool {
    text.chars().any(|ch| {
        (!ch.is_ascii()
            && (spec.wrap != Wrap::Shrink
                || !matches!(ch, '\u{00a0}'..='\u{024f}' | '\u{2010}'..='\u{2027}')))
            || (!ch.is_control() && spec.font.lookup_glyph_index(ch) == 0)
    })
}

struct Effects {
    renderer: crate::RendererRevision,
    underline: bool,
    strikethrough: bool,
    outline: usize,
    hollow: bool,
    path: Option<TextArc>,
}

#[derive(Clone, Copy)]
struct Glyph<'a> {
    face: &'a Loaded,
    id: u16,
    size: f32,
    pen: f32,
    baseline: f32,
    advance: f32,
    underline: Option<bool>,
    dropout: bool,
}

#[derive(Clone, Copy)]
struct CurvedBaseline {
    path: TextArc,
    first: f32,
    ascent: f32,
    descent: f32,
}

fn rich_glyphs(
    glyphs: &[typeset::rich::RichGlyph],
    dropout: bool,
) -> impl Iterator<Item = Glyph<'_>> + Clone {
    glyphs.iter().map(move |g| Glyph {
        face: &g.font,
        id: g.id,
        size: g.size,
        pen: g.pen,
        baseline: g.baseline,
        advance: g.advance,
        underline: g.underline,
        dropout,
    })
}

fn plain_glyphs<'a>(
    layout: &'a typeset::Setting,
    spec: &'a Spec<'_>,
) -> impl Iterator<Item = Glyph<'a>> + Clone {
    layout.glyphs.iter().enumerate().map(move |(i, g)| {
        let advance = layout
            .glyphs
            .get(i + 1)
            .filter(|n| n.baseline == g.baseline)
            .map_or_else(
                || spec.font.metrics_indexed(g.id, layout.size).advance_width,
                |next| next.pen - g.pen,
            );
        Glyph {
            face: spec.font,
            id: g.id,
            size: layout.size,
            pen: g.pen,
            baseline: g.baseline,
            advance,
            underline: None,
            dropout: spec.dropout,
        }
    })
}

/// A proof clips glyph stamps to the layer mask. Measurement keeps every stamped
/// cell sampled on the label, including ink the layer mask would discard.
pub(super) enum GlyphTarget<'a, 'm> {
    Proof(&'a mut Drawing<'m>),
    Measure {
        size: [i32; 2],
        placement: crate::layers::Placement,
        label: [u32; 2],
        gaps: Option<[i32; 4]>,
    },
    /// Whether every stamped cell lies inside the `size` box.
    Fits {
        size: [i32; 2],
        clear: bool,
    },
}
impl GlyphTarget<'_, '_> {
    pub(super) fn size(&self) -> [i32; 2] {
        match self {
            Self::Proof(drawing) => [drawing.width as i32, drawing.height as i32],
            Self::Measure { size, .. } | Self::Fits { size, .. } => *size,
        }
    }
    /// The half-open rectangle a proof keeps. Measurement keeps every cell, so it has none.
    pub(super) fn bounds(&self) -> Option<[i32; 4]> {
        match self {
            Self::Proof(drawing) => Some(drawing.bounds()),
            Self::Measure { .. } | Self::Fits { .. } => None,
        }
    }
    pub(super) fn set(&mut self, x: i32, y: i32, ink: bool) {
        match self {
            Self::Proof(drawing) => drawing.set(x, y, ink),
            Self::Measure {
                size: [w, h],
                placement,
                label,
                gaps,
            } => {
                let margins = [x, y, *w - 1 - x, *h - 1 - y];
                let nearest = gaps.map_or(margins, |prev| {
                    std::array::from_fn(|i| prev[i].min(margins[i]))
                });
                if *gaps != Some(nearest) && placement.samples_cell([x, y], *label) {
                    *gaps = Some(nearest);
                }
            }
            Self::Fits {
                size: [w, h],
                clear,
            } => *clear &= x >= 0 && y >= 0 && x < *w && y < *h,
        }
    }
}

impl Effects {
    fn of(kind: &LayerKind, scale: u32, renderer: crate::RendererRevision) -> Self {
        let LayerKind::Text {
            underline,
            strikethrough,
            outline_dots,
            hollow,
            arc,
            ..
        } = kind
        else {
            unreachable!("called for a text layer")
        };
        Self {
            renderer,
            underline: *underline,
            strikethrough: *strikethrough,
            outline: usize::from(*outline_dots) * scale as usize,
            hollow: *hollow,
            path: *arc,
        }
    }
    fn draw<'a>(
        &self,
        dest: &mut GlyphTarget,
        glyphs: impl Iterator<Item = Glyph<'a>> + Clone,
        ink: bool,
    ) -> Result<(), String> {
        // One circular baseline for all faces and sizes. Subsequent lines keep their
        // layout baseline offsets, including mark placement from shaping.
        let guide = self.path.map(|path| {
            let first = glyphs.clone().next().map_or(0., |g| g.baseline);
            let (ascent, descent) = glyphs.clone().fold((0_f32, 0_f32), |(a, d), g| {
                let metrics = g.face.horizontal_line_metrics(g.size);
                (
                    a.max(metrics.map_or(g.size, |v| v.ascent)),
                    d.min(metrics.map_or(0., |v| v.descent)),
                )
            });
            CurvedBaseline {
                path,
                first,
                ascent,
                descent,
            }
        });
        for g in glyphs {
            self.draw_glyph(dest, g, guide, ink)?;
        }
        Ok(())
    }

    fn draw_glyph(
        &self,
        dest: &mut GlyphTarget,
        g: Glyph,
        guide: Option<CurvedBaseline>,
        ink: bool,
    ) -> Result<(), String> {
        let tangent = if let Some(guide) = guide {
            let Some(tangent) = arc::Tangent::new(
                dest.size(),
                guide.path,
                [g.pen, g.baseline - guide.first],
                g.advance,
                guide.ascent,
                guide.descent,
            ) else {
                return Ok(());
            };
            Some(tangent)
        } else {
            None
        };
        let window = || {
            // Measurement keeps the whole stamp.
            let Some([l, t, r, b]) = dest.bounds() else {
                return [i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2];
            };
            if let Some(tangent) = tangent {
                tangent.window([l, t, r, b])
            } else {
                let (x, y) = (g.pen.round() as i32, g.baseline.round() as i32);
                [l - x, t - y, r - x, b - y]
            }
        };
        let m = glyph::window_stamp(
            g.face,
            g.id,
            g.size,
            g.dropout,
            self.renderer,
            self.outline,
            window,
        )?;
        let dots = m.dots;
        let mut stamp = |offset: [i32; 2], size: [usize; 2], data: &[bool]| {
            if let Some(tangent) = tangent {
                tangent.draw(dest, offset, size, data, ink);
            } else {
                let x = g.pen.round() as i32 + offset[0];
                let y = g.baseline.round() as i32 + offset[1];
                for (row, line) in data.chunks(size[0].max(1)).enumerate() {
                    for (col, &on) in line.iter().enumerate() {
                        if on {
                            dest.set(x + col as i32, y + row as i32, ink);
                        }
                    }
                }
            }
        };
        let mut offset = [m.left, -m.top];
        if self.outline == 0 {
            stamp(offset, [m.width, m.height], &dots);
        } else if !dots.is_empty() {
            let radius = self.outline;
            offset.iter_mut().for_each(|n| *n -= radius as i32);
            let data = outline(&dots, m.width, m.height, radius, self.hollow);
            stamp(offset, [m.width + 2 * radius, m.height + 2 * radius], &data);
        }
        // Round the endpoints independently so adjacent decorated advances share a boundary.
        let width = ((g.pen + g.advance).round() - g.pen.round())
            .clamp(0., crate::units::MAX_MASK_SIDE as f32) as usize;
        for (strike, enabled) in [
            (false, g.underline.unwrap_or(self.underline)),
            (true, self.strikethrough),
        ] {
            if enabled && width > 0 {
                let (top, height) = g.face.rule(g.size, strike);
                stamp(
                    [0, top],
                    [width, height as usize],
                    &vec![true; width * height as usize],
                );
            }
        }
        Ok(())
    }
}

/// Two passes over the stamp approximate distance to the nearest printed dot. Cardinal
/// neighbours are three units apart and diagonal neighbours four. Cost is linear in area.
fn outline(dots: &[bool], w: usize, h: usize, radius: usize, hollow: bool) -> Vec<bool> {
    let stride = w + 2 * radius;
    let mut distance = vec![u16::MAX; stride * (h + 2 * radius)];
    for (y, row) in dots.chunks_exact(w).enumerate() {
        for (x, &on) in row.iter().enumerate() {
            if on {
                distance[(y + radius) * stride + x + radius] = 0;
            }
        }
    }
    for _ in 0..2 {
        for i in 0..distance.len() {
            let x = i % stride;
            let mut d = distance[i];
            if x > 0 {
                d = d.min(distance[i - 1].saturating_add(3));
            }
            if i >= stride {
                let above = i - stride;
                d = d.min(distance[above].saturating_add(3));
                if x > 0 {
                    d = d.min(distance[above - 1].saturating_add(4));
                }
                if x + 1 < stride {
                    d = d.min(distance[above + 1].saturating_add(4));
                }
            }
            distance[i] = d;
        }
        distance.reverse();
    }
    distance
        .into_iter()
        .map(|d| usize::from(d) <= 3 * radius && (!hollow || d > 0))
        .collect()
}

/// Type measurements from the same shaper and line breaker that draw the proof.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TextMetrics {
    pub size_dots: f32,
    pub lines: Vec<String>,
    /// At least one printer dot was clipped at the edge of the text layer.
    pub overflow: bool,
    #[serde(skip)]
    pub(crate) box_gaps: Option<[i32; 4]>,
    #[serde(skip)]
    pub(crate) scale: f32,
}

pub fn text_metrics(
    layer: &crate::Layer,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
) -> Result<Option<TextMetrics>, String> {
    if !matches!(layer.kind, LayerKind::Text { .. }) {
        return Ok(None);
    }
    let size = layer.box_dots().map(|v| v as i32);
    let (width, height) = master.size_dots()?;
    let mut target = GlyphTarget::Measure {
        size,
        placement: crate::layers::Placement::of(layer),
        label: [width, height],
        gaps: None,
    };
    let mut metrics = TextMetrics::default();
    layout_type(
        &layer.kind,
        variant,
        master,
        ctx,
        size,
        1,
        master.renderer,
        Some(&mut target),
        Some(&mut metrics),
    )?;
    if let GlyphTarget::Measure { gaps, .. } = target {
        metrics.box_gaps = gaps;
        metrics.overflow = gaps.is_some_and(|edges| edges.iter().any(|&gap| gap < 0));
    }
    Ok(Some(metrics))
}

pub(crate) fn fitted_scale(
    layer: &crate::Layer,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
) -> Result<f32, String> {
    let mut metrics = TextMetrics::default();
    layout_type(
        &layer.kind,
        variant,
        master,
        ctx,
        layer.box_dots().map(|v| v as i32),
        1,
        master.renderer,
        None,
        Some(&mut metrics),
    )?;
    Ok(metrics.scale)
}

/// Fit once to the original box, exactly when the layer asks. Proof and measurement receive
/// the same glyph stamps, with the same baselines, before the proof mask clips their dots.
#[allow(clippy::too_many_arguments)]
fn layout_type(
    kind: &LayerKind,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    [w, h]: [i32; 2],
    scale: u32,
    renderer: crate::RendererRevision,
    target: Option<&mut GlyphTarget>,
    mut metrics: Option<&mut TextMetrics>,
) -> Result<(), String> {
    let pinned = if scale == 1 {
        exact_fit(kind, variant, master, ctx, [w, h])?
    } else {
        None
    };
    set_type(
        pinned.as_ref().unwrap_or(kind),
        variant,
        master,
        ctx,
        [w, h],
        scale,
        renderer,
        target,
        metrics.as_deref_mut(),
    )?;
    // Report the share of the requested size, as for any other fit.
    if let (
        Some(m),
        LayerKind::Text { font_size, .. },
        Some(LayerKind::Text {
            font_size: pinned, ..
        }),
    ) = (metrics, kind, &pinned)
    {
        m.scale *= pinned / font_size;
    }
    Ok(())
}

/// Sets and stamps the type in `kind` at the sizes it names.
#[allow(clippy::too_many_arguments)]
fn set_type(
    kind: &LayerKind,
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    [w, h]: [i32; 2],
    scale: u32,
    renderer: crate::RendererRevision,
    target: Option<&mut GlyphTarget>,
    metrics: Option<&mut TextMetrics>,
) -> Result<(), String> {
    let LayerKind::Text {
        value,
        bold,
        italic,
        weight,
        font,
        uppercase,
        stacked,
        spans,
        multilingual,
        invert,
        ..
    } = kind
    else {
        unreachable!("called for a text layer");
    };
    let resolved = crate::fields::resolve_layer(value, variant, ctx, master)?;
    let weight = crate::text_weight(*bold, *weight);
    let face = fonts::face(font, weight, *italic);
    let spec = spec_of(kind, &face, scale, renderer);
    let effects = Effects::of(kind, scale, renderer);
    if !spans.is_empty() || (*multilingual && unicode_layout_needed(&resolved, &spec)) {
        let (text, ranges) = crate::rich_text::prepare_fields(
            value, spans, variant, master, ctx, *uppercase, *stacked,
        )?;
        let glyphs =
            typeset::rich::set(&spec, font, weight, *italic, &text, &ranges, w, h, metrics);
        if let Some(target) = target {
            effects.draw(target, rich_glyphs(&glyphs, spec.dropout), !invert)?;
        }
    } else {
        let pars = typeset::paragraphs(&resolved, *uppercase, *stacked);
        let layout = typeset::set_measured(&spec, &pars, 0, 0, w, h, metrics);
        if let Some(target) = target {
            effects.draw(target, plain_glyphs(&layout, &spec), !invert)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_visible_glyph_windows_match_the_unhinted_vector_outline() {
        use resvg::tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

        struct Outline(PathBuilder);
        impl ttf_parser::OutlineBuilder for Outline {
            fn move_to(&mut self, x: f32, y: f32) {
                self.0.move_to(x, y);
            }
            fn line_to(&mut self, x: f32, y: f32) {
                self.0.line_to(x, y);
            }
            fn quad_to(&mut self, x: f32, y: f32, u: f32, v: f32) {
                self.0.quad_to(x, y, u, v);
            }
            fn curve_to(&mut self, x: f32, y: f32, u: f32, v: f32, a: f32, b: f32) {
                self.0.cubic_to(x, y, u, v, a, b);
            }
            fn close(&mut self) {
                self.0.close();
            }
        }

        let data = include_bytes!("../../assets/fonts/label/Oswald-Bold.ttf");
        let raw = ttf_parser::Face::parse(data, 0).unwrap();
        let mut outline_path = Outline(PathBuilder::new());
        let character = '‰';
        raw.outline_glyph(raw.glyph_index(character).unwrap(), &mut outline_path)
            .unwrap();
        let path = outline_path.0.finish().unwrap();
        let face = fonts::face("Oswald", fonts::BOLD, false);
        let id = face.font.lookup_glyph_index(character);
        let size = typeset::MAX_SIZE * super::super::artwork::MAX_SCALE as f32;
        let unit = size / f32::from(raw.units_per_em());
        let m = face.font.metrics_indexed(id, size);
        assert!((m.width * m.height) as u64 > super::super::artwork::LAYER_PIXELS);

        // Locate a curved edge cheaply, then evaluate its original vector at full size
        // with a different font reader and curve rasterizer.
        let (small, scan) = face.font.rasterize_indexed(id, size / 64.);
        let row = small.height / 2;
        let col = scan[row * small.width..(row + 1) * small.width]
            .iter()
            .position(|&v| v >= 128)
            .unwrap();
        let edge_x = (small.xmin + col as i32) as f32 * 64.;
        let edge_y = (row as i32 - small.ymin - small.height as i32) as f32 * 64.;
        for (degrees, radius) in [(0, 0), (0, 16), (27, 0)] {
            let arc = (degrees != 0).then_some(TextArc {
                radius: 6000.,
                start_angle: degrees as f32,
                inside: false,
                counterclockwise: false,
            });
            let effects = Effects {
                renderer: crate::RendererRevision::Original,
                underline: false,
                strikethrough: false,
                outline: radius,
                hollow: radius > 0,
                path: arc,
            };
            let (s, c) = (degrees as f32).to_radians().sin_cos();
            let (cx, cy) = if arc.is_some() {
                let shift = 6000. - face.font.horizontal_line_metrics(size).unwrap().descent;
                (15000. + shift * s, 15000. - shift * c)
            } else {
                (0., size)
            };
            let side = 160_usize;
            let left = (cx + c * edge_x - s * edge_y) as i32 - side as i32 / 2;
            let top = (cy + s * edge_x + c * edge_y) as i32 - side as i32 / 2;
            let mut mask = Mask::blank(side as u32, side as u32);
            let mut dest = Drawing {
                width: 30000,
                height: 30000,
                origin: [left, top],
                mask: &mut mask,
            };
            let glyph = Glyph {
                face: &face.font,
                id,
                size,
                pen: 0.,
                baseline: size,
                advance: 0.,
                underline: None,
                dropout: false,
            };
            effects
                .draw(
                    &mut GlyphTarget::Proof(&mut dest),
                    std::iter::once(glyph),
                    true,
                )
                .unwrap();
            let margin = radius + 2;
            let span = side + 2 * margin;
            let mut reference = Pixmap::new(span as u32, span as u32).unwrap();
            let mut paint = Paint::default();
            paint.set_color_rgba8(0, 0, 0, 255);
            let ts = Transform::from_row(
                c * unit,
                s * unit,
                s * unit,
                -c * unit,
                cx - left as f32 + margin as f32,
                cy - top as f32 + margin as f32,
            );
            reference.fill_path(&path, &paint, FillRule::Winding, ts, None);
            let dots: Vec<bool> = reference
                .pixels()
                .iter()
                .map(|p| p.alpha() >= super::super::INK_COVERAGE)
                .collect();
            let expected = if radius == 0 {
                dots
            } else {
                outline(&dots, span, span, radius, true)
            };
            let w = span + 2 * radius;
            let mut covered = 0;
            let mut diff = 0;
            for y in 0..side {
                for x in 0..side {
                    let on = expected[(y + margin + radius) * w + x + margin + radius];
                    covered += usize::from(on);
                    diff += usize::from(mask.ink(x as u32, y as u32) != on);
                }
            }
            assert!(
                covered > side && covered < side * (side - 1),
                "missing reference edge"
            );
            assert!(
                diff <= 48,
                "{degrees}°, outline {radius}: {diff} of {} pixels",
                side * side
            );
        }
    }

    #[test]
    fn font_rule_starts_at_the_metric_top_edge() {
        let face = fonts::face("Inter", 400, false);
        let size = 80.;
        for strike in [false, true] {
            let effects = Effects {
                renderer: crate::RendererRevision::Original,
                underline: !strike,
                strikethrough: strike,
                outline: 0,
                hollow: false,
                path: None,
            };
            let mut mask = Mask::blank(64, 150);
            let glyph = Glyph {
                face: &face.font,
                id: face.font.lookup_glyph_index(' '),
                size,
                pen: 8.,
                baseline: 80.,
                advance: 40.,
                underline: None,
                dropout: false,
            };
            effects
                .draw(
                    &mut GlyphTarget::Proof(&mut mask.drawing()),
                    std::iter::once(glyph),
                    true,
                )
                .unwrap();
            let (top, height) = face.font.rule(size, strike);
            assert!(height >= 2);
            assert_eq!(
                mask.ink_bounds(),
                Some([8, (80 + top) as u32, 47, (80 + top + height - 1) as u32])
            );
        }
    }

    #[test]
    fn mixed_sizes_share_the_same_curved_baseline() {
        let kind: LayerKind = serde_json::from_value(serde_json::json!({
            "type":"text","value":"I  I","font_size":40.,"bold":true,"align":"left",
            "valign":"top","invert":false,"arc":{"radius":100.,"inside":true},
            "spans":[{"start":3,"end":4,"font_size":16.}]
        }))
        .unwrap();
        let mut mask = Mask::blank(240, 240);
        let project = crate::Project::demo();
        let variant = &project.variants[0];
        render(
            &mut mask.drawing(),
            &kind,
            variant,
            &project.master,
            &crate::fields::Context::now(variant),
            None,
            "its own straight text layer",
            1,
            crate::RendererRevision::Original,
        )
        .unwrap();
        // With zero degrees at noon, the first I sits near the vertical axis and the
        // two intervening spaces put the smaller I farther clockwise. Both stems
        // must end at the same distance from the centre, to the nearest printer dot.
        let mut feet = [f32::INFINITY; 2];
        for y in 0..mask.height {
            for x in 0..mask.width {
                if mask.ink(x, y) {
                    let dx = x as f32 + 0.5 - 120.;
                    let dy = 120. - (y as f32 + 0.5);
                    let group = usize::from(dx.atan2(dy) > 0.25);
                    feet[group] = feet[group].min(dx.hypot(dy));
                }
            }
        }
        assert!((feet[0] - feet[1]).abs() <= 2., "stem radii {feet:?}");
    }

    #[test]
    fn rich_fields_stay_styled_and_numbered_text_requires_fixed_glyph_positions() {
        let mut project = crate::Project::demo();
        project.master.dynamic_fields = true;
        project.variants[0]
            .fields
            .insert("lot".into(), "pack".into());
        let variant = &project.variants[0];
        let ctx = crate::fields::Context::now(variant);
        let rich = |value: &str| -> LayerKind {
            serde_json::from_value(serde_json::json!({
                "type":"text","value":value,"font_size":28.,"bold":false,"align":"left","valign":"top","invert":false,
                "spans":[{"start":0,"end":1,"font_size":43.}]
            })).unwrap()
        };
        let mut bound = Mask::blank(220, 80);
        let mut pinned = super::super::FrozenLayout::new();
        render(
            &mut bound.drawing(),
            &rich("{lot}"),
            variant,
            &project.master,
            &ctx,
            Some(Pin::Capture(1, &mut pinned)),
            "its own straight text layer",
            1,
            crate::RendererRevision::Original,
        )
        .unwrap();
        let mut expected = Mask::blank(220, 80);
        let literal: LayerKind = serde_json::from_value(serde_json::json!({
            "type":"text","value":"pack","font_size":28.,"bold":false,"align":"left","valign":"top","invert":false,
            "spans":[{"start":0,"end":4,"font_size":43.}]
        })).unwrap();
        render(
            &mut expected.drawing(),
            &literal,
            variant,
            &project.master,
            &ctx,
            None,
            "its own straight text layer",
            1,
            crate::RendererRevision::Original,
        )
        .unwrap();
        assert_eq!(bound, expected);
        assert!(bound.ink_bounds().is_some());
        assert!(
            render(
                &mut bound.drawing(),
                &rich("{serial}"),
                variant,
                &project.master,
                &ctx,
                Some(Pin::Capture(1, &mut pinned)),
                "its own straight text layer",
                1,
                crate::RendererRevision::Original,
            )
            .unwrap_err()
            .contains("straight text layer")
        );
    }

    #[test]
    fn measurement_and_proof_receive_the_same_stamps_with_either_renderer() {
        use crate::RendererRevision::{Crisp, Original};
        let pad = 60_u32;
        let base = serde_json::json!({
            "type":"text","value":"Hgjy Qp","font_size":40.,"align":"left","valign":"middle",
            "bold":false,"invert":false,"wrap":"wrap"
        });
        let with = |extra: serde_json::Value| {
            let mut kind = base.clone();
            for (key, value) in extra.as_object().unwrap() {
                kind[key] = value.clone();
            }
            kind
        };
        let kinds = [
            base.clone(),
            with(serde_json::json!({"value":"small print 0123","font_size":9.,"wrap":"shrink"})),
            with(
                serde_json::json!({"value":"ARC TEXT","font_size":14.,"arc":{"radius":30.,"inside":false}}),
            ),
            with(serde_json::json!({"font_size":20.,"outline_dots":2,"hollow":true})),
            with(serde_json::json!({"font_size":20.,"underline":true,"strikethrough":true})),
            with(serde_json::json!({"spans":[{"start":0,"end":2,"font_size":50.}]})),
        ];
        let mut stamps = Vec::new();
        for renderer in [Original, Crisp] {
            let mut project = crate::Project::demo();
            project.master.renderer = renderer;
            let variant = &project.variants[0];
            let ctx = crate::fields::Context::now(variant);
            let mut overflowed = false;
            for json in &kinds {
                let kind: LayerKind = serde_json::from_value(json.clone()).unwrap();
                let layer = crate::Layer::placed("Text".into(), [120., 90., 200., 40.], kind);
                let [w, h] = layer.box_dots();
                let draw = |mask: &mut Mask, origin: i32| {
                    render(
                        &mut Drawing {
                            width: w,
                            height: h,
                            origin: [origin; 2],
                            mask,
                        },
                        &layer.kind,
                        variant,
                        &project.master,
                        &ctx,
                        None,
                        "its own straight text layer",
                        1,
                        renderer,
                    )
                    .unwrap();
                };
                // A window larger than the box keeps the ink a proof would clip.
                let mut unclipped = Mask::blank(w + 2 * pad, h + 2 * pad);
                draw(&mut unclipped, -(pad as i32));
                let [l, t, r, b] = unclipped.ink_bounds().unwrap();
                assert!(l > 0 && t > 0 && r + 1 < unclipped.width && b + 1 < unclipped.height);
                let p = pad as i32;
                let gaps = [
                    l as i32 - p,
                    t as i32 - p,
                    w as i32 - 1 - (r as i32 - p),
                    h as i32 - 1 - (b as i32 - p),
                ];
                let metrics = text_metrics(&layer, variant, &project.master, &ctx)
                    .unwrap()
                    .unwrap();
                assert_eq!(metrics.box_gaps, Some(gaps), "{renderer:?} {json}");
                assert_eq!(metrics.overflow, gaps.iter().any(|&g| g < 0));
                overflowed |= metrics.overflow;
                let mut proof = Mask::blank(w, h);
                draw(&mut proof, 0);
                for y in 0..h {
                    for x in 0..w {
                        assert_eq!(proof.ink(x, y), unclipped.ink(x + pad, y + pad));
                    }
                }
                stamps.push(unclipped);
            }
            assert!(overflowed, "{renderer:?}");
        }
        // Small type is where the two renderers draw different dots.
        assert_ne!(stamps[1], stamps[kinds.len() + 1]);
    }

    #[test]
    fn exactly_fitted_reversed_text_keeps_its_descender_inside_the_box() {
        use crate::RendererRevision::{Crisp, Original};
        let fitted = |exact: bool| -> LayerKind {
            serde_json::from_value(serde_json::json!({
                "type":"text","value":"5 mg","font_size":200.,"align":"center","valign":"middle",
                "bold":false,"invert":true,"wrap":"fit","kerning":true,"exact_fit":exact
            }))
            .unwrap()
        };
        for renderer in [Original, Crisp] {
            let mut project = crate::Project::demo();
            project.master.renderer = renderer;
            let variant = &project.variants[0];
            let ctx = crate::fields::Context::now(variant);
            let mut clipped_before = 0;
            for h in 12..40 {
                let place =
                    |kind| crate::Layer::placed("Dose".into(), [20.3, 30.6, 90., h as f32], kind);
                let old = text_metrics(&place(fitted(false)), variant, &project.master, &ctx)
                    .unwrap()
                    .unwrap();
                clipped_before += usize::from(old.overflow);
                let layer = place(fitted(true));
                let m = text_metrics(&layer, variant, &project.master, &ctx)
                    .unwrap()
                    .unwrap();
                let gaps = m.box_gaps.unwrap();
                assert!(
                    gaps.iter().all(|&g| g >= 0),
                    "{renderer:?} 90×{h}: {gaps:?}"
                );
                assert!(!m.overflow);
                assert!(m.size_dots <= old.size_dots);
                assert!((m.scale * 200. - m.size_dots).abs() < 0.01);
                if !old.overflow {
                    // Text the metrics already fit keeps its size.
                    assert_eq!(m.size_dots, old.size_dots);
                }
                // The proof clips nothing: every letter dot drawn with room to spare is
                // also in the box.
                let [w, bh] = layer.box_dots();
                let pad = 8;
                let mut roomy = Mask::blank(w + 2 * pad, bh + 2 * pad);
                let mut boxed = Mask::blank(w, bh);
                // The letters as ink: the holes the reversed box prints.
                let mut letters = fitted(true);
                if let LayerKind::Text { invert, .. } = &mut letters {
                    *invert = false;
                }
                for (mask, origin) in [(&mut roomy, -(pad as i32)), (&mut boxed, 0)] {
                    render(
                        &mut Drawing {
                            width: w,
                            height: bh,
                            origin: [origin; 2],
                            mask,
                        },
                        &letters,
                        variant,
                        &project.master,
                        &ctx,
                        None,
                        "its own straight text layer",
                        1,
                        renderer,
                    )
                    .unwrap();
                }
                let count = |m: &Mask| m.bits.iter().map(|b| b.count_ones()).sum::<u32>();
                assert_eq!(count(&roomy), count(&boxed), "{renderer:?} 90×{h}");
            }
            assert!(
                clipped_before > 0,
                "{renderer:?}: the old fit should clip somewhere"
            );
        }
        // Refine finds nothing to fix on a fitted dose line.
        let mut project = crate::Project::demo();
        project.master.set_built_in_layout(false).unwrap();
        let mut dose = fitted(true);
        if let LayerKind::Text { value, .. } = &mut dose {
            *value = "{name} 5 mg".into();
        }
        project.master.layers = vec![crate::Layer::placed(
            "Dose".into(),
            [20., 30., 200., 15.],
            dose,
        )];
        assert!(
            crate::refine::check_layout(&project, 2)
                .unwrap()
                .iter()
                .all(|i| i.kind != "text_overflow")
        );
    }

    #[test]
    fn one_dot_outline_has_four_neighbours_and_optional_fill() {
        for hollow in [false, true] {
            assert_eq!(
                outline(&[true], 1, 1, 1, hollow),
                [false, true, false, true, !hollow, true, false, true, false]
            );
        }
    }
}
