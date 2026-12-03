//! One-dimensional symbologies, encoded from their public specifications into modules.
//!
//! Wide elements are three modules wide. Every wide-and-narrow symbology here allows a 3:1
//! ratio, and whole modules keep every bar a whole number of printer dots.
use crate::CodeKind;

/// A linear symbol as modules, before it is scaled to printer dots.
pub(crate) struct Linear {
    /// Every module between the quiet zones; `true` is a bar.
    pub modules: Vec<bool>,
    /// Quiet zones before and after the symbol, in modules.
    pub quiet: (u32, u32),
    /// Module ranges whose bars run down into the readable text (EAN and UPC guards).
    pub guards: Vec<(usize, usize)>,
    /// Readable text and the module span it is centred under. Spans are measured from the
    /// first module, so a negative start sits in the left quiet zone.
    pub text: Vec<(String, i32, i32)>,
    /// Bars across the top and bottom of the symbol, as ITF-14 carries them.
    pub bearers: bool,
}

#[derive(Default)]
struct Bars(Vec<bool>);

impl Bars {
    fn run(&mut self, bar: bool, modules: usize) {
        self.0.extend(std::iter::repeat_n(bar, modules));
    }
    /// A fixed pattern, most significant of `width` bits first.
    fn bits(&mut self, pattern: u32, width: u32) {
        for i in (0..width).rev() {
            self.0.push(pattern >> i & 1 == 1);
        }
    }
    /// Alternating bars and spaces, starting with a bar; a set bit is a wide element.
    fn wide_narrow(&mut self, pattern: u32, elements: u32) {
        for (n, i) in (0..elements).rev().enumerate() {
            self.run(n % 2 == 0, if pattern >> i & 1 == 1 { 3 } else { 1 });
        }
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}

/// EAN/UPC digit patterns, left-hand odd parity (set A). Right-hand patterns are their
/// complement and left-hand even parity (set B) is the right-hand pattern reversed.
const EAN_L: [u32; 10] = [
    0b0001101, 0b0011001, 0b0010011, 0b0111101, 0b0100011, 0b0110001, 0b0101111, 0b0111011,
    0b0110111, 0b0001011,
];
/// EAN-13: which of the six left-hand digits use even parity, set by the leading digit.
const EAN13_PARITY: [u32; 10] = [
    0b000000, 0b001011, 0b001101, 0b001110, 0b010011, 0b011001, 0b011100, 0b010101, 0b010110,
    0b011010,
];
/// UPC-E with number system 0: which of the six digits use even parity, set by the check digit.
/// Number system 1 uses the complement.
const UPCE_PARITY: [u32; 10] = [
    0b111000, 0b110100, 0b110010, 0b110001, 0b101100, 0b100110, 0b100011, 0b101010, 0b101001,
    0b100101,
];

fn ean_right(d: u8) -> u32 {
    !EAN_L[d as usize] & 0x7f
}
fn ean_even(d: u8) -> u32 {
    ean_right(d).reverse_bits() >> 25
}

/// The GS1 modulo-10 check digit for the digits before it.
pub(crate) fn gs1_check(digits: &[u8]) -> u8 {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| u32::from(*d) * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    ((10 - sum % 10) % 10) as u8
}

fn digits(value: &str, name: &str, need: &str) -> Result<Vec<u8>, String> {
    let value = value.trim();
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{name} needs {need}."));
    }
    Ok(value.bytes().map(|b| b - b'0').collect())
}

/// `data` digits with the GS1 check digit added, or `data + 1` digits whose last is checked.
fn with_gs1_check(value: &str, name: &str, data: usize) -> Result<Vec<u8>, String> {
    let need = format!("{data} or {} digits", data + 1);
    let mut d = digits(value, name, &need)?;
    if d.len() == data {
        d.push(gs1_check(&d));
    } else if d.len() == data + 1 {
        let expected = gs1_check(&d[..data]);
        if d[data] != expected {
            return Err(format!(
                "The {name} check digit should be {expected}, not {}. Leave it off and Peelwell adds it.",
                d[data]
            ));
        }
    } else {
        return Err(format!("{name} needs {need}."));
    }
    Ok(d)
}

fn text(digits: &[u8]) -> String {
    digits.iter().map(|d| char::from(b'0' + d)).collect()
}

fn ean13(d: &[u8]) -> Bars {
    let mut b = Bars::default();
    b.bits(0b101, 3);
    let parity = EAN13_PARITY[d[0] as usize];
    for (i, &digit) in d[1..7].iter().enumerate() {
        let even = parity >> (5 - i) & 1 == 1;
        b.bits(
            if even {
                ean_even(digit)
            } else {
                EAN_L[digit as usize]
            },
            7,
        );
    }
    b.bits(0b01010, 5);
    for &digit in &d[7..13] {
        b.bits(ean_right(digit), 7);
    }
    b.bits(0b101, 3);
    b
}

fn ean13_symbol(value: &str) -> Result<Linear, String> {
    let d = with_gs1_check(value, "EAN-13", 12)?;
    Ok(Linear {
        modules: ean13(&d).0,
        quiet: (11, 7),
        guards: vec![(0, 3), (45, 50), (92, 95)],
        text: vec![
            (text(&d[..1]), -11, -1),
            (text(&d[1..7]), 3, 45),
            (text(&d[7..]), 50, 92),
        ],
        bearers: false,
    })
}

fn upca_symbol(value: &str) -> Result<Linear, String> {
    let d = with_gs1_check(value, "UPC-A", 11)?;
    // UPC-A is EAN-13 with a leading zero; its first and last digits' bars run long.
    let mut full = vec![0];
    full.extend_from_slice(&d);
    Ok(Linear {
        modules: ean13(&full).0,
        quiet: (9, 9),
        guards: vec![(0, 10), (45, 50), (85, 95)],
        text: vec![
            (text(&d[..1]), -9, -1),
            (text(&d[1..6]), 10, 45),
            (text(&d[6..11]), 50, 85),
            (text(&d[11..]), 96, 104),
        ],
        bearers: false,
    })
}

fn ean8_symbol(value: &str) -> Result<Linear, String> {
    let d = with_gs1_check(value, "EAN-8", 7)?;
    let mut b = Bars::default();
    b.bits(0b101, 3);
    for &digit in &d[..4] {
        b.bits(EAN_L[digit as usize], 7);
    }
    b.bits(0b01010, 5);
    for &digit in &d[4..] {
        b.bits(ean_right(digit), 7);
    }
    b.bits(0b101, 3);
    Ok(Linear {
        modules: b.0,
        quiet: (7, 7),
        guards: vec![(0, 3), (31, 36), (64, 67)],
        text: vec![(text(&d[..4]), 3, 31), (text(&d[4..]), 36, 64)],
        bearers: false,
    })
}

/// The UPC-A number a zero-suppressed UPC-E stands for: number system, six digits, no check.
fn upce_expand(ns: u8, d: &[u8]) -> Vec<u8> {
    let mut out = vec![ns];
    match d[5] {
        0..=2 => out.extend([d[0], d[1], d[5], 0, 0, 0, 0, d[2], d[3], d[4]]),
        3 => out.extend([d[0], d[1], d[2], 0, 0, 0, 0, 0, d[3], d[4]]),
        4 => out.extend([d[0], d[1], d[2], d[3], 0, 0, 0, 0, 0, d[4]]),
        _ => out.extend([d[0], d[1], d[2], d[3], d[4], 0, 0, 0, 0, d[5]]),
    }
    out
}

/// The checked twelve-digit UPC-A form of an eight-digit UPC-E scan.
pub(crate) fn expanded_upce(scan: &str) -> Option<String> {
    if scan.len() != 8 || !scan.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digits: Vec<_> = scan.bytes().map(|b| b - b'0').collect();
    let mut expanded = upce_expand(digits[0], &digits[1..7]);
    if digits[0] > 1 || gs1_check(&expanded) != digits[7] {
        return None;
    }
    expanded.push(digits[7]);
    Some(text(&expanded))
}

/// The six UPC-E digits for a UPC-A number (number system and ten digits), when it has one.
fn upce_compress(a: &[u8]) -> Option<[u8; 6]> {
    let (m, p) = (&a[1..6], &a[6..11]);
    let six = if m[2] <= 2 && m[3..] == [0, 0] && p[..2] == [0, 0] {
        [m[0], m[1], p[2], p[3], p[4], m[2]]
    } else if m[3..] == [0, 0] && p[..3] == [0, 0, 0] {
        [m[0], m[1], m[2], p[3], p[4], 3]
    } else if m[4] == 0 && p[..4] == [0, 0, 0, 0] {
        [m[0], m[1], m[2], m[3], p[4], 4]
    } else if p[..4] == [0, 0, 0, 0] && p[4] >= 5 {
        [m[0], m[1], m[2], m[3], m[4], p[4]]
    } else {
        return None;
    };
    (upce_expand(a[0], &six) == a[..11]).then_some(six)
}

fn upce_symbol(value: &str) -> Result<Linear, String> {
    const NEED: &str = "6, 7 or 8 digits, or a 12-digit UPC-A number that has a UPC-E form";
    let d = digits(value, "UPC-E", NEED)?;
    let (ns, six, given_check) = match d.len() {
        6 => (0, [d[0], d[1], d[2], d[3], d[4], d[5]], None),
        7 | 8 => (
            d[0],
            [d[1], d[2], d[3], d[4], d[5], d[6]],
            d.get(7).copied(),
        ),
        11 | 12 => {
            let six = upce_compress(&d).ok_or(
                "This UPC-A number has no UPC-E form. UPC-E only shortens numbers with runs of zeros.",
            )?;
            (d[0], six, d.get(11).copied())
        }
        _ => return Err(format!("UPC-E needs {NEED}.")),
    };
    if ns > 1 {
        return Err("UPC-E numbers start with number system 0 or 1.".into());
    }
    let full = upce_expand(ns, &six);
    let check = gs1_check(&full);
    if let Some(given) = given_check
        && given != check
    {
        return Err(format!(
            "The UPC-E check digit should be {check}, not {given}. Leave it off and Peelwell adds it."
        ));
    }
    let parity = if ns == 0 {
        UPCE_PARITY[check as usize]
    } else {
        !UPCE_PARITY[check as usize] & 0x3f
    };
    let mut b = Bars::default();
    b.bits(0b101, 3);
    for (i, &digit) in six.iter().enumerate() {
        let even = parity >> (5 - i) & 1 == 1;
        b.bits(
            if even {
                ean_even(digit)
            } else {
                EAN_L[digit as usize]
            },
            7,
        );
    }
    b.bits(0b010101, 6);
    Ok(Linear {
        modules: b.0,
        quiet: (9, 7),
        guards: vec![(0, 3), (45, 51)],
        text: vec![
            (text(&[ns]), -9, -1),
            (text(&six), 3, 45),
            (text(&[check]), 52, 58),
        ],
        bearers: false,
    })
}

const CODE39_CHARS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
/// Nine elements per character, bar first; a set bit is wide. The last entry is `*`.
const CODE39: [u32; 44] = [
    0b000110100,
    0b100100001,
    0b001100001,
    0b101100000,
    0b000110001,
    0b100110000,
    0b001110000,
    0b000100101,
    0b100100100,
    0b001100100,
    0b100001001,
    0b001001001,
    0b101001000,
    0b000011001,
    0b100011000,
    0b001011000,
    0b000001101,
    0b100001100,
    0b001001100,
    0b000011100,
    0b100000011,
    0b001000011,
    0b101000010,
    0b000010011,
    0b100010010,
    0b001010010,
    0b000000111,
    0b100000110,
    0b001000110,
    0b000010110,
    0b110000001,
    0b011000001,
    0b111000000,
    0b010010001,
    0b110010000,
    0b011010000,
    0b010000101,
    0b110000100,
    0b011000100,
    0b010101000,
    0b010100010,
    0b010001010,
    0b000101010,
    0b010010100,
];

fn indices(value: &str, alphabet: &str, why: &str) -> Result<Vec<usize>, String> {
    if value.is_empty() {
        return Err("Enter a value for the code.".into());
    }
    value
        .chars()
        .map(|c| alphabet.find(c).ok_or_else(|| why.to_string()))
        .collect()
}

fn code39_symbol(value: &str, check: bool) -> Result<Linear, String> {
    let mut idx = indices(
        value,
        CODE39_CHARS,
        "Code 39 takes digits, capital letters, spaces and - . $ / + %.",
    )?;
    if check {
        idx.push(idx.iter().sum::<usize>() % 43);
    }
    let mut b = Bars::default();
    for (n, i) in std::iter::once(43)
        .chain(idx.iter().copied())
        .chain([43])
        .enumerate()
    {
        if n > 0 {
            b.run(false, 1);
        }
        b.wide_narrow(CODE39[i], 9);
    }
    let shown: String = idx
        .iter()
        .map(|&i| CODE39_CHARS.as_bytes()[i] as char)
        .collect();
    let len = b.len() as i32;
    Ok(Linear {
        modules: b.0,
        quiet: (10, 10),
        guards: Vec::new(),
        text: vec![(shown, 0, len)],
        bearers: false,
    })
}

/// Code 93 characters: the 43 of Code 39, four shifts and the start/stop character, each nine
/// modules of three bars and three spaces.
const CODE93: [u32; 48] = [
    0x114, 0x148, 0x144, 0x142, 0x128, 0x124, 0x122, 0x150, 0x112, 0x10A, 0x1A8, 0x1A4, 0x1A2,
    0x194, 0x192, 0x18A, 0x168, 0x164, 0x162, 0x134, 0x11A, 0x158, 0x14C, 0x146, 0x12C, 0x116,
    0x1B4, 0x1B2, 0x1AC, 0x1A6, 0x196, 0x19A, 0x16C, 0x166, 0x136, 0x13A, 0x12E, 0x1D4, 0x1D2,
    0x1CA, 0x16E, 0x176, 0x1AE, 0x126, 0x1DA, 0x1D6, 0x132, 0x15E,
];

fn code93_check(values: &[usize], cycle: usize) -> usize {
    values
        .iter()
        .rev()
        .enumerate()
        .map(|(i, v)| v * (i % cycle + 1))
        .sum::<usize>()
        % 47
}

fn code93_symbol(value: &str) -> Result<Linear, String> {
    let mut idx = indices(
        value,
        CODE39_CHARS,
        "Code 93 takes digits, capital letters, spaces and - . $ / + %.",
    )?;
    let shown: String = value.to_string();
    idx.push(code93_check(&idx, 20));
    idx.push(code93_check(&idx, 15));
    let mut b = Bars::default();
    b.bits(CODE93[47], 9);
    for i in idx {
        b.bits(CODE93[i], 9);
    }
    b.bits(CODE93[47], 9);
    b.run(true, 1);
    let len = b.len() as i32;
    Ok(Linear {
        modules: b.0,
        quiet: (10, 10),
        guards: Vec::new(),
        text: vec![(shown, 0, len)],
        bearers: false,
    })
}

/// Interleaved 2 of 5 digits: five elements, two wide.
const ITF: [u32; 10] = [
    0b00110, 0b10001, 0b01001, 0b11000, 0b00101, 0b10100, 0b01100, 0b00011, 0b10010, 0b01010,
];

fn itf_bars(d: &[u8]) -> Bars {
    let mut b = Bars::default();
    b.bits(0b1010, 4);
    for pair in d.as_chunks::<2>().0 {
        let (bars, spaces) = (ITF[pair[0] as usize], ITF[pair[1] as usize]);
        for i in (0..5).rev() {
            b.run(true, if bars >> i & 1 == 1 { 3 } else { 1 });
            b.run(false, if spaces >> i & 1 == 1 { 3 } else { 1 });
        }
    }
    b.run(true, 3);
    b.run(false, 1);
    b.run(true, 1);
    b
}

fn itf14_symbol(value: &str) -> Result<Linear, String> {
    let d = with_gs1_check(value, "ITF-14", 13)?;
    let b = itf_bars(&d);
    let len = b.len() as i32;
    Ok(Linear {
        modules: b.0,
        quiet: (10, 10),
        guards: Vec::new(),
        text: vec![(text(&d), 0, len)],
        bearers: true,
    })
}

fn itf_symbol(value: &str, check: bool) -> Result<Linear, String> {
    let mut d = digits(value, "Interleaved 2 of 5", "digits only")?;
    if check {
        d.push(gs1_check(&d));
    }
    if d.len() % 2 == 1 {
        return Err(if check {
            "Interleaved 2 of 5 needs an even number of digits, check digit included. Add a leading 0."
        } else {
            "Interleaved 2 of 5 needs an even number of digits. Add a leading 0."
        }
        .into());
    }
    let b = itf_bars(&d);
    let len = b.len() as i32;
    Ok(Linear {
        modules: b.0,
        quiet: (10, 10),
        guards: Vec::new(),
        text: vec![(text(&d), 0, len)],
        bearers: false,
    })
}

const CODABAR_CHARS: &str = "0123456789-$:/.+ABCD";
/// Seven elements per character, bar first; a set bit is wide.
const CODABAR: [u32; 20] = [
    0b0000011, 0b0000110, 0b0001001, 0b1100000, 0b0010010, 0b1000010, 0b0100001, 0b0100100,
    0b0110000, 0b1001000, 0b0001100, 0b0011000, 0b1000101, 0b1010001, 0b1010100, 0b0010101,
    0b0011010, 0b0101001, 0b0001011, 0b0001110,
];

fn codabar_symbol(value: &str) -> Result<Linear, String> {
    let upper = value.trim().to_ascii_uppercase();
    let stops = |c: Option<char>| c.is_some_and(|c| "ABCD".contains(c));
    let full = if stops(upper.chars().next()) && stops(upper.chars().last()) && upper.len() > 1 {
        upper.clone()
    } else {
        format!("A{upper}A")
    };
    let inner = &full[1..full.len() - 1];
    if inner.is_empty() || inner.chars().any(|c| "ABCD".contains(c)) {
        return Err(
            "Codabar takes digits and - $ : / . +, with optional A–D start and stop letters at both ends."
                .into(),
        );
    }
    let idx = indices(
        &full,
        CODABAR_CHARS,
        "Codabar takes digits and - $ : / . +, with optional A–D start and stop letters at both ends.",
    )?;
    let mut b = Bars::default();
    for (n, i) in idx.into_iter().enumerate() {
        if n > 0 {
            b.run(false, 1);
        }
        b.wide_narrow(CODABAR[i], 7);
    }
    let len = b.len() as i32;
    Ok(Linear {
        modules: b.0,
        quiet: (10, 10),
        guards: Vec::new(),
        text: vec![(inner.to_string(), 0, len)],
        bearers: false,
    })
}

fn code128_symbol(value: &str) -> Result<Linear, String> {
    if !value.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err("Code 128 supports printable ASCII in Peelwell. Use QR for other text.".into());
    }
    let code = code128::Code128::encode(value.as_bytes());
    // The encoder includes both 10-module quiet zones in its width and bar coordinates.
    let mut modules = vec![false; code.len()];
    for bar in code.bar_coordinates() {
        for m in &mut modules[bar.x as usize..bar.x as usize + usize::from(bar.width)] {
            *m = true;
        }
    }
    let len = modules.len() as i32;
    Ok(Linear {
        modules,
        quiet: (0, 0),
        guards: Vec::new(),
        text: vec![(value.to_string(), 10, len - 10)],
        bearers: false,
    })
}

/// Encodes a linear symbology. `check` adds the optional check character of Code 39 and
/// Interleaved 2 of 5; the others always carry theirs.
pub(crate) fn encode(kind: CodeKind, value: &str, check: bool) -> Result<Linear, String> {
    match kind {
        CodeKind::Code128 => code128_symbol(value),
        CodeKind::Gs1_128 => {
            use rxing::oned::{Code128Writer, OneDimensionalCodeWriter};
            let data = super::gs1::parse(value)?.encoded;
            if data.len() > 48 {
                return Err(
                    "GS1-128 holds up to 48 data characters. Use GS1 DataMatrix for longer values."
                        .into(),
                );
            }
            // The writer uses U+00F1 for an FNC1 codeword in any code set.
            let escaped = format!("ñ{}", data.replace('\x1d', "ñ"));
            let modules = Code128Writer
                .encode_oned(&escaped)
                .map_err(|e| format!("GS1-128: {e}"))?;
            let end = modules.len() as i32;
            Ok(Linear {
                modules,
                quiet: (10, 10),
                guards: Vec::new(),
                text: vec![(value.to_owned(), 0, end)],
                bearers: false,
            })
        }
        CodeKind::Ean13 => ean13_symbol(value),
        CodeKind::Ean8 => ean8_symbol(value),
        CodeKind::UpcA => upca_symbol(value),
        CodeKind::UpcE => upce_symbol(value),
        CodeKind::Code39 => code39_symbol(value, check),
        CodeKind::Code93 => code93_symbol(value),
        CodeKind::Itf14 => itf14_symbol(value),
        CodeKind::Itf => itf_symbol(value, check),
        CodeKind::Codabar => codabar_symbol(value),
        CodeKind::Qr
        | CodeKind::DataMatrix
        | CodeKind::Pdf417
        | CodeKind::Aztec
        | CodeKind::Gs1DataMatrix => Err("This is a two-dimensional code.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gs1_check_digits_match_published_numbers() {
        // EAN-13 978-0-306-40615-7, UPC-A 036000291452, EAN-8 9638507 4, ITF-14 1 0012345 00001 7.
        assert_eq!(gs1_check(&[9, 7, 8, 0, 3, 0, 6, 4, 0, 6, 1, 5]), 7);
        assert_eq!(gs1_check(&[0, 3, 6, 0, 0, 0, 2, 9, 1, 4, 5]), 2);
        assert_eq!(gs1_check(&[9, 6, 3, 8, 5, 0, 7]), 4);
        assert_eq!(gs1_check(&[1, 0, 0, 1, 2, 3, 4, 5, 0, 0, 0, 0, 1]), 7);
    }

    #[test]
    fn symbols_have_their_specified_widths() {
        let width = |kind, value: &str| encode(kind, value, false).unwrap().modules.len();
        assert_eq!(width(CodeKind::Ean13, "978030640615"), 95);
        assert_eq!(width(CodeKind::UpcA, "03600029145"), 95);
        assert_eq!(width(CodeKind::Ean8, "9638507"), 67);
        assert_eq!(width(CodeKind::UpcE, "0123456"), 51);
        // Start, stop and each character take 15 modules at 3:1, with a one-module gap.
        assert_eq!(width(CodeKind::Code39, "AB"), 4 * 15 + 3);
        // Start, two checks, stop at nine modules each, plus the termination bar.
        assert_eq!(width(CodeKind::Code93, "AB"), 6 * 9 + 1);
        // Start (4), 7 pairs of 18 modules, stop (5).
        assert_eq!(width(CodeKind::Itf14, "1001234500001"), 4 + 7 * 18 + 5);
    }

    #[test]
    fn check_digits_are_added_or_verified() {
        let ean = encode(CodeKind::Ean13, "9780306406157", false).unwrap();
        assert_eq!(ean.text[2].0, "406157");
        let wrong = encode(CodeKind::Ean13, "9780306406158", false)
            .err()
            .unwrap();
        assert!(wrong.contains("should be 7, not 8"), "{wrong}");
        assert_eq!(
            encode(CodeKind::Ean13, "12345", false).err().unwrap(),
            "EAN-13 needs 12 or 13 digits."
        );
        assert!(encode(CodeKind::Ean8, "abc", false).is_err());
        assert!(encode(CodeKind::Itf14, "123", false).is_err());
    }

    #[test]
    fn upc_e_expands_and_compresses() {
        // 0 425261 4 is the UPC-E form of 0 42100 00526 4.
        assert_eq!(
            upce_expand(0, &[4, 2, 5, 2, 6, 1]),
            vec![0, 4, 2, 1, 0, 0, 0, 0, 5, 2, 6]
        );
        assert_eq!(
            upce_compress(&[0, 4, 2, 1, 0, 0, 0, 0, 5, 2, 6]),
            Some([4, 2, 5, 2, 6, 1])
        );
        assert_eq!(upce_compress(&[0, 3, 6, 0, 0, 0, 2, 9, 1, 4, 5]), None);
        let from_a = encode(CodeKind::UpcE, "042100005264", false).unwrap();
        let from_e = encode(CodeKind::UpcE, "04252614", false).unwrap();
        assert_eq!(from_a.modules, from_e.modules);
        assert!(encode(CodeKind::UpcE, "04252615", false).is_err());
        assert!(encode(CodeKind::UpcE, "2425261", false).is_err());
    }

    #[test]
    fn character_sets_are_enforced_with_clear_errors() {
        let e = encode(CodeKind::Code39, "abc", false).err().unwrap();
        assert!(e.starts_with("Code 39 takes"), "{e}");
        assert!(encode(CodeKind::Code93, "a", false).is_err());
        assert!(encode(CodeKind::Codabar, "12A34", false).is_err());
        assert!(encode(CodeKind::Codabar, "A1234B", false).is_ok());
        let odd = encode(CodeKind::Itf, "123", false).err().unwrap();
        assert!(odd.contains("even number"), "{odd}");
        assert!(encode(CodeKind::Itf, "123", true).is_ok());
    }
}
