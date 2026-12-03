//! The design as artwork: every layer drawn smooth and anti-aliased at screen resolution, in
//! the label's stock and ribbon colours, to compare with the 1-bit dots that print.
//!
//! It lays the label out exactly as a proof does, with the same boxes, turns, type sizes and
//! line breaks, and differs only in how the result becomes pixels:
//!
//! - Text, shapes, tables and the built-in layout are drawn by the proof's own code many times
//!   finer than the printer's dots, then each pixel averages a grid of samples.
//! - Pictures are drawn from the picture the design keeps, at the pixel size, with their
//!   threshold edge anti-aliased or their dithering shown as the grey it stands for. A picture
//!   kept only as dots, and one chosen per variant from a set of dots, is drawn from its dots.
//! - SVG artwork is drawn as vectors.
//! - Codes keep their modules: each dot is a crisp square, as it prints.
//!
//! Nothing here touches a proof: approvals, the print counts and every mask come from the
//! proof renderer alone.

use super::{Drawing, Mask, Pins, draw_layer, draw_template, table_ink};
use crate::layers::Placement;
use crate::{Layer, LayerKind, Master, Variant, fields::Context};

/// Samples across and down each pixel.
const SAMPLES: u32 = 4;
/// The finest a layer is drawn, in pixels to the printer's dot.
const MAX_FINENESS: u32 = 16;
/// The most pixels one fine layer buffer may hold. Larger visible areas draw in pieces.
pub(crate) const LAYER_PIXELS: u64 = 48_000_000;
/// A 4096-square source tile, turned again for curved text, spans at most 5793 pixels
/// per axis. The largest outlined stamp needs two 256-pixel margins on each side,
/// for source coverage and its distance map, still inside the fine-pixel budget.
const TILE_SIDE: u32 = 4096;
/// The most pixels an artwork image may hold. Larger requests get fewer pixels per dot.
pub const MAX_PIXELS: u64 = 40_000_000;
/// The most pixels to the printer's dot an artwork image may have.
pub const MAX_SCALE: u32 = 16;
/// The design drawn smooth, as ink coverage from 0 (bare stock) to 255 (solid ribbon).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artwork {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Pixels to the printer's dot, across and down.
    pub scale: u32,
    /// The printer's resolution the label is laid out at.
    pub dpi: u16,
    pub coverage: Vec<u8>,
}

impl Artwork {
    /// The image in `paper` and `ink` colours, as 8-bit RGBA.
    pub fn colourize(&self, paper: [u8; 3], ink: [u8; 3]) -> Vec<u8> {
        colourize(&self.coverage, paper, ink)
    }

    /// The image as an 8-bit RGB PNG in `paper` and `ink` colours.
    pub fn png(&self, paper: [u8; 3], ink: [u8; 3]) -> Result<Vec<u8>, String> {
        let mut rgb = Vec::with_capacity(self.coverage.len() * 3);
        for &c in &self.coverage {
            rgb.extend(blend(paper, ink, c));
        }
        encode_rgb(self.width, self.height, &rgb)
    }
}

/// Convert display coverage to opaque stock and ribbon pixels.
pub fn colourize(coverage: &[u8], paper: [u8; 3], ink: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(coverage.len() * 4);
    for &c in coverage {
        out.extend(blend(paper, ink, c));
        out.push(255);
    }
    out
}

/// `paper` with `coverage` of 255 of `ink` laid over it.
pub(crate) fn blend(paper: [u8; 3], ink: [u8; 3], coverage: u8) -> [u8; 3] {
    let c = u32::from(coverage);
    [0, 1, 2].map(|i| ((u32::from(paper[i]) * (255 - c) + u32::from(ink[i]) * c + 127) / 255) as u8)
}

/// An 8-bit RGB PNG.
pub(crate) fn encode_rgb(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    {
        let mut png = png::Encoder::new(&mut bytes, width, height);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        let mut writer = png.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgb).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}

/// The most pixels to the dot, up to `scale`, that a `width` × `height` dot label can have
/// within [`MAX_PIXELS`].
pub fn fit_scale(width: u32, height: u32, scale: u32) -> u32 {
    let dots = u64::from(width.max(1)) * u64::from(height.max(1));
    let most = ((MAX_PIXELS / dots) as f64).sqrt().floor() as u32;
    scale.clamp(1, MAX_SCALE).min(most).max(1)
}

/// Draws `variant` of `master` as artwork, `scale` pixels to the printer's dot (fewer when the
/// image would pass [`MAX_PIXELS`]). A layer that can't be drawn is left out, as the editing
/// proof leaves it out.
pub(crate) fn render(
    master: &Master,
    variant: &Variant,
    ctx: &Context,
    scale: u32,
    strict: bool,
) -> Result<Artwork, String> {
    let (width, height) = master.size_dots()?;
    let scale = fit_scale(width, height, scale);
    render_region(master, variant, ctx, scale, [0, 0, width, height], strict)
}

/// Draw a half-open rectangle in label dots, sampling on the same grid as the full artwork.
pub(crate) fn render_region(
    master: &Master,
    variant: &Variant,
    ctx: &Context,
    scale: u32,
    [left, top, right, bottom]: [u32; 4],
    strict: bool,
) -> Result<Artwork, String> {
    let (width, height) = master.size_dots()?;
    if !(1..=MAX_SCALE).contains(&scale)
        || right > width
        || bottom > height
        || left >= right
        || top >= bottom
        || u64::from(right - left) * u64::from(bottom - top) * u64::from(scale).pow(2) > MAX_PIXELS
    {
        return Err(crate::diag!("stage.proof.view_limit").into());
    }
    let mut canvas = Canvas {
        origin: [left * scale, top * scale],
        width: (right - left) * scale,
        height: (bottom - top) * scale,
        scale,
        ink: vec![0.0; ((right - left) * (bottom - top) * scale * scale) as usize],
    };
    if master.built_in_layout() {
        let whole = Place::upright([0.0, 0.0], [width as i32, height as i32]);
        canvas.paint(&whole, (scale * SAMPLES).min(MAX_FINENESS), |region| {
            region.bits(master.dpi, |fine| {
                draw_template(
                    fine,
                    master,
                    variant,
                    region.scale,
                    false,
                    crate::RendererRevision::Original,
                )
            })
        })?;
        if let (Some(logo), Some([x, y, w, h])) = (
            &master.logo,
            crate::template_layout::logo_box(master, width as i32, height as i32),
        ) && w > 0
            && h > 0
        {
            let place = Place::upright([x as f32, y as f32], [w, h]);
            if let Some(source) = &master.logo_source {
                canvas.paint(&place, scale, |region| {
                    picture(source, [0, 0, w, h], region)
                })?;
            } else {
                canvas.paint(&place, 1, |region| {
                    region.bits(master.dpi, |dots| {
                        dots.logo(logo, 0, 0, w, h);
                        Ok(())
                    })
                })?;
            }
        }
    }
    // Inverted boxes on a backing print only where it has ink, as the proof decides.
    let clipped: Vec<usize> = if master.layers.iter().any(|l| {
        !l.hidden
            && matches!(
                l.kind,
                LayerKind::Text {
                    invert: true,
                    clip_to_backing: true,
                    ..
                }
            )
    }) {
        super::box_backings(master, variant, ctx)?
            .into_iter()
            .filter(|(i, b)| {
                b.backed
                    && matches!(
                        master.layers[*i].kind,
                        LayerKind::Text {
                            clip_to_backing: true,
                            ..
                        }
                    )
            })
            .map(|(i, _)| i)
            .collect()
    } else {
        Vec::new()
    };
    for (index, layer) in master.layers.iter().enumerate().filter(|(_, l)| !l.hidden) {
        let [w, h] = layer.box_dots().map(|v| v as i32);
        if w as u32 * h as u32 > crate::units::MAX_DOTS {
            return Err("Imported layer exceeds the render limit.".into());
        }
        let place = Place {
            clip: clipped.contains(&index),
            origin: [layer.x, layer.y],
            size: [w, h],
            placement: Placement::of(layer),
            opaque: matches!(
                &layer.kind,
                LayerKind::Text { invert: true, .. } | LayerKind::Code { .. }
            ),
            covers: match &layer.kind {
                LayerKind::Table { table } => table_ink::opaque_areas(table, w, h, master.dpi),
                _ => Vec::new(),
            },
        };
        let density = match &layer.kind {
            LayerKind::Image {
                source: Some(_),
                binding: None,
                ..
            }
            | LayerKind::Svg { .. } => scale,
            LayerKind::Code { .. } | LayerKind::Image { .. } => 1,
            _ => (scale * SAMPLES).min(MAX_FINENESS),
        };
        if let Err(reason) = canvas.paint(&place, density, |region| {
            draw(index, layer, master, variant, ctx, region)
        }) && strict
        {
            return Err(reason);
        }
    }
    Ok(Artwork {
        width: canvas.width,
        height: canvas.height,
        scale,
        dpi: master.dpi,
        coverage: canvas
            .ink
            .into_iter()
            .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect(),
    })
}

/// A half-open window in fine layer pixels. The full box remains the coordinate system
/// for text layout, vector transforms, and image fitting.
#[derive(Clone, Copy)]
struct Region {
    size: [u32; 2],
    bounds: [u32; 4],
    scale: u32,
}

impl Region {
    fn bits(
        self,
        dpi: u16,
        draw: impl FnOnce(&mut Drawing<'_>) -> Result<(), String>,
    ) -> Result<Local, String> {
        let [left, top, right, bottom] = self.bounds;
        let mut mask = Mask::blank(right - left, bottom - top);
        mask.dpi = dpi.saturating_mul(self.scale as u16);
        draw(&mut Drawing {
            width: self.size[0],
            height: self.size[1],
            origin: [left as i32, top as i32],
            mask: &mut mask,
        })?;
        Ok(self.local(Source::Bits(mask)))
    }

    fn local(self, source: Source) -> Local {
        Local {
            source,
            offset: [self.bounds[0], self.bounds[1]],
            fineness: self.scale as f32,
        }
    }

    fn grey(self, values: Vec<u8>) -> Local {
        let [l, t, r, b] = self.bounds;
        self.local(Source::Grey {
            width: r - l,
            height: b - t,
            values,
        })
    }
}

fn draw(
    index: usize,
    layer: &Layer,
    master: &Master,
    variant: &Variant,
    ctx: &Context,
    region: Region,
) -> Result<Local, String> {
    let named = |reason: String| format!("{}: {reason}", layer.name);
    match &layer.kind {
        LayerKind::Image {
            logo,
            source: Some(source),
            binding: None,
        } => {
            let [w, h] = layer.box_dots();
            let k = (w as f32 / logo.width as f32).min(h as f32 / logo.height as f32);
            let dw = (logo.width as f32 * k).round().max(1.) as i32;
            let dh = (logo.height as f32 * k).round().max(1.) as i32;
            picture(
                source,
                [(w as i32 - dw) / 2, (h as i32 - dh) / 2, dw, dh],
                region,
            )
            .map_err(named)
        }
        LayerKind::Svg { artwork } => Ok(region.grey(
            artwork
                .darkness_region(region.size, region.bounds)
                .map_err(named)?,
        )),
        _ => {
            // Modules and captions use the exact native dots. Smooth source type is sampled
            // at finer sizes; printer hinting belongs only to the final native size.
            let renderer = if matches!(layer.kind, LayerKind::Code { .. }) {
                master.renderer
            } else {
                crate::RendererRevision::Original
            };
            // An exact fit is measured in printer dots, then drawn finer at that size.
            let pinned;
            let layer = match super::text_ink::exact_fit(
                &layer.kind,
                variant,
                master,
                ctx,
                layer.box_dots().map(|v| v as i32),
            )
            .map_err(named)?
            {
                Some(kind) => {
                    pinned = Layer {
                        kind,
                        ..layer.clone()
                    };
                    &pinned
                }
                None => layer,
            };
            let scaled;
            let layer = if region.scale > 1 {
                scaled = Layer {
                    kind: finer(&layer.kind, region.scale),
                    ..layer.clone()
                };
                &scaled
            } else {
                layer
            };
            let mut region = region;
            // A shifted letter just outside the tile can enter its left or top edge.
            if let LayerKind::Text {
                invert: true,
                knockout_spread,
                ..
            } = &layer.kind
            {
                let [x, y] = knockout_spread.axes();
                if x {
                    region.bounds[0] = region.bounds[0].saturating_sub(region.scale);
                }
                if y {
                    region.bounds[1] = region.bounds[1].saturating_sub(region.scale);
                }
            }
            region.bits(master.dpi, |fine| {
                draw_layer(
                    fine,
                    index,
                    layer,
                    master,
                    variant,
                    ctx,
                    &mut Pins {
                        inspected: None,
                        capture: None,
                        frozen: None,
                        codes: Vec::new(),
                    },
                    region.scale,
                    renderer,
                )
            })
        }
    }
}

/// Fit the picture inside its layer, then crop its samples, keeping the neighbours
/// that determine the anti-aliased threshold at the edge of the viewport.
fn picture(source: &crate::ImageSource, area: [i32; 4], region: Region) -> Result<Local, String> {
    let [x, y, w, h] = area.map(|v| v as u32 * region.scale);
    let [left, top, right, bottom] = region.bounds;
    let l = left.saturating_sub(x).saturating_sub(1).min(w);
    let t = top.saturating_sub(y).saturating_sub(1).min(h);
    let r = (right.saturating_sub(x) + 1).min(w);
    let b = (bottom.saturating_sub(y) + 1).min(h);
    if l >= r || t >= b {
        return Ok(region.local(Source::Grey {
            width: 0,
            height: 0,
            values: Vec::new(),
        }));
    }
    let values = source.coverage([w, h], [l, t, r, b])?;
    Ok(Region {
        bounds: [x + l, y + t, x + r, y + b],
        ..region
    }
    .grey(values))
}

/// `kind` with every length in dots grown `k` times, to draw it `k` times finer.
pub(super) fn finer(kind: &LayerKind, k: u32) -> LayerKind {
    let kf = k as f32;
    let mut finer = kind.clone();
    match &mut finer {
        LayerKind::Text {
            font_size,
            letter_spacing,
            arc,
            spans,
            ..
        } => {
            *font_size *= kf;
            *letter_spacing *= kf;
            if let Some(arc) = arc {
                arc.radius *= kf;
            }
            for span in spans {
                if let Some(size) = &mut span.font_size {
                    *size *= kf;
                }
            }
        }
        LayerKind::Shape {
            stroke, options, ..
        } => {
            *stroke *= kf;
            if let Some(radius) = &mut options.radius {
                *radius *= kf;
            }
        }
        LayerKind::Table { table } => {
            let grow = |style: &mut crate::tables::CellStyle| {
                if let Some(size) = &mut style.font_size {
                    *size *= kf;
                }
                if let Some(padding) = &mut style.padding {
                    *padding *= kf;
                }
            };
            grow(&mut table.style);
            for cell in table.cells.iter_mut().flatten() {
                grow(&mut cell.style);
            }
        }
        LayerKind::Code { .. } | LayerKind::Svg { .. } | LayerKind::Image { .. } => {}
    }
    finer
}

/// What a layer drew in its own box.
struct Local {
    source: Source,
    /// Where the drawing's top-left corner sits in the layer's box, in fine pixels.
    offset: [u32; 2],
    /// The drawing's pixels to the dot.
    fineness: f32,
}

enum Source {
    /// Ink or paper.
    Bits(Mask),
    /// Ink from 0 to 255.
    Grey {
        width: u32,
        height: u32,
        values: Vec<u8>,
    },
}

impl Local {
    /// The drawing's pixel column (`axis` 0) or row (1) at `at` dots across the layer's box.
    fn pixel(&self, axis: usize, at: f32) -> Option<u32> {
        let p = at * self.fineness;
        (p >= 0.)
            .then_some(p as u32)?
            .checked_sub(self.offset[axis])
    }

    /// The ink at pixel `[x, y]` of the drawing, out of 255; none past its edges.
    fn ink(&self, x: u32, y: u32) -> u8 {
        match &self.source {
            Source::Bits(mask) => {
                if mask.ink(x, y) {
                    255
                } else {
                    0
                }
            }
            Source::Grey {
                width,
                height,
                values,
            } => {
                if x < *width && y < *height {
                    values[(y * width + x) as usize]
                } else {
                    0
                }
            }
        }
    }

    /// The ink at `[x, y]` dots in the layer's box, out of 255.
    fn at(&self, [x, y]: [f32; 2]) -> u8 {
        match (self.pixel(0, x), self.pixel(1, y)) {
            (Some(px), Some(py)) => self.ink(px, py),
            _ => 0,
        }
    }
}

/// One line of samples across an upright layer's box: whether it falls in the box, the
/// drawing's pixel there and the box's dot.
#[derive(Clone, Copy)]
struct Line {
    inside: bool,
    pixel: Option<u32>,
    dot: i32,
}

/// Where a layer's box sits on the label, as a proof places it.
struct Place {
    /// The box's top-left corner before turning, in dots.
    origin: [f32; 2],
    /// The box in whole dots.
    size: [i32; 2],
    placement: Placement,
    /// The whole box covers what lies beneath it.
    opaque: bool,
    /// Parts of the box, `[x, y, w, h]` in its dots, that cover what lies beneath them.
    covers: Vec<[i32; 4]>,
    /// The covering box keeps its ink only where ink lies beneath it.
    clip: bool,
}

impl Place {
    fn upright(origin: [f32; 2], size: [i32; 2]) -> Place {
        Place {
            origin,
            size,
            placement: Placement::new(origin, size.map(|v| v as u32), (0., 1.)),
            opaque: false,
            covers: Vec::new(),
            clip: false,
        }
    }

    /// Whether the box's dot `[x, y]` covers what lies beneath it.
    fn covers(&self, x: i32, y: i32) -> bool {
        self.opaque
            || self
                .covers
                .iter()
                .any(|&[cx, cy, cw, ch]| x >= cx && y >= cy && x < cx + cw && y < cy + ch)
    }
}

/// The label being drawn: ink from 0 to 1 per pixel.
struct Canvas {
    origin: [u32; 2],
    width: u32,
    height: u32,
    scale: u32,
    ink: Vec<f32>,
}

impl Canvas {
    /// Lays `local` on the label at `place`. Each pixel takes [`SAMPLES`]² samples of the
    /// layer's box; ink lies over what's beneath, and covering parts of the box replace it.
    fn paint(
        &mut self,
        place: &Place,
        density: u32,
        mut draw: impl FnMut(Region) -> Result<Local, String>,
    ) -> Result<(), String> {
        let [left, top, right, bottom] = place.placement.bounds();
        let s = self.scale as f32;
        let [x, y] = self.origin;
        let output = [
            ((left * s).floor() as u32).max(x),
            ((top * s).floor() as u32).max(y),
            ((right * s).ceil() as u32).min(x + self.width),
            ((bottom * s).ceil() as u32).min(y + self.height),
        ];
        let size = place.size.map(|v| v as u32 * density);
        let mut pending = vec![output];
        while let Some([x0, y0, x1, y1]) = pending.pop() {
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let corners = [[x0, y0], [x1, y0], [x0, y1], [x1, y1]].map(|p| {
                place
                    .placement
                    .to_local(p.map(|v| v as f32 / s))
                    .map(|v| v * density as f32)
            });
            let lo = |axis: usize| {
                corners
                    .iter()
                    .map(|p| p[axis])
                    .fold(f32::INFINITY, f32::min)
                    .floor()
                    .max(0.) as u32
            };
            let hi = |axis: usize| {
                (corners
                    .iter()
                    .map(|p| p[axis])
                    .fold(f32::NEG_INFINITY, f32::max)
                    .ceil() as u32)
                    .min(size[axis])
            };
            let [l, t, r, b] = [lo(0), lo(1), hi(0), hi(1)];
            // One neighbour covers roundoff at fractional placement and rotated clip edges.
            let [l, t, r, b] = [
                l.saturating_sub(1),
                t.saturating_sub(1),
                (r + 1).min(size[0]),
                (b + 1).min(size[1]),
            ];
            if l >= r || t >= b {
                continue;
            }
            if r - l > TILE_SIDE || b - t > TILE_SIDE {
                // Split output pixels, so the rotated source windows may overlap but no
                // destination pixel composites the layer twice.
                if x1 - x0 >= y1 - y0 {
                    let mid = x0 + (x1 - x0) / 2;
                    pending.extend([[x0, y0, mid, y1], [mid, y0, x1, y1]]);
                } else {
                    let mid = y0 + (y1 - y0) / 2;
                    pending.extend([[x0, y0, x1, mid], [x0, mid, x1, y1]]);
                }
                continue;
            }
            let local = draw(Region {
                size,
                bounds: [l, t, r, b],
                scale: density,
            })?;
            self.paint_pixels(place, &local, [x0, y0, x1, y1]);
        }
        Ok(())
    }

    fn paint_pixels(&mut self, place: &Place, local: &Local, [x0, y0, x1, y1]: [u32; 4]) {
        let [w, h] = place.size;
        let [x, y] = self.origin;
        let s = self.scale as f32;
        let step = 1.0 / (s * SAMPLES as f32);
        let n = (SAMPLES * SAMPLES) as f32;
        let centre = |sample: u32| sample as f32 * step + step / 2.0;
        // An upright box maps each column and row of samples on its own, once.
        let upright = place.placement.upright().then(|| {
            let lines = |axis: usize, from: u32, to: u32, size: i32| -> Vec<Line> {
                (from * SAMPLES..to * SAMPLES)
                    .map(|sample| {
                        let at = centre(sample) - place.origin[axis];
                        Line {
                            inside: at >= 0.0 && at < size as f32,
                            pixel: local.pixel(axis, at),
                            dot: at.floor() as i32,
                        }
                    })
                    .collect()
            };
            (lines(0, x0, x1, w), lines(1, y0, y1, h))
        });
        for py in y0..y1 {
            for px in x0..x1 {
                // Samples that cover what's beneath, the ink among them, and ink elsewhere.
                let (mut covered, mut covering_ink, mut over) = (0u32, 0u32, 0u32);
                let mut sample = |inside: bool, ink: u8, covers: bool| {
                    if inside {
                        if covers {
                            covered += 1;
                            covering_ink += u32::from(ink);
                        } else {
                            over += u32::from(ink);
                        }
                    }
                };
                for j in 0..SAMPLES {
                    for i in 0..SAMPLES {
                        if let Some((columns, rows)) = &upright {
                            let c = columns[((px - x0) * SAMPLES + i) as usize];
                            let r = rows[((py - y0) * SAMPLES + j) as usize];
                            let inside = c.inside && r.inside;
                            let ink = match (c.pixel, r.pixel) {
                                (Some(x), Some(y)) if inside => local.ink(x, y),
                                _ => 0,
                            };
                            sample(inside, ink, inside && place.covers(c.dot, r.dot));
                        } else {
                            let at = place
                                .placement
                                .to_local([centre(px * SAMPLES + i), centre(py * SAMPLES + j)]);
                            let inside = at[0] >= 0.0
                                && at[1] >= 0.0
                                && at[0] < w as f32
                                && at[1] < h as f32;
                            let ink = if inside { local.at(at) } else { 0 };
                            let covers =
                                inside && place.covers(at[0].floor() as i32, at[1].floor() as i32);
                            sample(inside, ink, covers);
                        }
                    }
                }
                if covered == 0 && over == 0 {
                    continue;
                }
                let covered = covered as f32 / n;
                let mut covering_ink = covering_ink as f32 / (255.0 * n);
                let over = over as f32 / (255.0 * n);
                let pixel = &mut self.ink[((py - y) * self.width + (px - x)) as usize];
                if place.clip {
                    covering_ink *= *pixel;
                }
                // What showed before stays only where this layer neither inks nor covers.
                *pixel = (*pixel * (1.0 - covered - over).max(0.0) + covering_ink + over).min(1.0);
            }
        }
    }
}
