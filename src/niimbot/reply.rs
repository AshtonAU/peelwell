//! What the printer says back. Every parser takes a whole frame, checks lengths before
//! reading, and returns `None` for anything it can't read rather than guessing.
use super::frame::Frame;

/// A fault code from an error notice (`DB`) or the long print status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrinterFault(pub u8);

impl PrinterFault {
    pub const COVER_OPEN: PrinterFault = PrinterFault(0x01);
    pub const NO_PAPER: PrinterFault = PrinterFault(0x02);

    pub fn words(self) -> String {
        let known = match self.0 {
            0x01 => crate::diag!("printer.protocol.fault.cover"),
            0x02 => crate::diag!("printer.protocol.fault.paper"),
            0x03 => crate::diag!("printer.protocol.fault.battery_low"),
            0x04 => crate::diag!("printer.protocol.fault.battery"),
            0x05 => crate::diag!("printer.protocol.fault.stopped"),
            0x06 => crate::diag!("printer.protocol.fault.data"),
            0x07 => crate::diag!("printer.protocol.fault.head_hot"),
            0x08 | 0x0B => crate::diag!("printer.protocol.fault.feed"),
            0x09 => crate::diag!("printer.protocol.fault.label"),
            0x0A => crate::diag!("printer.protocol.fault.tag_write"),
            0x0C => crate::diag!("printer.protocol.fault.tag_missing"),
            0x0D => crate::diag!("printer.protocol.fault.tag_unwritten"),
            0x0E => crate::diag!("printer.protocol.fault.ribbon_missing"),
            0x0F => crate::diag!("printer.protocol.fault.head_unlocked"),
            0x11 => crate::diag!("printer.protocol.fault.ribbon_empty"),
            0x12 => crate::diag!("printer.protocol.fault.ribbon_mismatch"),
            0x13 => crate::diag!("printer.protocol.fault.roll_wrong"),
            0x14 => crate::diag!("printer.protocol.fault.labels_unknown"),
            0x15 => crate::diag!("printer.protocol.fault.supplies_unknown"),
            0x16 => crate::diag!("printer.protocol.fault.image_timeout"),
            0x17 => crate::diag!("printer.protocol.fault.ribbon_unknown"),
            code => {
                return crate::diag!(
                    "printer.protocol.fault.unknown",
                    code = format!("{code:#04x}")
                );
            }
        };
        known.to_owned()
    }
}

/// The transfer parameters (`B5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Transfer {
    /// Rows the printer can hold; a page this long is sent once per copy.
    pub cached_rows: Option<u16>,
    /// Rows between batch checks.
    pub batch_rows: Option<u16>,
    /// Bytes per write, for stream links.
    pub write_bytes: Option<u16>,
    /// Milliseconds between writes, for stream links. Unverified: the two SDKs read the
    /// interval from different bytes (8 and 9); this follows the classic SDK's byte 8.
    pub write_pause_ms: Option<u8>,
    /// Protocol version, major and minor.
    pub version: Option<(u8, u8)>,
}

impl Transfer {
    pub fn parse(f: &Frame) -> Option<Transfer> {
        if f.op != 0xB5 || f.data.len() < 6 {
            return None;
        }
        let n = f.data.len();
        let nonzero = |v: u16| (v > 0).then_some(v);
        Some(Transfer {
            cached_rows: f.u16_at(2).and_then(nonzero),
            batch_rows: f.u16_at(4).and_then(nonzero),
            write_bytes: if n >= 10 {
                f.u16_at(6).and_then(nonzero)
            } else {
                None
            },
            write_pause_ms: if n >= 10 {
                f.data.get(8).copied()
            } else {
                None
            },
            version: if n >= 13 {
                Some((f.data[11], f.data[12]))
            } else {
                None
            },
        })
    }

    /// Version 3.00 and later describe themselves through the capability table.
    pub fn self_describing(&self) -> bool {
        self.version.is_some_and(|(major, _)| major >= 3)
    }
}

/// The per-job modes a printer lists in its capability table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpeedModes {
    pub high_quality: bool,
    pub high_speed: bool,
}

/// The capability table (`BF`): key, length, value records. For job setup, record 7
/// restricts the catalogue density range and record 9 restricts its allowed media.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Capabilities {
    records: Vec<(u8, Vec<u8>)>,
    damaged: Option<Vec<u8>>,
}

impl Capabilities {
    pub const DPI: u8 = 4;
    pub const RFID: u8 = 5;
    pub const BATTERY_LEVELS: u8 = 6;
    pub const HEAD_DOTS: u8 = 10;
    pub const SPEED_MODES: u8 = 27;
    pub const REGION_UPDATES: u8 = 29;
    pub const COMPRESSED_ROWS: u8 = 30;
    pub const COMPRESSED_IMAGE: u8 = 34;

    pub fn parse(f: &Frame) -> Option<Capabilities> {
        if f.op != 0xBF || f.data.len() > super::frame::MAX_PAYLOAD {
            return None;
        }
        let mut records = Vec::new();
        let mut rest = f.data.as_slice();
        while !rest.is_empty() {
            let [key, len, tail @ ..] = rest else {
                return None;
            };
            let (value, tail) = tail.split_at_checked(usize::from(*len))?;
            records.push((*key, value.to_vec()));
            rest = tail;
        }
        Some(Capabilities {
            records,
            damaged: None,
        })
    }

    pub(super) fn from_reply(frame: &Frame) -> Self {
        Self::parse(frame).unwrap_or_else(|| Self {
            records: Vec::new(),
            damaged: Some(frame.data.clone()),
        })
    }

    pub(super) fn damaged_bytes(&self) -> Option<&[u8]> {
        self.damaged.as_deref()
    }

    /// A record read as a big-endian number. Absent, empty or over four bytes is `None`.
    pub fn number(&self, key: u8) -> Option<u32> {
        let (_, value) = self.records.iter().find(|(k, _)| *k == key)?;
        Self::record_number(value)
    }

    pub(super) fn record_number(value: &[u8]) -> Option<u32> {
        (!value.is_empty() && value.len() <= 4)
            .then(|| value.iter().fold(0u32, |acc, &b| acc << 8 | u32::from(b)))
    }

    /// Raw records are retained for read-only diagnostics, including unknown keys.
    pub fn records(&self) -> impl Iterator<Item = (u8, &[u8])> {
        self.records
            .iter()
            .map(|(key, bytes)| (*key, bytes.as_slice()))
    }

    /// Job setters must fit the ranges the printer advertised as well as the catalogue.
    pub(super) fn check_job_settings(&self, density: u8, media: u8) -> Result<(), super::Error> {
        for (key, value) in self.records() {
            match (key, value) {
                (7, [high, low]) if !(*low..=*high).contains(&density) => {
                    return Err(super::Error::Job(crate::diag!(
                        "printer.protocol.job_density",
                        low = low,
                        high = high,
                        density = density
                    )));
                }
                (9, [a, b, c, d]) => {
                    let types = u32::from_be_bytes([*a, *b, *c, *d]);
                    let bit = media
                        .checked_sub(1)
                        .and_then(|n| 1u32.checked_shl(u32::from(n)));
                    if bit.is_none_or(|bit| types & bit == 0) {
                        return Err(super::Error::Job(crate::diag!(
                            "printer.protocol.job_media",
                            media = media
                        )));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The raw strip budget for whole-image pages, or plain row transfer.
    pub fn image_budget(&self, version: (u8, u8)) -> Result<Option<u32>, String> {
        if self.damaged.is_some() {
            return Err(crate::diag!("printer.protocol.damaged").into());
        }
        let mut seen = [false; 256];
        for (key, value) in self.records() {
            if std::mem::replace(&mut seen[usize::from(key)], true) {
                return Err(crate::diag!("printer.protocol.duplicate", key = key));
            }
            let expected = match key {
                4 | 7 | 10 | 11 | 30 => Some(2),
                29 | 34 => Some(1),
                9 | 35 => Some(4),
                _ => None,
            };
            if value.is_empty() || expected.is_some_and(|len| value.len() != len) {
                return Err(crate::diag!("printer.protocol.length", key = key));
            }
        }
        if self
            .records()
            .any(|(key, value)| key == 7 && matches!(value,[high,low] if *low == 0 || low > high))
        {
            return Err(crate::diag!("printer.protocol.density_range").into());
        }
        if self.number(Self::REGION_UPDATES).is_some_and(|v| v != 0) {
            return Err(crate::diag!("printer.protocol.regions").into());
        }
        let image = self.number(Self::COMPRESSED_IMAGE).unwrap_or(0);
        if image > 1 {
            return Err(crate::diag!("printer.protocol.image_flags", image = image));
        }
        if self.number(Self::COMPRESSED_ROWS).is_some_and(|v| v > 0) && image == 0 {
            return Err(crate::diag!("printer.protocol.compressed_rows").into());
        }
        let limit = self.number(35);
        if image == 0 && limit.is_some_and(|n| n > 0) {
            return Err(crate::diag!("printer.protocol.conflicting_budget").into());
        }
        if image == 1 || version >= (3, 2) {
            for key in [Self::DPI, Self::HEAD_DOTS] {
                if self.number(key).is_none_or(|v| v == 0) {
                    return Err(crate::diag!(
                        "printer.protocol.positive_geometry",
                        key = key
                    ));
                }
            }
        }
        if image == 0 {
            return Ok(None);
        }
        let limit =
            limit.ok_or_else(|| crate::diag!("printer.protocol.missing_budget").to_owned())?;
        if limit <= super::image_block::STRIP_OVERHEAD {
            return Err(crate::diag!("printer.protocol.small_budget").into());
        }
        Ok(Some(limit))
    }

    /// The speed and quality modes in record 27. The record must appear once with a one-byte
    /// value; anything else lists no modes, so a damaged or contradictory table can never
    /// allow speed.
    ///
    /// Unverified: the vendor's code reads bit 0 as high quality and bit 1 as high speed, but
    /// no printer has confirmed what the bits mean. Until one does, speed is allowed only when
    /// the value is exactly 3, both modes listed.
    pub fn speed_modes(&self) -> SpeedModes {
        let mut records = self.records.iter().filter(|(k, _)| *k == Self::SPEED_MODES);
        match (records.next(), records.next()) {
            (Some((_, value)), None) if value.len() == 1 => SpeedModes {
                high_quality: value[0] & 1 != 0,
                high_speed: value[0] == 3,
            },
            _ => SpeedModes::default(),
        }
    }

    /// The highest battery level the printer reports; the first byte of record 6.
    pub fn battery_levels(&self) -> Option<u8> {
        let (_, value) = self
            .records
            .iter()
            .find(|(k, _)| *k == Self::BATTERY_LEVELS)?;
        value.first().copied().filter(|&v| v > 0)
    }
}

/// Repeated static facts must agree. Volatile readings are settled separately
/// by the job, and reserved bytes in identity replies have no bearing on a match.
pub(super) fn contradict(first: &Frame, next: &Frame) -> bool {
    if first == next {
        return false;
    }
    match first.op {
        0x02 | 0xd0 | 0xf4 => first.data != next.data,
        0x04 | 0x31 | 0x33 | 0xe4 | 0xc2 => first.first() != next.first(),
        0x1b => Roll::parse(first) != Roll::parse(next),
        0x48 => model_id(first) != model_id(next),
        0x49 | 0x4c => version(first) != version(next),
        0xb4 => write_size(first) != write_size(next),
        0xb5 => Transfer::parse(first) != Transfer::parse(next),
        0xbf => {
            let records = |frame| {
                Capabilities::parse(frame).map(|mut caps| {
                    caps.records.sort_unstable();
                    caps.records
                })
            };
            records(first) != records(next)
        }
        0xde => info_block_head(first) != info_block_head(next),
        _ => false,
    }
}

/// The model ID (key 8). A one-byte answer is the high byte.
pub fn model_id(f: &Frame) -> Option<u16> {
    match f.data.as_slice() {
        [hi, lo] => Some(u16::from_be_bytes([*hi, *lo])),
        [hi] => Some(u16::from(*hi) << 8),
        _ => None,
    }
}

/// A two-byte version (keys 9 and 12): major, a dot, then minor as two digits.
pub fn version(f: &Frame) -> Option<String> {
    match f.data.as_slice() {
        [major, minor] => Some(format!("{major}.{minor:02}")),
        _ => None,
    }
}

/// Battery bars (key 10) as a percentage of the printer's full level.
pub fn battery_percent(f: &Frame, levels: Option<u8>) -> Option<u8> {
    let bars = *f.data.first()?;
    let full = levels.unwrap_or(4);
    if bars > full {
        return None;
    }
    u8::try_from((u16::from(bars) * 100).checked_div(u16::from(full))?).ok()
}

/// The preferred write size (`B4`).
pub fn write_size(f: &Frame) -> Option<u16> {
    f.u16_at(0).filter(|&n| n > 0)
}

/// The printhead width from the information block (`DE`), for printers without a
/// capability table. Unverified: byte 6 (dots per millimetre or a resolution code) is unused.
pub fn info_block_head(f: &Frame) -> Option<u16> {
    (f.data.len() >= 10)
        .then(|| f.u16_at(4))
        .flatten()
        .filter(|&n| n > 0)
}

/// What a heartbeat says about the printer right now. `None` means not reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LiveState {
    pub cover_open: Option<bool>,
    pub paper_out: Option<bool>,
    pub battery_bars: Option<u8>,
}

/// Models whose classic heartbeat reports the cover as-is; the rest report it inverted.
const COVER_AS_IS: &[u16] = &[
    512, 514, 513, 2304, 1792, 3584, 5120, 2560, 3840, 4352, 272, 273, 274,
];

impl LiveState {
    /// The current heartbeat (`D9`): byte 4 is 0 when the cover is closed. Byte 5 is read as
    /// the SDK's paper state, 1 for out (its raw values aren't documented separately).
    pub fn current(f: &Frame) -> Option<LiveState> {
        let [_, _, battery, _, cover, paper, ..] = f.data.as_slice() else {
            return None;
        };
        (f.op == 0xd9).then_some(LiveState {
            battery_bars: Some(*battery),
            cover_open: Some(*cover != 0),
            paper_out: Some(*paper == 1),
        })
    }

    /// Models without a documented classic layout cannot provide an interpreted status.
    /// For known layouts, a truncated heartbeat is a malformed reply.
    pub(super) fn heartbeat(f: &Frame, model_id: u16) -> Result<Option<Self>, super::Error> {
        let malformed = || super::Error::Garbled(crate::diag!("printer.protocol.step.status"));
        if f.op != 0xdd {
            return Self::current(f).map(Some).ok_or_else(malformed);
        }
        let (len, cover, battery, paper): (usize, Option<usize>, Option<usize>, Option<usize>) =
            match model_id {
                256 | 258 | 260 => (10, Some(8), None, None),
                id if COVER_AS_IS.contains(&id) => (10, Some(8), Some(9), None),
                768..=772 | 774..=776 | 2816 | 4096 => (13, Some(9), Some(10), Some(11)),
                2049..=2052 => (19, Some(15), Some(16), Some(17)),
                1025 => (20, None, None, Some(18)),
                _ => return Ok(None),
            };
        if f.data.len() < len {
            return Err(malformed());
        }
        let field = |offset: Option<usize>| offset.and_then(|i| f.data.get(i).copied());
        let closed = u8::from(COVER_AS_IS.contains(&model_id));
        Ok(Some(LiveState {
            cover_open: field(cover).map(|raw| raw != closed),
            paper_out: field(paper).map(|raw| raw == 1),
            battery_bars: field(battery),
        }))
    }
}

/// The loaded roll, from its RFID tag (`1B`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roll {
    pub tag: [u8; 8],
    /// The roll's product code, printable ASCII only.
    pub stock_code: String,
    pub total: u16,
    pub used: u16,
    pub label_type: u8,
}

impl Roll {
    /// `Ok(None)` when the printer has no tag to read (a single zero byte).
    pub fn parse(f: &Frame) -> Result<Option<Roll>, ()> {
        let d = &f.data;
        if d.as_slice() == [0] {
            return Ok(None);
        }
        let tag: [u8; 8] = d.get(..8).ok_or(())?.try_into().map_err(|_| ())?;
        let code_len = usize::from(*d.get(8).ok_or(())?);
        let code = d.get(9..9 + code_len).ok_or(())?;
        let batch_len = usize::from(*d.get(9 + code_len).ok_or(())?);
        let at = 10 + code_len + batch_len;
        let total = f.u16_at(at).ok_or(())?;
        let used = f.u16_at(at + 2).ok_or(())?;
        let label_type = *d.get(at + 4).ok_or(())?;
        Ok(Some(Roll {
            tag,
            stock_code: code
                .iter()
                .filter(|b| b.is_ascii_graphic() || **b == b' ')
                .map(|&b| char::from(b))
                .collect::<String>()
                .trim()
                .to_owned(),
            total,
            used,
            label_type,
        }))
    }
}

/// The print status (`B3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// Labels printed so far in this job, every copy counted.
    pub printed: u16,
    /// Free buffer, in rows (long form only).
    pub free_rows: Option<u16>,
    /// A fault the long form reports (byte 6).
    pub fault: Option<PrinterFault>,
    /// The bytes compared between polls to tell whether anything is still happening.
    /// Unverified: neither SDK interprets bytes 2-3 and 7; they only show change here.
    pub fingerprint: Vec<u8>,
}

impl Progress {
    pub fn parse(f: &Frame) -> Option<Progress> {
        let d = &f.data;
        if f.op != 0xB3 || !matches!(d.len(), 4 | 8..) {
            return None;
        }
        let long = d.len() >= 8;
        Some(Progress {
            printed: f.u16_at(0)?,
            free_rows: if long { f.u16_at(4) } else { None },
            fault: if long && d[6] != 0 {
                Some(PrinterFault(d[6]))
            } else {
                None
            },
            fingerprint: d[..d.len().min(8)].to_vec(),
        })
    }
}

/// The status of one whole-image strip, including the cache available for its successor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageAck {
    pub index: u16,
    pub answer: BatchAnswer,
    pub free_rows: u16,
    pub printed: u16,
    pub fault: Option<PrinterFault>,
}

impl ImageAck {
    pub fn parse(frame: &Frame) -> Result<Self, super::Error> {
        let invalid = super::Error::Garbled(crate::diag!("printer.protocol.strip_ack"));
        let [ih, il, result, ph, pl, _, _, ch, cl, error, _, ..] = frame.data.as_slice() else {
            return Err(invalid);
        };
        if frame.op != 0x88 {
            return Err(invalid);
        }
        Ok(Self {
            index: u16::from_be_bytes([*ih, *il]),
            answer: match result {
                1 => BatchAnswer::Received,
                2 => BatchAnswer::SendAgain,
                _ => BatchAnswer::NotYet,
            },
            free_rows: u16::from_be_bytes([*ch, *cl]),
            printed: u16::from_be_bytes([*ph, *pl]),
            fault: (*error != 0).then_some(PrinterFault(*error)),
        })
    }
}

/// A batch acknowledgement (`D3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchAnswer {
    Received,
    SendAgain,
    NotYet,
}

pub fn batch_answer(f: &Frame) -> Option<(u16, BatchAnswer)> {
    let row = f.u16_at(0)?;
    let answer = match f.data.get(2)? {
        1 => BatchAnswer::Received,
        2 => BatchAnswer::SendAgain,
        _ => BatchAnswer::NotYet,
    };
    Some((row, answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(op: u8, data: &[u8]) -> Frame {
        Frame::new(op, data.to_vec())
    }

    #[test]
    fn transfer_parameters_read_by_length() {
        let short = Transfer::parse(&f(0xB5, &[0, 0, 0x03, 0xE8, 0, 0xC8])).unwrap();
        assert_eq!(short.cached_rows, Some(1000));
        assert_eq!(short.batch_rows, Some(200));
        assert_eq!((short.write_bytes, short.version), (None, None));
        let long =
            Transfer::parse(&f(0xB5, &[0, 0, 0x10, 0, 0, 0x64, 0, 0xC8, 2, 0, 0, 3, 1])).unwrap();
        assert_eq!(long.write_bytes, Some(200));
        assert_eq!(long.write_pause_ms, Some(2));
        assert_eq!(long.version, Some((3, 1)));
        assert!(long.self_describing());
        assert!(Transfer::parse(&f(0xB5, &[0, 0, 1])).is_none());
    }

    #[test]
    fn capability_records_parse_and_stop_at_damage() {
        let caps = Capabilities::parse(&f(
            0xBF,
            &[
                4, 2, 0x01, 0x2C, 10, 2, 0x03, 0x60, 13, 1, 2, 27, 1, 0, 6, 2, 4, 0,
            ],
        ))
        .unwrap();
        assert_eq!(caps.number(Capabilities::DPI), Some(300));
        assert_eq!(caps.number(Capabilities::HEAD_DOTS), Some(864));
        assert_eq!(caps.number(13), Some(2));
        assert_eq!(caps.speed_modes(), SpeedModes::default());
        assert_eq!(caps.image_budget((3, 1)), Ok(None));
        assert_eq!(caps.battery_levels(), Some(4));
        let region = Capabilities::parse(&f(0xBF, &[29, 1, 1])).unwrap();
        assert_eq!(
            region.image_budget((3, 2)).unwrap_err(),
            "Key 29 requests region updates."
        );
        // A record running past the end makes the whole table unreadable.
        assert!(Capabilities::parse(&f(0xBF, &[10, 4, 3])).is_none());
    }

    #[test]
    fn only_one_clear_speed_record_lists_the_modes() {
        let modes = |records: &[u8]| {
            Capabilities::parse(&f(0xBF, records))
                .unwrap()
                .speed_modes()
        };
        let both = SpeedModes {
            high_quality: true,
            high_speed: true,
        };
        assert_eq!(modes(&[7, 2, 1, 5, 27, 1, 3]), both);
        assert!(!modes(&[27, 1, 1]).high_speed && modes(&[27, 1, 1]).high_quality);
        // Unverified bit meanings: only both modes listed together allow speed.
        for unclear in [
            &[27, 1, 2][..],
            &[27, 1, 7],
            &[27, 1, 0],
            &[27, 2, 0, 3],
            &[27, 0],
            &[27, 1, 3, 27, 1, 3],
            &[27, 1, 3, 27, 1, 0],
            &[8, 1, 3],
        ] {
            assert!(!modes(unclear).high_speed, "{unclear:?}");
        }
    }

    #[test]
    fn information_keys_parse() {
        assert_eq!(model_id(&f(0x48, &[0x19, 0x00])), Some(6400));
        assert_eq!(model_id(&f(0x48, &[0x02])), Some(512));
        assert_eq!(model_id(&f(0x48, &[])), None);
        assert_eq!(version(&f(0x49, &[1, 5])).as_deref(), Some("1.05"));
        assert_eq!(version(&f(0x49, &[1])), None);
        assert_eq!(battery_percent(&f(0x4A, &[0]), Some(0)), None);
        assert_eq!(battery_percent(&f(0x4A, &[3]), None), Some(75));
        assert_eq!(battery_percent(&f(0x4A, &[2]), Some(5)), Some(40));
        assert_eq!(battery_percent(&f(0x4A, &[9]), None), None);
        assert_eq!(write_size(&f(0xB4, &[0, 180])), Some(180));
        assert_eq!(
            info_block_head(&f(0xDE, &[1, 0, 1, 5, 1, 0x80, 8, 2, 1, 0])),
            Some(384)
        );
    }

    #[test]
    fn a_roll_tag_parses_and_a_missing_tag_is_none() {
        let mut d = vec![1, 2, 3, 4, 5, 6, 7, 8, 5];
        d.extend(b"50x30");
        d.push(2);
        d.extend(b"B7");
        d.extend([0, 200, 0, 14, 1]);
        let roll = Roll::parse(&f(0x1B, &d)).unwrap().unwrap();
        assert_eq!(roll.tag, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(roll.stock_code, "50x30");
        assert_eq!((roll.total, roll.used, roll.label_type), (200, 14, 1));
        assert_eq!(Roll::parse(&f(0x1B, &[0])), Ok(None));
        assert!(Roll::parse(&f(0x1B, &d[..d.len() - 1])).is_err());
        assert!(Roll::parse(&f(0x1B, &[1, 2, 3, 4, 5, 6, 7, 8, 200])).is_err());
    }

    #[test]
    fn status_reads_both_forms() {
        let short = Progress::parse(&f(0xB3, &[0, 2, 0, 0])).unwrap();
        assert_eq!(
            (short.printed, short.free_rows, short.fault),
            (2, None, None)
        );
        let long = Progress::parse(&f(0xB3, &[0, 1, 0, 0, 0x01, 0x90, 0x02, 7])).unwrap();
        assert_eq!(long.free_rows, Some(400));
        assert_eq!(long.fault, Some(PrinterFault::NO_PAPER));
        assert!(Progress::parse(&f(0xB3, &[0, 1])).is_none());
    }

    #[test]
    fn heartbeats_follow_each_layout() {
        // The current form: byte 4 is 0 for a closed cover.
        let s = LiveState::current(&f(0xD9, &[0, 0, 4, 30, 1, 0])).unwrap();
        assert_eq!(
            (s.cover_open, s.paper_out, s.battery_bars),
            (Some(true), Some(false), Some(4))
        );
        // B21 family: 13 bytes, cover inverted (raw 0 is closed), paper at 11.
        let mut d = vec![0; 13];
        d[11] = 1;
        let s = LiveState::heartbeat(&f(0xDD, &d), 768).unwrap().unwrap();
        assert_eq!((s.cover_open, s.paper_out), (Some(false), Some(true)));
        // D11: reported as-is, so raw 1 is closed and raw 0 open.
        let mut d = vec![0; 10];
        d[8] = 1;
        assert_eq!(
            LiveState::heartbeat(&f(0xDD, &d), 512)
                .unwrap()
                .unwrap()
                .cover_open,
            Some(false)
        );
        d[8] = 0;
        assert_eq!(
            LiveState::heartbeat(&f(0xDD, &d), 512)
                .unwrap()
                .unwrap()
                .cover_open,
            Some(true)
        );
        // Known layouts reject a short status; unlisted layouts cannot be interpreted.
        assert!(LiveState::heartbeat(&f(0xDD, &[0; 9]), 512).is_err());
        assert_eq!(LiveState::heartbeat(&f(0xDD, &[0; 20]), 6400), Ok(None));
    }

    #[test]
    fn fault_words_cover_the_documented_codes() {
        assert_eq!(PrinterFault::COVER_OPEN.words(), "the cover is open");
        assert_eq!(
            PrinterFault(0x16).words(),
            "it timed out receiving the image"
        );
        assert_eq!(PrinterFault(0x1C).words(), "error 0x1c");
        assert_eq!(
            batch_answer(&f(0xD3, &[0, 199, 2])),
            Some((199, BatchAnswer::SendAgain))
        );
        assert_eq!(
            batch_answer(&f(0xD3, &[0, 199, 9])),
            Some((199, BatchAnswer::NotYet))
        );
    }
}

#[test]
fn arbitrary_information_fields_are_bounded() {
    for level in 0..=u8::MAX {
        for bars in 0..=u8::MAX {
            let frame = Frame {
                op: 0x4a,
                data: vec![bars],
            };
            let percent = battery_percent(&frame, Some(level));
            assert_eq!(percent.is_some(), level != 0 && bars <= level);
            assert!(percent.is_none_or(|n| n <= 100));
            assert!(frame.u16_at(usize::MAX).is_none());
        }
    }
}

#[cfg(test)]
mod captured_m3 {
    use super::*;
    use crate::niimbot::{frame::Reassembler, m3_capture::*};

    #[test]
    fn captured_replies_select_full_image_strips() {
        let frames = Reassembler::default().push(&[CONNECT, TRANSFER, CAPS].concat());
        let [connect, transfer, table] = frames.as_slice() else {
            panic!("Expected three valid frames")
        };
        assert_eq!((connect.op, connect.first()), (0xc2, Some(3)));
        let transfer = Transfer::parse(transfer).unwrap();
        assert_eq!(
            (transfer.version, transfer.cached_rows, transfer.batch_rows),
            (Some((3, 2)), Some(20000), Some(100))
        );
        let caps = Capabilities::parse(table).unwrap();
        assert_eq!(
            (caps.number(4), caps.number(10), caps.number(7)),
            (Some(300), Some(850), Some(0x501))
        );
        assert_eq!(caps.image_budget((3, 2)), Ok(Some(4096)));
    }

    #[test]
    fn ambiguous_or_incomplete_capabilities_do_not_enable_a_routine() {
        let geometry = [4, 2, 1, 44, 10, 2, 3, 82];
        type BudgetCase = (&'static [u8], Result<Option<u32>, &'static str>);
        let cases: &[BudgetCase] = &[
            (&[34, 1, 0], Ok(None)),
            (&[], Ok(None)),
            (
                &[34, 1, 1],
                Err("Image compression requires a budget in key 35."),
            ),
            (
                &[30, 2, 0, 1],
                Err("Key 30 requests compressed rows. Peelwell has no matching print routine."),
            ),
            (&[29, 1, 1], Err("Key 29 requests region updates.")),
            (
                &[35, 4, 0, 0, 16, 0],
                Err("Key 35 lists an image budget without image support in key 34."),
            ),
            (
                &[34, 1, 1, 34, 1, 0],
                Err("Capability key 34 occurs twice."),
            ),
        ];
        for (extra, expected) in cases {
            let f = Frame::new(0xbf, [geometry.as_slice(), extra].concat());
            assert_eq!(
                Capabilities::parse(&f)
                    .unwrap()
                    .image_budget((3, 2))
                    .as_ref()
                    .map_err(String::as_str),
                expected.as_ref().map_err(|v| *v)
            );
        }
        for (records, why) in [
            (&geometry[..4], "Key 10 must report a positive value."),
            (&geometry[4..], "Key 4 must report a positive value."),
        ] {
            assert_eq!(
                Capabilities::parse(&Frame::new(0xbf, records.to_vec()))
                    .unwrap()
                    .image_budget((3, 2))
                    .unwrap_err(),
                why
            );
        }
        for broken in [vec![34], vec![34, 2, 1]] {
            assert!(Capabilities::parse(&Frame::new(0xbf, broken)).is_none());
        }
    }
}

/// A short description of a capability-table key, for read-only reports. Keys Peelwell has no
/// reading for are described by what their values appear to control.
pub(super) fn capability_name(key: u8) -> &'static str {
    match key {
        1 => "language",
        2 => "model",
        3 => "tag reader variant",
        4 => "resolution",
        5 => "tag reader",
        6 => "battery",
        7 => "density range",
        8 => "speed",
        9 => "media types",
        10 => "printhead width",
        11 => "maximum height",
        12 => "cut length",
        13 => "head position",
        14 => "voice prompts",
        15 => "print styles",
        16 => "protocol",
        17 => "auto power-off",
        18 => "strip split",
        19 => "strip height",
        20 => "printer control",
        21 => "pause time query",
        22 => "test page time limit",
        23 => "clock",
        24 => "key settings",
        26 => "colour",
        27 => "speed or quality",
        28 => "tube calibration",
        29 => "region updates",
        30 => "compressed rows",
        31 => "tube media",
        32 => "16-level grey",
        33 => "stored templates",
        34 => "image compression",
        35 => "image budget",
        36 => "time limit",
        _ => "unknown",
    }
}
