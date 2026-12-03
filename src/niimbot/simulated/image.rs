//! The image receiver, including the long frame used only in the host-to-printer direction.
use super::{Fault, Frame, Reassembler, SimulatedPrinter};
use crate::niimbot::image_block::{MAX_ENCODED, decompress};

/// The two length octets of the strip index count toward the payload. The two zero
/// transport bytes after the footer do not.
const INDEX_BYTES: usize = 2;
const ENVELOPE: usize = 12;

#[derive(Debug, Default)]
pub(super) struct Receiver {
    pending: Vec<u8>,
    expected: usize,
}

impl Receiver {
    #[cfg(test)]
    pub(super) fn at_boundary(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn byte(&mut self, byte: u8) -> Result<Option<Frame>, &'static str> {
        if self.pending.is_empty() && matches!(byte, 0x00 | 0x03) {
            return Ok(None);
        }
        self.pending.push(byte);
        match self.pending.as_slice() {
            [0x55] | [0x55, 0x55] | [0x55, 0x55, _] => return Ok(None),
            [0x55, 0x55, 0xa7, a, b, c, d] => {
                let length = u32::from_be_bytes([*a, *b, *c, *d]);
                let length =
                    usize::try_from(length).map_err(|_| "image length exceeds host limits")?;
                if !(INDEX_BYTES + 1..=MAX_ENCODED + INDEX_BYTES).contains(&length) {
                    return Err("image frame length exceeds the strip buffer");
                }
                self.expected = length + ENVELOPE;
            }
            [0x55, 0x55, op, length] if *op != 0xa7 => {
                self.expected = usize::from(*length) + crate::niimbot::frame::OVERHEAD;
            }
            [0x55, 0x55, ..] => {}
            _ => return Err("invalid command frame prefix"),
        }
        if self.pending.len() != self.expected {
            return Ok(None);
        }
        let bytes = std::mem::take(&mut self.pending);
        self.expected = 0;
        match bytes.as_slice() {
            [
                0x55,
                0x55,
                0xa7,
                a,
                b,
                c,
                d,
                data @ ..,
                check,
                0xaa,
                0xaa,
                0,
                0,
            ] => {
                let sum = data
                    .iter()
                    .fold(0xa7 ^ a ^ b ^ c ^ d, |sum, byte| sum ^ byte);
                if sum != *check {
                    return Err("incorrect image checksum");
                }
                Ok(Some(Frame {
                    op: 0xa7,
                    data: data.to_vec(),
                }))
            }
            [0x55, 0x55, 0xa7, ..] => Err("invalid image footer or transport padding"),
            _ => Reassembler::default()
                .push(&bytes)
                .pop()
                .map(Some)
                .ok_or("invalid command frame"),
        }
    }
}

impl SimulatedPrinter {
    pub(super) fn image_error(&mut self, message: &str) {
        self.violation(message.into());
        self.fault_code = 6;
        self.reply(0xdb, vec![self.fault_code]);
    }

    pub(super) fn image_data(&mut self, frame: &Frame) {
        let Some(page) = self.job.as_mut().and_then(|job| job.page.as_mut()) else {
            return self.image_error("image strip outside a page");
        };
        let Some([hi, lo, compressed @ ..]) = frame.data.get(..) else {
            return self.image_error("strip index missing");
        };
        if u16::from_be_bytes([*hi, *lo]) != page.strip || page.pending_rows.is_some() {
            return self.image_error("unexpected image strip");
        }
        let stride = page.cols.div_ceil(8);
        // Key 35 bounds raw rows, even when LZO expands an incompressible strip.
        let Some(capacity) = self
            .image_budget
            .and_then(|budget| budget.checked_sub(12))
            .and_then(|raw| raw.checked_div(u32::from(stride)))
        else {
            return self.image_error("missing or unusable whole-image budget");
        };
        let remaining = page.rows.saturating_sub(page.next);
        let rows = remaining.min(self.profile.cached_rows);
        let rows = usize::from(rows.min(u16::try_from(capacity).unwrap_or(u16::MAX)));
        let reserved = page.last_data_reply == Some((page.strip, 2));
        if !reserved && rows > usize::from(page.available_rows) {
            return self.image_error("strip exceeds the last reported free cache");
        }
        if rows == 0 {
            return self.image_error("image strip past the end of the page");
        }
        match decompress(compressed, rows * usize::from(stride)) {
            Ok(raw) => page.pending_rows = Some(raw),
            Err(_) => {
                return self.image_error("invalid compressed image or wrong decompressed length");
            }
        }
        if matches!(self.fault, Some(Fault::DisconnectBlock { after_pages }) if self.pages.len() == after_pages)
        {
            self.disconnected = true;
        }
        #[cfg(test)]
        match self.fault {
            Some(Fault::UnsolicitedAck) => self.confirm_strip(),
            Some(Fault::SilenceAfterBlock(n)) if n == page.strip => self.silent = true,
            Some(Fault::NoticeMidPage) => {
                self.fault_code = 7;
                self.reply(0xdb, vec![7]);
            }
            _ => {}
        }
    }

    pub(super) fn image_check(&mut self, frame: &Frame) {
        let Some(page) = self.job.as_mut().and_then(|job| job.page.as_mut()) else {
            return self.image_error("image check outside a page");
        };
        let [hi, lo] = frame.data.as_slice() else {
            return self.image_error("missing strip acknowledgement index");
        };
        let index = u16::from_be_bytes([*hi, *lo]);
        if let Some((last, result)) = page.last_data_reply
            && index == last
            && (index != page.strip || page.pending_rows.is_none())
        {
            return self.strip_status(last, result, 0);
        }
        if index != page.strip {
            return self.image_error("incorrect strip acknowledgement index");
        }
        self.confirm_strip();
    }

    fn confirm_strip(&mut self) {
        let Some(page) = self.job.as_mut().and_then(|job| job.page.as_mut()) else {
            return self.image_error("image acknowledgement outside a page");
        };
        let strip = page.strip;
        #[cfg(test)]
        if self.fault == Some(Fault::DelayedAck) && self.checks < 2 {
            self.checks += 1;
            return self.strip_status(strip, if self.checks == 1 { 3 } else { 0 }, 0);
        }
        #[cfg(test)]
        match self.fault {
            Some(Fault::OverheatAck) => {
                self.fault_code = 7;
                return self.strip_status(strip, 1, 7);
            }
            Some(Fault::FutureAck) => return self.strip_status(u16::MAX, 1, 0),
            Some(Fault::ShortAck) => return self.reply(0x88, vec![0, 0, 1]),
            Some(Fault::WrongAck) => return self.reply(0x7e, vec![3, 2]),
            _ => {}
        }
        let Some(raw) = page.pending_rows.take() else {
            return self.image_error("image check before a complete strip");
        };
        #[cfg(test)]
        let retry = {
            self.checks = self.checks.saturating_add(1);
            self.fault == Some(Fault::RejectEveryBlock)
                || (matches!(
                    self.fault,
                    Some(Fault::RejectBlockOnce | Fault::SplitNegativeAck)
                ) && self.checks == 1)
        };
        #[cfg(not(test))]
        let retry = false;
        if !retry {
            let stride = usize::from(page.cols.div_ceil(8));
            if stride == 0 {
                return self.image_error("zero-width image strip");
            }
            for row in raw.chunks_exact(stride) {
                let index = usize::from(page.next);
                let Some((dst, received)) =
                    page.image.get_mut(index).zip(page.received.get_mut(index))
                else {
                    return self.image_error("strip exceeds declared page height");
                };
                if dst.len() != row.len() {
                    return self.image_error("incorrect strip stride");
                }
                dst.copy_from_slice(row);
                *received = true;
                page.next = page.next.saturating_add(1);
            }
            self.buffered = self
                .buffered
                .saturating_add(u32::from(page.next.saturating_sub(page.batch_start)));
            page.batch_start = page.next;
            page.strip = page.strip.saturating_add(1);
        }
        #[cfg(test)]
        if retry {
            self.rejected.push((self.log.len(), strip..=strip));
        }
        let outcome = if retry { 2 } else { 1 };
        page.last_data_reply = Some((strip, outcome));
        #[cfg(test)]
        if self.fault == Some(Fault::DropPositiveAck) && strip == 0 && !retry {
            return;
        }
        self.strip_status(strip, outcome, 0);
    }

    fn strip_status(&mut self, strip: u16, status: u8, error: u8) {
        let [hi, lo] = strip.to_be_bytes();
        let [ch, cl] = self.job_printed.to_be_bytes();
        let free = self
            .profile
            .cached_rows
            .saturating_sub(u16::try_from(self.buffered).unwrap_or(u16::MAX));
        #[cfg(test)]
        let free = if self.fault == Some(Fault::RejectBlockOnce) && status == 2 {
            0 // This rejected strip retains its slot.
        } else {
            free
        };
        if let Some(page) = self.job.as_mut().and_then(|job| job.page.as_mut()) {
            page.available_rows = free;
        }
        let [fh, fl] = free.to_be_bytes();
        let data = vec![hi, lo, status, ch, cl, 0, 0, fh, fl, error, 0];
        #[cfg(test)]
        if status == 2 && self.fault == Some(Fault::SplitNegativeAck) {
            self.reply(0x88, data);
            let [fh, fl] = free.saturating_sub(1).to_be_bytes();
            return self.reply(0x88, vec![hi, lo, status, ch, cl, 0, 0, fh, fl, error, 0]);
        }
        if status == 2 && self.profile.repeats_resend_request {
            let mut note = Frame::new(0x88, data.clone()).encode();
            note.extend(Frame::new(0x88, data).encode());
            self.outbox.push_back((note, false));
        } else {
            self.reply(0x88, data);
        }
    }
}
