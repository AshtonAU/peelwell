//! Every request Peelwell can send to a printer.
//!
//! [`Request::encode_into`] adds the connection prefix when needed. Compressed
//! strips use the separate four-byte-length encoder. The vendor protocol
//! also has commands that change stored settings, write tags or flash, feed paper, calibrate
//! or update firmware; none of them can be expressed here. [`SENDABLE`] lists every opcode
//! this module can produce, and the tests prove each request stays inside it.
use super::frame::Frame;
use super::rows::RowFrame;
use std::num::NonZeroU16;

/// Opcodes the driver can emit, and nothing else.
pub const SENDABLE: &[u8] = &[
    0x01, // print start
    0x03, // page start
    0x13, // page size
    0x15, // copies of this page
    0x1A, // read the roll's tag
    0x21, // density, per job
    0x23, // label type, per job
    0x40, // printer information by key
    0x83, 0x84, 0x85, // row data
    0x86, // batch check
    0x89, // query compressed strip
    0xA7, // whole-image raster strip
    0xA3, // print status
    0xA4, // preferred write size
    0xA5, // transfer parameters
    0xAF, // capability table
    0xC1, // connect
    0xDA, // cancel
    0xDC, // heartbeat and information block
    0xE3, // page end
    0xF3, // print end
];

/// Information keys the driver reads (opcode 0x40). Every one is a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoKey {
    Battery = 10,
    Firmware = 9,
    Hardware = 12,
    ModelId = 8,
}

/// Which heartbeat to send (opcode 0xDC), by protocol generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heartbeat {
    /// `DC 01`, answered with `DD`.
    Classic,
    /// `DC 04`, answered with `D9`.
    Current,
    /// `DC 03`, answered with the information block `DE`.
    InfoBlock,
}

/// A print density checked against the model's range. Zero, and anything outside the range,
/// can't be built, so a weakened density can never reach a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Density(u8);

impl Density {
    pub fn for_model(level: u8, model: &str) -> Option<Density> {
        let (min, max, _) = super::catalog::by_name(model)?.density;
        (min..=max).contains(&level).then_some(Density(level))
    }

    pub fn level(self) -> u8 {
        self.0
    }
}

/// The per-job speed or quality choice carried by the 8-byte print start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// Byte 0, the vendor's "high quality". Always sent unless speed was asked for.
    Best = 0,
    /// Byte 1, "high speed", only for a job approved in Speed on a printer whose capability
    /// table (record 27) sets the high-speed bit. The printer's stored speed (0x22) is never
    /// touched.
    Fast = 1,
}

/// The forms of print start this driver uses. The vendor's 9-byte form, whose last byte can
/// store a job as a template on the printer, isn't among them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintStart {
    /// `[1]`.
    Plain,
    /// `[total(2)]`.
    Total(u16),
    /// `[total(2), 0, 0, 0, 0 (no compression), 0, quality]`.
    Extended(u16, Quality),
    WholeImage(NonZeroU16, Quality),
}

/// Page size for row transfers or whole-image mode zero. The latter fixes all cut fields
/// to zero. Region and template-name tails cannot be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageSize {
    /// `[rows(2), cols(2)]`.
    RowsCols { rows: u16, cols: u16 },
    /// `[rows(2), cols(2), copies(2)]`.
    WithCopies { rows: u16, cols: u16, copies: u16 },
    WholeImage {
        rows: NonZeroU16,
        cols: NonZeroU16,
        copies: NonZeroU16,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Connect,
    Info(InfoKey),
    TransferParameters,
    Capabilities,
    PreferredWriteSize,
    Heartbeat(Heartbeat),
    ReadRoll,
    LabelType(u8),
    Density(Density),
    PrintStart(PrintStart),
    PageStart,
    PageSize(PageSize),
    PageCopies(u16),
    Rows(RowFrame),
    BatchCheck { last_row: u16 },
    ImageCheck(u16),
    PageEnd,
    Status,
    PrintEnd,
    Cancel,
}

fn be(n: u16) -> [u8; 2] {
    n.to_be_bytes()
}

impl Request {
    /// What the reply is called in error messages.
    pub fn step(&self) -> &'static str {
        match self {
            Request::Connect => crate::diag!("printer.protocol.step.connection"),
            Request::Info(InfoKey::ModelId) => crate::diag!("printer.protocol.step.model"),
            Request::Info(InfoKey::Firmware) => crate::diag!("printer.protocol.step.firmware"),
            Request::Info(InfoKey::Hardware) => crate::diag!("printer.protocol.step.hardware"),
            Request::Info(InfoKey::Battery) => crate::diag!("printer.protocol.step.battery"),
            Request::TransferParameters => crate::diag!("printer.protocol.step.transfer"),
            Request::Capabilities => crate::diag!("printer.protocol.step.capabilities"),
            Request::PreferredWriteSize => crate::diag!("printer.protocol.step.write_size"),
            Request::Heartbeat(_) => crate::diag!("printer.protocol.step.status"),
            Request::ReadRoll => crate::diag!("printer.protocol.step.roll"),
            Request::LabelType(_) => crate::diag!("printer.protocol.step.label_type"),
            Request::Density(_) => crate::diag!("printer.protocol.step.density"),
            Request::PrintStart(_) => crate::diag!("printer.protocol.print_start"),
            Request::PageStart => crate::diag!("printer.protocol.step.page_start"),
            Request::PageSize(_) => crate::diag!("printer.protocol.step.page_size"),
            Request::PageCopies(_) => crate::diag!("printer.protocol.step.copies"),
            Request::Rows(_) => crate::diag!("printer.protocol.step.image_rows"),
            Request::BatchCheck { .. } => crate::diag!("printer.protocol.step.batch_check"),
            Request::ImageCheck(_) => crate::diag!("printer.protocol.strip_ack"),
            Request::PageEnd => crate::diag!("printer.protocol.step.page_end"),
            Request::Status => crate::diag!("printer.protocol.step.print_status"),
            Request::PrintEnd => crate::diag!("printer.protocol.step.print_end"),
            Request::Cancel => crate::diag!("printer.protocol.step.cancel"),
        }
    }

    /// Checks the opcode before encoding; the prefixed connect is a single write.
    pub(super) fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), super::Error> {
        let frame = self.frame();
        if !SENDABLE.contains(&frame.op) {
            return Err(super::Error::Job(crate::diag!(
                "printer.protocol.disabled_command",
                opcode = format!("{:#04x}", frame.op)
            )));
        }
        if *self == Request::Connect {
            out.push(0x03);
        }
        frame.encode_into(out)
    }

    pub fn frame(&self) -> Frame {
        let (op, data): (u8, Vec<u8>) = match self {
            Request::Connect => (0xc1, vec![1]),
            Request::Info(key) => (0x40, vec![*key as u8]),
            Request::TransferParameters => (0xA5, vec![1]),
            Request::Capabilities => (0xAF, vec![1]),
            Request::PreferredWriteSize => (0xA4, vec![1]),
            Request::Heartbeat(Heartbeat::Classic) => (0xDC, vec![1]),
            Request::Heartbeat(Heartbeat::InfoBlock) => (0xDC, vec![3]),
            Request::Heartbeat(Heartbeat::Current) => (0xDC, vec![4]),
            Request::ReadRoll => (0x1A, vec![1]),
            Request::LabelType(t) => (0x23, vec![*t]),
            Request::Density(d) => (0x21, vec![d.level()]),
            Request::PrintStart(PrintStart::Plain) => (0x01, vec![1]),
            Request::PrintStart(PrintStart::Total(total)) => (0x01, be(*total).to_vec()),
            Request::PrintStart(PrintStart::Extended(total, quality)) => {
                let [hi, lo] = be(*total);
                (0x01, vec![hi, lo, 0, 0, 0, 0, 0, *quality as u8])
            }
            Request::PrintStart(PrintStart::WholeImage(total, quality)) => {
                let [hi, lo] = total.get().to_be_bytes();
                (0x01, vec![hi, lo, 0, 0, 0, 1, 0, *quality as u8])
            }
            Request::PageStart => (0x03, vec![1]),
            Request::PageSize(PageSize::RowsCols { rows, cols }) => {
                (0x13, [be(*rows), be(*cols)].concat())
            }
            Request::PageSize(PageSize::WithCopies { rows, cols, copies }) => {
                (0x13, [be(*rows), be(*cols), be(*copies)].concat())
            }
            Request::PageSize(PageSize::WholeImage { rows, cols, copies }) => {
                let mut data = [rows.get(), cols.get(), copies.get()]
                    .into_iter()
                    .flat_map(u16::to_be_bytes)
                    .collect::<Vec<_>>();
                data.extend([0; 5]); // Fixed mode 0 with no cut or storage parameters.
                (0x13, data)
            }
            Request::ImageCheck(index) => (0x89, index.to_be_bytes().to_vec()),
            Request::PageCopies(copies) => (0x15, be(*copies).to_vec()),
            Request::Rows(row) => return row.frame(),
            Request::BatchCheck { last_row } => {
                let [hi, lo] = be(*last_row);
                (0x86, vec![hi, lo, 1])
            }
            Request::PageEnd => (0xE3, vec![1]),
            Request::Status => (0xA3, vec![1]),
            Request::PrintEnd => (0xF3, vec![1]),
            Request::Cancel => (0xDA, vec![1]),
        };
        Frame::new(op, data)
    }
}

/// An A7 uses a four-byte length and carries one independent LZO1X stream.
pub(super) struct ImageStrip(Vec<u8>);

impl ImageStrip {
    pub(super) fn new(index: u16, raw: &[u8]) -> Result<Self, super::Error> {
        if raw.is_empty() {
            return Err(super::Error::Job(
                crate::diag!("printer.protocol.strip_empty").into(),
            ));
        }
        let compressed = super::image_block::compress(raw)?;
        let length = u32::try_from(compressed.len())
            .ok()
            .and_then(|n| n.checked_add(2))
            .ok_or_else(|| {
                super::Error::Job(crate::diag!("printer.protocol.strip_frame_limit").into())
            })?;
        let op = 0xa7;
        if !SENDABLE.contains(&op) {
            return Err(super::Error::Job(
                crate::diag!("printer.protocol.image_disabled").into(),
            ));
        }
        let mut bytes = vec![0x55, 0x55, op];
        bytes.extend(length.to_be_bytes());
        bytes.extend(index.to_be_bytes());
        bytes.extend(compressed);
        let xor = bytes.iter().skip(2).fold(0, |a, b| a ^ b);
        // The two zero bytes are transport padding outside the frame and its checksum.
        bytes.extend([xor, 0xaa, 0xaa, 0, 0]);
        Ok(Self(bytes))
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::niimbot::rows::{RowFrame, RowKind};

    fn every_request() -> Vec<Request> {
        let d = Density::for_model(3, "M3").unwrap();
        let mut all = vec![
            Request::Connect,
            Request::TransferParameters,
            Request::Capabilities,
            Request::PreferredWriteSize,
            Request::ReadRoll,
            Request::LabelType(1),
            Request::Density(d),
            Request::PrintStart(PrintStart::Plain),
            Request::PrintStart(PrintStart::Total(2)),
            Request::PrintStart(PrintStart::Extended(2, Quality::Best)),
            Request::PrintStart(PrintStart::Extended(2, Quality::Fast)),
            Request::PageStart,
            Request::PageSize(PageSize::RowsCols {
                rows: 240,
                cols: 96,
            }),
            Request::PageSize(PageSize::WithCopies {
                rows: 240,
                cols: 96,
                copies: 1,
            }),
            Request::PageCopies(1),
            Request::BatchCheck { last_row: 199 },
            Request::ImageCheck(258),
            Request::PrintStart(PrintStart::WholeImage(NonZeroU16::MIN, Quality::Best)),
            Request::PrintStart(PrintStart::WholeImage(NonZeroU16::MIN, Quality::Fast)),
            Request::PageSize(PageSize::WholeImage {
                rows: NonZeroU16::MIN,
                cols: NonZeroU16::MIN,
                copies: NonZeroU16::MIN,
            }),
            Request::PageEnd,
            Request::Status,
            Request::PrintEnd,
            Request::Cancel,
        ];
        for key in [
            InfoKey::Battery,
            InfoKey::Firmware,
            InfoKey::Hardware,
            InfoKey::ModelId,
        ] {
            all.push(Request::Info(key));
        }
        for hb in [Heartbeat::Classic, Heartbeat::Current, Heartbeat::InfoBlock] {
            all.push(Request::Heartbeat(hb));
        }
        for kind in [RowKind::Blank, RowKind::Dots, RowKind::Bitmap] {
            all.push(Request::Rows(RowFrame::sample(kind)));
        }
        all
    }

    #[test]
    fn every_request_stays_inside_the_sendable_set() {
        use std::collections::BTreeSet;
        let mut encoded = BTreeSet::new();
        let mut start_modes = BTreeSet::new();
        for request in every_request() {
            let frame = request.frame();
            let mut wire = Vec::new();
            request.encode_into(&mut wire).unwrap();
            let mut expected = Vec::new();
            if request == Request::Connect {
                expected.push(0x03);
            }
            expected.extend(frame.encode());
            assert_eq!(wire, expected, "{request:?}");
            encoded.insert(frame.op);
            if frame.op == 0x01
                && let [_, _, 0, 0, 0, image, 0, quality] = frame.data.as_slice()
            {
                start_modes.insert((*image, *quality));
            }
        }
        assert_eq!(
            start_modes,
            BTreeSet::from([(0, 0), (0, 1), (1, 0), (1, 1)])
        );
        encoded.insert(ImageStrip::new(0, &[1]).unwrap().bytes()[2]);
        let mut connect = Vec::new();
        Request::Connect.encode_into(&mut connect).unwrap();
        assert_eq!(encoded, SENDABLE.iter().copied().collect());
        assert_eq!(
            connect,
            [0x03, 0x55, 0x55, 0xC1, 0x01, 0x01, 0xC1, 0xAA, 0xAA]
        );
    }

    #[test]
    fn settings_flash_tags_feed_and_firmware_commands_cannot_be_sent() {
        let forbidden = [
            0x22, // stored print speed
            0x26, 0x27, 0x28, // language, auto power-off, reset
            0x2C, 0x2D, 0x2E, 0x2F, // print mode, material, volume, anti-counterfeit
            0x58, 0x09, 0x07, 0x11, // voice, keys, clock and compression, template storage
            0x70, // RFID write
            0x8E, 0x5A, // calibration and test page
            0x0E, 0x0F, 0x5C, 0x1E, // tube calibration, half-cut, reverse feed
            0xA1, // network settings
            0xF5, 0xF7, // firmware update
            0x87, 0x88, // compressed row commands and reply-only acknowledgement
        ];
        for op in forbidden {
            assert!(!SENDABLE.contains(&op), "{op:#04x} must never be sendable");
        }
    }

    #[test]
    fn print_start_and_page_size_never_carry_storage_or_region_updates() {
        for r in every_request() {
            let f = r.frame();
            match f.op {
                // 9 bytes or more would include the template-store flag.
                0x01 => {
                    assert!(matches!(f.data.len(), 1 | 2 | 8), "{r:?}");
                    if f.data.len() == 8 {
                        assert_eq!(
                            f.data[5],
                            u8::from(matches!(r, Request::PrintStart(PrintStart::WholeImage(..))))
                        );
                        let Request::PrintStart(
                            PrintStart::Extended(_, quality) | PrintStart::WholeImage(_, quality),
                        ) = r
                        else {
                            panic!("unexpected 8-byte start: {r:?}");
                        };
                        assert!(f.data[7] <= 1, "quality is 0 or 1");
                        assert_eq!(f.data[7], quality as u8);
                    }
                }
                // Long forms carry cut settings, compression modes or a template name.
                0x13 if matches!(r, Request::PageSize(PageSize::WholeImage { .. })) => {
                    assert_eq!(f.data.get(6..), Some([0; 5].as_slice()))
                }
                0x13 => assert!(matches!(f.data.len(), 4 | 6), "{r:?}"),
                0x21 => assert!((1..=15).contains(&f.data[0])),
                _ => {}
            }
        }
        let worked = Request::PrintStart(PrintStart::Extended(2, Quality::Best)).frame();
        assert_eq!(
            worked.encode(),
            [
                0x55, 0x55, 0x01, 0x08, 0, 2, 0, 0, 0, 0, 0, 0, 0x0B, 0xAA, 0xAA
            ]
        );
        // Speed changes only the quality byte; the job is never stored on the printer.
        let fast = Request::PrintStart(PrintStart::Extended(2, Quality::Fast)).frame();
        assert_eq!(fast.data, [0, 2, 0, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn densities_outside_the_range_cannot_be_built() {
        for model in super::super::catalog::MODELS {
            let (low, high, _) = model.density;
            for level in 0..=255 {
                let value = Density::for_model(level, model.name);
                assert_eq!(
                    value.map(Density::level),
                    (low..=high).contains(&level).then_some(level)
                );
            }
            assert!(Density::for_model(0xfe, model.name).is_none());
        }
        assert!(Density::for_model(1, "unknown").is_none());
        assert_eq!(Density::for_model(15, "A63").unwrap().level(), 15);
    }
}

#[test]
fn whole_image_requests_have_only_the_documented_fields() {
    let qty = NonZeroU16::new(3).unwrap();
    let rows = NonZeroU16::new(236).unwrap();
    let cols = NonZeroU16::new(472).unwrap();
    let start = Request::PrintStart(PrintStart::WholeImage(qty, Quality::Best));
    assert_eq!(
        start.frame().encode(),
        [0x55, 0x55, 1, 8, 0, 3, 0, 0, 0, 1, 0, 0, 0x0b, 0xaa, 0xaa]
    );
    let size = Request::PageSize(PageSize::WholeImage {
        rows,
        cols,
        copies: qty,
    });
    assert_eq!(
        size.frame().encode(),
        [
            0x55, 0x55, 0x13, 11, 0, 236, 1, 216, 0, 3, 0, 0, 0, 0, 0, 0x2e, 0xaa, 0xaa
        ]
    );
    let index = 0x0102;
    assert_eq!(
        Request::ImageCheck(index).frame().encode(),
        [0x55, 0x55, 0x89, 2, 1, 2, 0x88, 0xaa, 0xaa]
    );
    // Single input byte: one literal followed by the LZO end marker. Length includes the index.
    let literal = 0xa5;
    let strip = ImageStrip::new(index, &[literal]).unwrap();
    assert_eq!(
        strip.bytes(),
        [
            0x55, 0x55, 0xa7, 0, 0, 0, 7, 1, 2, 18, literal, 17, 0, 0, 0x05, 0xaa, 0xaa, 0, 0
        ]
    );
}
