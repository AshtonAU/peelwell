//! Rasterise symbol modules directly at printer-dot resolution, including quiet zones.
//!
//! Every module is a whole number of printer dots, so bars and cells keep the exact widths
//! scanners expect.
mod gs1;
mod linear;
mod matrix;
mod qr;
#[cfg(test)]
mod tests;

use crate::{CodeKind, LayerKind, Mask, Variant};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};
use rxing::BarcodeFormat;

pub(crate) use linear::expanded_upce;
pub use qr::{QR_HELPERS, QrContent, QrEcc, WifiSecurity};

impl CodeKind {
    /// Every symbology, in the order the editor offers them.
    pub const ALL: [CodeKind; 16] = [
        CodeKind::Qr,
        CodeKind::DataMatrix,
        CodeKind::Pdf417,
        CodeKind::Aztec,
        CodeKind::Gs1_128,
        CodeKind::Gs1DataMatrix,
        CodeKind::Code128,
        CodeKind::Ean13,
        CodeKind::Ean8,
        CodeKind::UpcA,
        CodeKind::UpcE,
        CodeKind::Code39,
        CodeKind::Code93,
        CodeKind::Itf14,
        CodeKind::Itf,
        CodeKind::Codabar,
    ];

    /// The serialized symbology name.
    pub fn key(self) -> &'static str {
        match self {
            CodeKind::Qr => "qr",
            CodeKind::Code128 => "code128",
            CodeKind::Ean13 => "ean13",
            CodeKind::Ean8 => "ean8",
            CodeKind::UpcA => "upca",
            CodeKind::UpcE => "upce",
            CodeKind::Code39 => "code39",
            CodeKind::Code93 => "code93",
            CodeKind::Itf14 => "itf14",
            CodeKind::Itf => "itf",
            CodeKind::Codabar => "codabar",
            CodeKind::DataMatrix => "datamatrix",
            CodeKind::Pdf417 => "pdf417",
            CodeKind::Aztec => "aztec",
            CodeKind::Gs1_128 => "gs1_128",
            CodeKind::Gs1DataMatrix => "gs1_datamatrix",
        }
    }

    /// The name people know it by.
    pub fn title(self) -> &'static str {
        match self {
            CodeKind::Qr => "QR code",
            CodeKind::Code128 => "Code 128",
            CodeKind::Ean13 => "EAN-13",
            CodeKind::Ean8 => "EAN-8",
            CodeKind::UpcA => "UPC-A",
            CodeKind::UpcE => "UPC-E",
            CodeKind::Code39 => "Code 39",
            CodeKind::Code93 => "Code 93",
            CodeKind::Itf14 => "ITF-14",
            CodeKind::Itf => "Interleaved 2 of 5",
            CodeKind::Codabar => "Codabar",
            CodeKind::DataMatrix => "Data Matrix",
            CodeKind::Pdf417 => "PDF417",
            CodeKind::Aztec => "Aztec",
            CodeKind::Gs1_128 => "GS1-128",
            CodeKind::Gs1DataMatrix => "GS1 DataMatrix",
        }
    }

    /// A symbology by its key, ignoring case, spaces, dashes and underscores.
    pub fn parse(text: &str) -> Option<CodeKind> {
        let folded: String = text
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '_'))
            .collect::<String>()
            .to_ascii_lowercase();
        match folded.as_str() {
            "gs1128" | "ean128" | "ucc128" => Some(CodeKind::Gs1_128),
            "gs1datamatrix" => Some(CodeKind::Gs1DataMatrix),
            "barcode" => Some(CodeKind::Code128),
            "interleaved2of5" | "i2of5" => Some(CodeKind::Itf),
            "qrcode" => Some(CodeKind::Qr),
            other => CodeKind::ALL.into_iter().find(|k| k.key() == other),
        }
    }

    /// Bars in one row, as opposed to a 2D matrix or stack.
    pub fn is_linear(self) -> bool {
        !matches!(
            self,
            CodeKind::Qr
                | CodeKind::DataMatrix
                | CodeKind::Pdf417
                | CodeKind::Aztec
                | CodeKind::Gs1DataMatrix
        )
    }

    pub fn application_identifiers(self) -> bool {
        matches!(self, Self::Gs1_128 | Self::Gs1DataMatrix)
    }

    pub fn supports_caption(self) -> bool {
        self.is_linear() || self == Self::Gs1DataMatrix
    }

    /// Whether the symbology has an optional check character to add (Code 39 and
    /// Interleaved 2 of 5). EAN, UPC, ITF-14, Code 93 and Code 128 always carry theirs.
    pub fn optional_check(self) -> bool {
        matches!(self, CodeKind::Code39 | CodeKind::Itf)
    }

    /// Whether the symbology carries a GS1 number, which needs a GS1 company prefix to be
    /// valid in retail.
    pub fn gs1(self) -> bool {
        matches!(
            self,
            CodeKind::Ean13 | CodeKind::Ean8 | CodeKind::UpcA | CodeKind::UpcE | CodeKind::Itf14
        )
    }

    /// A value that encodes, for new layers.
    pub fn sample(self) -> &'static str {
        match self {
            CodeKind::Qr | CodeKind::DataMatrix | CodeKind::Pdf417 | CodeKind::Aztec => {
                "https://example.com"
            }
            CodeKind::Gs1_128 | CodeKind::Gs1DataMatrix => "(01)09501101530003",
            CodeKind::Code128 => "LABEL01",
            CodeKind::Ean13 => "590123412345",
            CodeKind::Ean8 => "9638507",
            CodeKind::UpcA => "03600029145",
            CodeKind::UpcE => "0425261",
            CodeKind::Code39 => "LABEL-01",
            CodeKind::Code93 => "LABEL-01",
            CodeKind::Itf14 => "1001234500001",
            CodeKind::Itf => "12345678",
            CodeKind::Codabar => "A40156B",
        }
    }

    /// What the value field takes, for hints and errors.
    pub fn input_hint(self) -> &'static str {
        match self {
            CodeKind::Qr | CodeKind::DataMatrix | CodeKind::Pdf417 | CodeKind::Aztec => "Any text",
            CodeKind::Gs1_128 | CodeKind::Gs1DataMatrix => {
                "For example (17)261231 for expiry or (10)ABC123 for a lot"
            }
            CodeKind::Code128 => "Printable ASCII",
            CodeKind::Ean13 => "12 digits; the check digit is added",
            CodeKind::Ean8 => "7 digits; the check digit is added",
            CodeKind::UpcA => "11 digits; the check digit is added",
            CodeKind::UpcE => "6 or 7 digits, or a UPC-A that shortens",
            CodeKind::Code39 => "Digits, capitals, space and - . $ / + %",
            CodeKind::Code93 => "Digits, capitals, space and - . $ / + %",
            CodeKind::Itf14 => "13 digits; the check digit is added",
            CodeKind::Itf => "An even number of digits",
            CodeKind::Codabar => "Digits and - $ : / . +, with A–D ends",
        }
    }
}

/// A GTIN element string or a Digital Link URI carrying the GTIN primary key.
pub(crate) fn retail_payload(kind: CodeKind, value: &str) -> bool {
    if kind == CodeKind::Gs1DataMatrix {
        return value.contains("(01)");
    }
    if !matches!(kind, CodeKind::Qr | CodeKind::DataMatrix) {
        return false;
    }
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    if host.is_empty() {
        return false;
    }
    let mut segments = path.split(['?', '#']).next().unwrap_or("").split('/');
    while let Some(s) = segments.next() {
        if s == "01"
            && segments
                .next()
                .is_some_and(|v| v.len() == 14 && v.bytes().all(|b| b.is_ascii_digit()))
        {
            return true;
        }
    }
    false
}

/// The parts of a code layer that decide its dots, with placeholders already filled in.
pub(crate) struct CodeSpec<'a> {
    renderer: crate::RendererRevision,
    pub value: &'a str,
    pub family: &'a str,
    pub kind: CodeKind,
    pub readable: bool,
    pub check: bool,
    pub ecc: QrEcc,
}

/// The payload a code layer encodes for a variant: built from its QR helper when it has one,
/// otherwise its value with `{name}` and `{detail}` filled in.
pub fn layer_payload(kind: &LayerKind, variant: &Variant) -> Result<String, String> {
    layer_payload_at(kind, variant, false, &crate::fields::Context::now(variant))
}

pub fn layer_payload_at(
    kind: &LayerKind,
    variant: &Variant,
    dynamic: bool,
    ctx: &crate::fields::Context,
) -> Result<String, String> {
    let resolve = |text: &str| crate::fields::resolve_with(text, variant, ctx, dynamic);
    match kind {
        LayerKind::Code {
            qr: Some(content), ..
        } => {
            let mut filled = content.clone();
            for (key, _, text) in content.active_fields() {
                filled.set(key, &resolve(text)?);
            }
            filled.payload()
        }
        LayerKind::Code { value, .. } => resolve(value),
        _ => Err("Not a code layer.".into()),
    }
}

/// Whether an encoder accepts the payload, independently of its eventual size.
pub fn check_value(kind: CodeKind, value: &str, check: bool) -> Result<(), String> {
    check_value_with_ecc(kind, value, check, QrEcc::default())
}

pub(crate) fn check_value_with_ecc(
    kind: CodeKind,
    value: &str,
    check: bool,
    ecc: QrEcc,
) -> Result<(), String> {
    match kind {
        CodeKind::Qr => encode_qr(value, ecc).map(drop),
        CodeKind::DataMatrix | CodeKind::Gs1DataMatrix => {
            matrix::data_matrix_symbol(kind, value, Default::default()).map(drop)
        }
        CodeKind::Pdf417 => matrix::pdf417_symbol(value, 1, 30)
            .map(drop)
            .ok_or_else(|| "The text is too long for a PDF417 code.".into()),
        CodeKind::Aztec => matrix::aztec_modules(value).map(drop),
        _ => linear::encode(kind, value, check).map(drop),
    }
}

/// Whether a code layer encodes for a variant at its current size, with the reason when not.
pub fn check_code_layer(layer: &crate::Layer, variant: &Variant) -> Result<(), String> {
    check_code_layer_at(layer, variant, false, &crate::fields::Context::now(variant))
}

pub fn check_code_layer_at(
    layer: &crate::Layer,
    variant: &Variant,
    dynamic: bool,
    ctx: &crate::fields::Context,
) -> Result<(), String> {
    let value = layer_payload_at(&layer.kind, variant, dynamic, ctx)?;
    let [width, height] = layer.box_dots();
    layer_mask(
        &layer.kind,
        &value,
        width,
        height,
        "",
        crate::RendererRevision::Original,
        None,
    )
    .map(drop)
}

/// Native symbol extent before placement, excluding its clear margins and caption.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Footprint {
    pub module: u32,
    pub symbol: [u32; 4],
    /// Required clear modules on left, top, right and bottom.
    pub quiet: [u32; 4],
}

pub(crate) struct CodeRaster {
    pub mask: Mask,
    pub linear: Option<LinearLayout>,
    pub footprint: Option<Footprint>,
}

pub(crate) fn layer_mask(
    kind: &LayerKind,
    value: &str,
    width: u32,
    height: u32,
    family: &str,
    renderer: crate::RendererRevision,
    pinned: Option<QrLayout>,
) -> Result<CodeRaster, String> {
    let LayerKind::Code {
        code,
        readable,
        check,
        ecc,
        ..
    } = kind
    else {
        return Err("Not a code layer.".into());
    };
    code_mask_pinned(
        &CodeSpec {
            renderer,
            value,
            family,
            kind: *code,
            readable: *readable,
            check: *check,
            ecc: *ecc,
        },
        width,
        height,
        pinned,
    )
}

#[cfg(test)]
pub(crate) fn code_mask(spec: &CodeSpec, width: u32, height: u32) -> Result<Mask, String> {
    code_mask_pinned(spec, width, height, None).map(|r| r.mask)
}

fn code_mask_pinned(
    spec: &CodeSpec,
    width: u32,
    height: u32,
    pinned: Option<QrLayout>,
) -> Result<CodeRaster, String> {
    if spec.value.is_empty() {
        return Err("Enter a value for the code.".into());
    }
    if width == 0
        || height == 0
        || width > crate::units::MAX_MASK_SIDE
        || height > crate::units::MAX_MASK_SIDE
        || width.saturating_mul(height) > crate::units::MAX_DOTS
    {
        return Err("The code box is outside the supported proof dimensions.".into());
    }
    let matrix = |(mask, footprint)| CodeRaster {
        mask,
        linear: None,
        footprint: Some(footprint),
    };
    let other = |mask| CodeRaster {
        mask,
        linear: None,
        footprint: None,
    };
    match spec.kind {
        CodeKind::Qr => qr_mask(spec.value, spec.ecc, width, height, pinned).map(matrix),
        CodeKind::DataMatrix | CodeKind::Gs1DataMatrix => {
            matrix::data_matrix(spec, width, height).map(matrix)
        }
        CodeKind::Aztec => matrix::aztec(spec.value, width, height).map(other),
        CodeKind::Pdf417 => matrix::pdf417(spec.value, width, height).map(other),
        kind => {
            let symbol = linear_symbol(kind, spec.value, spec.check, width)?;
            let layout = LinearLayout::measure(&symbol, width, kind)?;
            let mask = draw_linear(&symbol, spec, width, height, layout)?;
            let footprint = matches!(kind, CodeKind::Gs1_128 | CodeKind::Ean8 | CodeKind::Ean13)
                .then(|| {
                    let band = if spec.readable {
                        text_band(layout.scale, height)
                    } else {
                        0
                    };
                    Footprint {
                        module: layout.scale,
                        symbol: [layout.x0, 0, layout.modules * layout.scale, height - band],
                        quiet: [symbol.quiet.0, 0, symbol.quiet.1, 0],
                    }
                });
            Ok(CodeRaster {
                mask,
                linear: Some(layout),
                footprint,
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct QrLayout {
    version: u8,
    correction: u8,
}

pub(crate) fn qr_layout(value: &str, ecc: QrEcc) -> Result<QrLayout, String> {
    let qr = encode_qr(value, ecc)?;
    Ok(QrLayout {
        version: qr.version().value(),
        correction: qr.error_correction_level() as u8,
    })
}

const QR_MARGIN: u32 = 4;

fn encode_qr(value: &str, ecc: QrEcc) -> Result<QrCode, String> {
    // Even version 40 at the lowest error-correction setting holds at most 7,089 numeric digits.
    if value.len() > 7_089 {
        return Err("The text is too long for a QR code.".into());
    }
    QrCode::encode_text(value, ecc.level()).map_err(|_| {
        format!(
            "The text is too long for a QR code at {} error correction.",
            match ecc {
                QrEcc::Low => "low",
                QrEcc::Medium => "medium",
                QrEcc::Quartile => "quartile",
                QrEcc::High => "high",
            }
        )
    })
}

/// The smallest square in printer dots that fits this QR payload and its quiet zone.
pub fn qr_minimum_dots(value: &str, ecc: QrEcc) -> Result<u32, String> {
    Ok(encode_qr(value, ecc)?.size() as u32 + 2 * QR_MARGIN)
}

fn qr_mask(
    value: &str,
    ecc: QrEcc,
    width: u32,
    height: u32,
    pinned: Option<QrLayout>,
) -> Result<(Mask, Footprint), String> {
    let qr = if let Some(layout) = pinned {
        let correction = [
            QrCodeEcc::Low,
            QrCodeEcc::Medium,
            QrCodeEcc::Quartile,
            QrCodeEcc::High,
        ]
        .get(layout.correction as usize)
        .ok_or("Invalid approved QR correction level.")?;
        if !(1..=40).contains(&layout.version) {
            return Err("Invalid approved QR version.".into());
        }
        let version = Version::new(layout.version);
        QrCode::encode_segments_advanced(
            &QrSegment::make_segments(value),
            *correction,
            version,
            version,
            None,
            false,
        )
        .map_err(|_| "The serial exceeds the approved QR version and correction level.")?
    } else {
        encode_qr(value, ecc)?
    };
    let side = qr.size() as u32;
    let full_side = side + 2 * QR_MARGIN;
    let scale = width.min(height) / full_side;
    if scale == 0 {
        return Err(format!(
            "This QR code needs at least {full_side} × {full_side} printer dots, including its quiet zone."
        ));
    }

    let x0 = (width - full_side * scale) / 2 + QR_MARGIN * scale;
    let y0 = (height - full_side * scale) / 2 + QR_MARGIN * scale;
    let mut mask = Mask::blank(width, height);
    for y in 0..side {
        for x in 0..side {
            if qr.get_module(x as i32, y as i32) {
                mask.rect(
                    (x0 + x * scale) as i32,
                    (y0 + y * scale) as i32,
                    scale as i32,
                    scale as i32,
                    true,
                );
            }
        }
    }
    Ok((
        mask,
        Footprint {
            module: scale,
            symbol: [x0, y0, side * scale, side * scale],
            quiet: [QR_MARGIN; 4],
        },
    ))
}

/// Height of the readable-text band under the bars, in dots, for a module of `scale` dots:
/// nine modules as EAN prints its digits, but never less than a fifth of the code's height,
/// so text under fine bars stays legible, nor more than two fifths.
fn text_band(scale: u32, height: u32) -> u32 {
    (scale * 9).max(height / 5).max(12).min(height * 2 / 5)
}

fn linear_symbol(
    kind: CodeKind,
    value: &str,
    check: bool,
    width: u32,
) -> Result<linear::Linear, String> {
    if value.len() > width as usize {
        return Err(format!(
            "This {} value is too long for the available width.",
            kind.title()
        ));
    }
    linear::encode(kind, value, check)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct LinearLayout {
    modules: u32,
    scale: u32,
    x0: u32,
}

impl LinearLayout {
    fn measure(symbol: &linear::Linear, width: u32, kind: CodeKind) -> Result<Self, String> {
        let modules = symbol.modules.len() as u32;
        let total = symbol.quiet.0 + modules + symbol.quiet.1;
        let scale = width / total;
        if scale == 0 {
            return Err(format!(
                "This {} value needs at least {total} printer dots across, including its quiet zones.",
                kind.title()
            ));
        }
        let x0 = (width - total * scale) / 2 + symbol.quiet.0 * scale;
        Ok(Self { modules, scale, x0 })
    }

    pub(crate) fn for_value(
        kind: CodeKind,
        value: &str,
        check: bool,
        width: u32,
    ) -> Result<Self, String> {
        Self::measure(&linear_symbol(kind, value, check, width)?, width, kind)
    }
}

/// Draws the measured whole-dot module grid, with bearer bars and readable text where needed.
fn draw_linear(
    symbol: &linear::Linear,
    spec: &CodeSpec,
    width: u32,
    height: u32,
    layout: LinearLayout,
) -> Result<Mask, String> {
    let readable = spec.readable;
    let name = spec.kind.title();
    let LinearLayout { modules, scale, x0 } = layout;
    let band = if readable {
        text_band(scale, height)
    } else {
        0
    };
    let bearer = if symbol.bearers { 2 * scale } else { 0 };
    let bars_bottom = height - band;
    let bar_top = bearer;
    let bar_end = bars_bottom.saturating_sub(bearer);
    if (readable && band < 10)
        || ((band > 0 || bearer > 0) && bar_end < bar_top + (3 * scale).max(6))
    {
        return Err(format!(
            "This {name} is too short for its bars{}. Make the layer taller.",
            if readable { " and readable text" } else { "" }
        ));
    }
    let mut mask = Mask::blank(width, height);
    if bearer > 0 {
        let left = x0 - symbol.quiet.0 * scale;
        let span = ((symbol.quiet.0 + modules + symbol.quiet.1) * scale) as i32;
        mask.rect(left as i32, 0, span, bearer as i32, true);
        mask.rect(
            left as i32,
            (bars_bottom - bearer) as i32,
            span,
            bearer as i32,
            true,
        );
    }
    let guard_end = bars_bottom + band / 2;
    let mut i = 0;
    while i < symbol.modules.len() {
        if !symbol.modules[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < symbol.modules.len() && symbol.modules[i] {
            i += 1;
        }
        let long = readable && symbol.guards.iter().any(|&(a, b)| start >= a && start < b);
        let bottom = if long { guard_end } else { bar_end };
        mask.rect(
            (x0 + start as u32 * scale) as i32,
            bar_top as i32,
            ((i - start) as u32 * scale) as i32,
            (bottom - bar_top) as i32,
            true,
        );
    }
    if readable {
        for (text, from, to) in &symbol.text {
            // One module clear of the guards on each side.
            let x = x0 as i32 + (from + 1) * scale as i32;
            let w = (to - from - 2) * scale as i32;
            mask.drawing().label_line(
                text,
                spec.family,
                false,
                x,
                bars_bottom as i32,
                w,
                band as i32,
                band as f32,
                "center",
                "bottom",
                true,
                1,
                spec.renderer,
            )?;
        }
    }
    Ok(mask)
}

pub(crate) fn scan_format(kind: CodeKind) -> BarcodeFormat {
    match kind {
        CodeKind::Qr => BarcodeFormat::QR_CODE,
        CodeKind::DataMatrix | CodeKind::Gs1DataMatrix => BarcodeFormat::DATA_MATRIX,
        CodeKind::Pdf417 => BarcodeFormat::PDF_417,
        CodeKind::Aztec => BarcodeFormat::AZTEC,
        CodeKind::Code128 | CodeKind::Gs1_128 => BarcodeFormat::CODE_128,
        CodeKind::Ean13 => BarcodeFormat::EAN_13,
        CodeKind::Ean8 => BarcodeFormat::EAN_8,
        CodeKind::UpcA => BarcodeFormat::UPC_A,
        CodeKind::UpcE => BarcodeFormat::UPC_E,
        CodeKind::Code39 => BarcodeFormat::CODE_39,
        CodeKind::Code93 => BarcodeFormat::CODE_93,
        CodeKind::Itf14 | CodeKind::Itf => BarcodeFormat::ITF,
        CodeKind::Codabar => BarcodeFormat::CODABAR,
    }
}

/// What a scanner reads from a code, decoded with GS1 hints for the GS1 symbologies: implicit
/// check digits included, Codabar's start and stop bars omitted, and GS1 data in its element
/// string form with group separators, behind its `]C1` or `]d2` symbology identifier.
pub(crate) fn scan_text(kind: CodeKind, value: &str, check: bool) -> Result<String, String> {
    match kind {
        CodeKind::Gs1_128 => Ok(format!("]C1{}", gs1::parse(value)?.encoded)),
        CodeKind::Gs1DataMatrix => Ok(format!("]d2{}", gs1::parse(value)?.encoded)),
        kind if kind.is_linear() => {
            let symbol = linear::encode(kind, value, check)?;
            Ok(symbol.text.into_iter().map(|(text, _, _)| text).collect())
        }
        _ => Ok(value.to_string()),
    }
}
