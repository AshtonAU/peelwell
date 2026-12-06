//! Lengths, dots and the limits every part of Peelwell shares. Change a rule here and the
//! designer, approvals, settings and printing all follow.

use std::ops::RangeInclusive;

/// Millimetres in an inch.
pub const MM_PER_INCH: f32 = 25.4;

/// A label side, in millimetres.
pub const LABEL_MM: RangeInclusive<f32> = 1.0..=250.0;

/// How far, in millimetres, a loaded roll's tagged label size may differ from a proof's on
/// either side before a print is refused. Covers rounding to whole dots and the catalogue's
/// whole-millimetre sizes.
pub const ROLL_SIZE_TOLERANCE_MM: f32 = 0.5;

/// Labels wanted for one variant.
pub const QUANTITY: RangeInclusive<u32> = 1..=1_000_000;

pub const MAX_SAVED_SIZES: usize = 200;
/// Line-up designs Settings keeps for lining up a new roll.
pub const MAX_LINEUP_DESIGNS: usize = 20;
pub const MAX_MASK_SIDE: u32 = 16_384;
pub const STOCK_NOTE_BYTES: usize = 1024;
pub const STOCK_TEXT_BYTES: usize = 256;
pub const STOCK_RECEIVE_ROLLS: RangeInclusive<u32> = 1..=1000;
/// Rolls whose hand count stock keeps; the oldest goes first.
pub const STOCK_COUNTED_ROLLS: usize = 64;
/// Press warns when a roll or ribbon is down to this share of its full size, in percent.
/// Roll tags and ribbon lengths are estimates, and a tag has read twice the true count.
pub const SUPPLY_LOW_PERCENT: u32 = 20;
pub const PRINTER_ID_BYTES: usize = 256;
/// A USB serial number or hub port remembered to find a printer again after a replug.
pub const USB_DESCRIPTOR_BYTES: usize = 64;
pub const PATH_BYTES: usize = 4096;
pub const CHART_WIDTHS: RangeInclusive<u8> = 1..=6;
pub const PROFILE_NOTE_BYTES: usize = 2048;
pub(crate) const PROFILE_BYTES: usize = 64 * 1024;
pub(crate) const PREFERENCES_BYTES: usize = 256 * 1024;
pub(crate) const IMAGE_DECODER_SIDE: u32 = 20_000;
pub(crate) const IMAGE_DECODER_BYTES: u64 = 192 * 1024 * 1024;

pub const MAX_VERSIONS: usize = 256;
pub const SERIAL_DIGITS: u8 = 20;
pub const MAX_DOCUMENT_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_LOGO_SIDE: u32 = 4096;
pub(crate) const MAX_LOGO_DOTS: u32 = 2_097_152;
pub const MAX_VARIANTS: usize = 1000;
pub const LINE_CHARS: usize = 160;
pub const DEFAULT_DPI: u16 = 300;
pub const DPI: RangeInclusive<u16> = 100..=1200;

/// Import limits apply before spreadsheet cells are expanded into order rows.
pub const ORDER_ROWS: usize = 1000;
pub const WORKBOOK_ENTRY_BYTES: usize = 16 << 20;
pub const WORKBOOK_BYTES: usize = 32 << 20;
pub const ORDER_CSV_BYTES: usize = 4 * 1024 * 1024;
pub const ORDER_COLUMNS: usize = 256;
pub const ORDER_HEADER_BYTES: usize = 256;
pub const ORDER_CELL_BYTES: usize = 4096;
pub const ORDER_SHEETS: usize = 32;

/// Copies in one print job; the printer counts them in 16 bits.
pub const COPIES: RangeInclusive<u32> = 1..=u16::MAX as u32;

/// Calibration travel in dots on either printer axis.
pub const OFFSET_DOTS: RangeInclusive<i16> = -64..=64;

/// Maximum storage for the immutable masks validated before a numbered run.
pub const MAX_NUMBERED_RUN_BYTES: u64 = 128 * 1024 * 1024;

/// The most dots any one image, layer or label may cover, to bound memory.
pub const MAX_LAYER_AREA: u64 = 64_000_000;
pub const MAX_DOTS: u32 = 8_000_000;

/// The backing between die-cut labels, in millimetres. A ribbon moves with the media, so each
/// label uses its own length plus this gap. Rolls usually leave 2 to 3 mm; the larger figure
/// keeps the ribbon left from being overstated.
pub const LABEL_GAP_MM: f32 = 3.0;

/// The largest stock file Peelwell reads.
pub const MAX_STOCK_BYTES: u64 = 16 * 1024 * 1024;

/// Characters kept from a name when it becomes part of a file name.
pub const FILE_STEM_CHARS: usize = 60;

pub fn describe_length(mm: f32, inches: bool) -> String {
    if inches {
        let v = mm / MM_PER_INCH;
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else if (mm - mm.round()).abs() < 0.05 {
        format!("{mm:.0}")
    } else {
        format!("{mm:.1}")
    }
}

pub fn describe_size(width: f32, height: f32, inches: bool) -> String {
    let unit = if inches { "in" } else { "mm" };
    format!(
        "{} × {} {unit}",
        describe_length(width, inches),
        describe_length(height, inches)
    )
}

/// A whole count, optionally written with thousands separators.
pub fn parse_count(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.bytes().all(|b| b.is_ascii_digit()) {
        return t.parse().ok();
    }
    let mut groups = t.split(',');
    let first = groups.next()?;
    if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !groups.all(|v| v.len() == 3 && v.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    t.replace(',', "").parse().ok()
}

/// A length in millimetres, with an optional explicit unit and no display rounding.
pub fn parse_length(text: &str, inches: bool) -> Option<f32> {
    let text = text.trim();
    let (value, inches) = if let Some(mm) = text.strip_suffix("mm") {
        (mm, false)
    } else if let Some(value) = text.strip_suffix("in").or_else(|| text.strip_suffix('"')) {
        (value, true)
    } else {
        (text, inches)
    };
    let value = parse_number(value)? * if inches { MM_PER_INCH } else { 1. };
    value.is_finite().then_some(value)
}

pub fn parse_number(text: &str) -> Option<f32> {
    text.trim()
        .replace('−', "-")
        .replace(',', ".")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

pub fn mm_hundredths(dots: f64, dpi: u16) -> f64 {
    (dots * f64::from(MM_PER_INCH) / f64::from(dpi) * 100.).round() / 100.
}

pub fn fractional_dots(mm: f32, dpi: f32) -> f32 {
    mm * dpi / MM_PER_INCH
}

pub fn fractional_mm(dots: f32, dpi: f32) -> f32 {
    dots * MM_PER_INCH / dpi
}

pub fn points_to_dots(points: f32, dpi: f32) -> f32 {
    points * dpi / 72.
}

pub fn dots_to_points(dots: f32, dpi: f32) -> f32 {
    dots * 72. / dpi
}

pub fn dots_per_mm(dpi: u16) -> f32 {
    f32::from(dpi) / MM_PER_INCH
}

/// Dots for a length at a resolution, rounded to the nearest dot. Proofs, approvals and the
/// printer's limits all use this one rounding.
pub fn mm_to_dots(mm: f32, dpi: u16) -> u32 {
    fractional_dots(mm, f32::from(dpi)).round() as u32
}

/// The length of a number of dots at a resolution.
pub fn dots_to_mm(dots: u32, dpi: u16) -> f32 {
    fractional_mm(dots as f32, f32::from(dpi))
}

/// Whether a length is a valid label side.
pub fn label_side_ok(mm: f32) -> bool {
    mm.is_finite() && LABEL_MM.contains(&mm)
}

/// "1–65,535" style text for a range, for messages.
pub fn range_text(range: &RangeInclusive<u32>) -> String {
    format!("{}–{}", thousands(*range.start()), thousands(*range.end()))
}

/// A whole number with comma thousands separators.
pub fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_round_trip_to_the_dot() {
        // The M3 at 300 dpi: 40 × 20 mm is 472 × 236 dots.
        assert_eq!((mm_to_dots(40.0, 300), mm_to_dots(20.0, 300)), (472, 236));
        assert_eq!(mm_to_dots(12.0, 203), 96);
        assert!((dots_to_mm(851, 300) - 72.05).abs() < 0.01);
        assert!(label_side_ok(1.0) && label_side_ok(250.0));
        assert!(!label_side_ok(0.5) && !label_side_ok(f32::NAN) && !label_side_ok(251.0));
        assert_eq!(range_text(&COPIES), "1–65,535");
        assert_eq!(thousands(1_000_000), "1,000,000");
    }
}
