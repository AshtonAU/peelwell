//! A streaming receiver for tests and the simulator session. The receiver's packet
//! allowance is independent of the sender's, just as it would be on the printer.
use super::credits::Paced;
use crate::{
    Mask, Media,
    link::{Error, Wire},
    printers::{Direction, Model},
};
use std::{collections::VecDeque, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    Lid,
    LidAfterFirst,
    Paper,
    Overheat,
    Cancel,
    Timeout,
}

pub struct Simulated(Paced<Receiver>);

impl Simulated {
    pub fn new(model: Model, fault: Fault) -> Self {
        Self::with_media(model, fault, Media::Gap)
    }

    pub fn with_media(model: Model, fault: Fault, media: Media) -> Self {
        Self(Paced::new(Receiver::new(model, fault, media), 64))
    }
}

impl Wire for Simulated {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.0.send(bytes).await
    }
    async fn send_page(
        &mut self,
        bytes: &[u8],
        status: crate::link::PageStatus,
    ) -> Result<(), Error> {
        self.0.send_page(bytes, status).await
    }
    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        self.0.recv(wait).await
    }
    async fn close(&mut self) -> Option<String> {
        self.0.close().await
    }
}

struct Receiver {
    model: Model,
    fault: Fault,
    media: Media,
    packets_left: u8,
    dropped: usize,
    incoming: Vec<u8>,
    outgoing: VecDeque<Vec<u8>>,
    last_image: Option<Mask>,
    pages: u32,
    printing: bool,
    density: Option<u8>,
    configured_media: Option<Media>,
    fault_sent: bool,
    feed: Option<u8>,
}

impl Receiver {
    fn new(model: Model, fault: Fault, media: Media) -> Self {
        Self {
            model,
            fault,
            media,
            packets_left: 1,
            dropped: 0,
            incoming: Vec::new(),
            outgoing: VecDeque::from([vec![2, 32, 0]]),
            last_image: None,
            pages: 0,
            printing: false,
            density: None,
            configured_media: None,
            fault_sent: false,
            feed: None,
        }
    }

    fn serial(&self) -> String {
        let prefix = match self.model.name {
            "M110" => "Q002",
            "M120" => "Q009",
            "M220" => "Q054",
            "D30" => "MIHP",
            "D35" => "Q126",
            "PM-241-BT" => "Q103",
            _ => "XXXX",
        };
        format!("{prefix}SIM00000001")
    }

    fn binary_status(&self, query: u8) -> Option<Vec<u8>> {
        let mut out = vec![0x1a];
        match query {
            0x07 => out.extend([7, 1, 3, 2]),
            0x08 => out.extend([4, 85]),
            0x09 => {
                out.push(8);
                out.extend(self.serial().bytes());
            }
            0x12 if self.fault == Fault::LidAfterFirst && self.pages > 0 => out.extend([5, 0x99]),
            0x12 => out.extend([5, 0x98]),
            0x13 => out.extend([3, 0xa8]),
            0x11 => out.extend([6, 0x89]),
            0x19 => out.extend([
                0x0c,
                match self.media {
                    Media::Gap => 0x0a,
                    Media::BlackMark => 0x26,
                    Media::Continuous => 0x0b,
                    Media::Transparent => 0xff,
                },
            ]),
            _ => return None,
        }
        Some(out)
    }

    fn report_fault(&mut self) {
        if self.fault_sent {
            return;
        }
        let (kind, value) = match self.fault {
            Fault::Lid => (5, 0x99),
            Fault::Paper => (6, 0x88),
            Fault::Overheat => (3, 0xa9),
            Fault::Cancel => (0x0b, 0xb8),
            Fault::Timeout | Fault::None | Fault::LidAfterFirst => return,
        };
        self.fault_sent = true;
        self.outgoing.push_back(vec![0x1a, kind, value]);
    }

    fn finish(&mut self) {
        self.pages += 1;
        self.printing = true;
        if !self.model.shipping() {
            if matches!(self.fault, Fault::None | Fault::LidAfterFirst) {
                self.outgoing.push_back(vec![0x1a, 0x0f, 0x0c]);
            } else {
                self.report_fault();
            }
        }
    }

    fn capture(
        &mut self,
        start: usize,
        stride: usize,
        rows: usize,
        inverted: bool,
    ) -> Result<usize, Error> {
        if stride == 0
            || stride > self.model.head_dots.div_ceil(8) as usize
            || !(1..=u16::MAX as usize).contains(&rows)
        {
            return Err(bad());
        }
        let end = start + stride * rows;
        let Some(payload) = self.incoming.get(start..end) else {
            return Ok(0);
        };
        let mut bits = payload.to_vec();
        if inverted {
            for b in &mut bits {
                *b = !*b;
            }
        }
        self.last_image = Some(Mask {
            dpi: self.model.dpi,
            width: u32::try_from(stride * 8).map_err(|_| bad())?,
            height: u32::try_from(rows).map_err(|_| bad())?,
            bits,
        });
        Ok(end)
    }

    /// Consume exactly one command, or zero while its length-delimited body is arriving.
    fn binary(&mut self) -> Result<usize, Error> {
        let data = &self.incoming;
        if data.len() < 3 && !data.starts_with(&[0x1b, 0x40]) {
            return Ok(0);
        }
        if let [0x1f, 0x11, query, ..] = data.as_slice()
            && let Some(status) = self.binary_status(*query)
        {
            self.outgoing.push_back(status);
            return Ok(3);
        }
        match data.as_slice() {
            [0x1f, 0x11, media @ (0x0a | 0x0b | 0x26), ..] => {
                self.configured_media = Some(match *media {
                    0x0a => Media::Gap,
                    0x0b => Media::Continuous,
                    _ => Media::BlackMark,
                });
                Ok(3)
            }
            [0x1f, 0x11, 0x02 | 0x24] | [0x1b, 0x4e, 0x04 | 0x0d] | [0x1f, 0xf0, 3 | 5] => Ok(0),
            [0x1f, 0x11, 0x02, n, ..] | [0x1b, 0x4e, 0x04, n, ..] => {
                self.density = Some(*n);
                Ok(4)
            }
            [0x1b, 0x4e, 0x0d, 5, ..] | [0x1f, 0x11, 0x24, _, ..] => Ok(4),
            [0x1b, 0x40, ..] => Ok(2),
            [0x1d, 0x76, 0x30, ..] if data.len() < 8 => Ok(0),
            [0x1d, 0x76, 0x30, 0, w0, w1, h0, h1, ..] => {
                let stride = u16::from_le_bytes([*w0, *w1]) as usize;
                let rows = u16::from_le_bytes([*h0, *h1]) as usize;
                let used = self.capture(8, stride, rows, false)?;
                if used == 0 {
                    self.report_fault();
                } else if self.model.direction == Direction::Left && self.media == Media::Gap {
                    self.finish();
                }
                Ok(used)
            }
            [0x1f, 0xf0, 5, 0, ..] => Ok(4),
            [0x1f, 0xf0, 3, 0, ..] => {
                self.finish();
                Ok(4)
            }
            [0x1b, 0x64, n, ..] => {
                self.feed = Some(*n);
                self.finish();
                Ok(3)
            }
            _ => Err(bad()),
        }
    }

    fn shipping(&mut self) -> Result<usize, Error> {
        let data = &self.incoming;
        if data.starts_with(b"BITMAP ") {
            let mut commas = data
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == b',')
                .map(|(i, _)| i);
            let Some(end) = commas.nth(4) else {
                return Ok(0);
            };
            let fields: Vec<_> = std::str::from_utf8(&data[7..end])
                .map_err(|_| bad())?
                .split(',')
                .collect();
            let ["0", "0", width, height, "1"] = fields.as_slice() else {
                return Err(bad());
            };
            let width = width.parse().map_err(|_| bad())?;
            let height = height.parse().map_err(|_| bad())?;
            return self.capture(end + 1, width, height, true);
        }
        let Some(end) = data.windows(2).position(|b| b == b"\r\n") else {
            return Ok(0);
        };
        let line = std::str::from_utf8(&data[..end]).map_err(|_| bad())?;
        if let Some(query) = line.strip_prefix("SSS") {
            let val = match query {
                "GETSN" => self.serial(),
                "GETVERSION" => "1.2".into(),
                "GETCAP" => {
                    if self.pages > 0 && matches!(self.fault, Fault::Lid | Fault::LidAfterFirst) {
                        "OPEN"
                    } else {
                        "CLOSED"
                    }
                    .into()
                }
                "GETPAPER" => if self.pages > 0 && self.fault == Fault::Paper {
                    "NO"
                } else {
                    "YES"
                }
                .into(),
                "GETTEMP" => if self.pages > 0 && self.fault == Fault::Overheat {
                    "ALARM"
                } else {
                    "NORMAL"
                }
                .into(),
                "GETPRINTING" if self.pages > 0 && self.fault == Fault::Timeout => {
                    return Ok(end + 2);
                }
                "GETPRINTING"
                    if self.pages > 0
                        && !matches!(self.fault, Fault::None | Fault::LidAfterFirst) =>
                {
                    "PAUSE".into()
                }
                "GETPRINTING" if self.printing => {
                    self.printing = false;
                    "DOING".into()
                }
                "GETPRINTING" => "DONE".into(),
                _ => return Err(bad()),
            };
            self.outgoing
                .push_back(format!("{line}:{val}\r\n").into_bytes());
        } else if line == "PRINT 1,1" {
            if self.last_image.is_none() {
                return Err(bad());
            }
            self.finish();
        } else if let Some(density) = line.strip_prefix("DENSITY ") {
            self.density = Some(density.parse().map_err(|_| bad())?);
        } else {
            match line {
                "BLINE 3 mm,0 mm" => self.configured_media = Some(Media::BlackMark),
                "GAP 3 mm,0 mm" => self.configured_media = Some(Media::Gap),
                "GAP 0 mm,0 mm" => self.configured_media = Some(Media::Continuous),
                "DIRECTION 0,0" | "REFERENCE 0,0" | "SPEED 4" | "CLS" | "" => {}
                _ if line.starts_with("SIZE ") => {}
                _ => return Err(bad()),
            }
        }
        Ok(end + 2)
    }
}

fn bad() -> Error {
    Error::Link("Invalid command in the simulated Phomemo stream.".into())
}

impl super::credits::Notifications for Receiver {
    async fn notification(&mut self, wait: Duration) -> Result<Option<(bool, Vec<u8>)>, Error> {
        Ok(self.recv(wait).await?.map(|packet| (true, packet)))
    }
}

impl Wire for Receiver {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.packets_left == 0 || bytes.len() > 32 {
            self.dropped += bytes.len();
            return Ok(());
        }
        self.packets_left -= 1;
        if self.packets_left == 0 {
            self.outgoing.push_back(vec![1, 2]);
        }
        self.incoming.extend(bytes);
        while !self.incoming.is_empty() {
            let used = if self.model.shipping() {
                self.shipping()?
            } else {
                self.binary()?
            };
            if used == 0 {
                break;
            }
            self.incoming.drain(..used);
        }
        Ok(())
    }
    async fn recv(&mut self, _: Duration) -> Result<Option<Vec<u8>>, Error> {
        let next = self.outgoing.pop_front();
        if let Some(&[1, n]) = next.as_deref() {
            self.packets_left += n;
        }
        Ok(next)
    }
    async fn close(&mut self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phomemo::{catalog, session};
    use crate::{
        PrintMode,
        device::Job,
        printers::{self, Tier},
    };

    fn pattern(model: Model) -> Mask {
        let (width, height) = if model.direction == Direction::Left {
            (325, 17)
        } else {
            (17, 325)
        };
        let mut mask = Mask::blank(width, height);
        mask.dpi = 203;
        for y in 0..height {
            for x in 0..width {
                if (3 * x + 7 * y) % 13 < 3 {
                    mask.rect(x as i32, y as i32, 1, 1, true);
                }
            }
        }
        mask
    }

    fn job(model: Model, mask: &Mask, media: Media) -> Job<'_> {
        Job {
            model,
            media,
            mask,
            copies: 2,
            density: model.density_default,
            offset: Default::default(),
            experimental: true,
            print_mode: PrintMode::Quality,
        }
    }

    #[test]
    fn compact_pages_have_the_expected_command_headers_and_endings() {
        let mut mask = Mask::blank(8, 1);
        mask.dpi = 203;
        mask.rect(0, 0, 1, 1, true);
        for (name, expected) in [
            ("M110", b"\x1f\x11\x0a\x1b\x4e\x04\x06\x1b\x4e\x0d\x05\x1d\x76\x30\x00\x01\x00\x01\x00\x80\x1f\xf0\x05\x00\x1f\xf0\x03\x00".as_slice()),
            ("D30", b"\x1f\x11\x0a\x1f\x11\x02\x02\x1f\x11\x24\x0b\x1b\x40\x1d\x76\x30\x00\x01\x00\x01\x00\x80".as_slice()),
        ] {
            let job = job(printers::named(name).unwrap(), &mask, Media::Gap);
            assert_eq!(crate::phomemo::escpos::page(&job, &mask).unwrap(), expected);
        }
        let shipping = job(printers::named("PM-241-BT").unwrap(), &mask, Media::Gap);
        assert_eq!(
            crate::phomemo::tspl::page(&shipping, &mask).unwrap(),
            b"SIZE 1.001 mm,0.125 mm\r\nGAP 3 mm,0 mm\r\nDIRECTION 0,0\r\nREFERENCE 0,0\r\nDENSITY 8\r\nSPEED 4\r\nCLS\r\nBITMAP 0,0,1,1,1,\x7f\r\nPRINT 1,1\r\n"
        );
    }

    #[tokio::test]
    async fn every_printer_decodes_two_whole_pages_dot_for_dot() {
        for &model in catalog::MODELS
            .iter()
            .filter(|m| m.tier == Tier::Experimental)
        {
            for media in model.media() {
                let mask = pattern(model);
                let job = job(model, &mask, media);
                let mut sim = Simulated::with_media(model, Fault::None, media);
                let status = session::identify(&mut sim, model).await.unwrap();
                assert_eq!(
                    status.serial.as_deref().and_then(catalog::from_advertised),
                    Some(model)
                );
                assert_eq!(sim.0.inner().pages, 0);
                assert_eq!(sim.0.inner().density, None);
                session::print(&mut sim, model, &job, None, None)
                    .await
                    .unwrap();
                let rx = sim.0.inner();
                assert_eq!(rx.dropped, 0);
                assert_eq!(rx.pages, 2);
                assert_eq!(rx.density, Some(job.density));
                assert_eq!(rx.configured_media, Some(media));
                let image = rx.last_image.as_ref().unwrap();
                assert_eq!(image, &job.image().unwrap());
                let left = match model.name {
                    "M110" | "M120" => 183,
                    "M220" => 279,
                    _ => 0,
                };
                let sideways = model.direction == Direction::Left;
                for y in 0..image.height {
                    for x in 0..image.width {
                        let expected = if sideways {
                            mask.ink(mask.width - 1 - y, x)
                        } else {
                            x >= left && mask.ink(x - left, y)
                        };
                        assert_eq!(image.ink(x, y), expected, "{} at {x},{y}", model.name);
                    }
                }
                if sideways && media == Media::Continuous {
                    assert_eq!(rx.feed, Some(23));
                }
            }
        }
    }

    #[tokio::test]
    async fn status_errors_leave_one_uncertain_copy_and_never_send_another() {
        for name in ["M110", "PM-241-BT"] {
            let m = printers::named(name).unwrap();
            let mask = pattern(m);
            for fault in [
                Fault::Lid,
                Fault::Paper,
                Fault::Overheat,
                Fault::Cancel,
                Fault::Timeout,
            ] {
                let mut sim = Simulated::new(m, fault);
                let failure = session::print(&mut sim, m, &job(m, &mask, Media::Gap), None, None)
                    .await
                    .unwrap_err();
                assert!(failure.uncertain);
                // The BLE sender stops at the next credit wait when interrupted mid-raster.
                let finished_page = name == "PM-241-BT" || fault == Fault::Timeout;
                assert_eq!(sim.0.inner().pages, u32::from(finished_page));
            }
        }
    }

    #[tokio::test]
    async fn losing_readiness_between_copies_reports_the_confirmed_count() {
        for name in ["M110", "PM-241-BT"] {
            let m = printers::named(name).unwrap();
            let mask = pattern(m);
            let mut sim = Simulated::new(m, Fault::LidAfterFirst);
            let failure = session::print(&mut sim, m, &job(m, &mask, Media::Gap), None, None)
                .await
                .unwrap_err();
            assert_eq!(
                failure.detail,
                "Close the printer lid. The printer confirmed 1 of 2 copies before the interruption."
            );
            assert!(failure.uncertain);
            assert_eq!(sim.0.inner().pages, 1);
        }
    }

    #[tokio::test]
    async fn narrow_stock_is_centered_to_the_pin_across_m_series_heads() {
        let outputs = tempfile::tempdir().unwrap();
        for name in ["M110", "M120", "M220"] {
            let m = printers::named(name).unwrap();
            for width in [7, 40, m.head_dots - 3, m.head_dots] {
                let mut mask = Mask::blank(width, 1);
                mask.dpi = m.dpi;
                mask.rect(0, 0, 1, 1, true);
                mask.rect(width as i32 - 1, 0, 1, 1, true);
                let job = job(m, &mask, Media::Gap);
                let mut sim = Simulated::new(m, Fault::None);
                session::print(&mut sim, m, &job, None, None).await.unwrap();
                let page = sim.0.inner().last_image.as_ref().unwrap();
                let path = crate::device::virtual_print(&job, outputs.path(), "centering").unwrap();
                let saved = image::open(path).unwrap().to_luma8();
                assert_eq!(saved.dimensions(), (page.width, page.height));
                for (x, y, value) in saved.enumerate_pixels() {
                    assert_eq!(value.0[0], if page.ink(x, y) { 0 } else { 255 });
                }
                let [left, _, right, _] = page.ink_bounds().unwrap();
                assert_eq!(right - left + 1, width);
                assert_eq!(left, (m.head_dots - width) / 2);
                assert!((m.head_dots - 1 - right).abs_diff(left) <= 1);
            }
        }
    }

    #[tokio::test]
    async fn mismatched_live_serial_or_stock_leaves_the_receiver_untouched() {
        let m = printers::named("M110").unwrap();
        let mask = pattern(m);
        for mut sim in [
            Simulated::new(printers::named("M120").unwrap(), Fault::None),
            Simulated::with_media(m, Fault::None, Media::Continuous),
        ] {
            let failure = session::print(&mut sim, m, &job(m, &mask, Media::Gap), None, None)
                .await
                .unwrap_err();
            assert!(!failure.uncertain);
            assert_eq!(sim.0.inner().density, None);
            assert_eq!(sim.0.inner().pages, 0);
        }
    }

    #[tokio::test]
    async fn an_unpaced_sender_loses_its_next_write() {
        let mut receiver = Receiver::new(printers::named("M110").unwrap(), Fault::None, Media::Gap);
        receiver.send(&[0x1f, 0x11, 0x12]).await.unwrap();
        receiver.send(&[0x1f, 0x11, 0x11]).await.unwrap();
        assert_eq!(receiver.dropped, 3);
    }

    #[tokio::test]
    async fn each_numbered_label_goes_out_once_as_prepared() {
        let m = printers::named("M110").unwrap();
        let first = pattern(m);
        let mut second = first.clone();
        second.rect(2, 2, 3, 3, true);
        let job = job(m, &first, Media::Gap);
        let pages = [first.clone(), second.clone()];
        let mut sim = Simulated::new(m, Fault::None);
        session::print(&mut sim, m, &job, Some(&pages), None)
            .await
            .unwrap();
        let rx = sim.0.inner();
        assert_eq!(rx.pages, 2);
        let last = Job {
            mask: &second,
            copies: 1,
            ..job
        };
        assert_eq!(rx.last_image.as_ref().unwrap(), &last.image().unwrap());
        // A list that doesn't match the run is refused before anything is sent.
        let mut sim = Simulated::new(m, Fault::None);
        let refused = session::print(&mut sim, m, &job, Some(&pages[..1]), None)
            .await
            .unwrap_err();
        assert!(!refused.uncertain);
        assert_eq!(sim.0.inner().pages, 0);
    }
}
