//! Placed artwork: text, codes, shapes and images positioned in dots on a design's master.
use crate::Logo;
use crate::codes::{QrContent, QrEcc};
use crate::image_prep::ImageSource;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Membership is written by the containing layer stack.
    #[serde(skip)]
    pub group: Option<u32>,
    #[serde(deserialize_with = "deserialize_name")]
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub kind: LayerKind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeKind {
    Qr,
    Code128,
    Ean13,
    Ean8,
    #[serde(rename = "upca")]
    UpcA,
    #[serde(rename = "upce")]
    UpcE,
    Code39,
    Code93,
    Itf14,
    /// Interleaved 2 of 5.
    Itf,
    Codabar,
    #[serde(rename = "datamatrix")]
    DataMatrix,
    Pdf417,
    Aztec,
    #[serde(rename = "gs1_128")]
    Gs1_128,
    #[serde(rename = "gs1_datamatrix")]
    Gs1DataMatrix,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerKind {
    Code {
        value: String,
        code: CodeKind,
        /// Print the caption under the symbol. Absent in files with no caption.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        readable: bool,
        /// Adds the optional check character of Code 39 and Interleaved 2 of 5.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        check: bool,
        /// QR error correction; medium when absent.
        #[serde(default, skip_serializing_if = "QrEcc::is_medium")]
        ecc: QrEcc,
        /// The QR content helper's fields. When present, the payload is built from them and
        /// `value` holds the same payload for reading.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        qr: Option<QrContent>,
    },
    /// Text in a box. Every setting added after the first release defaults to how text drew
    /// before it existed and is left out of the file while it holds that default, so older
    /// designs load and draw exactly as they did.
    Text {
        value: String,
        font_size: f32,
        bold: bool,
        /// The slanted faces. Files without it draw upright.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        italic: bool,
        /// `"left"`, `"center"`, `"right"` or `"justify"`.
        align: String,
        valign: String,
        invert: bool,
        #[serde(default, skip_serializing_if = "KnockoutSpread::is_none")]
        knockout_spread: KnockoutSpread,
        /// A circular guide centred in the layer, measured in printer dots.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arc: Option<TextArc>,
        /// The font family; empty is [`crate::fonts::DEFAULT_FAMILY`].
        #[serde(default, skip_serializing_if = "String::is_empty")]
        font: String,
        /// A weight from 1 to 1000. When absent, `bold` chooses 700 or 400.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<u16>,
        /// Extra space after each character, in dots. Negative tightens.
        #[serde(default, skip_serializing_if = "is_zero")]
        letter_spacing: f32,
        /// Baseline to baseline as a multiple of the type size. When absent, the font's own
        /// line spacing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line_height: Option<f32>,
        #[serde(default, skip_serializing_if = "Wrap::is_shrink")]
        wrap: Wrap,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        uniform_size: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        uppercase: bool,
        /// One character per line, top to bottom, for a narrow upright strip.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stacked: bool,
        /// Set with the font's kerning and ligatures. Off in files from before it existed, so
        /// their text keeps its spacing; new text layers turn it on.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        kerning: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        underline: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        strikethrough: bool,
        #[serde(default, skip_serializing_if = "is_zero_u8")]
        outline_dots: u8,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hollow: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        multilingual: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spans: Vec<crate::TextSpan>,
        /// Fit sizes the type by the dots it prints, descenders and hinting included, so no
        /// dot is clipped at the edge of the box. Off in files from before it existed, so
        /// their text keeps its size; new text layers turn it on.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        exact_fit: bool,
        /// An inverted box placed over ink prints its fill only on that ink, so it can knock
        /// letters out of what lies beneath but never adds black beyond it. A box over bare
        /// paper still prints whole. Off in files from before it existed; new text layers turn
        /// it on.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        clip_to_backing: bool,
    },
    Shape {
        shape: String,
        filled: bool,
        stroke: f32,
        #[serde(
            default,
            skip_serializing_if = "crate::shapes::ShapeOptions::is_default"
        )]
        options: crate::shapes::ShapeOptions,
    },
    Svg {
        #[serde(flatten)]
        artwork: crate::svg_artwork::Artwork,
    },
    /// A grid of cells. Files from before tables existed have none.
    Table {
        #[serde(flatten)]
        table: crate::tables::Table,
    },
    Image {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        binding: Option<crate::fields::ImageBinding>,
        logo: Logo,
        /// The greyscale picture the dots were made from and how, so they can be made again.
        /// Images from before Peelwell kept sources have only `logo`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<ImageSource>,
    },
}
pub const MAX_SVG_BYTES: usize = 4 << 20;
pub const MAX_OUTLINE: u8 = 16;
fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// One total printer dot of extra clear lettering along each chosen layer axis.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KnockoutSpread {
    #[default]
    None,
    X,
    Y,
    Xy,
}

impl KnockoutSpread {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    pub fn column(self) -> &'static str {
        match self {
            Self::None => "0",
            Self::X => "X",
            Self::Y => "Y",
            Self::Xy => "XY",
        }
    }

    pub(crate) fn axes(self) -> [bool; 2] {
        [
            matches!(self, Self::X | Self::Xy),
            matches!(self, Self::Y | Self::Xy),
        ]
    }
}

/// Circular baseline guide, centred on the text layer. Zero degrees is twelve o'clock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextArc {
    pub radius: f32,
    #[serde(default)]
    pub start_angle: f32,
    #[serde(default)]
    pub counterclockwise: bool,
    #[serde(default)]
    pub inside: bool,
}

impl TextArc {
    pub fn validate(self) -> Result<(), String> {
        if !SIZE.contains(&self.radius) || !(-360.0..=360.0).contains(&self.start_angle) {
            return Err(crate::diag!("validation.arc").into());
        }
        Ok(())
    }

    /// Unit vector from the centre to the start of the path, in layer coordinates.
    pub fn radial(self) -> [f32; 2] {
        let (sin, cos) = self.start_angle.to_radians().sin_cos();
        [sin, -cos]
    }
}

/// How text fills its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wrap {
    /// Each line of the text stays one line, and the type shrinks until the longest fits the
    /// width (and, for several lines, the box's height). How text always drew.
    #[default]
    Shrink,
    /// Lines wrap at spaces to fit the width at the chosen size. Lines past the bottom of the
    /// box are cut off.
    Wrap,
    /// Lines wrap, and the type shrinks until every word and line fits the box.
    Fit,
}

impl Wrap {
    pub const ALL: [Wrap; 3] = [Wrap::Shrink, Wrap::Wrap, Wrap::Fit];

    fn is_shrink(&self) -> bool {
        *self == Wrap::Shrink
    }

    /// The name files and the agent tools use.
    pub fn name(self) -> &'static str {
        match self {
            Wrap::Shrink => "shrink",
            Wrap::Wrap => "wrap",
            Wrap::Fit => "fit",
        }
    }

    pub fn from_name(name: &str) -> Option<Wrap> {
        Wrap::ALL.into_iter().find(|w| w.name() == name)
    }
}

/// The weight a text layer asks for: its own `weight`, or 700 when bold and 400 when not.
pub fn is_bold(weight: u16) -> bool {
    weight >= 600
}

pub fn text_weight(bold: bool, weight: Option<u16>) -> u16 {
    weight.unwrap_or(if bold {
        crate::fonts::BOLD
    } else {
        crate::fonts::REGULAR
    })
}

impl LayerKind {
    pub fn default_name(&self) -> &'static str {
        match self {
            LayerKind::Text { .. } => "Text",
            LayerKind::Code {
                code: crate::CodeKind::Qr,
                ..
            } => "QR",
            LayerKind::Code { code, .. } => code.title(),
            LayerKind::Table { .. } => "Table",
            LayerKind::Image { .. } => "Image",
            LayerKind::Shape { shape, .. } => match shape.as_str() {
                "rect" => "Rectangle",
                "rounded_rect" => "Rounded rectangle",
                "ellipse" => "Ellipse",
                "line" => "Line",
                "polygon" => "Polygon",
                "triangle" => "Triangle",
                "arrow" => "Arrow",
                _ => "Shape",
            },
            _ => "Artwork",
        }
    }

    /// A code layer with every option at its default.
    pub fn code(value: impl Into<String>, code: CodeKind) -> LayerKind {
        LayerKind::Code {
            value: value.into(),
            code,
            readable: code.application_identifiers(),
            check: false,
            ecc: QrEcc::Medium,
            qr: None,
        }
    }

    /// An image layer of fixed dots, with no source to remake them from.
    pub fn image(logo: Logo) -> LayerKind {
        LayerKind::Image {
            logo,
            source: None,
            binding: None,
        }
    }
}
/// Where a layer may sit, in dots from the label's top-left corner.
pub const POSITION: RangeInclusive<f32> = -32_768.0..=32_768.0;
/// A layer's width or height, in dots.
pub const SIZE: RangeInclusive<f32> = 0.5..=8192.0;
/// Older files can store larger nominal sizes; the printer renderer caps them.
pub const FONT_SIZE: RangeInclusive<f32> = 1.0..=8192.0;
pub const MAX_TYPE_DOTS: f32 = 512.;
/// Sizes a new text, span or cell edit can ask the printer renderer to draw.
pub const EDITABLE_FONT_SIZE: RangeInclusive<f32> = 1.0..=MAX_TYPE_DOTS;

pub(crate) fn checked_font_size(dots: f32) -> Result<f32, String> {
    EDITABLE_FONT_SIZE
        .contains(&dots)
        .then_some(dots)
        .ok_or_else(|| crate::diag!("table.error.type_size").into())
}
pub(crate) const MAX_NAME: usize = 80;
pub(crate) fn clean_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect()
}

// Older designs could save arbitrary display names. Clean these cosmetic values on load.
fn deserialize_name<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let name = String::deserialize(input)?;
    Ok(clean_name(&name))
}

pub const MAX_TEXT_CHARS: usize = 2048;
pub const MAX_LAYERS: usize = 1000;
/// Extra space between characters, in dots.
pub const LETTER_SPACING: RangeInclusive<f32> = -1024.0..=1024.0;
/// Baseline to baseline, as a multiple of the type size.
pub const LINE_HEIGHT: RangeInclusive<f32> = 0.5..=5.0;
/// Font weights, as CSS numbers them.
pub const WEIGHT: RangeInclusive<u16> = 1..=1000;
pub const SHAPE_STROKE: RangeInclusive<f32> = 0.0..=8192.0;
pub const POLYGON_SIDES: RangeInclusive<u8> = 3..=32;
pub const ALIGNS: [&str; 4] = ["left", "center", "right", "justify"];
pub const VALIGNS: [&str; 3] = ["top", "middle", "bottom"];
pub const MAX_CODE_BYTES: usize = 4096;

/// Whether a code at this rotation still scans: codes turn only in right angles.
pub fn right_angle(rotation: f32) -> bool {
    (rotation / 90. - (rotation / 90.).round()).abs() <= 0.00001
}

impl LayerKind {
    /// Whether this layer draws by rules an earlier release doesn't know: type fitted to its
    /// printed dots, or an inverted box kept to its backing. Files holding one say so.
    pub(crate) fn uses_box_rules(&self) -> bool {
        match self {
            Self::Text {
                exact_fit,
                wrap,
                uniform_size,
                invert,
                clip_to_backing,
                ..
            } => {
                (*exact_fit && (*wrap == Wrap::Fit || *uniform_size))
                    || (*invert && *clip_to_backing)
            }
            _ => false,
        }
    }

    /// Warn when this variant would have visible characters without printable glyphs.
    pub fn glyph_warning(
        &self,
        master: &crate::Master,
        variant: &crate::Variant,
        ctx: &crate::fields::Context,
    ) -> Option<String> {
        if let Self::Table { table } = self {
            // Cells are set as multilingual text, so each one is checked as such. Coverage
            // doesn't depend on the type size, so any resolution will do.
            return table.areas().into_iter().find_map(|a| {
                table
                    .text_kind(a.top, a.left, 300)
                    .glyph_warning(master, variant, ctx)
            });
        }
        let Self::Text {
            multilingual,
            font,
            weight,
            italic,
            bold,
            value,
            spans,
            uppercase,
            ..
        } = self
        else {
            return None;
        };
        if !multilingual && spans.is_empty() {
            return None;
        }
        let mut resolved = crate::fields::resolve_layer(value, variant, ctx, master).ok()?;
        if *uppercase {
            resolved = resolved.to_uppercase();
        }
        let missing =
            crate::fonts::missing_characters(font, text_weight(*bold, *weight), *italic, &resolved);
        if missing.is_empty() {
            return None;
        }
        let codes = missing
            .iter()
            .take(6)
            .map(|c| format!("U+{:04X}", *c as u32))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!(
            "Missing glyphs ({codes}). Install a font covering these characters."
        ))
    }

    pub fn shape(shape: &str, stroke: f32) -> Self {
        Self::Shape {
            shape: shape.into(),
            filled: false,
            stroke,
            options: Default::default(),
        }
    }

    /// A new text layer in the default family, centred vertically and kerned, with every other
    /// setting at its default.
    pub fn text(value: impl Into<String>, font_size: f32, bold: bool, align: &str) -> LayerKind {
        LayerKind::Text {
            value: value.into(),
            font_size,
            bold,
            italic: false,
            align: align.into(),
            arc: None,
            valign: "middle".into(),
            invert: false,
            font: String::new(),
            weight: None,
            letter_spacing: 0.0,
            line_height: None,
            wrap: Wrap::Shrink,
            uniform_size: false,
            uppercase: false,
            stacked: false,
            kerning: true,
            underline: false,
            strikethrough: false,
            outline_dots: 0,
            knockout_spread: KnockoutSpread::None,
            hollow: false,
            multilingual: true,
            spans: Vec::new(),
            exact_fit: true,
            clip_to_backing: true,
        }
    }
}

/// Where a layer's own box sits on the label, as `raster::compose` places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    centre: [f32; 2],
    half: [f32; 2],
    sin: f32,
    cos: f32,
}

impl Placement {
    pub(crate) fn of(layer: &Layer) -> Placement {
        Self::new(
            [layer.x, layer.y],
            layer.box_dots(),
            layer.rotation_components(),
        )
    }

    pub(crate) fn new(origin: [f32; 2], size: [u32; 2], angle: (f32, f32)) -> Self {
        Self::from_box(origin, size.map(|v| v as f32), angle)
    }

    pub(crate) fn from_box([x, y]: [f32; 2], [w, h]: [f32; 2], (sin, cos): (f32, f32)) -> Self {
        Placement {
            centre: [x + w / 2., y + h / 2.],
            half: [w / 2., h / 2.],
            sin,
            cos,
        }
    }

    pub(crate) fn upright(self) -> bool {
        self.sin == 0. && self.cos == 1.
    }

    pub(crate) fn bounds(self) -> [f32; 4] {
        let [hw, hh] = self.half;
        let [cx, cy] = self.centre;
        let hx = self.cos.abs() * hw + self.sin.abs() * hh;
        let hy = self.sin.abs() * hw + self.cos.abs() * hh;
        [cx - hx, cy - hy, cx + hx, cy + hy]
    }

    pub(crate) fn fits(self, width: u32, height: u32, dx: i32, dy: i32) -> bool {
        let [x0, y0, x1, y1] = self.bounds();
        x0 + dx as f32 >= -0.01
            && y0 + dy as f32 >= -0.01
            && x1 + dx as f32 <= width as f32 + 0.01
            && y1 + dy as f32 <= height as f32 + 0.01
    }

    /// Local mask cell sampled by the centre of a label dot, including cells outside the box.
    pub(crate) fn sample_dot(self, x: i32, y: i32) -> [i32; 2] {
        self.to_local([x as f32 + 0.5, y as f32 + 0.5])
            .map(|v| v.floor() as i32)
    }

    /// Would an unclipped local dot appear in the printed label? Under rotation,
    /// a unit square may contain several label-dot centres or none at all.
    pub(crate) fn samples_cell(self, cell: [i32; 2], label: [u32; 2]) -> bool {
        let [cx, cy] = self
            .to_label(cell.map(|v| v as f32 + 0.5))
            .map(|v| v.floor() as i32);
        // Every point in the rotated square lies within one dot of its centre.
        for y in (cy - 1).max(0)..=(cy + 1).min(label[1] as i32 - 1) {
            for x in (cx - 1).max(0)..=(cx + 1).min(label[0] as i32 - 1) {
                if self.sample_dot(x, y) == cell {
                    return true;
                }
            }
        }
        false
    }

    /// A point in the layer's box to the same point on the label.
    pub(crate) fn to_label(self, [u, v]: [f32; 2]) -> [f32; 2] {
        let (px, py) = (u - self.half[0], v - self.half[1]);
        [
            self.centre[0] + self.cos * px - self.sin * py,
            self.centre[1] + self.sin * px + self.cos * py,
        ]
    }

    /// A point on the label to the same point in the layer's box.
    pub(crate) fn to_local(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let (dx, dy) = (x - self.centre[0], y - self.centre[1]);
        [
            self.cos * dx + self.sin * dy + self.half[0],
            -self.sin * dx + self.cos * dy + self.half[1],
        ]
    }
}

impl Layer {
    pub fn placed(name: String, [x, y, width, height]: [f32; 4], kind: LayerKind) -> Self {
        Self {
            name,
            x,
            y,
            width,
            height,
            kind,
            rotation: 0.,
            hidden: false,
            locked: false,
            group: None,
        }
    }

    /// Dot coordinates in the rotated layer, measured from its upper left.
    pub fn local_point(&self, label: [f32; 2]) -> [f32; 2] {
        Placement::of(self).to_local(label)
    }

    /// Label dots at a point in the layer's own box.
    pub fn label_point(&self, local: [f32; 2]) -> [f32; 2] {
        Placement::of(self).to_label(local)
    }

    pub fn box_dots(&self) -> [u32; 2] {
        [
            self.width.round().max(1.) as u32,
            self.height.round().max(1.) as u32,
        ]
    }

    pub(crate) fn rotation_components(&self) -> (f32, f32) {
        if matches!(self.kind, LayerKind::Code { .. }) {
            match (self.rotation / 90.).round().rem_euclid(4.) as u8 {
                0 => (0., 1.),
                1 => (1., 0.),
                2 => (0., -1.),
                _ => (-1., 0.),
            }
        } else {
            self.rotation.to_radians().sin_cos()
        }
    }

    /// Preserve physical dimensions when moving artwork between print resolutions.
    pub fn rescale(&mut self, from_dpi: u16, to_dpi: u16) -> Result<(), String> {
        if !crate::units::DPI.contains(&from_dpi) || !crate::units::DPI.contains(&to_dpi) {
            return Err("Invalid label resolution.".into());
        }
        if from_dpi == to_dpi {
            return Ok(());
        }
        let k = f32::from(to_dpi) / f32::from(from_dpi);
        self.x *= k;
        self.y *= k;
        self.width *= k;
        self.height *= k;
        if let crate::LayerKind::Text {
            font_size,
            arc,
            outline_dots,
            spans,
            letter_spacing,
            ..
        } = &mut self.kind
        {
            for span in spans {
                if let Some(size) = &mut span.font_size {
                    *size *= k;
                }
            }
            if *outline_dots > 0 {
                *outline_dots = ((f32::from(*outline_dots) * k).round() as u8)
                    .clamp(1, crate::layer_limits::MAX_OUTLINE);
            }
            *font_size *= k;
            *letter_spacing *= k;
            if let Some(arc) = arc {
                arc.radius *= k;
            }
        }
        if let crate::LayerKind::Shape {
            stroke, options, ..
        } = &mut self.kind
        {
            *stroke = (*stroke * k).max(1.0);
            if let Some(radius) = &mut options.radius {
                *radius *= k;
            }
        }
        if let crate::LayerKind::Table { table } = &mut self.kind {
            table.scale(k);
        }
        crate::image_prep::refresh_layer(self)
    }

    pub fn validate_name(name: &str) -> Result<(), String> {
        if name.chars().take(MAX_NAME + 1).count() > MAX_NAME || name.chars().any(char::is_control)
        {
            return Err(format!(
                "A layer name may contain up to {MAX_NAME} characters and no control characters."
            ));
        }
        Ok(())
    }

    /// The one check every layer passes, whether it came from a file, the editor or an asset.
    pub fn validate(&self) -> Result<(), String> {
        Self::validate_name(&self.name)?;
        if !SIZE.contains(&self.width)
            || !SIZE.contains(&self.height)
            || self.width * self.height > crate::units::MAX_DOTS as f32
            || !self.rotation.is_finite()
            || !POSITION.contains(&self.x)
            || !POSITION.contains(&self.y)
        {
            return Err(format!("Layer {} has invalid bounds.", self.name));
        }
        match &self.kind {
            LayerKind::Code { value, .. }
                if value.is_empty()
                    || value.len() > MAX_CODE_BYTES
                    || !right_angle(self.rotation) =>
            {
                Err(crate::diag!("validation.code").into())
            }
            LayerKind::Code {
                qr: Some(content), ..
            } if content
                .fields()
                .iter()
                .map(|(_, _, v)| v.len())
                .sum::<usize>()
                > MAX_CODE_BYTES =>
            {
                Err(crate::diag!("validation.qr").into())
            }
            LayerKind::Svg { artwork } => artwork.validate(),
            LayerKind::Table { table } => table.validate(),
            LayerKind::Image {
                logo,
                source,
                binding,
            } => {
                logo.validate()?;
                if let Some(source) = source {
                    source.validate()?;
                }
                if let Some(binding) = binding {
                    binding.validate()?;
                }
                Ok(())
            }
            LayerKind::Text {
                value, font_size, ..
            } if value.chars().count() > MAX_TEXT_CHARS || !FONT_SIZE.contains(font_size) => {
                Err(crate::diag!("validation.text").into())
            }
            LayerKind::Text {
                font,
                arc,
                value,
                spans,
                weight,
                letter_spacing,
                line_height,
                align,
                valign,
                ..
            } => {
                if !ALIGNS.contains(&align.as_str()) || !VALIGNS.contains(&valign.as_str()) {
                    return Err(crate::diag!("validation.text").into());
                }
                if let Some(arc) = arc {
                    arc.validate()?;
                }
                crate::rich_text::validate(value, spans)?;
                if matches!(self.kind, LayerKind::Text { outline_dots, .. } if outline_dots > MAX_OUTLINE)
                {
                    return Err(format!("Outline width must be 0–{MAX_OUTLINE} dots."));
                }
                crate::fonts::validate_family(font)?;
                if weight.is_some_and(|w| !WEIGHT.contains(&w)) {
                    return Err(crate::diag!("validation.weight").into());
                }
                if !LETTER_SPACING.contains(letter_spacing) {
                    return Err(crate::diag!("validation.spacing").into());
                }
                if line_height.is_some_and(|l| !LINE_HEIGHT.contains(&l)) {
                    return Err(format!(
                        "Line height is {}–{} times the type size.",
                        LINE_HEIGHT.start(),
                        LINE_HEIGHT.end()
                    ));
                }
                Ok(())
            }
            LayerKind::Shape { shape, stroke, .. }
                if !crate::shapes::SHAPES.contains(&shape.as_str())
                    || !SHAPE_STROKE.contains(stroke) =>
            {
                Err(crate::diag!("validation.shape").into())
            }
            LayerKind::Shape { shape, options, .. } => options.validate(shape),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_coverage_checks_the_resolved_custom_field() {
        let mut project = crate::Project::demo();
        project.master.dynamic_fields = true;
        let variant = &mut project.variants[0];
        variant.fields.insert("lot".into(), "\u{10ffff}".into());
        let mut kind = LayerKind::text("{lot}", 18.0, false, "left");
        if let LayerKind::Text { multilingual, .. } = &mut kind {
            *multilingual = true;
        }
        let context = crate::fields::Context::now(variant);
        assert!(
            kind.glyph_warning(&project.master, variant, &context)
                .unwrap()
                .contains("U+10FFFF")
        );
    }

    #[test]
    fn text_without_italic_loads_upright_and_saves_as_before() {
        let saved = r#"{"name":"Name","x":0.0,"y":0.0,"width":90.0,"height":30.0,"rotation":0.0,"kind":{"type":"text","value":"{name}","font_size":24.0,"bold":true,"align":"left","valign":"middle","invert":false}}"#;
        let layer: Layer = serde_json::from_str(saved).unwrap();
        assert!(matches!(layer.kind, LayerKind::Text { italic: false, .. }));
        assert_eq!(serde_json::to_string(&layer).unwrap(), saved);
        let mut slanted = layer;
        if let LayerKind::Text { italic, .. } = &mut slanted.kind {
            *italic = true;
        }
        let json = serde_json::to_string(&slanted).unwrap();
        assert!(json.contains("\"italic\":true"), "{json}");
        assert_eq!(serde_json::from_str::<Layer>(&json).unwrap(), slanted);
    }
}
