//! Pictures to printer dots: decoding, the greyscale source a design keeps, adjustments and
//! one-bit conversion by threshold or dithering.
//!
//! A design keeps the picture as a bounded greyscale PNG beside the dots made from it, so the
//! dithering, tone, crop and orientation can change later without importing it again. The dots
//! are made at the layer's own size, one source sample per printer dot, so dither patterns
//! print as drawn instead of being resampled.
use crate::units::{MAX_LOGO_DOTS, MAX_LOGO_SIDE};
use crate::{Layer, LayerKind, Logo};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// The longest side of a kept source, in pixels. Larger pictures are scaled down on import.
pub const MAX_SOURCE_SIDE: u32 = 1200;
/// Sources in files may be larger, up to the 1-bit image limit, so dots converted from an
/// older logo keep every dot.
const MAX_STORED_SIDE: u32 = MAX_LOGO_SIDE;
/// The compressed source a file may hold.
const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
/// Pictures larger than this are refused before decoding.
const MAX_INPUT_PIXELS: u64 = 24_000_000;

pub const BRIGHTNESS: RangeInclusive<i8> = -100..=100;
pub const GAMMA_PERCENT: RangeInclusive<u16> = 20..=500;
pub const CONTRAST: RangeInclusive<i8> = -100..=100;
pub const THRESHOLD: RangeInclusive<u8> = 1..=254;

/// How grey becomes ink or paper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dither {
    /// Darker than the threshold prints. Best for logos and line art.
    #[default]
    Threshold,
    /// Error diffusion to four neighbours; smooth photos.
    FloydSteinberg,
    /// Diffuses three quarters of the error; crisp, high-contrast photos.
    Atkinson,
    /// Wide error diffusion; the smoothest gradients.
    Stucki,
    /// Two-row error diffusion; close to Stucki and quicker.
    Burkes,
    /// Ordered 4 × 4 pattern; regular texture that survives thermal spread.
    Bayer4,
    /// Ordered 8 × 8 pattern; finer steps of grey.
    Bayer8,
    BlueNoise,
}

impl Dither {
    pub const ALL: [Dither; 8] = [
        Dither::Threshold,
        Dither::FloydSteinberg,
        Dither::Atkinson,
        Dither::Stucki,
        Dither::Burkes,
        Dither::Bayer4,
        Dither::Bayer8,
        Dither::BlueNoise,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Dither::Threshold => "threshold",
            Dither::FloydSteinberg => "floyd_steinberg",
            Dither::Atkinson => "atkinson",
            Dither::Stucki => "stucki",
            Dither::Burkes => "burkes",
            Dither::Bayer4 => "bayer4",
            Dither::Bayer8 => "bayer8",
            Dither::BlueNoise => "blue_noise",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Dither::Threshold => "Threshold",
            Dither::FloydSteinberg => "Floyd–Steinberg",
            Dither::Atkinson => "Atkinson",
            Dither::Stucki => "Stucki",
            Dither::Burkes => "Burkes",
            Dither::Bayer4 => "Bayer 4×4",
            Dither::Bayer8 => "Bayer 8×8",
            Dither::BlueNoise => "Blue noise",
        }
    }

    pub fn parse(text: &str) -> Option<Dither> {
        let folded = text
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '-', '–'], "_");
        match folded.as_str() {
            "none" | "threshold" => Some(Dither::Threshold),
            "fs" | "floyd" | "floyd_steinberg" => Some(Dither::FloydSteinberg),
            "bayer" | "ordered" | "bayer_4" | "bayer4x4" | "bayer_4×4" => Some(Dither::Bayer4),
            "bayer_8" | "bayer8x8" | "bayer_8×8" => Some(Dither::Bayer8),
            other => Dither::ALL.into_iter().find(|d| d.key() == other),
        }
    }
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}
fn unit_gamma() -> u16 {
    100
}
fn is_unit_gamma(v: &u16) -> bool {
    *v == unit_gamma()
}
fn mid_grey() -> u8 {
    128
}
fn is_mid_grey(v: &u8) -> bool {
    *v == 128
}

/// How a source becomes dots. Every field is left out of a file at its default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAdjust {
    #[serde(default, skip_serializing_if = "is_default")]
    pub dither: Dither,
    /// Grey level that separates ink from paper, 1–254; 128 by default.
    #[serde(default = "mid_grey", skip_serializing_if = "is_mid_grey")]
    pub threshold: u8,
    /// −100 to 100.
    #[serde(default, skip_serializing_if = "is_default")]
    pub brightness: i8,
    /// −100 to 100.
    #[serde(default, skip_serializing_if = "is_default")]
    pub contrast: i8,
    /// Gamma in hundredths. 100 is neutral.
    #[serde(default = "unit_gamma", skip_serializing_if = "is_unit_gamma")]
    pub gamma_percent: u16,
    #[serde(default = "mid_grey", skip_serializing_if = "is_mid_grey")]
    pub mask_threshold: u8,
    /// Swaps ink and paper before conversion.
    #[serde(default, skip_serializing_if = "is_default")]
    pub invert: bool,
    /// Pixels trimmed from the source's left, top, right and bottom, before turning.
    #[serde(default, skip_serializing_if = "is_default")]
    pub crop: [u32; 4],
    /// Quarter turns clockwise, 0–3, after cropping.
    #[serde(default, skip_serializing_if = "is_default")]
    pub turns: u8,
    /// Mirrors left to right, after turning.
    #[serde(default, skip_serializing_if = "is_default")]
    pub flip_x: bool,
    /// Mirrors top to bottom, after turning.
    #[serde(default, skip_serializing_if = "is_default")]
    pub flip_y: bool,
}

impl Default for ImageAdjust {
    fn default() -> Self {
        ImageAdjust {
            dither: Dither::Threshold,
            threshold: 128,
            gamma_percent: unit_gamma(),
            mask_threshold: mid_grey(),
            brightness: 0,
            contrast: 0,
            invert: false,
            crop: [0; 4],
            turns: 0,
            flip_x: false,
            flip_y: false,
        }
    }
}

/// A picture kept in a design so its dots can be made again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageSource {
    pub width: u32,
    pub height: u32,
    /// The picture as an 8-bit greyscale PNG, with any transparency laid on white paper.
    #[serde(with = "crate::raster::byte_string")]
    pub png: std::sync::Arc<[u8]>,
    /// Optional greyscale foreground confidence PNG in the original picture coordinates.
    #[serde(
        default,
        with = "crate::raster::byte_string",
        skip_serializing_if = "<[u8]>::is_empty"
    )]
    pub mask_png: std::sync::Arc<[u8]>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub adjust: ImageAdjust,
}

/// Formats Peelwell reads, for file dialogs.
pub const EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "svg", "svgz"];

fn is_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(1024)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    (text.starts_with("<?xml") || text.starts_with("<svg") || text.starts_with("<!--"))
        && String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]).contains("<svg")
}

/// Grey from straight-alpha RGBA, laid on white paper. The same weights as Peelwell's first
/// PNG importer, so a picture thresholds exactly as it did before sources were kept.
fn grey_on_white(r: u8, g: u8, b: u8, a: u8) -> u8 {
    let luma = (54 * r as u32 + 183 * g as u32 + 19 * b as u32) / 256;
    ((luma * a as u32 + 255 * (255 - a as u32)) / 255) as u8
}

pub(crate) fn encode_grey(width: u32, height: u32, grey: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut png = png::Encoder::new(&mut out, width, height);
    png.set_color(png::ColorType::Grayscale);
    png.set_depth(png::BitDepth::Eight);
    png.set_compression(png::Compression::High);
    let mut writer = png.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(grey).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Scales a greyscale picture to `w` × `h` with a triangle filter, which averages when shrinking.
fn resize(grey: Vec<u8>, from: (u32, u32), to: (u32, u32)) -> Vec<u8> {
    if from == to {
        return grey;
    }
    let image = image::GrayImage::from_raw(from.0, from.1, grey).expect("buffer matches size");
    image::imageops::resize(&image, to.0, to.1, image::imageops::FilterType::Triangle).into_raw()
}

/// How a newly opened picture becomes dots: a hard threshold keeps logos, line art and text
/// crisp, but turns a photo into solid ink, so a picture with much mid-grey diffuses instead.
/// Atkinson keeps the contrast photos need on a thermal printer.
pub fn suggested_dither(grey: &[u8]) -> Dither {
    if grey.is_empty() {
        return Dither::Threshold;
    }
    // Anti-aliased edges are mid-grey too, but only a thin share of a drawing.
    let mid = grey.iter().filter(|&&g| (48..=207).contains(&g)).count();
    if mid * 100 >= grey.len() * PHOTO_MID_PERCENT {
        Dither::Atkinson
    } else {
        Dither::Threshold
    }
}

/// The share of mid-grey pixels, in percent, from which a picture counts as a photo.
const PHOTO_MID_PERCENT: usize = 20;

/// The largest size with `w` × `h`'s proportions inside `box_w` × `box_h`.
fn fit(w: u32, h: u32, box_w: u32, box_h: u32) -> (u32, u32) {
    let k = (box_w as f64 / w as f64).min(box_h as f64 / h as f64);
    (
        ((w as f64 * k).round() as u32).clamp(1, box_w.max(1)),
        ((h as f64 * k).round() as u32).clamp(1, box_h.max(1)),
    )
}

impl ImageSource {
    /// Reads a picture within the document import size limit.
    pub fn open(path: &std::path::Path) -> Result<ImageSource, String> {
        Self::decode(&crate::dirs::read_limited(path)?)
    }

    /// Reads a PNG, JPEG, WebP, BMP, GIF (first frame) or SVG and keeps it as greyscale, scaled
    /// down to [`MAX_SOURCE_SIDE`] when larger.
    pub fn decode(bytes: &[u8]) -> Result<ImageSource, String> {
        if bytes.is_empty() {
            return Err("The image file is empty.".into());
        }
        let (w, h, rgba) = if is_svg(bytes) || bytes.starts_with(&[0x1f, 0x8b]) {
            let xml;
            let svg = if bytes.starts_with(&[0x1f, 0x8b]) {
                xml = crate::svg_artwork::unpack_svg(bytes)?;
                if !is_svg(&xml) {
                    return Err(crate::diag!("validation.svg_unpacked").into());
                }
                xml.as_slice()
            } else {
                bytes
            };
            let xml = std::str::from_utf8(svg).map_err(|_| "SVG artwork must use UTF-8.")?;
            crate::svg_artwork::with_bounded_xml(xml, || {
                rune::image::svg_rgba(svg, MAX_SOURCE_SIDE)
                    .map_err(|e| format!("Cannot read the SVG: {}", e.0))
            })?
        } else {
            let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| format!("Cannot read the image: {e}"))?;
            if reader.format().is_none() {
                return Err(
                    "This isn't an image Peelwell reads. Use PNG, JPEG, WebP, BMP, GIF or SVG."
                        .into(),
                );
            }
            let mut reader = reader;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(crate::units::IMAGE_DECODER_SIDE);
            limits.max_image_height = Some(crate::units::IMAGE_DECODER_SIDE);
            limits.max_alloc = Some(crate::units::IMAGE_DECODER_BYTES);
            reader.limits(limits.clone());
            let (iw, ih) = reader
                .into_dimensions()
                .map_err(|e| format!("Cannot read the image: {e}"))?;
            if iw == 0 || ih == 0 {
                return Err("The image has no pixels.".into());
            }
            if u64::from(iw) * u64::from(ih) > MAX_INPUT_PIXELS {
                return Err(crate::diag!("validation.raster_limit").into());
            }
            let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| format!("Cannot read the image: {e}"))?;
            reader.limits(limits);
            let decoded = reader
                .decode()
                .map_err(|e| format!("Cannot read the image: {e}"))?
                .into_rgba8();
            (decoded.width(), decoded.height(), decoded.into_raw())
        };
        let mut source = Self::from_rgba(w, h, &rgba)?;
        source.adjust.dither = suggested_dither(&source.pixels()?);
        Ok(source)
    }

    pub(crate) fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Result<ImageSource, String> {
        let pixels = u64::from(w) * u64::from(h);
        if pixels == 0 || pixels > MAX_INPUT_PIXELS || pixels * 4 != rgba.len() as u64 {
            return Err("Invalid image dimensions.".into());
        }
        let grey: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| grey_on_white(p[0], p[1], p[2], p[3]))
            .collect();
        let (sw, sh) = if w.max(h) > MAX_SOURCE_SIDE {
            fit(w, h, MAX_SOURCE_SIDE, MAX_SOURCE_SIDE)
        } else {
            (w, h)
        };
        let grey = resize(grey, (w, h), (sw, sh));
        Ok(ImageSource {
            width: sw,
            height: sh,
            png: encode_grey(sw, sh, &grey)?.into(),
            mask_png: Default::default(),
            adjust: ImageAdjust::default(),
        })
    }

    /// A source from 1-bit dots, for images imported before sources were kept. Orientation,
    /// crop and invert then apply; dithering has no grey to work with.
    pub fn from_logo(logo: &Logo) -> Result<ImageSource, String> {
        logo.validate()?;
        let mut grey = Vec::with_capacity((logo.width * logo.height) as usize);
        for y in 0..logo.height {
            for x in 0..logo.width {
                grey.push(if logo.ink(x, y) { 0 } else { 255 });
            }
        }
        Ok(ImageSource {
            width: logo.width,
            height: logo.height,
            png: encode_grey(logo.width, logo.height, &grey)?.into(),
            mask_png: Default::default(),
            adjust: ImageAdjust::default(),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        let a = &self.adjust;
        if self.width == 0
            || self.height == 0
            || self.width > MAX_STORED_SIDE
            || self.height > MAX_STORED_SIDE
            || self.mask_png.len() > MAX_SOURCE_BYTES
            || self.png.len() > MAX_SOURCE_BYTES
        {
            return Err("The image source has invalid dimensions.".into());
        }
        if !THRESHOLD.contains(&a.threshold)
            || !BRIGHTNESS.contains(&a.brightness)
            || !CONTRAST.contains(&a.contrast)
            || !GAMMA_PERCENT.contains(&a.gamma_percent)
            || !THRESHOLD.contains(&a.mask_threshold)
            || a.turns > 3
        {
            return Err(
                "Image adjustments are out of range: threshold 1–254, mask threshold 1–254, gamma 20–500%, brightness and contrast −100 to 100, 0–3 turns."
                    .into(),
            );
        }
        let [l, t, r, b] = a.crop;
        if l.saturating_add(r) >= self.width || t.saturating_add(b) >= self.height {
            return Err("The crop leaves no picture.".into());
        }
        Ok(())
    }

    /// Restores the entire picture, including the default cutoff for a future mask.
    pub fn restore_background(&mut self) {
        self.mask_png = Default::default();
        self.adjust.mask_threshold = mid_grey();
    }

    /// The source's grey pixels, row by row.
    pub fn pixels(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        self.decode_plane(&self.png)
    }

    fn decode_plane(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .map_err(|e| format!("The kept image is damaged: {e}"))?;
        let info = reader.info();
        if (info.width, info.height) != (self.width, self.height) {
            return Err("The kept image doesn't match its recorded size.".into());
        }
        if info.animation_control.is_some()
            || info.color_type != png::ColorType::Grayscale
            || info.bit_depth != png::BitDepth::Eight
        {
            return Err("The kept image must be a single 8-bit greyscale PNG.".into());
        }
        let mut grey = vec![0; (self.width * self.height) as usize];
        reader
            .next_frame(&mut grey)
            .map_err(|e| format!("The kept image is damaged: {e}"))?;
        Ok(grey)
    }

    /// The source after crop, turns and flips, as `(width, height, grey)`.
    pub fn oriented(&self) -> Result<(u32, u32, Vec<u8>), String> {
        Ok(self.orient_plane(&self.pixels()?))
    }

    fn orient_plane(&self, grey: &[u8]) -> (u32, u32, Vec<u8>) {
        let a = &self.adjust;
        let [l, t, r, b] = a.crop;
        let (cw, ch) = (self.width - l - r, self.height - t - b);
        let at = |x: u32, y: u32| grey[((y + t) * self.width + x + l) as usize];
        let (w, h) = if a.turns % 2 == 1 { (ch, cw) } else { (cw, ch) };
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let x = if a.flip_x { w - 1 - x } else { x };
                let y = if a.flip_y { h - 1 - y } else { y };
                // Where (x, y) of the turned picture comes from in the cropped one.
                let (sx, sy) = match a.turns {
                    1 => (y, ch - 1 - x),
                    2 => (cw - 1 - x, ch - 1 - y),
                    3 => (cw - 1 - y, x),
                    _ => (x, y),
                };
                out.push(at(sx, sy));
            }
        }
        (w, h, out)
    }

    /// The picture's size in pixels after crop and turns.
    pub fn oriented_size(&self) -> (u32, u32) {
        let [l, t, r, b] = self.adjust.crop;
        let w = self.width.saturating_sub(l.saturating_add(r)).max(1);
        let h = self.height.saturating_sub(t.saturating_add(b)).max(1);
        if self.adjust.turns % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// Dots for a box of `box_w` × `box_h` printer dots: the picture fitted inside, keeping its
    /// proportions, one sample per dot.
    pub fn dots(&self, box_w: u32, box_h: u32) -> Result<Logo, String> {
        let (w, h, grey) = self.oriented()?;
        let (mut tw, mut th) = fit(w, h, box_w.max(1), box_h.max(1));
        // Keep within the 1-bit image limits; the renderer scales the rest of the way.
        if !Logo::size_ok(tw, th) {
            let k = (MAX_LOGO_SIDE as f64 / tw as f64)
                .min(MAX_LOGO_SIDE as f64 / th as f64)
                .min((MAX_LOGO_DOTS as f64 / (tw as f64 * th as f64)).sqrt());
            tw = ((tw as f64 * k).floor() as u32).max(1);
            th = ((th as f64 * k).floor() as u32).max(1);
        }
        let grey = resize(grey, (w, h), (tw, th));
        let mut logo = convert(&grey, tw, th, &self.adjust);
        if !self.mask_png.is_empty() {
            let (_, _, mask) = self.orient_plane(&self.decode_plane(&self.mask_png)?);
            let stride = tw.div_ceil(8);
            let bits = std::sync::Arc::make_mut(&mut logo.bits);
            for (i, confidence) in resize(mask, (w, h), (tw, th)).into_iter().enumerate() {
                if confidence < self.adjust.mask_threshold {
                    let (x, y) = (i as u32 % tw, i as u32 / tw);
                    crate::raster::set_dot(bits, stride, x, y, false);
                }
            }
        }
        Ok(logo)
    }
}

/// Triangle-filter a rectangle of the output without changing the phase or support of
/// the full-image filter. The weights for an axis depend only on the global pixel centre.
fn resize_region(
    plane: &[u8],
    [sw, sh]: [u32; 2],
    [w, h]: [u32; 2],
    [l, t, r, b]: [u32; 4],
) -> Vec<u8> {
    let weights = |from: u32, to: u32, at: u32| {
        let ratio = from as f32 / to as f32;
        let centre = (at as f32 + 0.5) * ratio - 0.5;
        let radius = ratio.max(1.);
        let first = (centre - radius).ceil().max(0.) as usize;
        let last = ((centre + radius).floor() as usize + 1).min(from as usize);
        let mut taps: Vec<f32> = (first..last)
            .map(|i| (1. - ((i as f32 - centre) / radius).abs()).max(0.))
            .collect();
        let total = taps.iter().sum::<f32>();
        for tap in &mut taps {
            *tap /= total;
        }
        (first, taps)
    };
    let columns: Vec<_> = (l..r).map(|x| weights(sw, w, x)).collect();
    let start = columns[0].0;
    let (last, taps) = &columns[columns.len() - 1];
    let mut row = vec![0.; last + taps.len() - start];
    let mut out = Vec::with_capacity(((r - l) * (b - t)) as usize);
    for y in t..b {
        let (first, taps) = weights(sh, h, y);
        row.fill(0.);
        for (i, weight) in taps.iter().enumerate() {
            let offset = (first + i) * sw as usize + start;
            for (value, &sample) in row.iter_mut().zip(&plane[offset..]) {
                *value += *weight * f32::from(sample);
            }
        }
        for (x, taps) in &columns {
            out.push(
                row[x - start..]
                    .iter()
                    .zip(taps)
                    .map(|(v, k)| v * k)
                    .sum::<f32>()
                    .round() as u8,
            );
        }
    }
    out
}

impl ImageSource {
    /// The picture as smooth ink, `width` × `height` pixels, 0 (paper) to 255 (ink): what its
    /// dots stand for, for the artwork view. A thresholded picture keeps its edges where the
    /// threshold falls, anti-aliased; a dithered one shows the grey its dots make; a cut-out
    /// background stays paper.
    pub(crate) fn coverage(&self, size: [u32; 2], bounds: [u32; 4]) -> Result<Vec<u8>, String> {
        let [l, t, r, b] = bounds;
        if l >= r || t >= b || r > size[0] || b > size[1] {
            return Err("Invalid picture size.".into());
        }
        let (w, h, grey) = self.oriented()?;
        let a = &self.adjust;
        let width = r - l;
        let toned: Vec<f32> = resize_region(&grey, [w, h], size, bounds)
            .into_iter()
            .map(|v| tone(v, a))
            .collect();
        let threshold = f32::from(a.threshold);
        let mut ink = match a.dither {
            Dither::Threshold => below(&toned, width, threshold),
            // Ordered patterns shift with the threshold setting.
            Dither::Bayer4 | Dither::Bayer8 | Dither::BlueNoise => toned
                .iter()
                .map(|v| 1.0 - ((v + 128.0 - threshold) / 255.0).clamp(0.0, 1.0))
                .collect(),
            _ => toned
                .iter()
                .map(|v| 1.0 - (v / 255.0).clamp(0.0, 1.0))
                .collect(),
        };
        if !self.mask_png.is_empty() {
            let (_, _, mask) = self.orient_plane(&self.decode_plane(&self.mask_png)?);
            let confidence: Vec<f32> = resize_region(&mask, [w, h], size, bounds)
                .into_iter()
                .map(f32::from)
                .collect();
            let cut = below(&confidence, width, f32::from(a.mask_threshold));
            for (ink, cut) in ink.iter_mut().zip(cut) {
                *ink *= 1.0 - cut;
            }
        }
        Ok(ink.into_iter().map(|v| (v * 255.0).round() as u8).collect())
    }
}

/// How much of each pixel of a smooth surface, `width` across, lies below `level`, from 0 to 1.
/// The level line crosses each pixel at the slope its neighbours give, so the edge comes out
/// anti-aliased at any size; a flat pixel is wholly below or not.
fn below(values: &[f32], width: u32, level: f32) -> Vec<f32> {
    let w = width as usize;
    let h = values.len() / w.max(1);
    let at = |x: usize, y: usize| values[y * w + x];
    let slope = |a: f32, b: f32, span: usize| (b - a) / span.max(1) as f32;
    let mut out = Vec::with_capacity(values.len());
    for y in 0..h {
        for x in 0..w {
            let v = at(x, y);
            let (l, r) = (x.saturating_sub(1), (x + 1).min(w - 1));
            let (t, b) = (y.saturating_sub(1), (y + 1).min(h - 1));
            let gradient = slope(at(l, y), at(r, y), r - l).hypot(slope(at(x, t), at(x, b), b - t));
            out.push(if gradient < 1e-3 {
                if v < level { 1.0 } else { 0.0 }
            } else {
                (0.5 + (level - v) / gradient).clamp(0.0, 1.0)
            });
        }
    }
    out
}

/// The tone curve: brightness and contrast about mid-grey, then invert.
fn tone(v: u8, a: &ImageAdjust) -> f32 {
    let k = ((100.0 + f32::from(a.contrast)) / 100.0).powi(2);
    let v = ((f32::from(v) - 128.0) * k + 128.0 + f32::from(a.brightness) * 2.55).clamp(0.0, 255.0);
    let v = if a.gamma_percent == 100 {
        v
    } else {
        255.0 * (v / 255.0).powf(100.0 / f32::from(a.gamma_percent))
    };
    if a.invert { 255.0 - v } else { v }
}

/// A Bayer index matrix of side `n` (a power of two), built by recursive doubling.
fn bayer(n: usize) -> Vec<u32> {
    let mut m = vec![0u32];
    let mut side = 1;
    while side < n {
        let next = side * 2;
        let mut out = vec![0; next * next];
        for y in 0..side {
            for x in 0..side {
                let v = 4 * m[y * side + x];
                out[y * next + x] = v;
                out[y * next + x + side] = v + 2;
                out[(y + side) * next + x] = v + 3;
                out[(y + side) * next + x + side] = v + 1;
            }
        }
        m = out;
        side = next;
    }
    m
}

/// Error-diffusion kernels as `(dx, dy, weight)` and their divisor.
fn kernel(d: Dither) -> (&'static [(i32, i32, f32)], f32) {
    match d {
        Dither::FloydSteinberg => (&[(1, 0, 7.), (-1, 1, 3.), (0, 1, 5.), (1, 1, 1.)], 16.),
        Dither::Atkinson => (
            &[
                (1, 0, 1.),
                (2, 0, 1.),
                (-1, 1, 1.),
                (0, 1, 1.),
                (1, 1, 1.),
                (0, 2, 1.),
            ],
            8.,
        ),
        Dither::Stucki => (
            &[
                (1, 0, 8.),
                (2, 0, 4.),
                (-2, 1, 2.),
                (-1, 1, 4.),
                (0, 1, 8.),
                (1, 1, 4.),
                (2, 1, 2.),
                (-2, 2, 1.),
                (-1, 2, 2.),
                (0, 2, 4.),
                (1, 2, 2.),
                (2, 2, 1.),
            ],
            42.,
        ),
        Dither::Burkes => (
            &[
                (1, 0, 8.),
                (2, 0, 4.),
                (-2, 1, 2.),
                (-1, 1, 4.),
                (0, 1, 8.),
                (1, 1, 4.),
                (2, 1, 2.),
            ],
            32.,
        ),
        _ => (&[], 1.),
    }
}

/// One-bit dots from grey, `w` × `h`. Dark becomes ink.
fn convert(grey: &[u8], w: u32, h: u32, a: &ImageAdjust) -> Logo {
    let stride = w.div_ceil(8);
    let mut bits = vec![0u8; (stride * h) as usize];
    let mut put = |x, y| crate::raster::set_dot(&mut bits, stride, x, y, true);
    let threshold = f32::from(a.threshold);
    let (wu, hu) = (w as usize, h as usize);
    match a.dither {
        Dither::Threshold => {
            for (i, &v) in grey.iter().enumerate() {
                if tone(v, a) < threshold {
                    put(i as u32 % w, i as u32 / w);
                }
            }
        }
        Dither::BlueNoise => {
            const TILE: &[u8; 1024] = include_bytes!("../assets/dithers/blue-noise.bin");
            for (i, &v) in grey.iter().enumerate() {
                let (x, y) = (i % wu, i / wu);
                let level = f32::from(TILE[y % 32 * 32 + x % 32]);
                let value = tone(v, a);
                if value + 128.0 - threshold < (level + 0.5) * 255.0 / 256.0 {
                    put(x as u32, y as u32);
                }
            }
        }
        Dither::Bayer4 | Dither::Bayer8 => {
            let n = if a.dither == Dither::Bayer4 { 4 } else { 8 };
            let m = bayer(n);
            let cells = (n * n) as f32;
            for (i, &v) in grey.iter().enumerate() {
                let (x, y) = (i % wu, i / wu);
                let limit = (m[(y % n) * n + x % n] as f32 + 0.5) * 256.0 / cells;
                // The threshold setting shifts the pattern: below 128 prints lighter.
                if tone(v, a) + 128.0 - threshold < limit {
                    put(x as u32, y as u32);
                }
            }
        }
        d => {
            let (taps, divisor) = kernel(d);
            let mut buf: Vec<f32> = grey.iter().map(|&v| tone(v, a)).collect();
            for y in 0..hu {
                // Serpentine: every other row runs right to left, mirroring the kernel.
                let reverse = y % 2 == 1;
                for step in 0..wu {
                    let x = if reverse { wu - 1 - step } else { step };
                    let old = buf[y * wu + x];
                    let ink = old < threshold;
                    if ink {
                        put(x as u32, y as u32);
                    }
                    let err = old - if ink { 0.0 } else { 255.0 };
                    for &(dx, dy, weight) in taps {
                        let nx = x as i32 + if reverse { -dx } else { dx };
                        let ny = y + dy as usize;
                        if nx >= 0 && (nx as usize) < wu && ny < hu {
                            buf[ny * wu + nx as usize] += err * weight / divisor;
                        }
                    }
                }
            }
        }
    }
    Logo {
        width: w,
        height: h,
        bits: bits.into(),
    }
}

/// Makes an image layer's dots again from its source at the layer's current size. Layers
/// without a source keep their dots.
pub fn refresh_layer(layer: &mut Layer) -> Result<(), String> {
    let [w, h] = layer.box_dots();
    if let LayerKind::Image {
        logo,
        source: Some(source),
        ..
    } = &mut layer.kind
    {
        *logo = source.dots(w, h)?;
    }
    Ok(())
}

/// Initial picture bounds within a label, in printer dots.
pub fn picture_bounds(width: f32, height: f32) -> (f32, f32) {
    (width * 0.8, height * 0.65)
}

/// A new image layer's source and dots, sized to fit `max_w` × `max_h` dots without
/// enlarging a picture past one source pixel per dot. Returns the kind and the box.
pub fn new_image(
    source: ImageSource,
    max_w: f32,
    max_h: f32,
) -> Result<(LayerKind, f32, f32), String> {
    let (w, h) = source.oriented_size();
    let scale = (max_w / w as f32).min(max_h / h as f32).min(1.0);
    let width = (w as f32 * scale).round().max(1.0);
    let height = (h as f32 * scale).round().max(1.0);
    let logo = source.dots(width as u32, height as u32)?;
    Ok((
        LayerKind::Image {
            logo,
            source: Some(source),
            binding: None,
        },
        width,
        height,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_picture_samples_match_a_full_triangle_resize() {
        let from = [23, 17];
        let pixels: Vec<u8> = (0..from[0] * from[1])
            .map(|i| ((i * 37 + i / 5) % 256) as u8)
            .collect();
        for size in [[13, 11], [97, 81], [23, 17], [37, 9]] {
            let whole = resize(pixels.clone(), (from[0], from[1]), (size[0], size[1]));
            let area = [3, 2, size[0] - 2, size[1]];
            let patch = resize_region(&pixels, from, size, area);
            let expected: Vec<_> = (area[1]..area[3])
                .flat_map(|y| {
                    &whole[(y * size[0] + area[0]) as usize..(y * size[0] + area[2]) as usize]
                })
                .copied()
                .collect();
            assert_eq!(patch, expected, "resize to {size:?}");
        }
    }

    fn gradient(w: u32, h: u32) -> Vec<u8> {
        (0..h)
            .flat_map(|_| (0..w).map(move |x| (x * 255 / (w - 1)) as u8))
            .collect()
    }

    fn ink_share(logo: &Logo) -> f32 {
        let mut ink = 0;
        for y in 0..logo.height {
            for x in 0..logo.width {
                ink += logo.ink(x, y) as u32;
            }
        }
        ink as f32 / (logo.width * logo.height) as f32
    }

    #[test]
    fn checks_input_pixels_before_decoding_a_raster() {
        let mut png = encode_grey(1, 1, &[255]).unwrap();
        png[16..20].copy_from_slice(&6000u32.to_be_bytes());
        png[20..24].copy_from_slice(&4001u32.to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(&png[12..29]);
        png[29..33].copy_from_slice(&crc.sum().to_be_bytes());
        assert!(
            ImageSource::decode(&png)
                .unwrap_err()
                .contains("24 megapixels")
        );
    }

    #[test]
    fn every_dither_is_deterministic_and_in_bounds() {
        let grey = gradient(97, 31);
        for dither in Dither::ALL {
            let a = ImageAdjust {
                dither,
                ..ImageAdjust::default()
            };
            let first = convert(&grey, 97, 31, &a);
            let again = convert(&grey, 97, 31, &a);
            assert_eq!(first, again, "{dither:?}");
            first.validate().unwrap();
            // Padding bits past the right edge stay clear.
            for y in 0..31 {
                let last = first.bits[(y * 13 + 12) as usize];
                assert_eq!(last & 0x7f, 0, "{dither:?} row {y}");
            }
            // A left-to-right gradient comes out about half ink, darker on the left.
            let share = ink_share(&first);
            assert!((0.4..=0.6).contains(&share), "{dither:?}: {share}");
            let left: u32 = (0..31).map(|y| first.ink(2, y) as u32).sum();
            let right: u32 = (0..31).map(|y| first.ink(94, y) as u32).sum();
            assert!(left > right, "{dither:?}");
        }
    }

    #[test]
    fn dithers_keep_mid_grey_near_half_ink() {
        let grey = vec![128u8; 64 * 64];
        for dither in Dither::ALL.into_iter().skip(1) {
            let a = ImageAdjust {
                dither,
                ..ImageAdjust::default()
            };
            let share = ink_share(&convert(&grey, 64, 64, &a));
            assert!((0.4..=0.6).contains(&share), "{dither:?}: {share}");
        }
    }

    #[test]
    fn invert_swaps_ink_and_paper() {
        let grey = gradient(40, 8);
        for dither in [Dither::Threshold, Dither::Bayer8] {
            let plain = ImageAdjust {
                dither,
                ..ImageAdjust::default()
            };
            let inverted = ImageAdjust {
                invert: true,
                ..plain
            };
            let (a, b) = (
                convert(&grey, 40, 8, &plain),
                convert(&grey, 40, 8, &inverted),
            );
            assert!(a.ink(0, 0) && !b.ink(0, 0));
            assert!(!a.ink(39, 0) && b.ink(39, 0));
        }
    }

    #[test]
    fn brightness_and_contrast_move_the_ink() {
        let grey = gradient(64, 4);
        let at = |brightness, contrast| {
            ink_share(&convert(
                &grey,
                64,
                4,
                &ImageAdjust {
                    brightness,
                    contrast,
                    dither: Dither::FloydSteinberg,
                    ..ImageAdjust::default()
                },
            ))
        };
        assert!(at(50, 0) < at(0, 0));
        assert!(at(-50, 0) > at(0, 0));
        // Full negative contrast flattens everything to mid-grey.
        let flat = at(0, -100);
        assert!((0.4..=0.6).contains(&flat), "{flat}");
    }

    #[test]
    fn bayer_matrices_hold_every_level_once() {
        for n in [4, 8] {
            let mut m = bayer(n);
            m.sort();
            assert_eq!(m, (0..(n * n) as u32).collect::<Vec<_>>());
        }
        assert_eq!(bayer(4)[..4], [0, 8, 2, 10]);
    }

    fn sample_source() -> ImageSource {
        // A 6 × 4 picture: black left column, white elsewhere, a grey bottom row.
        let mut grey = vec![255u8; 24];
        for y in 0..4 {
            grey[y * 6] = 0;
        }
        for x in 0..6 {
            grey[18 + x] = 100;
        }
        ImageSource {
            width: 6,
            height: 4,
            png: encode_grey(6, 4, &grey).unwrap().into(),
            mask_png: Default::default(),
            adjust: ImageAdjust::default(),
        }
    }

    #[test]
    fn crop_turn_and_flip_reorient_the_source() {
        let mut s = sample_source();
        let (w, h, px) = s.oriented().unwrap();
        assert_eq!((w, h, px[0], px[5]), (6, 4, 0, 255));
        s.adjust.turns = 1;
        let (w, h, px) = s.oriented().unwrap();
        // A quarter turn clockwise puts the left column along the top.
        assert_eq!((w, h), (4, 6));
        assert!(px[..4].iter().all(|&v| v == 0 || v == 100));
        assert_eq!(px[4 * 5 + 1], 255);
        s.adjust.turns = 0;
        s.adjust.flip_x = true;
        let (_, _, px) = s.oriented().unwrap();
        assert_eq!((px[0], px[5]), (255, 0));
        s.adjust.flip_x = false;
        s.adjust.crop = [1, 0, 0, 1];
        let (w, h, px) = s.oriented().unwrap();
        assert_eq!((w, h), (5, 3));
        assert!(px.iter().all(|&v| v == 255));
        s.adjust.crop = [3, 0, 3, 0];
        assert!(s.oriented().is_err());
    }

    #[test]
    fn dots_fit_the_box_one_sample_per_dot() {
        let s = sample_source();
        let logo = s.dots(60, 60).unwrap();
        assert_eq!((logo.width, logo.height), (60, 40));
        let huge = s.dots(8000, 8000).unwrap();
        assert!(Logo::size_ok(huge.width, huge.height));
        huge.validate().unwrap();
    }

    #[test]
    fn formats_decode_to_the_same_grey() {
        let mut rgba = image::RgbaImage::new(5, 3);
        for (x, _, p) in rgba.enumerate_pixels_mut() {
            *p = image::Rgba([x as u8 * 60, x as u8 * 60, x as u8 * 60, 255]);
        }
        let mut sources = Vec::new();
        for format in [
            image::ImageFormat::Png,
            image::ImageFormat::Bmp,
            image::ImageFormat::Gif,
            image::ImageFormat::WebP,
        ] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            let img = image::DynamicImage::ImageRgba8(rgba.clone());
            let img = if format == image::ImageFormat::Bmp || format == image::ImageFormat::Gif {
                image::DynamicImage::ImageRgb8(img.to_rgb8())
            } else {
                img
            };
            img.write_to(&mut bytes, format).unwrap();
            let source = ImageSource::decode(bytes.get_ref()).unwrap();
            assert_eq!((source.width, source.height), (5, 3), "{format:?}");
            sources.push(source.pixels().unwrap());
        }
        for other in &sources[1..] {
            for (a, b) in sources[0].iter().zip(other) {
                assert!(a.abs_diff(*b) <= 3, "{a} vs {b}");
            }
        }
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(rgba).to_rgb8())
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        assert_eq!(ImageSource::decode(jpeg.get_ref()).unwrap().width, 5);
        assert!(ImageSource::decode(b"not an image").is_err());
        assert!(ImageSource::decode(&[]).is_err());
    }

    #[test]
    fn photos_open_dithered_and_drawings_open_with_a_threshold() {
        let png = |pixel: &dyn Fn(u32, u32) -> u8| {
            let img = image::GrayImage::from_fn(64, 48, |x, y| image::Luma([pixel(x, y)]));
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageLuma8(img)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            ImageSource::decode(bytes.get_ref()).unwrap()
        };
        // A smooth photo-like gradient, mostly mid-grey.
        let photo = png(&|x, y| (40 + (x * 2 + y) % 180) as u8);
        assert_eq!(photo.adjust.dither, Dither::Atkinson);
        // Black-on-white line art with a soft one-pixel edge.
        let drawing = png(&|x, _| match x {
            20..=23 => 0,
            24 => 128,
            _ => 255,
        });
        assert_eq!(drawing.adjust.dither, Dither::Threshold);
        // Dithering keeps a photo's mid-tones as a pattern rather than solid ink.
        let (w, h) = photo.oriented_size();
        let dots = photo.dots(w, h).unwrap();
        let share = ink_share(&dots);
        assert!((0.2..0.8).contains(&share), "{share}");
        assert_eq!(suggested_dither(&[]), Dither::Threshold);
    }

    #[test]
    fn compressed_svg_yields_the_same_source_as_the_drawing() {
        use std::io::Write;
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="1"><rect width="5" height="1"/></svg>"#;
        let mut writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        writer.write_all(svg).unwrap();
        let compressed = writer.finish().unwrap();
        assert_eq!(ImageSource::decode(&compressed), ImageSource::decode(svg));
    }

    #[test]
    fn kept_sources_require_a_single_greyscale_frame() {
        let mut source = sample_source();
        let rgb = image::RgbImage::new(source.width, source.height);
        let mut encoded = std::io::Cursor::new(Vec::new());
        rgb.write_to(&mut encoded, image::ImageFormat::Png).unwrap();
        source.png = encoded.into_inner().into();
        assert!(source.pixels().unwrap_err().contains("8-bit greyscale"));
    }

    #[test]
    fn svg_is_rasterised_at_the_source_size() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="10" height="10" fill="black"/></svg>"#;
        let s = ImageSource::decode(svg).unwrap();
        assert_eq!((s.width, s.height), (MAX_SOURCE_SIDE, MAX_SOURCE_SIDE / 2));
        let logo = s.dots(40, 20).unwrap();
        assert!(logo.ink(5, 10) && !logo.ink(35, 10));
    }

    #[test]
    fn large_pictures_are_kept_small() {
        let big = image::GrayImage::from_fn(3000, 1000, |x, _| image::Luma([(x % 256) as u8]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        big.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let s = ImageSource::decode(bytes.get_ref()).unwrap();
        assert_eq!((s.width, s.height), (MAX_SOURCE_SIDE, 400));
        s.validate().unwrap();
    }

    #[test]
    fn default_threshold_matches_the_first_png_importer() {
        // A semi-transparent ramp converts exactly as `Logo::from_bytes` at 128 did.
        let mut rgba = image::RgbaImage::new(64, 4);
        for (x, y, p) in rgba.enumerate_pixels_mut() {
            *p = image::Rgba([(x * 4) as u8, 90, 200, (y * 80) as u8 + 15]);
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        rgba.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let old = Logo::from_bytes(bytes.get_ref(), 128, false).unwrap();
        let mut source = ImageSource::decode(bytes.get_ref()).unwrap();
        // A ramp is mostly mid-grey, so it opens dithered; the threshold itself is unchanged.
        assert_eq!(source.adjust.dither, Dither::Atkinson);
        source.adjust.dither = Dither::Threshold;
        assert_eq!(old, source.dots(64, 4).unwrap());
    }

    #[test]
    fn adjustments_are_left_out_of_files_at_their_defaults() {
        let s = sample_source();
        let json = serde_json::to_value(&s).unwrap();
        assert!(json.get("adjust").is_none(), "{json}");
        let mut tuned = s.clone();
        tuned.adjust.dither = Dither::Atkinson;
        tuned.adjust.turns = 1;
        let json = serde_json::to_value(&tuned).unwrap();
        assert_eq!(
            json["adjust"],
            serde_json::json!({"dither": "atkinson", "turns": 1})
        );
        assert_eq!(serde_json::from_value::<ImageSource>(json).unwrap(), tuned);
    }
}

#[cfg(test)]
mod picture_adjustment_tests {
    use super::*;

    #[test]
    fn legacy_adjustments_keep_their_dots_and_encoding() {
        let old: ImageAdjust = serde_json::from_str(r#"{"threshold":140}"#).unwrap();
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"threshold":140}"#);
        let grey = [0, 127, 139, 140, 141, 255];
        assert_eq!(convert(&grey, 6, 1, &old).bits.as_ref(), [0b11100000]);
        let gamma = ImageAdjust {
            gamma_percent: 200,
            ..old
        };
        assert_eq!(convert(&grey, 6, 1, &gamma).bits.as_ref(), [0b10000000]);
    }

    #[test]
    fn retained_mask_tracks_flips_and_survives_an_inverted_picture() {
        let mut source = ImageSource::from_rgba(3, 1, &[255; 12]).unwrap();
        let original = serde_json::to_value(&source).unwrap();
        assert!(original.get("mask_png").is_none() && original.get("adjust").is_none());
        source.mask_png = encode_grey(3, 1, &[0, 180, 255]).unwrap().into();
        source.adjust.invert = true;
        source.adjust.flip_x = true;
        assert_eq!(source.dots(3, 1).unwrap().bits.as_ref(), [0b11000000]);
        source.adjust.mask_threshold = 200;
        let saved: ImageSource =
            serde_json::from_value(serde_json::to_value(&source).unwrap()).unwrap();
        assert_eq!(saved.dots(3, 1).unwrap().bits.as_ref(), [0b10000000]);
        source.mask_png = Default::default();
        assert_eq!(source.dots(3, 1).unwrap().bits.as_ref(), [0b11100000]);
    }
}
