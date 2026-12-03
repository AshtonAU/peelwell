//! An in-memory printer for tests and scripted rehearsal.
//!
//! It answers the handshake from a catalogue model, accepts exactly the command sequence of
//! the routine it is set up for, decodes every row frame back into dots, and records anything
//! the driver does wrong as a violation. Faults can be injected: asleep, flaky, unsupported,
//! hang, lid open and no paper.
mod image;
#[cfg(test)]
mod schedules;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::time::Duration;

use super::Wire;
use super::catalog::{self, Entry};
use super::frame::{Frame, Reassembler};
use super::session::Routine;

/// What goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Accepts print start but loses the acknowledgement.
    #[cfg(test)]
    LostStartAck,
    /// Reports a count from a previous job in the initial cache reply.
    #[cfg(test)]
    StaleInitialCount,
    /// Loses the positive reply for the first accepted strip.
    #[cfg(test)]
    DropPositiveAck,
    /// Duplicates the first strip rejection in a later read with different telemetry.
    #[cfg(test)]
    SplitNegativeAck,
    /// Never answers anything.
    Asleep,
    /// Drops the first connection answer, scatters and merges replies, adds line noise,
    /// echoes replies, asks for one batch again and is slow to take another.
    Flaky,
    /// Answers the connection request with 1, the protocol the Bluetooth SDK refuses.
    #[cfg(test)]
    Unsupported,
    /// Takes print start and the first batch of rows, then goes silent.
    Hang,
    /// The cover is open: the heartbeat says so and print start is answered with a notice.
    LidOpen,
    /// The labels run out after the first copy.
    NoPaper,
    /// Rejects the first compressed strip, asking for it again.
    #[cfg(test)]
    RejectBlockOnce,
    /// Keeps the job open and refuses its first terminal command.
    #[cfg(test)]
    RefuseEndOnce,
    /// A refused cancel leaves the pending page and its counts intact.
    #[cfg(test)]
    RefuseCancel,
    /// Requests a resend of each submitted compressed strip.
    #[cfg(test)]
    RejectEveryBlock,
    /// Stops responding once this zero-based strip arrives.
    #[cfg(test)]
    SilenceAfterBlock(u16),
    /// Reports an overheated head while receiving the image.
    #[cfg(test)]
    NoticeMidPage,
    /// Drops the transport during the first image transfer after this many completed pages.
    DisconnectBlock { after_pages: usize },
    /// Acknowledges complete strips without waiting for an index query.
    #[cfg(test)]
    UnsolicitedAck,
    /// Returns two pending results before accepting the first strip.
    #[cfg(test)]
    DelayedAck,
    /// Names an index that has never been sent.
    #[cfg(test)]
    FutureAck,
    /// D11 with physical page notices and a silent or lagging status channel.
    #[cfg(test)]
    SilentStatus,
    #[cfg(test)]
    LaggingStatus,
    /// Returns a printer fault inside the acknowledgement.
    #[cfg(test)]
    OverheatAck,
    /// Returns a short acknowledgement.
    #[cfg(test)]
    ShortAck,
    /// Returns an unrelated opcode while the host awaits the strip result.
    #[cfg(test)]
    WrongAck,
    /// Reports more printed copies than the job requested.
    #[cfg(test)]
    ExcessCount,
    /// Refuses the count poll after accepting a complete page.
    #[cfg(test)]
    NoFinalStatus,
    /// The roll ends on this copy, counted from 1: the printer's own count includes it, and
    /// the paper-out fault arrives with that count.
    #[cfg(test)]
    RunsOutCounting(u16),
    /// Every copy is counted cleanly, then a fault arrives with the print end answer.
    #[cfg(test)]
    NoticeAtEnd(u8),
}

/// Commands the driver must never send, whatever happens.
const FORBIDDEN: &[u8] = &[
    0x07, 0x09, 0x0E, 0x0F, 0x11, 0x1E, 0x22, 0x26, 0x27, 0x28, 0x2C, 0x2D, 0x2E, 0x2F, 0x58, 0x5A,
    0x5C, 0x70, 0x88, 0x8E, 0xA1, 0xF5, 0xF7,
];

#[derive(Debug, Clone)]
pub struct Profile {
    pub entry: &'static Entry,
    pub model_id: u16,
    /// The answer to the connection request.
    pub agreement: u8,
    /// Protocol version in the transfer parameters; `None` sends the short form.
    pub version: Option<(u8, u8)>,
    /// The physical printhead.
    pub head_dots: u16,
    /// Reports its printhead: in the information block before 3.00, in capability 10 after.
    pub reports_head: bool,
    pub batch_rows: u16,
    pub cached_rows: u16,
    pub write_size: Option<u16>,
    /// Extra capability records, such as a compression flag.
    pub extra_capabilities: Vec<(u8, Vec<u8>)>,
    pub roll: Option<SimRoll>,
    pub heartbeat: bool,
    /// The routine whose sequence this printer accepts.
    pub expects: Routine,
    /// Tolerates page start in the buffered routines, as the classic SDK sends it.
    pub accepts_page_start: bool,
    pub firmware: (u8, u8),
    pub connect_answer: Option<u8>,
    /// Labels never come out, and nothing in the status changes.
    pub jammed: bool,
    /// Rejects the first batch once.
    #[cfg(test)]
    pub reject_first_batch: bool,
    /// Asks for the first batch again, repeating that request within one notification.
    pub repeats_resend_request: bool,
    /// Sends a stray not-supported answer just before its real answer to this command, once.
    pub stray_not_supported: Option<u8>,
    /// Doesn't know the status poll, and sends a page notice as each copy comes out.
    pub notices_instead_of_status: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimRoll {
    pub tag: [u8; 8],
    pub code: String,
    pub total: u16,
    pub used: u16,
    pub label_type: u8,
}

/// One page as the printer decoded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintedPage {
    pub cols: u16,
    pub copies: u16,
    /// Packed rows, including the last partial byte when the width is unaligned.
    pub rows: Vec<Vec<u8>>,
}

#[derive(Debug, Default)]
struct PageInProgress {
    rows: u16,
    cols: u16,
    copies: u16,
    image: Vec<Vec<u8>>,
    received: Vec<bool>,
    next: u16,
    batch_start: u16,
    strip: u16,
    /// Free rows in the most recent B3 or indexed strip reply.
    available_rows: u16,
    /// Repeated indexed queries return the last strip or row batch's actual decision.
    last_data_reply: Option<(u16, u8)>,
    pending_rows: Option<Vec<u8>>,
    copies_set: bool,
}

#[derive(Debug, Default)]
struct JobInProgress {
    total: u16,
    page_started: bool,
    last_page_closed: bool,
    page: Option<PageInProgress>,
}

pub struct SimulatedPrinter {
    pub profile: Profile,
    pub fault: Option<Fault>,
    receiver: image::Receiver,
    disconnected: bool,
    /// Notifications waiting to be read, and whether one may be cut in two.
    outbox: VecDeque<(Vec<u8>, bool)>,
    seed: u32,
    lead_byte: bool,
    connects: u32,
    tag_reads: u32,
    checks: u32,
    silent: bool,
    job: Option<JobInProgress>,
    /// Copies decoded and waiting to come out.
    waiting: u16,
    hold: Option<(u16, super::session::PrintControl)>,
    /// Rows held in the buffer for pages not yet printed.
    buffered: u32,
    job_printed: u16,
    lifetime_printed: u32,
    image_budget: Option<u32>,
    status_ticks: u8,
    fault_code: u8,
    /// Each genuine raster rejection and the end of the command log when it happened.
    #[cfg(test)]
    rejected: Vec<(usize, std::ops::RangeInclusive<u16>)>,
    /// Every frame received, in order.
    pub log: Vec<Frame>,
    pub violations: Vec<String>,
    pub pages: Vec<PrintedPage>,
    pub label_type: Option<u8>,
    pub density: Option<u8>,
    /// Fails at the end of this page (counted from 1): a fault notice in the same
    /// notification as the page-end answer, after the page has been decoded and kept.
    pub interrupt_page: Option<usize>,
    pub ended: bool,
    pub cancelled: bool,
    /// The largest single write received.
    pub largest_write: usize,
}

impl SimulatedPrinter {
    /// A catalogue model set up for `expects`: answering 2 for the paged routine, 3 for the
    /// buffered one, and protocol version 3.01 with a capability table for the self-described
    /// one.
    pub fn new(model: &str, expects: Routine) -> SimulatedPrinter {
        let entry = catalog::by_name(model).unwrap_or_else(|| panic!("no model {model}"));
        let model_id = entry.ids[0];
        let head_dots = entry
            .head_dots
            // Deliberately not the driver's printable-width rule: the nominal millimetre width
            // at 8 or 12 dots per millimetre, so the two can't agree by sharing a guess.
            .unwrap_or(entry.width_mm * if entry.dpi >= 300 { 12 } else { 8 });
        let (agreement, version) = match expects {
            Routine::Paged => (2, None),
            Routine::Buffered => (3, Some((2, 5))),
            Routine::SelfDescribed => (3, Some((3, 1))),
            Routine::WholeImage => (3, Some((3, 2))),
        };
        SimulatedPrinter {
            profile: Profile {
                entry,
                model_id,
                agreement,
                version,
                head_dots: if expects == Routine::WholeImage {
                    850
                } else {
                    head_dots
                },
                reports_head: true,
                batch_rows: if expects == Routine::WholeImage {
                    100
                } else {
                    200
                },
                cached_rows: if expects == Routine::WholeImage {
                    20_000
                } else {
                    1000
                },
                write_size: None,
                extra_capabilities: Vec::new(),
                roll: None,
                heartbeat: true,
                expects,
                accepts_page_start: false,
                firmware: (1, 21),
                connect_answer: None,
                jammed: false,
                #[cfg(test)]
                reject_first_batch: false,
                repeats_resend_request: false,
                stray_not_supported: None,
                notices_instead_of_status: false,
            },
            fault: None,
            receiver: image::Receiver::default(),
            disconnected: false,
            outbox: VecDeque::new(),
            seed: 0x9E37_79B9,
            lead_byte: false,
            connects: 0,
            tag_reads: 0,
            checks: 0,
            silent: false,
            job: None,
            waiting: 0,
            hold: None,
            buffered: 0,
            job_printed: 0,
            lifetime_printed: 0,
            image_budget: None,
            status_ticks: 0,
            fault_code: 0,
            #[cfg(test)]
            rejected: Vec::new(),
            log: Vec::new(),
            violations: Vec::new(),
            pages: Vec::new(),
            label_type: None,
            density: None,
            interrupt_page: None,
            ended: false,
            cancelled: false,
            largest_write: 0,
        }
    }

    #[cfg(test)]
    pub fn with_fault(mut self, fault: Fault) -> Self {
        self.fault = Some(fault);
        self
    }

    /// Answers the connection request with `agreement` instead of the routine's usual one.
    #[cfg(test)]
    pub fn answering(mut self, agreement: u8) -> Self {
        self.profile.agreement = agreement;
        self
    }

    #[cfg(test)]
    pub fn with_roll(mut self, used: u16, total: u16, label_type: u8) -> Self {
        self.profile.roll = Some(SimRoll {
            tag: [7, 1, 2, 3, 4, 5, 6, 8],
            code: "50x30".into(),
            total,
            used,
            label_type,
        });
        self
    }

    /// Keep a partial run visible until the operator asks to stop after the next label.
    pub(crate) fn hold_after(&mut self, copies: u16, control: super::session::PrintControl) {
        self.hold = Some((copies, control));
    }

    #[cfg(test)]
    pub(super) fn fault_notice(&mut self, code: u8) -> Vec<u8> {
        self.fault_code = code;
        Frame::new(0xdb, vec![code]).encode()
    }

    #[cfg(test)]
    pub fn printed(&self) -> u32 {
        self.lifetime_printed
    }

    #[cfg(test)]
    pub(crate) fn has_active_job(&self) -> bool {
        self.job.is_some()
    }

    /// The opcodes received, in order, without row data and status polls.
    #[cfg(test)]
    pub fn steps(&self) -> Vec<u8> {
        self.log
            .iter()
            .map(|f| f.op)
            .filter(|op| !matches!(op, 0x83 | 0x84 | 0x85 | 0x86 | 0xA3))
            .collect()
    }

    fn random(&mut self, below: u32) -> u32 {
        self.seed = self.seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.seed >> 16) % below.max(1)
    }

    fn flaky(&self) -> bool {
        self.fault == Some(Fault::Flaky)
    }

    /// Queues one notification. A flaky printer adds noise and sometimes repeats the reply
    /// inside the same notification.
    fn reply(&mut self, op: u8, data: Vec<u8>) {
        let mut note = Vec::new();
        if self.flaky() && self.random(4) == 0 {
            // The empty noise frame has a bad checksum and can be skipped unambiguously.
            note.extend([0x00, 0x55, 0x55, 0x7F, 0, 0, 0xaa, 0xaa]);
        }
        if data.len() > super::frame::MAX_PAYLOAD {
            return self.violation("Reply exceeds the frame size limit.".into());
        }
        let bytes = Frame::new(op, data).encode();
        note.extend(&bytes);
        // An echo only ever shares its own notification.
        let echo = self.flaky() && self.random(5) == 0;
        if echo {
            note.extend(&bytes);
        }
        self.outbox.push_back((note, !echo));
    }

    fn unsupported(&mut self) {
        self.reply(0x00, vec![1]);
    }

    fn violation(&mut self, what: String) {
        self.violations.push(what);
    }

    /// Bytes from the driver.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.largest_write = self.largest_write.max(bytes.len());
        if bytes.starts_with(&[0x03, 0x55, 0x55, 0xC1]) {
            self.lead_byte = true;
        }
        for &byte in bytes {
            match self.receiver.byte(byte) {
                Ok(Some(frame)) => self.receive_frame(frame),
                Ok(None) => {}
                Err(message) => {
                    self.receiver = image::Receiver::default();
                    return self.image_error(message);
                }
            }
        }
    }

    fn receive_frame(&mut self, frame: Frame) {
        self.log.push(frame.clone());
        if FORBIDDEN.contains(&frame.op) {
            self.violation(format!("forbidden command {:#04x}", frame.op));
        }
        if self.fault != Some(Fault::Asleep) && !self.silent && !self.disconnected {
            self.handle(frame);
        }
    }

    /// Bytes for the driver. A flaky printer delivers several notifications at once, or
    /// part of one, at random.
    pub fn drain(&mut self) -> Option<Vec<u8>> {
        #[cfg(test)]
        if self.fault == Some(Fault::SplitNegativeAck) {
            return self.outbox.pop_front().map(|(note, _)| note);
        }
        if !self.flaky() {
            let all: Vec<u8> = self.outbox.drain(..).flat_map(|(note, _)| note).collect();
            return (!all.is_empty()).then_some(all);
        }
        let (first, splittable) = self.outbox.pop_front()?;
        if splittable && first.len() > 1 && self.random(2) == 0 {
            let cut = 1 + self.random(u32::try_from(first.len()).unwrap_or(u32::MAX) - 1) as usize;
            self.outbox.push_front((first[cut..].to_vec(), true));
            return Some(first[..cut].to_vec());
        }
        let mut out = first;
        for _ in 0..self.random(3) {
            match self.outbox.pop_front() {
                Some((next, _)) => out.extend(next),
                None => break,
            }
        }
        Some(out)
    }

    fn generation_three(&self) -> bool {
        self.profile
            .version
            .is_some_and(|(major, minor)| u16::from(major) * 100 + u16::from(minor) >= 204)
    }

    fn handle(&mut self, f: Frame) {
        let first = f.first().unwrap_or(0);
        if self.profile.stray_not_supported == Some(f.op) {
            self.profile.stray_not_supported = None;
            self.unsupported();
        }
        if self.profile.expects == Routine::WholeImage {
            if matches!(f.op, 0xda | 0xa3 | 0xe3 | 0xf3) && f.data.as_slice() != [1] {
                return self.image_error("invalid image job control payload");
            }
            if self.cancelled && self.job.is_some() && !matches!(f.op, 0xda | 0xa3 | 0xf3) {
                return self.image_error("unexpected command during cancellation");
            }
        }
        match f.op {
            0xC1 => self.on_connect(),
            0xA5 => self.on_transfer(),
            0xAF if self.profile.version.is_some_and(|(m, _)| m >= 3) => self.on_capabilities(),
            0x40 => match first {
                8 => self.reply(0x48, self.profile.model_id.to_be_bytes().to_vec()),
                9 => self.reply(0x49, vec![self.profile.firmware.0, self.profile.firmware.1]),
                12 => self.reply(0x4C, vec![1, 0]),
                10 => self.reply(0x4A, vec![3]),
                _ => self.unsupported(),
            },
            0xA4 if self.profile.agreement == 3 && self.profile.write_size.is_some() => {
                let size = self.profile.write_size.unwrap_or(0);
                self.reply(0xB4, size.to_be_bytes().to_vec());
            }
            0xDC => self.on_heartbeat(first),
            0x1A => self.on_tag(),
            0x23 => {
                let ok = self.profile.entry.media.contains(&first);
                if !ok {
                    self.violation(format!("label type {first} isn't one the model takes"));
                }
                self.label_type = Some(first);
                self.reply(0x33, vec![u8::from(ok)]);
            }
            0x21 => {
                let (low, high, _) = self.profile.entry.density;
                let ok = f.data.len() == 1 && (low..=high).contains(&first);
                if !ok {
                    self.violation(format!("density {first} is outside {low}-{high}"));
                }
                self.density = Some(first);
                self.reply(0x31, vec![u8::from(ok)]);
            }
            0x01 => self.on_print_start(&f),
            0x13 => self.on_page_size(&f),
            0x83..=0x86 | 0x03 | 0x15 if self.profile.expects == Routine::WholeImage => {
                self.image_error("row or separate page-start command in image mode");
            }
            0x03 => self.on_page_start(),
            0x15 => self.on_page_copies(&f),
            0xa7 if self.profile.expects == Routine::WholeImage => self.image_data(&f),
            0x89 if self.profile.expects == Routine::WholeImage => self.image_check(&f),
            0x83..=0x85 => self.on_rows(&f),
            0x86 => self.on_batch_check(&f),
            0xE3 => self.on_page_end(),
            0xA3 => self.on_status(),
            0xF3 => self.on_print_end(),
            0xDA => {
                if self.job.is_none() {
                    return self.image_error("cancel outside a job");
                }
                #[cfg(test)]
                if self.fault == Some(Fault::RefuseCancel) {
                    return self.reply(0xd0, vec![0]);
                }
                self.cancelled = true;
                self.waiting = 0;
                self.buffered = 0;
                self.reply(0xD0, vec![1]);
            }
            op => {
                if !FORBIDDEN.contains(&op) && !matches!(op, 0xA4 | 0xAF) {
                    self.violation(format!("unexpected command {op:#04x}"));
                }
                self.unsupported();
            }
        }
    }

    fn on_connect(&mut self) {
        if !self.lead_byte {
            self.violation("connect without its lead byte".into());
        }
        self.lead_byte = false;
        self.connects += 1;
        if self.flaky() && self.connects == 1 {
            return; // lost on the air
        }
        if self.profile.expects == Routine::WholeImage {
            self.outbox
                .push_back((super::m3_capture::CONNECT.to_vec(), false));
            return;
        }
        let answer = match self.fault {
            #[cfg(test)]
            Some(Fault::Unsupported) => 1,
            _ => self
                .profile
                .connect_answer
                .unwrap_or(self.profile.agreement),
        };
        self.reply(0xC2, vec![answer]);
    }

    fn on_capabilities(&mut self) {
        let mut records = if self.profile.expects == Routine::WholeImage {
            let frames = Reassembler::default().push(super::m3_capture::CAPS);
            let Some(caps) = frames.first().and_then(super::reply::Capabilities::parse) else {
                return self.image_error("invalid M3 capability capture");
            };
            caps.records()
                .map(|(key, value)| (key, value.to_vec()))
                .collect()
        } else {
            let mut records = vec![
                (4, self.profile.entry.dpi.to_be_bytes().to_vec()),
                (6, vec![4, 0]),
                (13, vec![2]),
                (27, vec![0]),
            ];
            if self.profile.reports_head {
                records.push((10, self.profile.head_dots.to_be_bytes().to_vec()));
            }
            records
        };
        records.retain(|(key, _)| {
            !self
                .profile
                .extra_capabilities
                .iter()
                .any(|(k, _)| k == key)
        });
        records.extend(self.profile.extra_capabilities.iter().cloned());
        let mut data = Vec::new();
        for (key, value) in records {
            if key == 35 {
                self.image_budget = match value.as_slice() {
                    [a, b, c, d] => Some(u32::from_be_bytes([*a, *b, *c, *d])),
                    _ => None,
                };
            }
            let Ok(len) = u8::try_from(value.len()) else {
                return self.image_error("capability exceeds the length field");
            };
            data.extend([key, len]);
            data.extend(value);
        }
        self.reply(0xbf, data);
    }

    fn on_transfer(&mut self) {
        if self.profile.expects == Routine::WholeImage {
            let Some(mut transfer) = Reassembler::default()
                .push(super::m3_capture::TRANSFER)
                .pop()
            else {
                return self.image_error("invalid M3 transfer capture");
            };
            let Some(limits) = transfer.data.get_mut(2..6) else {
                return self.image_error("missing M3 cache and batch limits");
            };
            let [ch, cl] = self.profile.cached_rows.to_be_bytes();
            let [bh, bl] = self.profile.batch_rows.to_be_bytes();
            limits.copy_from_slice(&[ch, cl, bh, bl]);
            return self.reply(transfer.op, transfer.data);
        }
        let mut data = vec![0, 0];
        data.extend(self.profile.cached_rows.to_be_bytes());
        data.extend(self.profile.batch_rows.to_be_bytes());
        if let Some((major, minor)) = self.profile.version {
            data.extend([0, 200, 1, 0, 0, major, minor]);
        }
        self.reply(0xB5, data);
    }

    fn on_heartbeat(&mut self, form: u8) {
        let lid_open = self.fault == Some(Fault::LidOpen);
        match form {
            3 if self.profile.reports_head => {
                let mut data = vec![1, 0, 1, 21];
                data.extend(self.profile.head_dots.to_be_bytes());
                data.extend([8, 2, 1, 0]);
                self.reply(0xDE, data);
            }
            4 if self.profile.heartbeat && self.generation_three() => {
                self.reply(0xD9, vec![0, 0, 3, 25, u8::from(lid_open), 0, 1, 0, 0]);
            }
            1 if self.profile.heartbeat => match Entry::family(self.profile.model_id) {
                // D11 family: ten bytes, cover byte as-is (1 closed), battery after it.
                2 | 7 | 9 | 10 => {
                    let mut data = vec![0; 10];
                    data[8] = u8::from(!lid_open);
                    data[9] = 3;
                    self.reply(0xDD, data);
                }
                // B21 family: thirteen bytes, cover inverted (0 closed), battery, paper.
                3 => {
                    let mut data = vec![0; 13];
                    data[9] = u8::from(lid_open);
                    data[10] = 3;
                    self.reply(0xDD, data);
                }
                _ => self.unsupported(),
            },
            _ => self.unsupported(),
        }
    }

    fn on_tag(&mut self) {
        self.tag_reads += 1;
        let Some(roll) = self.profile.roll.clone() else {
            return self.reply(0x1B, vec![0]);
        };
        if self.flaky() && self.tag_reads <= 2 {
            return self.reply(0x1B, vec![0]); // still reading
        }
        let mut data = roll.tag.to_vec();
        let Ok(len) = u8::try_from(roll.code.len()) else {
            return self.violation("Roll code is too long.".into());
        };
        data.push(len);
        data.extend(roll.code.as_bytes());
        data.extend([4, b'L', b'O', b'T', b'1']);
        data.extend(roll.total.to_be_bytes());
        data.extend(roll.used.to_be_bytes());
        data.push(roll.label_type);
        self.reply(0x1B, data);
    }

    /// Whether the capability table this printer sends sets the high-speed bit.
    fn lists_high_speed(&self) -> bool {
        self.profile
            .extra_capabilities
            .iter()
            .find(|(k, _)| *k == 27)
            .is_some_and(|(_, v)| v.as_slice() == [3])
    }

    fn plain_q_page(&self) -> bool {
        self.profile.expects == Routine::Buffered && self.profile.agreement == 2
    }

    fn on_print_start(&mut self, f: &Frame) {
        if self.job.is_some() {
            return self.reply(0x02, vec![0]);
        }
        let total = f.u16_at(0);
        let expected_len = match self.profile.expects {
            Routine::Paged | Routine::Buffered if self.profile.agreement == 2 => 1,
            Routine::Paged | Routine::Buffered => 2,
            Routine::SelfDescribed | Routine::WholeImage => 8,
        };
        if f.data.len() != expected_len {
            return self.image_error(&format!(
                "print start had {} bytes; expected {expected_len}",
                f.data.len()
            ));
        }
        if expected_len == 8 {
            let compressed = u8::from(self.profile.expects == Routine::WholeImage);
            if f.data.get(2..7) != Some(&[0, 0, 0, compressed, 0]) {
                return self.image_error("incorrect print start flags");
            }
            match f.data.last() {
                Some(0) => {}
                Some(1) if self.lists_high_speed() => {}
                _ => return self.image_error("unsupported print quality"),
            }
        }
        if self.label_type.is_none() || self.density.is_none() {
            return self.image_error("print start before label type and density");
        }
        if self.fault == Some(Fault::LidOpen) {
            return self.reply(0xDB, vec![0x01]);
        }
        self.job = Some(JobInProgress {
            total: if expected_len == 1 {
                0
            } else {
                total.unwrap_or(0)
            },
            ..JobInProgress::default()
        });
        self.ended = false;
        self.cancelled = false;
        self.job_printed = 0;
        self.checks = 0;
        self.waiting = 0;
        self.buffered = 0;
        self.status_ticks = 0;
        self.fault_code = 0;
        #[cfg(test)]
        if self.fault == Some(Fault::LostStartAck) {
            return;
        }
        self.reply(0x02, vec![1]);
    }

    fn on_page_start(&mut self) {
        let allowed = self.profile.expects == Routine::Paged
            || self.plain_q_page()
            || self.profile.accepts_page_start;
        if !allowed {
            self.violation("page start in a routine that doesn't send it".into());
        }
        match self.job.as_mut() {
            Some(job) if job.page.is_none() && !job.page_started => job.page_started = true,
            Some(_) => return self.image_error("page start while a page is open"),
            None => self.violation("page start outside a job".into()),
        }
        self.reply(0x04, vec![1]);
    }

    fn on_page_size(&mut self, f: &Frame) {
        let paged = self.profile.expects == Routine::Paged || self.plain_q_page();
        let expected_len = match self.profile.expects {
            Routine::Buffered if self.plain_q_page() => 4,
            Routine::Paged => 4,
            Routine::WholeImage => 11,
            Routine::SelfDescribed | Routine::Buffered => 6,
        };
        if f.data.len() != expected_len {
            return self.image_error("incorrect page size form");
        }
        if self.profile.expects == Routine::WholeImage && f.data.get(6..) != Some(&[0; 5]) {
            return self.image_error("incorrect image page mode");
        }
        let (Some(rows), Some(cols)) = (f.u16_at(0), f.u16_at(2)) else {
            return self.image_error("missing page dimensions");
        };
        let copies = if paged { 1 } else { f.u16_at(4).unwrap_or(0) };
        if rows == 0
            || cols == 0
            || copies == 0
            || u32::from(rows) * u32::from(cols) > crate::units::MAX_DOTS
            || cols > self.profile.head_dots
        {
            return self.image_error(&format!(
                "invalid page dimensions {cols} × {rows} or copies {copies}"
            ));
        }
        let Some(job) = self.job.as_mut() else {
            return self.image_error("page size outside a job");
        };
        if job.page.is_some() {
            return self.image_error("page size while another page is open");
        }
        if paged && !job.page_started {
            return self.image_error("page size without page start");
        }
        job.page_started = false;
        job.last_page_closed = false;
        job.page = Some(PageInProgress {
            rows,
            cols,
            copies,
            image: vec![vec![0; usize::from(cols.div_ceil(8))]; usize::from(rows)],
            received: vec![false; usize::from(rows)],
            ..PageInProgress::default()
        });
        let answer = match self.profile.expects {
            Routine::WholeImage => vec![1, 0],
            Routine::Paged => vec![1, 1],
            Routine::Buffered | Routine::SelfDescribed => vec![2, 1, 0],
        };
        self.reply(0x14, answer);
    }

    fn on_page_copies(&mut self, f: &Frame) {
        if self.profile.expects != Routine::Paged {
            return self.image_error("separate copies command in a buffered routine");
        }
        let copies = f.u16_at(0).unwrap_or(0);
        match self.job.as_mut().and_then(|j| j.page.as_mut()) {
            Some(page) if copies > 0 && !page.copies_set && page.next == 0 => {
                page.copies = copies;
                page.copies_set = true;
            }
            _ => return self.image_error("copies without a freshly opened page"),
        }
        self.reply(0x16, vec![1]);
    }

    // The paged command sequence groups 200 rows regardless of the reported Q-family batch size.
    fn rows_per_batch(&self) -> u16 {
        if self.profile.expects == Routine::Paged {
            200
        } else {
            self.profile.batch_rows
        }
    }

    fn on_rows(&mut self, f: &Frame) {
        let head_bytes = f64::from(self.profile.head_dots.div_ceil(8));
        let batch_rows = self.rows_per_batch();
        let mut problems = Vec::new();
        let Some(page) = self.job.as_mut().and_then(|j| j.page.as_mut()) else {
            return self.violation("row data outside a page".into());
        };
        if self.profile.expects == Routine::Paged && !page.copies_set {
            return self.image_error("rows before page copies");
        }
        let count_at = if f.op == 0x84 { 2 } else { 5 };
        let (first, count) = match (f.u16_at(0), f.data.get(count_at)) {
            (Some(first), Some(&count)) if f.op == 0x84 || f.data.len() >= 6 => {
                (u32::from(first), u32::from(count))
            }
            _ => return self.violation(format!("short row frame {:?}", f.data)),
        };
        if first != u32::from(page.next) {
            let next = page.next;
            return self.image_error(&format!("rows start at {first}, expected {next}"));
        }
        if count == 0 || first + count > u32::from(page.rows) {
            let what = format!("{count} rows at {first} on a {}-row page", page.rows);
            return self.violation(what);
        }
        let batch = u32::from(batch_rows.max(1));
        if (first + count - 1) / batch != first / batch {
            problems.push(format!("a run at {first} crosses a batch edge"));
        }
        let row_bytes = usize::from(page.cols.div_ceil(8));
        let mut row = vec![0u8; row_bytes];
        if f.op != 0x84 {
            let ink = &f.data[2..5];
            let body = &f.data[6..];
            if f.op == 0x85 {
                if body.len() != row_bytes {
                    problems.push(format!("bitmap of {} bytes for {row_bytes}", body.len()));
                }
                for (i, b) in body.iter().take(row_bytes).enumerate() {
                    row[i] = *b;
                }
            } else {
                if !body.len().is_multiple_of(2) || body.len() > row_bytes {
                    problems.push(format!(
                        "dot list of {} bytes for {row_bytes}-byte rows",
                        body.len()
                    ));
                }
                let mut last = None;
                for pair in body.as_chunks::<2>().0 {
                    let dot = u16::from_be_bytes([pair[0], pair[1]]);
                    if usize::from(dot / 8) >= row_bytes || last.is_some_and(|l| dot <= l) {
                        problems.push(format!("dot {dot} out of order or range"));
                        continue;
                    }
                    row[usize::from(dot / 8)] |= 0x80 >> (dot % 8);
                    last = Some(dot);
                }
            }
            // The printer's own count of ink per third of its head.
            let mut thirds = [0u32; 3];
            for (i, b) in row.iter().enumerate() {
                let part = if (i as f64) < head_bytes / 3.0 {
                    0
                } else if (i as f64) < 2.0 * head_bytes / 3.0 {
                    1
                } else {
                    2
                };
                thirds[part] += b.count_ones();
            }
            let want: Vec<u8> = thirds
                .iter()
                .map(|&n| u8::try_from(n).unwrap_or(u8::MAX))
                .collect();
            if ink != want.as_slice() {
                problems.push(format!("ink {ink:?} at row {first}, expected {want:?}"));
            }
            if row.iter().all(|&b| b == 0) {
                problems.push(format!("inked frame with no ink at row {first}"));
            }
        }
        if !problems.is_empty() {
            return self.image_error(&problems.join("; "));
        }
        for r in first..first + count {
            page.image[r as usize] = row.clone();
            page.received[r as usize] = true;
        }
        let Ok(next) = u16::try_from(first + count) else {
            return self.violation("Row index exceeds the page limit.".into());
        };
        page.next = next;
        #[cfg(test)]
        if self.fault == Some(Fault::UnsolicitedAck)
            && (next == page.rows || next - page.batch_start == batch_rows)
        {
            let [hi, lo] = (next - 1).to_be_bytes();
            self.on_batch_check(&Frame::new(0x86, vec![hi, lo, 1]));
        }
    }

    fn on_batch_check(&mut self, f: &Frame) {
        let batch_rows = self.rows_per_batch();
        let last = f.u16_at(0).unwrap_or(0);
        if !matches!(f.data.as_slice(), [_, _, 1]) {
            return self.image_error("invalid batch check");
        }
        self.checks += 1;
        let checks = self.checks;
        let flaky = self.flaky();
        let Some(page) = self.job.as_mut().and_then(|j| j.page.as_mut()) else {
            return self.violation("batch check outside a page".into());
        };
        if let Some((index, result)) = page.last_data_reply
            && page.next == page.batch_start
            && last == index
        {
            let [hi, lo] = index.to_be_bytes();
            return self.reply(0xd3, vec![hi, lo, result]);
        }
        let prior_last = page.batch_start.checked_sub(1);
        let ends_batch =
            page.next.checked_sub(page.batch_start) == Some(batch_rows) || page.next == page.rows;
        if page.next.checked_sub(1) != Some(last) || !ends_batch {
            let (next, start) = (page.next, page.batch_start);
            return self.image_error(&format!(
                "batch check for row {last} after rows {start}..{next}"
            ));
        }
        let repeat = self.profile.repeats_resend_request && checks == 1;
        #[cfg(test)]
        let reject = self.profile.reject_first_batch;
        #[cfg(not(test))]
        let reject = false;
        let status = if (flaky || repeat || reject) && checks == 1 {
            #[cfg(test)]
            self.rejected
                .push((self.log.len(), page.batch_start..=last));
            // Lost the batch: start it again.
            page.next = page.batch_start;
            2
        } else if flaky && checks == 2 {
            0
        } else {
            let taken = u32::from(page.next - page.batch_start);
            page.batch_start = page.next;
            self.buffered += taken;
            1
        };
        if status != 0 {
            page.last_data_reply = Some((last, status));
        }
        let mut data = last.to_be_bytes().to_vec();
        data.push(status);
        if repeat {
            // The same request twice, with an unrelated frame between so neither is dropped
            // as an echo.
            let mut note = Frame::new(0xD3, data.clone()).encode();
            note.extend(Frame::new(0xC4, vec![1]).encode());
            note.extend(Frame::new(0xD3, data).encode());
            self.outbox.push_back((note, false));
            return;
        }
        if flaky && let Some(prior_last) = prior_last {
            // The previous accepted batch can also have an unsolicited receipt.
            let [hi, lo] = prior_last.to_be_bytes();
            self.reply(0xd3, vec![hi, lo, 1]);
        }
        self.reply(0xD3, data);
        if self.fault == Some(Fault::Hang) && status == 1 {
            self.silent = true;
        }
    }

    fn on_page_end(&mut self) {
        let Some(job) = self.job.as_mut() else {
            return self.image_error("page end outside a job");
        };
        if job.last_page_closed && job.page.is_none() && !job.page_started {
            return self.image_error("page end repeated after the page closed");
        }
        let Some(page) = job.page.take() else {
            return self.image_error("page end without a page");
        };
        if page.next != page.rows
            || page.batch_start != page.rows
            || page.pending_rows.is_some()
            || !page.received.iter().all(|&r| r)
        {
            return self.image_error("page end with unacknowledged or missing raster data");
        }
        let copies = page.copies;
        if job.total > 0
            && u32::from(self.waiting) + u32::from(self.job_printed) + u32::from(copies)
                > u32::from(job.total)
        {
            return self.image_error("more copies than print start announced");
        }
        job.last_page_closed = true;
        self.pages.push(PrintedPage {
            cols: page.cols,
            copies,
            rows: page.image,
        });
        self.waiting = self.waiting.saturating_add(copies);
        if self.interrupt_page == Some(self.pages.len()) {
            // A low battery stops it as the page ends.
            self.fault_code = 0x03;
            let mut note = Frame::new(0xE4, vec![1]).encode();
            note.extend(Frame::new(0xDB, vec![0x03]).encode());
            self.outbox.push_back((note, false));
            return;
        }
        self.reply(0xE4, vec![1]);
        if self.profile.notices_instead_of_status && !self.profile.jammed {
            let ready = self.hold.as_ref().map_or(self.waiting, |(limit, _)| {
                self.waiting.min(limit.saturating_sub(self.job_printed))
            });
            for _ in 0..ready {
                self.finish_waiting_copy();
                self.reply(0xE0, self.job_printed.to_be_bytes().to_vec());
            }
        }
    }

    fn on_print_end(&mut self) {
        let Some(job) = &self.job else {
            return self.image_error("print end outside a job");
        };
        let complete = job.last_page_closed
            && self.waiting == 0
            && self.job_printed > 0
            && (job.total == 0 || self.job_printed == job.total);
        if self.cancelled {
            let asked = self
                .log
                .iter()
                .rev()
                .take_while(|f| f.op != 0xda)
                .any(|f| f.op == 0xa3 && f.data == [1]);
            if !asked && !self.profile.notices_instead_of_status {
                return self.image_error("print end before cancellation status");
            }
        } else if !complete && self.fault_code == 0 {
            return self.image_error("print end before final count or fault");
        }
        #[cfg(test)]
        if self.fault == Some(Fault::RefuseEndOnce) {
            self.fault = None;
            return self.reply(0xf4, vec![0]);
        }
        self.ended = true;
        self.job = None;
        self.reply(0xf4, vec![1]);
        #[cfg(test)]
        if let Some(Fault::NoticeAtEnd(code)) = self.fault {
            self.fault_code = code;
            self.reply(0xDB, vec![code]);
        }
    }

    fn count_copy(&mut self) {
        self.job_printed = self.job_printed.saturating_add(1);
        self.lifetime_printed = self.lifetime_printed.saturating_add(1);
    }

    pub(super) fn finish_waiting_copy(&mut self) {
        if self.waiting > 0 {
            self.waiting -= 1;
            self.count_copy();
            if self.waiting == 0 {
                self.buffered = 0;
            }
        }
    }

    fn on_status(&mut self) {
        if self.profile.notices_instead_of_status {
            #[cfg(test)]
            match self.fault {
                Some(Fault::SilentStatus) => return,
                Some(Fault::LaggingStatus) => return self.reply(0xb3, vec![0; 4]),
                _ => {}
            }
            return self.unsupported();
        }
        #[cfg(test)]
        if !self.cancelled && self.waiting > 0 {
            match self.fault {
                Some(Fault::NoFinalStatus) => return self.unsupported(),
                Some(Fault::ExcessCount) => {
                    let [hi, lo] = self
                        .job
                        .as_ref()
                        .map_or(1, |job| job.total.saturating_add(1))
                        .to_be_bytes();
                    return self.reply(0xb3, vec![hi, lo, 0, 0, 1, 0, 0, 0]);
                }
                _ => {}
            }
        }
        // Printing empties the buffer, and one copy comes out every other poll.
        self.status_ticks = self.status_ticks.wrapping_add(1);
        self.buffered = self.buffered.saturating_sub(300);
        let held = self
            .hold
            .as_ref()
            .is_some_and(|(limit, control)| self.job_printed >= *limit && !control.stopping());
        if self.waiting > 0
            && self.status_ticks.is_multiple_of(2)
            && self.fault_code == 0
            && !self.profile.jammed
            && !held
        {
            if self.fault == Some(Fault::NoPaper) && self.job_printed >= 1 {
                if self.fault_code == 0 {
                    self.fault_code = 0x02;
                    self.reply(0xDB, vec![0x02]);
                }
            } else {
                self.finish_waiting_copy();
                #[cfg(test)]
                if self.fault == Some(Fault::RunsOutCounting(self.job_printed)) {
                    self.fault_code = 0x02;
                    self.reply(0xDB, vec![0x02]);
                }
            }
        }
        #[cfg(test)]
        let stale = self.fault == Some(Fault::StaleInitialCount)
            && !self.cancelled
            && self
                .job
                .as_ref()
                .and_then(|job| job.page.as_ref())
                .is_some_and(|page| page.next == 0);
        #[cfg(not(test))]
        let stale = false;
        let printed = (if stale { 1 } else { self.job_printed }).to_be_bytes();
        if self.profile.agreement == 2 {
            return self.reply(0xB3, vec![printed[0], printed[1], 0, 0]);
        }
        let in_page = self
            .job
            .as_ref()
            .and_then(|j| j.page.as_ref())
            .map_or(0, |p| u32::from(p.next - p.batch_start));
        let free = u32::from(self.profile.cached_rows).saturating_sub(self.buffered + in_page);
        let Ok(free) = u16::try_from(free) else {
            return self.image_error("free rows exceed the cache field");
        };
        if let Some(page) = self.job.as_mut().and_then(|job| job.page.as_mut()) {
            page.available_rows = free;
        }
        let free = free.to_be_bytes();
        let busy = u8::from(self.waiting > 0);
        let code = self.fault_code;
        self.reply(
            0xB3,
            vec![printed[0], printed[1], 0, 0, free[0], free[1], code, busy],
        );
    }
}

impl Wire for SimulatedPrinter {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        self.send_with(bytes, || {}).await.map(|_| ())
    }
    async fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> Result<usize, crate::link::Error> {
        if self.disconnected {
            return Err(crate::link::Error::Disconnected);
        }
        submitted();
        self.feed(bytes);
        Ok(bytes.len())
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        if self.disconnected {
            return Err(crate::link::Error::Disconnected);
        }
        if let Some(bytes) = self.drain() {
            return Ok(Some(bytes));
        }
        tokio::time::sleep(wait).await;
        Ok(None)
    }

    async fn close(&mut self) -> Option<String> {
        self.disconnected = true;
        None
    }

    fn max_write(&self) -> Option<usize> {
        // This profile represents the captured USB CDC endpoint, a byte stream.
        (self.profile.expects != Routine::WholeImage)
            .then(|| self.profile.write_size.map_or(180, usize::from))
    }
}
