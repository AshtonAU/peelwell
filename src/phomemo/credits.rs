//! The BLE bridge grants packets in credits and negotiates a separate write length.
use crate::link::{Error, Wire};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Whether a packet came from the ff03 bridge characteristic, and its payload.
/// ff01 carries status data only. Some printers also put status on ff03.
pub trait Notifications: Wire {
    fn notification(
        &mut self,
        wait: Duration,
    ) -> impl Future<Output = Result<Option<(bool, Vec<u8>)>, Error>>;
}

pub struct Paced<W> {
    raw: W,
    max_payload: usize,
    packet_size: usize,
    credits: u32,
    per_credit: u8,
    used: u8,
    pending: VecDeque<Vec<u8>>,
    streams: [super::reply::Stream; 2],
}

impl<W: Notifications> Paced<W> {
    pub fn new(raw: W, mtu_payload: usize) -> Self {
        Self {
            raw,
            max_payload: mtu_payload.max(1),
            packet_size: 20,
            credits: 1,
            per_credit: 1,
            used: 0,
            pending: VecDeque::new(),
            streams: Default::default(),
        }
    }

    fn update_ratio(&mut self, count: u8) -> Result<(), Error> {
        if count == 0 {
            return Err(Error::Link("Invalid packets per BLE credit.".into()));
        }
        if self.used > 0 && self.per_credit != count {
            // Consume the partly used credit under the old limit.
            self.credits -= 1;
            self.used = 0;
        }
        self.per_credit = count;
        Ok(())
    }

    fn accept(&mut self, flow: bool, bytes: Vec<u8>) -> Result<Option<Vec<u8>>, Error> {
        let stream = &mut self.streams[usize::from(flow)];
        if flow && matches!(bytes.first(), Some(1 | 2)) {
            if !stream.at_boundary() {
                return Err(Error::Link(
                    "Ambiguous flow packet inside a partial ff03 status.".into(),
                ));
            }
            match bytes.as_slice() {
                [1, add] => self.credits = self.credits.saturating_add(u32::from(*add)),
                [2, size] | [2, size, 0] if *size > 0 => self.packet_size = usize::from(*size),
                _ => return Err(Error::Link("Invalid BLE bridge notification.".into())),
            }
            return Ok(None);
        }
        if stream.at_boundary() && bytes.first() != Some(&0x1a) {
            return Ok(Some(bytes));
        }
        let frames = stream.feed(&bytes).map_err(Error::Link)?;
        let mut data = Vec::new();
        for frame in frames {
            if frame[1] == 0x36 {
                self.update_ratio(frame[2])?;
            } else {
                data.extend(frame);
            }
        }
        Ok((!data.is_empty()).then_some(data))
    }

    #[cfg(test)]
    pub(super) fn inner(&self) -> &W {
        &self.raw
    }
}

impl<W: Notifications> Paced<W> {
    async fn transfer(
        &mut self,
        mut bytes: &[u8],
        page: Option<crate::link::PageStatus>,
    ) -> Result<(), Error> {
        let mut status = super::reply::Status::default();
        let mut frames = super::reply::Frames::default();
        while !bytes.is_empty() {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(Error::Timeout);
                }
                // Process already-delivered faults and smaller write limits before using
                // any outstanding credits. A partial status could contain a stop signal.
                let must_wait = self.credits == 0 || self.streams.iter().any(|s| !s.at_boundary());
                let wait = if must_wait { left } else { Duration::ZERO };
                let Some((flow, packet)) = self.raw.notification(wait).await? else {
                    if must_wait {
                        return Err(Error::Timeout);
                    }
                    break;
                };
                if let Some(packet) = self.accept(flow, packet)? {
                    if page == Some(crate::link::PageStatus::Framed) {
                        let kinds = frames.receive(&packet, &mut status).map_err(Error::Link)?;
                        if kinds.contains(&0x0f) {
                            return Err(Error::Link(
                                "Unexpected completion before the end of the page.".into(),
                            ));
                        }
                    } else if page == Some(crate::link::PageStatus::Silent) {
                        return Err(Error::Link(
                            "Unexpected shipping printer status during the page.".into(),
                        ));
                    }
                    if self.pending.len() >= 128 {
                        return Err(Error::Link(
                            "Too many notifications while waiting for BLE credits.".into(),
                        ));
                    }
                    self.pending.push_back(packet);
                }
            }
            let size = bytes.len().min(self.max_payload).min(self.packet_size);
            self.raw.send(&bytes[..size]).await?;
            bytes = &bytes[size..];
            self.used += 1;
            if self.used == self.per_credit {
                self.used = 0;
                self.credits -= 1;
            }
        }
        Ok(())
    }
}

impl<W: Notifications> Wire for Paced<W> {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.transfer(bytes, None).await
    }

    async fn send_page(
        &mut self,
        bytes: &[u8],
        status: crate::link::PageStatus,
    ) -> Result<(), Error> {
        self.transfer(bytes, Some(status)).await
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        if let Some(packet) = self.pending.pop_front() {
            return Ok(Some(packet));
        }
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let next = if left.is_zero() {
                None
            } else {
                self.raw.notification(left).await?
            };
            let Some((flow, packet)) = next else {
                return if self.streams.iter().any(|s| !s.at_boundary()) {
                    Err(Error::Link("Truncated printer status.".into()))
                } else {
                    Ok(None)
                };
            };
            if let Some(data) = self.accept(flow, packet)? {
                return Ok(Some(data));
            }
        }
    }

    async fn close(&mut self) -> Option<String> {
        self.raw.close().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Bridge {
        writes: Vec<usize>,
        replies: VecDeque<Vec<u8>>,
    }
    impl Wire for Bridge {
        async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
            self.writes.push(bytes.len());
            Ok(())
        }
        async fn recv(&mut self, _: Duration) -> Result<Option<Vec<u8>>, Error> {
            Ok(self.replies.pop_front())
        }
        async fn close(&mut self) -> Option<String> {
            None
        }
    }

    impl Notifications for Bridge {
        async fn notification(&mut self, wait: Duration) -> Result<Option<(bool, Vec<u8>)>, Error> {
            if self.writes.is_empty() {
                return Ok(None);
            }
            Ok(self.recv(wait).await?.map(|bytes| (true, bytes)))
        }
    }

    #[tokio::test]
    async fn packet_caps_and_grants_are_applied_independently() {
        let bridge = Bridge {
            replies: VecDeque::from([vec![2, 64, 0], vec![0x1a, 0x36, 1], vec![1, 1]]),
            ..Bridge::default()
        };
        let mut paced = Paced::new(bridge, 23);
        // One initial packet then one packet from the reported credit.
        assert_eq!(paced.send(&[0; 150]).await, Err(Error::Timeout));
        assert_eq!(paced.raw.writes, [20, 23]);
    }

    #[tokio::test]
    async fn fragmented_fault_during_credit_wait_stops_the_stream() {
        let bridge = Bridge {
            replies: VecDeque::from([vec![0x1a, 5], vec![0x99], vec![1, 1]]),
            ..Bridge::default()
        };
        let mut paced = Paced::new(bridge, 64);
        let mut page = vec![0; 128];
        page[..3].copy_from_slice(&[0x1f, 0x11, 0x0a]);
        assert!(
            paced
                .send_page(&page, crate::link::PageStatus::Framed)
                .await
                .unwrap_err()
                .to_string()
                .contains("lid")
        );
        assert_eq!(paced.raw.writes, [20]);
    }
    #[test]
    fn split_status_data_cannot_grant_packets_and_mixed_notifications_keep_every_status() {
        let mut paced = Paced::new(Bridge::default(), 64);
        assert_eq!(paced.accept(false, vec![0x1a, 7, 2]).unwrap(), None);
        assert_eq!(paced.accept(true, vec![1, 3]).unwrap(), None);
        assert_eq!(
            paced.accept(false, vec![1, 12]).unwrap(),
            Some(vec![0x1a, 7, 2, 1, 12])
        );
        assert_eq!(paced.credits, 4);
        assert_eq!(
            paced
                .accept(true, vec![0x1a, 5, 0x98, 0x1a, 0x36, 1, 0x1a, 3, 0xa8])
                .unwrap(),
            Some(vec![0x1a, 5, 0x98, 0x1a, 3, 0xa8])
        );
        assert_eq!(paced.per_credit, 1);
        assert_eq!(paced.accept(true, vec![0x1a, 7, 3]).unwrap(), None);
        assert!(paced.accept(true, vec![1, 75]).is_err());
        assert_eq!(paced.credits, 4);
    }

    #[test]
    fn malformed_grants_and_packet_limits_are_refused() {
        for bad in [
            vec![1],
            vec![1, 2, 1],
            vec![2, 0],
            vec![2, 0, 0],
            vec![2, 10, 54],
            vec![0x1a, 0x36, 0],
        ] {
            let mut paced = Paced::new(Bridge::default(), 64);
            assert!(paced.accept(true, bad).is_err());
            assert_eq!(paced.credits, 1);
        }
    }
}
