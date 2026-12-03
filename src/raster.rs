use crate::typeset::{self, Spec};
use crate::{LayerKind, Layout, Logo, Master, Ribbon, Stock, Variant, Wrap, fonts};
use serde::{Deserialize, Serialize};
use std::path::Path;
mod glyph;
pub(crate) mod knockout;
use crate::RendererRevision;
mod serial_text;
use serial_text::TextLayout;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum FrozenLayer {
    Text(TextLayout),
    Qr(crate::codes::QrLayout),
    Linear(crate::codes::LinearLayout),
    /// A table's numbered cells, by row × columns + column.
    Table(std::collections::BTreeMap<usize, FrozenLayer>),
}
pub(crate) type FrozenLayout = std::collections::BTreeMap<usize, FrozenLayer>;

/// Glyph coverage, out of 255, at or above which a dot prints. Just under half: of the levels
/// tried from 64 to 160, it breaks the fewest 6–8 pt glyphs across the bundled sans faces,
/// keeping thin stems without filling the counters of bold type. Lower levels only help
/// hairline serifs, which dropout control serves better. `small_type_keeps_its_shapes`
/// holds the result.
pub(crate) const INK_COVERAGE: u8 = 110;

pub(crate) mod byte_string {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(value: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(value))
    }
    pub fn deserialize<'de, D: Deserializer<'de>, T: From<Vec<u8>>>(d: D) -> Result<T, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Bytes {
            Text(String),
            Legacy(Vec<u8>),
        }
        match Bytes::deserialize(d)? {
            Bytes::Text(s) => STANDARD.decode(s).map_err(serde::de::Error::custom),
            Bytes::Legacy(b) => Ok(b),
        }
        .map(T::from)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mask {
    #[serde(default = "default_dpi")]
    pub dpi: u16,
    pub width: u32,
    pub height: u32,
    #[serde(with = "byte_string")]
    pub bits: Vec<u8>,
}
fn default_dpi() -> u16 {
    300
}
pub(crate) fn set_dot(bits: &mut [u8], stride: u32, x: u32, y: u32, ink: bool) {
    let byte = &mut bits[(y * stride + x / 8) as usize];
    let flag = 0x80 >> (x % 8);
    if ink { *byte |= flag } else { *byte &= !flag }
}

impl Mask {
    pub(crate) fn blank(w: u32, h: u32) -> Self {
        Self {
            width: w,
            height: h,
            dpi: crate::units::DEFAULT_DPI,
            bits: vec![0; (w.div_ceil(8) * h) as usize],
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if !crate::units::DPI.contains(&self.dpi)
            || self.width == 0
            || self.height == 0
            || self.width > crate::units::MAX_MASK_SIDE
            || self.height > crate::units::MAX_MASK_SIDE
            || self.width.saturating_mul(self.height) > crate::units::MAX_DOTS
            || self.bits.len() != (self.width.div_ceil(8) * self.height) as usize
        {
            Err("Invalid one-bit mask geometry.".into())
        } else {
            Ok(())
        }
    }
    /// The inked area as `[left, top, right, bottom]`, inclusive, or `None` when blank.
    pub fn ink_bounds(&self) -> Option<[u32; 4]> {
        let stride = self.width.div_ceil(8) as usize;
        let mut bounds: Option<[u32; 4]> = None;
        for y in 0..self.height {
            let row = &self.bits[y as usize * stride..(y as usize + 1) * stride];
            if row.iter().all(|b| *b == 0) {
                continue;
            }
            let first = (0..self.width).find(|&x| self.ink(x, y));
            let last = (0..self.width).rev().find(|&x| self.ink(x, y));
            if let (Some(l), Some(r)) = (first, last) {
                bounds = Some(match bounds {
                    None => [l, y, r, y],
                    Some([bl, bt, br, _]) => [bl.min(l), bt, br.max(r), y],
                });
            }
        }
        bounds
    }

    pub(crate) fn translated(&self, dx: i32, dy: i32) -> Self {
        let mut shifted = Self::blank(self.width, self.height);
        shifted.dpi = self.dpi;
        for y in 0..self.height {
            for x in 0..self.width {
                if self.ink(x, y) {
                    shifted.set(x as i32 + dx, y as i32 + dy, true);
                }
            }
        }
        shifted
    }

    pub fn ink(&self, x: u32, y: u32) -> bool {
        x < self.width
            && y < self.height
            && (self.bits[(y * self.width.div_ceil(8) + x / 8) as usize] & (0x80 >> (x % 8))) != 0
    }
    pub(crate) fn set(&mut self, x: i32, y: i32, ink: bool) {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return;
        }
        set_dot(
            &mut self.bits,
            self.width.div_ceil(8),
            x as u32,
            y as u32,
            ink,
        );
    }
    pub(crate) fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, ink: bool) {
        for r in y.max(0)..(y + h).min(self.height as i32) {
            for c in x.max(0)..(x + w).min(self.width as i32) {
                self.set(c, r, ink);
            }
        }
    }
    pub fn colourize(&self, paper: [u8; 3], ink: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::with_capacity((self.width * self.height * 4) as usize);
        for y in 0..self.height {
            for x in 0..self.width {
                out.extend(if self.ink(x, y) { ink } else { paper });
                out.push(255);
            }
        }
        out
    }
    pub fn save_png(&self, path: impl AsRef<Path>) -> Result<(), String> {
        crate::dirs::atomic_export(path.as_ref(), &self.png()?)
    }

    /// The mask as a one-bit greyscale PNG: ink black, paper white, one pixel per dot.
    pub fn png(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let mut bytes = Vec::new();
        {
            let mut png = png::Encoder::new(&mut bytes, self.width, self.height);
            png.set_color(png::ColorType::Grayscale);
            png.set_depth(png::BitDepth::One);
            let mut writer = png.write_header().map_err(|e| e.to_string())?;
            let pixels: Vec<u8> = self.bits.iter().map(|p| !p).collect();
            writer
                .write_image_data(&pixels)
                .map_err(|e| e.to_string())?;
            writer.finish().map_err(|e| e.to_string())?;
        }
        Ok(bytes)
    }
    pub(crate) fn drawing(&mut self) -> Drawing<'_> {
        Drawing {
            width: self.width,
            height: self.height,
            origin: [0, 0],
            mask: self,
        }
    }
}

/// A window onto a layer's full drawing coordinates. Layout keeps the full width and height;
/// the backing mask stores only the half-open rectangle returned by `bounds`.
pub(crate) struct Drawing<'a> {
    width: u32,
    height: u32,
    origin: [i32; 2],
    mask: &'a mut Mask,
}

impl Drawing<'_> {
    fn replace(&mut self, mask: Mask) {
        if self.mask.width == mask.width && self.mask.height == mask.height {
            *self.mask = mask;
        } else {
            let [left, top, right, bottom] = self.bounds();
            for y in top..bottom {
                for x in left..right {
                    self.set(x, y, mask.ink(x as u32, y as u32));
                }
            }
        }
    }

    fn bounds(&self) -> [i32; 4] {
        let [x, y] = self.origin;
        [
            x,
            y,
            x + self.mask.width as i32,
            y + self.mask.height as i32,
        ]
    }

    fn set(&mut self, x: i32, y: i32, ink: bool) {
        self.mask.set(x - self.origin[0], y - self.origin[1], ink);
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, ink: bool) {
        self.mask
            .rect(x - self.origin[0], y - self.origin[1], w, h, ink);
    }
    /// Sets `pars` in the box at (`x`, `y`), `w` by `h` dots, and draws it, clipped to the box.
    /// Returns the type size used.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text(
        &mut self,
        pars: &[Vec<char>],
        spec: &Spec,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        ink: bool,
    ) -> Result<Option<f32>, String> {
        if pars.iter().all(|p| p.is_empty()) || w <= 0 || h <= 0 {
            return Ok(None);
        }
        let setting = typeset::set(spec, pars, x, y, w, h);
        self.draw_setting(&setting, spec, [x, y, w, h], ink)?;
        Ok(Some(setting.size))
    }

    fn draw_setting(
        &mut self,
        setting: &typeset::Setting,
        spec: &Spec,
        [x, y, w, h]: [i32; 4],
        ink: bool,
    ) -> Result<(), String> {
        let [left, top, right, bottom] = self.bounds();
        let (left, top, right, bottom) =
            (left.max(x), top.max(y), right.min(x + w), bottom.min(y + h));
        if left >= right || top >= bottom {
            return Ok(());
        }
        for g in &setting.glyphs {
            let pen = g.pen.round() as i32;
            let baseline = g.baseline.round() as i32;
            let m = glyph::window_stamp(
                spec.font,
                g.id,
                setting.size,
                spec.dropout,
                spec.renderer,
                0,
                || [left - pen, top - baseline, right - pen, bottom - baseline],
            )?;
            let gx = pen + m.left;
            let gy = baseline - m.top;
            for b in gy.max(top)..(gy + m.height as i32).min(bottom) {
                for a in gx.max(left)..(gx + m.width as i32).min(right) {
                    if m.dots[(b - gy) as usize * m.width + (a - gx) as usize] {
                        self.set(a, b, ink)
                    }
                }
            }
        }
        Ok(())
    }

    /// One line of the built-in layout in `family`, shrunk to fit as it always has been.
    /// `scale` is how many times finer than the printer's dots the line is drawn.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn label_line(
        &mut self,
        s: &str,
        family: &str,
        bold: bool,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        desired: f32,
        align: &str,
        valign: &str,
        ink: bool,
        scale: u32,
        renderer: RendererRevision,
    ) -> Result<(), String> {
        let face = fonts::face(family, crate::text_weight(bold, None), false);
        let spec = Spec {
            font: &face.font,
            size: desired,
            slanted: face.italic,
            // A chosen label font is set with its kerning; the default keeps its old spacing.
            kerning: !family.trim().is_empty(),
            letter_spacing: 0.,
            line_height: None,
            wrap: Wrap::Shrink,
            align,
            valign,
            renderer,
            dropout: face.dropout_control(),
            max_size: typeset::MAX_SIZE * scale as f32,
        };
        self.text(&[s.chars().collect()], &spec, x, y, w, h, ink)
            .map(drop)
    }
    fn logo(&mut self, l: &Logo, x: i32, y: i32, w: i32, h: i32) {
        if w <= 0 || h <= 0 {
            return;
        }
        let [left, top, right, bottom] = self.bounds();
        for dy in (top - y).max(0)..(bottom - y).min(h) {
            for dx in (left - x).max(0)..(right - x).min(w) {
                if l.ink(
                    dx as u32 * l.width / w as u32,
                    dy as u32 * l.height / h as u32,
                ) {
                    self.set(x + dx, y + dy, true);
                }
            }
        }
    }
}

/// Coverage, out of 255, a run must reach somewhere for dropout control to keep a dot in it.
/// Fainter runs are antialiasing at a stroke's edge, not a stroke.
const DROPOUT_FLOOR: u8 = 40;

/// Which of a glyph's `w` × `h` coverage values print. A value prints at `threshold`
/// or above. With `dropout`, every row and column run of coverage that reaches
/// [`DROPOUT_FLOOR`] but prints nowhere keeps its strongest dot, as a hinted rasteriser's
/// dropout control does, so a stroke thinner than a dot doesn't vanish.
fn glyph_dots(coverage: &[u8], w: usize, h: usize, dropout: bool, threshold: u8) -> Vec<bool> {
    let mut dots: Vec<bool> = coverage.iter().map(|c| *c >= threshold).collect();
    if !dropout {
        return dots;
    }
    let mut keep = |run: &mut dyn Iterator<Item = usize>| {
        let mut best: Option<usize> = None;
        let mut printed = false;
        let finish = |best: &mut Option<usize>, printed: &mut bool, dots: &mut Vec<bool>| {
            if let Some(i) = best.take()
                && !*printed
                && coverage[i] >= DROPOUT_FLOOR
            {
                dots[i] = true;
            }
            *printed = false;
        };
        for i in run {
            if coverage[i] == 0 {
                finish(&mut best, &mut printed, &mut dots);
                continue;
            }
            printed |= coverage[i] >= threshold;
            if best.is_none_or(|b| coverage[i] > coverage[b]) {
                best = Some(i);
            }
        }
        finish(&mut best, &mut printed, &mut dots);
    };
    for row in 0..h {
        keep(&mut (row * w..(row + 1) * w));
    }
    for col in 0..w {
        keep(&mut (0..h).map(|row| row * w + col));
    }
    dots
}

pub(crate) fn render(master: &Master, variant: &Variant) -> Result<Mask, String> {
    render_at(master, variant, &crate::fields::Context::now(variant))
}

pub(crate) fn render_at(
    master: &Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
) -> Result<Mask, String> {
    render_layers(master, variant, ctx, None, None)
}

/// The strict renderer every production caller uses: any layer issue is an error.
pub(crate) fn render_layers(
    master: &Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
    capture: Option<&mut FrozenLayout>,
    frozen: Option<&FrozenLayout>,
) -> Result<Mask, String> {
    let (mask, issue) = compose(master, variant, ctx, capture, frozen, None, None)?;
    issue.map_or(Ok(mask), |(_, reason)| Err(reason))
}

type LayerIssue = (usize, String);

/// Keep recoverable artwork errors attached to the editing preview.
pub(crate) fn preview(
    master: &Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
) -> Result<(Mask, Option<LayerIssue>), String> {
    compose(master, variant, ctx, None, None, None, None)
}

/// What drew the editing preview's dots, for the dot check.
pub(crate) struct Trace {
    pub codes: Vec<(usize, crate::codes::Footprint, bool)>,
    /// For each dot, row by row: the layer that last drew or covered it, as its index plus one;
    /// [`Trace::LOGO`] for the built-in layout's logo; 0 for the rest of the built-in layout,
    /// or for paper nothing covered.
    pub owners: Vec<u16>,
    /// Each visible text layer's own box as drawn, before it was turned and placed.
    pub texts: Vec<(usize, Mask)>,
    /// How each visible inverted text box sits on the ink beneath it.
    pub backings: Vec<(usize, BoxBacking)>,
}

impl Trace {
    pub const LOGO: u16 = u16::MAX;

    fn new(master: &Master) -> Result<Self, String> {
        let (width, height) = master.size_dots()?;
        Ok(Self {
            owners: vec![0; (width * height) as usize],
            texts: Vec::new(),
            codes: Vec::new(),
            backings: Vec::new(),
        })
    }
}

/// The editing preview with what drew it. The dots are exactly [`preview`]'s.
pub(crate) fn traced(
    master: &Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
) -> Result<(Mask, Trace), String> {
    let mut trace = Trace::new(master)?;
    let (mask, _) = compose(master, variant, ctx, None, None, Some(&mut trace), None)?;
    Ok((mask, trace))
}

type BeforeLayer<'a> = dyn FnMut(usize, &Mask, &[u16]) + 'a;

/// Inspect the visible ink and its owners immediately before each layer paints. Returns how
/// each inverted text box sits on its backing.
pub(crate) fn visit_underlays(
    master: &Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
    visit: &mut BeforeLayer<'_>,
) -> Result<Vec<(usize, BoxBacking)>, String> {
    let mut trace = Trace::new(master)?;
    compose(
        master,
        variant,
        ctx,
        None,
        None,
        Some(&mut trace),
        Some(visit),
    )?;
    Ok(trace.backings)
}

#[cfg(test)]
thread_local! { pub(crate) static COMPOSITIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

fn compose<'a>(
    master: &'a Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
    capture: Option<&'a mut FrozenLayout>,
    frozen: Option<&'a FrozenLayout>,
    mut trace: Option<&mut Trace>,
    mut before_layer: Option<&mut BeforeLayer<'_>>,
) -> Result<(Mask, Option<LayerIssue>), String> {
    #[cfg(test)]
    COMPOSITIONS.set(COMPOSITIONS.get() + 1);
    let mut issue = None;
    let mut pins = Pins {
        inspected: trace.is_some().then(Vec::new),
        capture,
        frozen,
        codes: Vec::new(),
    };
    let (width, height) = master.size_dots()?;
    let mut out = Mask::blank(width, height);
    out.dpi = master.dpi;
    if master.built_in_layout() {
        draw_template(
            &mut out.drawing(),
            master,
            variant,
            1,
            true,
            master.renderer,
        )?;
        if let Some(trace) = trace.as_deref_mut()
            && master.logo.is_some()
            && let Some([x, y, w, h]) =
                crate::template_layout::logo_box(master, width as i32, height as i32)
        {
            for row in y.max(0)..(y + h).min(height as i32) {
                for col in x.max(0)..(x + w).min(width as i32) {
                    trace.owners[(row as u32 * width + col as u32) as usize] = Trace::LOGO;
                }
            }
        }
    }
    let mut protected = master
        .layers
        .iter()
        .any(|l| !l.hidden && matches!(l.kind, LayerKind::Code { .. }))
        .then(|| Mask::blank(width, height));
    for (index, layer) in master.layers.iter().enumerate().filter(|(_, l)| !l.hidden) {
        let [w, h] = layer.box_dots().map(|v| v as i32);
        if w as u32 * h as u32 > crate::units::MAX_DOTS {
            return Err("Imported layer exceeds the render limit.".into());
        }
        let mut local = Mask::blank(w as u32, h as u32);
        let opaque = matches!(
            &layer.kind,
            LayerKind::Text { invert: true, .. } | LayerKind::Code { .. }
        );
        // An inverted header covers what lies beneath it, like an inverted text box.
        let covers = match &layer.kind {
            LayerKind::Table { table } => table_ink::opaque_areas(table, w, h, master.dpi),
            _ => Vec::new(),
        };
        if let Err(reason) = draw_layer(
            &mut local.drawing(),
            index,
            layer,
            master,
            variant,
            ctx,
            &mut pins,
            1,
            master.renderer,
        ) {
            issue.get_or_insert((index, reason));
            continue;
        }
        if let Some(trace) = trace.as_deref_mut() {
            if let Some(visit) = before_layer.as_deref_mut() {
                visit(index, &out, &trace.owners);
            } else if matches!(&layer.kind, LayerKind::Text { .. }) {
                trace.texts.push((index, local.clone()));
            }
        }
        let is_code = matches!(&layer.kind, LayerKind::Code { .. });
        let place = crate::layers::Placement::of(layer);
        // An inverted box on a backing changes only the dots that have ink beneath them.
        let mut clip = false;
        if let LayerKind::Text {
            invert: true,
            clip_to_backing,
            ..
        } = &layer.kind
            && (*clip_to_backing || trace.is_some())
        {
            let backing = BoxBacking::measure(&local, &place, &out);
            clip = *clip_to_backing && backing.backed;
            if let Some(trace) = trace.as_deref_mut() {
                trace.backings.push((index, backing));
            }
        }
        let [x0, y0, x1, y1] = place.bounds();
        if is_code && !place.fits(width, height, 0, 0) {
            issue.get_or_insert_with(|| {
                (
                    index,
                    format!("{}: code extends past the printable area.", layer.name),
                )
            });
        }
        for y in (y0.floor() as i32).max(0)..(y1.ceil() as i32).min(height as i32) {
            for x in (x0.floor() as i32).max(0)..(x1.ceil() as i32).min(width as i32) {
                let [lx, ly] = place.sample_dot(x, y);
                if lx >= 0 && ly >= 0 && lx < w && ly < h {
                    if clip && !out.ink(x as u32, y as u32) {
                        continue;
                    }
                    let on = local.ink(lx as u32, ly as u32);
                    if on
                        || opaque
                        || covers.iter().any(|&[cx, cy, cw, ch]| {
                            lx >= cx && ly >= cy && lx < cx + cw && ly < cy + ch
                        })
                    {
                        if let Some(reserved) = &mut protected {
                            if reserved.ink(x as u32, y as u32) && out.ink(x as u32, y as u32) != on
                            {
                                issue.get_or_insert_with(|| {
                                    (
                                        index,
                                        format!(
                                            "{} obscures a barcode or its quiet zone.",
                                            layer.name
                                        ),
                                    )
                                });
                            }
                            if is_code {
                                reserved.set(x, y, true);
                            }
                        }
                        out.set(x, y, on);
                        if let Some(trace) = trace.as_deref_mut() {
                            // A design holds at most `MAX_LAYERS` layers, well inside u16.
                            trace.owners[(y as u32 * width + x as u32) as usize] =
                                (index + 1) as u16;
                        }
                    }
                }
            }
        }
    }
    if issue.is_none() {
        for (layer, code, expected) in pins.codes {
            verify_code(&out, layer, code, &expected)?;
        }
    }
    if let (Some(trace), Some(codes)) = (trace, pins.inspected) {
        trace.codes = codes;
    }
    Ok((out, issue))
}

/// Numbered proofs pin each serial's layout: captured at approval, enforced when printing.
struct Pins<'a> {
    inspected: Option<Vec<(usize, crate::codes::Footprint, bool)>>,
    capture: Option<&'a mut FrozenLayout>,
    frozen: Option<&'a FrozenLayout>,
    codes: Vec<(&'a crate::Layer, crate::CodeKind, String)>,
}

impl Pins<'_> {
    fn numbered(&self) -> bool {
        self.capture.is_some() || self.frozen.is_some()
    }
}

/// Draws one layer into its own box. An error belongs to this layer alone: the preview keeps
/// the rest of the label and marks it, while the strict renderer refuses the proof.
///
/// `scale` is how many times finer than the printer's dots the box is drawn, with `layer`'s
/// lengths already grown to match; every proof draws at 1.
#[allow(clippy::too_many_arguments)]
fn draw_layer<'a>(
    local: &mut Drawing<'_>,
    index: usize,
    layer: &'a crate::Layer,
    master: &Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
    pins: &mut Pins<'a>,
    scale: u32,
    renderer: RendererRevision,
) -> Result<(), String> {
    let (w, h) = (local.width as i32, local.height as i32);
    let named = |e: String| format!("{}: {e}", layer.name);
    match &layer.kind {
        LayerKind::Code {
            code,
            check,
            ecc,
            readable,
            ..
        } => {
            let numbered = pins.numbered();
            let serial = numbered
                && master.dynamic_fields
                && crate::fields::templates(&layer.kind)
                    .into_iter()
                    .any(crate::fields::uses_serial);
            if serial
                && (*readable
                    || matches!(
                        code,
                        crate::CodeKind::DataMatrix
                            | crate::CodeKind::Gs1DataMatrix
                            | crate::CodeKind::Aztec
                            | crate::CodeKind::Pdf417
                    ))
            {
                return Err(named(
                    "this serial needs a fixed code layout. Use QR or linear bars with the readable caption turned off.".into(),
                ));
            }
            let resolved =
                crate::codes::layer_payload_at(&layer.kind, variant, master.dynamic_fields, ctx)
                    .map_err(named)?;
            let pin = if numbered && *code == crate::CodeKind::Qr {
                Some(if let Some(frozen) = pins.frozen {
                    let Some(FrozenLayer::Qr(layout)) = frozen.get(&index) else {
                        return Err(named("missing approved QR dimensions.".into()));
                    };
                    *layout
                } else {
                    let layout = crate::codes::qr_layout(&resolved, *ecc).map_err(named)?;
                    if let Some(capture) = pins.capture.as_deref_mut() {
                        capture.insert(index, FrozenLayer::Qr(layout));
                    }
                    layout
                })
            } else {
                None
            };
            let raster = crate::codes::layer_mask(
                &layer.kind,
                &resolved,
                w as u32,
                h as u32,
                &master.label_font,
                renderer,
                pin,
            )
            .map_err(named)?;
            if let (Some(list), Some(footprint)) = (&mut pins.inspected, raster.footprint) {
                let retail = crate::codes::retail_payload(*code, &resolved);
                list.push((index, footprint, retail));
            }
            local.replace(raster.mask);
            if serial && let Some(current) = raster.linear {
                if let Some(frozen) = pins.frozen {
                    let approved = match frozen.get(&index) {
                        Some(FrozenLayer::Linear(layout)) => *layout,
                        None => {
                            // Early version 4 proofs stored text and QR pins only.
                            // Recover this barcode's grid from the original proof value.
                            let start = crate::fields::Context {
                                number: variant.counter.start,
                                ..*ctx
                            };
                            let value = crate::codes::layer_payload_at(
                                &layer.kind,
                                variant,
                                master.dynamic_fields,
                                &start,
                            )
                            .map_err(named)?;
                            crate::codes::LinearLayout::for_value(*code, &value, *check, w as u32)
                                .map_err(named)?
                        }
                        _ => return Err(named("invalid approved barcode layout.".into())),
                    };
                    if current != approved {
                        return Err(named(format!(
                            "serial {} needs a different barcode width than the approved proof. Pad the serial and approve again.",
                            ctx.number
                        )));
                    }
                } else if let Some(capture) = pins.capture.as_deref_mut() {
                    capture.insert(index, FrozenLayer::Linear(current));
                }
            }
            if numbered {
                let expected = crate::codes::scan_text(*code, &resolved, *check).map_err(named)?;
                pins.codes.push((layer, *code, expected));
            }
        }
        LayerKind::Text { .. } => {
            let pin = match (pins.capture.as_deref_mut(), pins.frozen) {
                (Some(capture), _) => Some(text_ink::Pin::Capture(index, capture)),
                (_, Some(layout)) => Some(text_ink::Pin::Use(index, layout)),
                _ => None,
            };
            text_ink::render(
                local,
                &layer.kind,
                variant,
                master,
                ctx,
                pin,
                "its own straight text layer",
                scale,
                renderer,
            )
            .map_err(named)?;
            local.mask.spread_reversed_text(&layer.kind, scale);
        }
        LayerKind::Svg { artwork } => {
            local.replace(artwork.mask(w as u32, h as u32).map_err(named)?)
        }
        LayerKind::Table { table } => {
            let pin = match (pins.capture.as_deref_mut(), pins.frozen) {
                (Some(capture), _) => Some(table_ink::Pin::Capture(capture)),
                (_, Some(layout)) => Some(table_ink::Pin::Use(match layout.get(&index) {
                    Some(FrozenLayer::Table(cells)) => Some(cells),
                    None => None,
                    Some(_) => return Err(named("invalid approved table layout.".into())),
                })),
                _ => None,
            };
            table_ink::render(
                local, index, table, variant, master, ctx, pin, scale, renderer,
            )
            .map_err(named)?;
        }
        LayerKind::Image { logo, binding, .. } => {
            let logo = if let Some(b) = binding {
                crate::fields::ImageBinding::validate_pattern(&b.pattern).map_err(named)?;
                let filename = b.image_name(variant, ctx, master).map_err(named)?;
                b.images
                    .get(&filename)
                    .ok_or_else(|| named(format!("no embedded image named {filename:?}.")))?
            } else {
                logo
            };
            let scale = (w as f32 / logo.width as f32).min(h as f32 / logo.height as f32);
            let dw = (logo.width as f32 * scale).round().max(1.) as i32;
            let dh = (logo.height as f32 * scale).round().max(1.) as i32;
            local.logo(logo, (w - dw) / 2, (h - dh) / 2, dw, dh);
        }
        LayerKind::Shape {
            shape,
            filled,
            stroke,
            options,
        } if options.is_default() && matches!(shape.as_str(), "rect" | "line" | "ellipse") => {
            let thickness = (*stroke).round().max(1.) as i32;
            let [left, top, right, bottom] = local.bounds();
            for y in top..bottom {
                for x in left..right {
                    let on = match shape.as_str() {
                        "ellipse" => {
                            let nx = (x as f32 + 0.5 - w as f32 / 2.) / (w as f32 / 2.);
                            let ny = (y as f32 + 0.5 - h as f32 / 2.) / (h as f32 / 2.);
                            let d = nx * nx + ny * ny;
                            let inner = (1. - 2. * thickness as f32 / w.min(h) as f32).max(0.);
                            d <= 1. && (*filled || d >= inner * inner)
                        }
                        "line" => {
                            let top = (h - thickness + 1) / 2;
                            y >= top && y < top + thickness
                        }
                        _ => {
                            *filled
                                || x < thickness
                                || y < thickness
                                || x >= w - thickness
                                || y >= h - thickness
                        }
                    };
                    if on {
                        local.set(x, y, true);
                    }
                }
            }
        }
        LayerKind::Shape {
            shape,
            filled,
            stroke,
            options,
        } => {
            shape_path::draw(local, shape, *filled, *stroke, options);
        }
    }
    Ok(())
}

// Sample the composed dots back into the code's own orientation, including its quiet zone.
fn verify_code(
    mask: &Mask,
    layer: &crate::Layer,
    kind: crate::CodeKind,
    expected: &str,
) -> Result<(), String> {
    let [w, h] = layer.box_dots();
    let place = crate::layers::Placement::of(layer);
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let [x, y] = place
                .to_label([x as f32 + 0.5, y as f32 + 0.5])
                .map(|v| v.floor() as u32);
            pixels.push(if mask.ink(x, y) { 0 } else { 255 });
        }
    }
    let format = crate::codes::scan_format(kind);
    let mut hints = rxing::DecodeHints {
        AssumeGs1: Some(kind.application_identifiers()),
        ..rxing::DecodeHints::default()
    };
    let decoded = rxing::helpers::detect_in_luma_with_hints(pixels, w, h, Some(format), &mut hints)
        .map_err(|error| {
            format!(
                "{}: the code cannot be decoded from the numbered proof ({error}).",
                layer.name
            )
        })?;
    // The decoder reports GS1 DataMatrix's identifier apart from its text.
    let gs1_matrix = decoded
        .getRXingResultMetadata()
        .get(&rxing::RXingResultMetadataType::SYMBOLOGY_IDENTIFIER)
        .is_some_and(|id| {
            matches!(id, rxing::RXingResultMetadataValue::SymbologyIdentifier(id) if id == "]d2")
        });
    let text = if gs1_matrix {
        format!("]d2{}", decoded.getText())
    } else {
        decoded.getText().to_owned()
    };
    if text != expected {
        return Err(format!(
            "{}: the decoded code differs from its approved value.",
            layer.name
        ));
    }
    Ok(())
}

/// The built-in layout over the whole of `out`, `scale` times finer than the printer's dots.
/// The logo is left out unless `logo`.
fn draw_template(
    out: &mut Drawing<'_>,
    master: &Master,
    variant: &Variant,
    scale: u32,
    logo: bool,
    renderer: RendererRevision,
) -> Result<(), String> {
    let w = out.width as i32;
    let h = out.height as i32;
    use crate::TemplateField;
    let [header, footer_rule] = crate::template_layout::rules(master, w, h);
    let rule = |out: &mut Drawing<'_>, [x, y, width, height]: [i32; 4]| {
        out.rect(x, y, width, height, true)
    };
    let line = |out: &mut Drawing<'_>, field: TemplateField| {
        let [x, y, width, height] = field.geometry(master, w, h);
        out.label_line(
            field.value(master, variant),
            &master.label_font,
            field.bold(),
            x,
            y,
            width,
            height,
            field.font_size(h),
            "left",
            "middle",
            field != TemplateField::Brand || master.layout != Layout::SolidHeader,
            scale,
            renderer,
        )
    };
    rule(out, header);
    line(out, TemplateField::Brand)?;
    if let (true, Some(logo), Some([x, y, width, height])) = (
        logo,
        &master.logo,
        crate::template_layout::logo_box(master, w, h),
    ) {
        out.logo(logo, x, y, width, height);
    }
    line(out, TemplateField::Name)?;
    line(out, TemplateField::Detail)?;
    rule(out, footer_rule);
    line(out, TemplateField::Footer)
}

impl Stock {
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Gold => [217, 188, 124],
            Self::Silver => [202, 207, 208],
            Self::White => [251, 250, 246],
        }
    }
}
impl Ribbon {
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Black | Self::BlackRed => [23, 26, 24],
            Self::Blue => [36, 76, 158],
            Self::Red => [176, 43, 48],
            Self::Gold => [182, 143, 60],
            Self::White => [250, 250, 246],
            Self::Green => [24, 82, 55],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fontdue::Font;

    fn spec(font: &fonts::Loaded, italic: bool) -> Spec<'_> {
        Spec {
            font,
            size: 64.,
            slanted: italic,
            kerning: false,
            letter_spacing: 0.,
            line_height: None,
            wrap: Wrap::Shrink,
            align: "left",
            valign: "middle",
            renderer: RendererRevision::Original,
            dropout: false,
            max_size: typeset::MAX_SIZE,
        }
    }

    /// Where a line's ink lands, from its left edge to its right, laid out as `text` does.
    fn ink_span(font: &Font, s: &str, size: f32, lead: f32) -> (i32, i32) {
        let mut pen = lead;
        let (mut left, mut right) = (i32::MAX, i32::MIN);
        for ch in s.chars() {
            let m = font.metrics(ch, size);
            if m.width > 0 {
                left = left.min(pen.round() as i32 + m.xmin);
                right = right.max(pen.round() as i32 + m.xmin + m.width as i32);
            }
            pen += m.advance_width;
        }
        (left, right)
    }

    #[test]
    fn italic_lines_fit_with_their_overhang() {
        for s in [
            "Elderflower",
            "Marmalade 2",
            "jfj",
            "10 mg",
            "KEEP REFRIGERATED",
        ] {
            for bold in [false, true] {
                let face = fonts::face("", crate::text_weight(bold, None), true);
                let chars: Vec<char> = s.chars().collect();
                let (size, needed, lead) =
                    typeset::fit_line(&spec(&face.font, true), &chars, 180, 60);
                assert!(needed <= 180.01, "{s}: {needed} dots wide");
                let (left, right) = ink_span(&face.font, s, size, lead);
                assert!(left >= -1 && right <= 181, "{s}: ink spans {left}..{right}");
            }
        }
    }

    #[test]
    fn upright_lines_still_fit_by_advance() {
        let face = fonts::face("", fonts::BOLD, false);
        let chars: Vec<char> = "Elderflower".chars().collect();
        let (size, needed, lead) = typeset::fit_line(&spec(&face.font, false), &chars, 180, 60);
        let advance: f32 = "Elderflower"
            .chars()
            .map(|c| face.font.metrics(c, size).advance_width)
            .sum();
        assert_eq!((needed, lead), (advance, 0.));
    }

    fn draw(family: &str, italic: bool, value: &str) -> Mask {
        let face = fonts::face(family, fonts::BOLD, italic);
        let mut m = Mask::blank(300, 60);
        let mut sp = spec(&face.font, face.italic);
        sp.size = 48.;
        m.drawing()
            .text(
                &typeset::paragraphs(value, false, false),
                &sp,
                0,
                0,
                300,
                60,
                true,
            )
            .unwrap();
        m
    }

    #[test]
    fn italic_draws_the_slanted_faces() {
        let (upright, slanted) = (
            draw("", false, "Rosehip 10 g"),
            draw("", true, "Rosehip 10 g"),
        );
        assert!(slanted.ink_bounds().is_some());
        assert_ne!(upright.bits, slanted.bits);
    }

    #[test]
    fn each_family_draws_its_own_dots() {
        let mut seen: Vec<Vec<u8>> = Vec::new();
        for family in fonts::BUNDLED {
            let m = draw(family.name, false, "Hamburgefonstiv 0123");
            assert!(m.ink_bounds().is_some(), "{}", family.name);
            assert!(
                !seen.contains(&m.bits),
                "{} draws like another family",
                family.name
            );
            seen.push(m.bits);
        }
    }

    #[test]
    fn a_missing_family_draws_in_the_default_family() {
        let missing = draw("Helvetica Imaginary Pro", false, "Lot 42");
        let default = draw("", false, "Lot 42");
        assert_eq!(missing.bits, default.bits);
    }

    #[test]
    fn nothing_draws_for_empty_text_or_a_blank_box() {
        let face = fonts::face("", fonts::REGULAR, false);
        let mut m = Mask::blank(100, 40);
        let sp = spec(&face.font, false);
        assert_eq!(
            m.drawing()
                .text(
                    &typeset::paragraphs("", false, false),
                    &sp,
                    0,
                    0,
                    100,
                    40,
                    true
                )
                .unwrap(),
            None
        );
        assert_eq!(
            m.drawing()
                .text(
                    &typeset::paragraphs("\n\n", false, false),
                    &sp,
                    0,
                    0,
                    100,
                    40,
                    true
                )
                .unwrap(),
            None
        );
        assert_eq!(
            m.drawing()
                .text(
                    &typeset::paragraphs("A", false, false),
                    &sp,
                    0,
                    0,
                    0,
                    40,
                    true
                )
                .unwrap(),
            None
        );
        assert!(m.ink_bounds().is_none());
    }

    /// A glyph's shape as topology: its separate pieces of ink (8-connected) and the
    /// enclosed counters (4-connected paper not reaching the edge).
    fn topology(dots: &[bool], w: usize, h: usize) -> (usize, usize) {
        // Pad by one dot of paper so open shapes reach the edge.
        let (pw, ph) = (w + 2, h + 2);
        let mut grid = vec![false; pw * ph];
        for y in 0..h {
            for x in 0..w {
                grid[(y + 1) * pw + x + 1] = dots[y * w + x];
            }
        }
        let count = |ink: bool, diagonal: bool| {
            let mut seen = vec![false; pw * ph];
            let mut pieces = 0;
            for start in 0..pw * ph {
                if grid[start] != ink || seen[start] {
                    continue;
                }
                let mut edge = false;
                let mut stack = vec![start];
                seen[start] = true;
                while let Some(i) = stack.pop() {
                    let (x, y) = ((i % pw) as i32, (i / pw) as i32);
                    edge |= x == 0 || y == 0 || x == pw as i32 - 1 || y == ph as i32 - 1;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            if (dx == 0 && dy == 0) || (!diagonal && dx != 0 && dy != 0) {
                                continue;
                            }
                            let (nx, ny) = (x + dx, y + dy);
                            if nx < 0 || ny < 0 || nx >= pw as i32 || ny >= ph as i32 {
                                continue;
                            }
                            let n = ny as usize * pw + nx as usize;
                            if grid[n] == ink && !seen[n] {
                                seen[n] = true;
                                stack.push(n);
                            }
                        }
                    }
                }
                if ink || !edge {
                    pieces += 1;
                }
            }
            pieces
        };
        (count(true, true), count(false, false))
    }

    /// How many small glyphs lose their shape: broken strokes or filled counters, against the
    /// same glyph drawn eight times larger.
    fn small_type_errors(family: &str, weight: u16) -> usize {
        let face = fonts::face(family, weight, false);
        let mut errors = 0;
        for dpi in [203.0_f32, 300.0] {
            for pt in [6.0_f32, 7.0, 8.0] {
                let size = pt / 72.0 * dpi;
                for c in "aeosgmnwBRSPQ08469%&@ilt".chars() {
                    let (big, coverage) = face.font.rasterize(c, size * 8.0);
                    let reference: Vec<bool> = coverage.iter().map(|v| *v >= 128).collect();
                    let want = topology(&reference, big.width, big.height);
                    let (m, coverage) = face.font.rasterize(c, size);
                    let dots = glyph_dots(
                        &coverage,
                        m.width,
                        m.height,
                        face.dropout_control(),
                        INK_COVERAGE,
                    );
                    if topology(&dots, m.width, m.height) != want {
                        errors += 1;
                    }
                }
            }
        }
        errors
    }

    #[test]
    fn fitted_type_keeps_counters_stems_and_hairline_joins() {
        use crate::RendererRevision::{Crisp, Original};
        for (family, weight, italic, letter, ppem, wanted) in [
            ("", 400, false, 'e', 12.18, (1, 1)),
            ("", 700, false, 'a', 18., (1, 1)),
            ("", 700, true, '6', 19.18, (1, 1)),
        ] {
            let face = fonts::face(family, weight, italic);
            let id = face.font.lookup_glyph_index(letter);
            for (renderer, survives) in [(Original, false), (Crisp, true)] {
                let g =
                    glyph::stamp(&face.font, id, ppem, face.dropout_control(), renderer).unwrap();
                assert_eq!(
                    topology(&g.dots, g.width, g.height) == wanted,
                    survives,
                    "{letter} at {ppem}"
                );
            }
        }

        let bold = fonts::face("", 700, false);
        let h = glyph::stamp(
            &bold.font,
            bold.font.lookup_glyph_index('H'),
            12.18,
            false,
            Crisp,
        )
        .unwrap();
        let strokes: Vec<_> = h
            .dots
            .chunks(h.width)
            .map(|row| {
                row.split(|ink| !ink)
                    .filter(|run| !run.is_empty())
                    .map(<[bool]>::len)
                    .collect::<Vec<_>>()
            })
            .filter(|runs| runs.len() == 2)
            .collect();
        assert_eq!(strokes, vec![vec![1, 1]; 7]);

        // Hinting this serif's crossbar alone would split H into two pieces at 18 ppem.
        let serif = fonts::face("Playfair Display", 400, false);
        let id = serif.font.lookup_glyph_index('H');
        let h = glyph::stamp(&serif.font, id, 18., true, Crisp).unwrap();
        assert_eq!(topology(&h.dots, h.width, h.height), (1, 0));
        let original = glyph::stamp(&serif.font, id, 18., true, Original).unwrap();
        assert_eq!(
            (h.left, h.top, h.dots),
            (original.left, original.top, original.dots)
        );
    }

    #[test]
    fn small_type_keeps_its_shapes() {
        // 24 glyphs at 6, 7 and 8 pt, at 203 and 300 dpi: 144 per face. Each budget is what
        // the face scores today; a change that breaks more small glyphs fails here.
        // Bebas Neue is capitals only, so its lower-case checks stand in for capitals; Playfair
        // Display's hairlines are thinner than a dot, and dropout control keeps most of them.
        let budgets: &[(&str, u16, usize)] = &[
            ("Barlow Semi Condensed", 400, 1),
            ("Barlow Semi Condensed", 700, 7),
            ("Oswald", 400, 0),
            ("Oswald", 700, 4),
            ("Bebas Neue", 400, 9),
            ("Bebas Neue", 700, 9),
            ("Archivo Narrow", 400, 2),
            ("Archivo Narrow", 700, 8),
            ("Inter", 400, 1),
            ("Inter", 700, 2),
            ("Barlow", 400, 0),
            ("Barlow", 700, 6),
            ("IBM Plex Sans", 400, 3),
            ("IBM Plex Sans", 700, 7),
            ("Quicksand", 400, 7),
            ("Quicksand", 700, 6),
            ("Playfair Display", 400, 38),
            ("Playfair Display", 700, 35),
            ("Source Serif 4", 400, 7),
            ("Source Serif 4", 700, 9),
            ("JetBrains Mono", 400, 7),
            ("JetBrains Mono", 700, 9),
            ("Patrick Hand", 400, 11),
            ("Patrick Hand", 700, 11),
        ];
        let mut report = Vec::new();
        let mut over = Vec::new();
        for family in fonts::BUNDLED {
            for weight in [fonts::REGULAR, fonts::BOLD] {
                let errors = small_type_errors(family.name, weight);
                report.push(format!("(\"{}\", {weight}, {errors}),", family.name));
                let budget = budgets
                    .iter()
                    .find(|(f, w, _)| *f == family.name && *w == weight)
                    .map_or(0, |b| b.2);
                if errors > budget {
                    over.push(format!("{} {weight}: {errors} > {budget}", family.name));
                }
            }
        }
        assert!(over.is_empty(), "{over:?}\nscores:\n{}", report.join("\n"));
    }

    #[test]
    fn dropout_control_keeps_hairlines_but_not_bold_or_the_default_family() {
        let light = fonts::face("Playfair Display", fonts::REGULAR, false);
        assert!(light.dropout_control());
        assert!(fonts::face("Playfair Display", fonts::BOLD, false).dropout_control());
        assert!(!fonts::face("Inter", fonts::BOLD, false).dropout_control());
        assert!(!fonts::face("", fonts::REGULAR, false).dropout_control());
        // A one-dot hairline at 30% coverage: dropped without control, kept with it.
        let coverage = [0, 80, 0, 0, 80, 0];
        assert_eq!(
            glyph_dots(&coverage, 3, 2, false, INK_COVERAGE),
            vec![false; 6]
        );
        assert_eq!(
            glyph_dots(&coverage, 3, 2, true, INK_COVERAGE),
            vec![false, true, false, false, true, false]
        );
        // Faint antialiasing below the floor stays paper.
        assert_eq!(
            glyph_dots(&[0, 20, 0], 3, 1, true, INK_COVERAGE),
            vec![false; 3]
        );
    }
}

mod arc;
pub(crate) mod artwork;
mod shape_path;
mod table_ink;
mod text_ink;
pub use text_ink::TextMetrics;
pub(crate) use text_ink::{GlyphBox, glyph_boxes, reference};
pub(crate) use text_ink::{fitted_scale, text_metrics};
mod backing;
pub(crate) use backing::{BoxBacking, box_backings};
