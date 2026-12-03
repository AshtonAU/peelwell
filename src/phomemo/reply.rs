use crate::Media;

#[derive(Default, Debug)]
pub struct Status {
    pub battery: Option<u8>,
    pub firmware: Option<String>,
    pub serial: Option<String>,
    pub media: Option<Media>,
    lid_closed: bool,
    paper_present: bool,
    temperature_ok: bool,
}

impl Status {
    pub(super) fn ready(&self) -> Result<(), String> {
        if !self.lid_closed {
            return Err("Close the printer lid.".into());
        }
        if !self.paper_present {
            return Err("The printer is out of paper.".into());
        }
        if !self.temperature_ok {
            return Err("The printhead is overheated.".into());
        }
        Ok(())
    }

    pub(super) fn tspl(
        firmware: String,
        serial: String,
        lid_closed: bool,
        paper_present: bool,
        temperature_ok: bool,
    ) -> Self {
        Self {
            firmware: Some(firmware),
            serial: Some(serial),
            lid_closed,
            paper_present,
            temperature_ok,
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub(super) struct Stream(Vec<u8>);

impl Stream {
    pub(super) fn at_boundary(&self) -> bool {
        self.0.is_empty()
    }

    /// Hold a coalesced notification until its last frame is complete: a fault
    /// split after a completion byte must still be checked before confirming a page.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        if self.0.len().saturating_add(bytes.len()) > 8192 {
            return Err("Oversized printer status notification.".into());
        }
        self.0.extend(bytes);
        let mut pos = 0;
        let mut frames = Vec::new();
        while pos < self.0.len() {
            let rest = &self.0[pos..];
            if rest[0] != 0x1a {
                return Err("Invalid printer status prefix.".into());
            }
            let Some(&kind) = rest.get(1) else {
                return Ok(Vec::new());
            };
            let size = match kind {
                0x07 | 0x31 | 0x15 => 5,
                0x08 => 17,
                0x03..=0x06 | 0x09 | 0x0b | 0x0c | 0x0e | 0x0f | 0x17 | 0x1d | 0x36 => 3,
                _ => return Err(format!("Unknown printer status {kind:#04x}.")),
            };
            if rest.len() < size {
                return Ok(Vec::new());
            }
            frames.push(rest[..size].to_vec());
            pos += size;
        }
        self.0.clear();
        Ok(frames)
    }
}

#[derive(Default)]
pub(super) struct Frames(Stream);

const HEAD_COOL: u8 = 0xa8;
const HEAD_OVERHEATED: u8 = 0xa9;
const LID_CLOSED: u8 = 0x98;
const LID_OPEN: u8 = 0x99;
const PAPER_PRESENT: u8 = 0x89;
const PAPER_EMPTY: u8 = 0x88;
const LOW_BATTERY_PERCENT: [u8; 3] = [10, 5, 3];

impl Frames {
    pub(super) fn receive(&mut self, bytes: &[u8], status: &mut Status) -> Result<Vec<u8>, String> {
        let mut kinds = Vec::new();
        for rest in self.0.feed(bytes)? {
            let kind = rest[1];
            let value = rest[2];
            match (kind, value) {
                (3, HEAD_COOL) => status.temperature_ok = true,
                (3, HEAD_OVERHEATED) => return Err("The printhead is overheated.".into()),
                (4, 0..=100) => status.battery = Some(value),
                (4, 0xa1..=0xa3) => {
                    status.battery = Some(LOW_BATTERY_PERCENT[usize::from(value - 0xa1)])
                }
                (4, _) => status.battery = None,
                (5, LID_CLOSED) => status.lid_closed = true,
                (5, LID_OPEN) => return Err("Close the printer lid.".into()),
                (6, PAPER_PRESENT) => status.paper_present = true,
                (6, PAPER_EMPTY) => return Err("The printer is out of paper.".into()),
                (7, _) => status.firmware = Some(format!("{}.{}.{}", value, rest[3], rest[4])),
                (8, _) => {
                    status.serial = Some(
                        std::str::from_utf8(&rest[2..])
                            .map_err(|_| "Invalid serial number.")?
                            .into(),
                    )
                }
                (0x0b, 0xb8) => return Err("The print was cancelled.".into()),
                (0x0c, _) => {
                    status.media = Some(match value {
                        0x0a => Media::Gap,
                        0x0b => Media::Continuous,
                        0x26 => Media::BlackMark,
                        _ => return Err("Unknown loaded media type.".into()),
                    })
                }
                (0x0f, 0x0c) | (0x09 | 0x0e | 0x15 | 0x17 | 0x1d | 0x31 | 0x36, _) => {}
                _ => {
                    return Err(format!(
                        "Unrecognised printer status {kind:#04x}/{value:#04x}."
                    ));
                }
            }
            kinds.push(kind);
        }
        Ok(kinds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_and_joined_status_is_checked_in_full() {
        let mut frames = Frames::default();
        let mut status = Status::default();
        assert!(frames.receive(&[0x1a], &mut status).unwrap().is_empty());
        assert!(
            frames
                .receive(&[0x05, 0x98, 0x1a, 0x04, 0xa2, 0x1a, 0x07, 1], &mut status)
                .unwrap()
                .is_empty()
        );
        assert_eq!(frames.receive(&[2, 3], &mut status).unwrap(), [5, 4, 7]);
        assert!(status.lid_closed);
        assert_eq!(status.firmware.as_deref(), Some("1.2.3"));
        assert_eq!(status.battery, Some(5));
        assert!(
            frames
                .receive(&[0x1a, 0x0f, 0x0c, 0x1a, 5, 0x99], &mut status)
                .is_err()
        );
    }
}

#[test]
fn status_is_independent_of_notification_boundaries() {
    for kind in 0..=255 {
        for len in 0..=17 {
            let mut bytes = vec![0x1a, kind];
            bytes.extend((0..len).map(|n: u8| n.wrapping_mul(kind)));
            let all = Stream::default().feed(&bytes);
            for split in 0..=bytes.len() {
                let mut decoder = Stream::default();
                let parts = decoder.feed(&bytes[..split]).and_then(|mut first| {
                    first.extend(decoder.feed(&bytes[split..])?);
                    Ok(first)
                });
                assert_eq!(parts, all);
            }
        }
    }
}
