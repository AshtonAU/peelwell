//! Bluetooth LE through the platform's own stack (BlueZ on Linux, WinRT on Windows, Core
//! Bluetooth on macOS).
//!
//! NIIMBOT printers carry the protocol on one characteristic in a vendor service: writes
//! without response go out on it, and notifications come back on it. Scanning only listens;
//! connecting never pairs.
//!
//! On Linux the system's pairing is read before connecting. An unpaired printer that refuses
//! access for want of authentication or encryption ends the attempt at once, with no retry,
//! and a pairing that changed by the time the link closes is reported as a warning. If
//! BlueZ can't report the pairing, setup stops before connecting.
pub use crate::link::ble::Radio;
#[cfg(test)]
use crate::link::ble::{CONNECT_TRIES, connect_with_retries};
use crate::link::ble::{Endpoint, Inbox, Peer, transport, write_limit};
use std::time::Duration;

use btleplug::api::{Characteristic, Peripheral as _, WriteType};
use tokio::time::timeout;
use uuid::Uuid;

use super::{Error, Wire};
use crate::link::Error as LinkError;
#[cfg(test)]
use crate::link::pairing::PairingGuard;
use crate::link::pairing::authentication_failure;

/// Peelwell’s choice order when the platform returns several recognised services as a set.
/// The SDK takes its first match in discovery order.
const SERVICES: [Uuid; 3] = [
    Uuid::from_u128(0xE7810A71_73AE_499D_8C15_FAA9AEF0C3F2),
    Uuid::from_u128(0x0000E0FF_3C17_D293_8E48_14FE2E4DA212),
    Uuid::from_u128(0x0000E3E5_0000_1000_8000_00805F9B34FB),
];
/// Either data UUID is valid within a recognised service.
const CHARACTERISTICS: [Uuid; 2] = [
    Uuid::from_u128(0xBEF8D6C9_9C21_4C9E_B632_BD58C1009F9F),
    Uuid::from_u128(0x0000FFE1_0000_1000_8000_00805F9B34FB),
];
impl Radio {
    /// Connects to a device heard earlier and opens its data characteristic.
    pub(crate) async fn connect(
        &self,
        endpoint: Endpoint,
        limit: Duration,
    ) -> Result<BleWire, Error> {
        if crate::link::hardware_blocked() {
            return Err(LinkError::Link(crate::link::HARDWARE_BLOCKED.into()).into());
        }
        let until = tokio::time::Instant::now() + limit;
        let peer = Peer::connect(self.peripheral(&endpoint.id).await?, endpoint, limit).await?;
        let setup = async {
            let characteristics = peer.peripheral.characteristics();
            let data = data_characteristic(&characteristics)
                .ok_or(Error::NotAPrinter(characteristics.len()))?;
            let stream = peer
                .peripheral
                .notifications()
                .await
                .map_err(|e| peer.pairing.error(e))?;
            let notifications = Inbox::listen(stream, vec![(data.service_uuid, data.uuid)]);
            peer.peripheral
                .subscribe(&data)
                .await
                .map_err(|e| peer.pairing.error(e))?;
            Ok::<_, Error>((data, notifications))
        };
        let (data, notifications) = peer.setup(until, setup).await?;
        let write_limit = write_limit(peer.peripheral.mtu());
        Ok(BleWire {
            peer,
            refused: false,
            data,
            notifications,
            write_limit,
        })
    }
}

/// Match the service and data UUIDs accepted by the vendor's discovery callbacks.
fn data_characteristic(all: &std::collections::BTreeSet<Characteristic>) -> Option<Characteristic> {
    for service in SERVICES {
        for wanted in CHARACTERISTICS {
            if let Some(c) = all
                .iter()
                .find(|c| c.service_uuid == service && c.uuid == wanted)
            {
                return Some(c.clone());
            }
        }
    }
    None
}

pub struct BleWire {
    peer: Peer,
    refused: bool,
    data: Characteristic,
    notifications: Inbox,
    write_limit: usize,
}

impl Wire for BleWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        for piece in bytes.chunks(self.write_limit) {
            self.send_with(piece, || {}).await?;
        }
        Ok(())
    }

    async fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> Result<usize, LinkError> {
        if self.refused {
            return Err(LinkError::PairingRequired);
        }
        let piece = &bytes[..bytes.len().min(self.write_limit)];
        self.notifications.check()?;
        submitted();
        let written = timeout(
            Duration::from_secs(5),
            self.peer
                .peripheral
                .write(&self.data, piece, WriteType::WithoutResponse),
        )
        .await
        .map_err(|_| LinkError::Timeout)?;
        if let Err(e) = written {
            let error = if authentication_failure(&e) {
                self.peer.pairing.error(e)
            } else {
                transport(e)
            };
            self.refused = error == LinkError::PairingRequired;
            return Err(error);
        }
        Ok(piece.len())
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        Ok(self.notifications.recv(wait).await?.map(|(_, data)| data))
    }

    async fn close(&mut self) -> Option<String> {
        let warning = self.peer.finish().await;
        match (self.refused, warning) {
            (true, Some(change)) => Some(format!("{} {change}", crate::link::pair_manually())),
            (true, None) => Some(crate::link::pair_manually().to_owned()),
            (false, warning) => warning,
        }
    }

    fn max_write(&self) -> Option<usize> {
        Some(self.write_limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use btleplug::api::CharPropFlags;
    use std::collections::BTreeSet;

    fn ch(service: Uuid, uuid: Uuid, properties: CharPropFlags) -> Characteristic {
        Characteristic {
            uuid,
            service_uuid: service,
            properties,
            descriptors: BTreeSet::new(),
        }
    }

    #[test]
    fn the_known_characteristic_wins_over_a_capable_stranger() {
        let rw = CharPropFlags::NOTIFY | CharPropFlags::WRITE_WITHOUT_RESPONSE;
        let vendor = Uuid::from_u128(0x1234_5678_9ABC_DEF0_1234_5678_9ABC_DEF0);
        let mut all = BTreeSet::new();
        all.insert(ch(vendor, Uuid::from_u128(7), rw));
        all.insert(ch(SERVICES[2], CHARACTERISTICS[1], rw));
        assert_eq!(data_characteristic(&all).unwrap().uuid, CHARACTERISTICS[1]);
    }

    #[test]
    fn two_recognised_services_use_the_platform_independent_preference() {
        let rw = CharPropFlags::NOTIFY | CharPropFlags::WRITE_WITHOUT_RESPONSE;
        let all = BTreeSet::from([
            ch(SERVICES[0], CHARACTERISTICS[0], rw),
            ch(SERVICES[2], CHARACTERISTICS[1], rw),
        ]);
        assert_eq!(data_characteristic(&all).unwrap().service_uuid, SERVICES[0]);
    }

    #[test]
    fn unrecognised_services_and_characteristics_cannot_receive_a_handshake() {
        let rw = CharPropFlags::NOTIFY | CharPropFlags::WRITE_WITHOUT_RESPONSE;
        let standard = Uuid::from_u128(0x0000_180F_0000_1000_8000_0080_5F9B_34FB);
        let vendor = Uuid::from_u128(0xAAAA_0000_0000_0000_0000_0000_0000_0001);
        let mut all = BTreeSet::new();
        all.insert(ch(standard, Uuid::from_u128(1), rw));
        all.insert(ch(vendor, Uuid::from_u128(2), CharPropFlags::NOTIFY));
        assert!(data_characteristic(&all).is_none());
        all.insert(ch(vendor, Uuid::from_u128(3), rw));
        all.insert(ch(vendor, CHARACTERISTICS[0], rw));
        all.insert(ch(SERVICES[0], Uuid::from_u128(4), rw));
        assert!(data_characteristic(&all).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_security_refusal_ends_the_connection_without_a_retry() {
        use std::cell::Cell;
        let refusal_error =
            || btleplug::Error::RuntimeError("org.bluez.Error.AuthenticationFailed".into());
        let other = || btleplug::Error::RuntimeError("le-connection-abort-by-local".into());
        // Only a printer known to be unpaired stops at the first refusal.
        let cases = [
            (
                PairingGuard::seen(false),
                true,
                1,
                Some(LinkError::PairingRequired),
            ),
            (PairingGuard::seen(true), true, CONNECT_TRIES, None),
            (PairingGuard::unknown(), true, CONNECT_TRIES, None),
            (PairingGuard::seen(false), false, CONNECT_TRIES, None),
        ];
        for (pairing, security, attempts, expected) in cases {
            let tries = Cell::new(0);

            let result = connect_with_retries(
                tokio::time::Instant::now() + Duration::from_secs(35),
                || std::future::ready(Ok(false)),
                || {
                    tries.set(tries.get() + 1);
                    let e = if security { refusal_error() } else { other() };
                    std::future::ready(Err(e))
                },
                &pairing,
            )
            .await;
            let error = result.unwrap_err();
            assert_eq!(tries.get(), attempts, "{error:?}");

            match expected {
                Some(e) => assert_eq!(error, e),
                None => assert_ne!(error, LinkError::PairingRequired),
            }
        }
        assert!(
            LinkError::PairingRequired
                .to_string()
                .contains("system's Bluetooth settings")
        );
    }

    #[test]
    fn the_write_size_follows_the_mtu_and_never_drops_below_the_default() {
        assert_eq!(write_limit(23), 20);
        assert_eq!(write_limit(0), 20);
        assert_eq!(write_limit(185), 182);
        assert_eq!(write_limit(517), 514);
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;
    use crate::niimbot::{
        Rows,
        frame::Frame,
        request::Density,
        session::{Job, Routine, Session},
        simulated::SimulatedPrinter,
    };
    use btleplug::api::ValueNotification;
    use futures::StreamExt;
    use tokio::sync::broadcast;

    struct Adapter {
        printer: SimulatedPrinter,
        radio: broadcast::Sender<ValueNotification>,
        inbox: Inbox,
        burst: usize,
        at: u8,
        strips: usize,
    }

    impl Adapter {
        fn new(at: u8, burst: usize) -> Self {
            // Match the native Windows/macOS broadcast capacity. This receiver fails
            // the test on lag so loss before the application inbox cannot hide a fault.
            let (radio, rx) = broadcast::channel(16);
            let stream = futures::stream::unfold(rx, |mut rx| async move {
                match rx.recv().await {
                    Ok(n) => Some((n, rx)),
                    Err(broadcast::error::RecvError::Closed) => None,
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        panic!("backend dropped {n} notifications")
                    }
                }
            })
            .boxed();
            let inbox = Inbox::listen(stream, vec![(SERVICES[0], CHARACTERISTICS[0])]);
            Self {
                printer: SimulatedPrinter::new("M3", Routine::WholeImage),
                radio,
                inbox,
                burst,
                at,
                strips: 0,
            }
        }

        async fn notify(&self, value: Vec<u8>) {
            let packet = ValueNotification {
                service_uuid: SERVICES[0],
                uuid: CHARACTERISTICS[0],
                value,
            };
            if self.radio.send(packet).is_err() {
                // A full inbox ends its subscription. A transmitter cannot observe this
                // through the characteristic write; the driver must check its own inbox.
                assert!(self.inbox.check().is_err());
            }
            tokio::task::yield_now().await;
        }
    }

    impl Wire for Adapter {
        async fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
            self.inbox.check()?;
            self.printer.send(bytes).await?;
            if let Some(data) = self.printer.drain() {
                self.notify(data).await;
            }
            self.strips += usize::from(bytes.starts_with(&[0x55, 0x55, 0xa7]));
            if bytes.starts_with(&[0x55, 0x55, self.at]) {
                self.notify(Frame::new(0xdb, vec![7]).encode()).await;
                for _ in 0..self.burst {
                    self.notify(Frame::new(0x4a, vec![2]).encode()).await;
                }
            }
            Ok(())
        }

        async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, LinkError> {
            let packet = self.inbox.recv(wait).await?.map(|(_, bytes)| bytes);
            if packet.as_deref() == Some(Frame::new(0xdb, vec![7]).encode().as_slice()) {
                // The simulated peripheral must retain its overheating condition through F3.
                self.printer.fault_notice(7);
            }
            Ok(packet)
        }

        async fn close(&mut self) -> Option<String> {
            self.printer.close().await
        }
        fn max_write(&self) -> Option<usize> {
            Some(20)
        }
    }

    async fn interrupted(at: u8, burst: usize) -> (Adapter, Error) {
        let mut session = Session::new(Adapter::new(at, burst));
        let id = session.identify().await.unwrap();
        let rows = Rows {
            width: 472,
            rows: vec![vec![0x55; 59]; 236],
        };
        let job = Job {
            rows: &rows,
            copies: 1,
            density: Density::for_model(3, "M3").unwrap(),
            label_type: 1,
            head_dots: 850,
            fast: false,
        };
        let error = session.print(&id, &job).await.unwrap_err();
        assert!(error.dispatched);
        (session.into_wire(), error.error)
    }

    #[tokio::test(start_paused = true)]
    async fn a_notification_during_the_exposure_save_prevents_bluetooth_submission() {
        let adapter = Adapter::new(0xff, 0);
        let radio = adapter.radio.clone();
        let mut control = crate::niimbot::session::PrintControl::new(|_| {});
        control.set_checkpoint(move |counts| {
            if counts.pending != 0 {
                radio
                    .send(ValueNotification {
                        service_uuid: SERVICES[0],
                        uuid: CHARACTERISTICS[0],
                        value: Frame::new(0xdb, vec![7]).encode(),
                    })
                    .unwrap();
            }
            Ok(())
        });
        let mut session = Session::new(adapter);
        let id = session.identify().await.unwrap();
        session.set_print_control(Some(control));
        let rows = Rows {
            width: 8,
            rows: vec![vec![0xaa]],
        };
        let job = Job {
            rows: &rows,
            copies: 1,
            density: Density::for_model(3, "M3").unwrap(),
            label_type: 1,
            head_dots: 850,
            fast: false,
        };
        let failure = session.print(&id, &job).await.unwrap_err();
        assert_eq!(
            failure.error,
            Error::Printer(crate::niimbot::PrinterFault(7))
        );
        assert!(!failure.dispatched);
        let adapter = session.into_wire();
        assert_eq!(adapter.strips, 0);
        assert!(adapter.printer.ended);
    }

    #[tokio::test(start_paused = true)]
    async fn a_fault_burst_during_a_paced_strip_cannot_be_evicted_into_success() {
        for burst in [32, 256] {
            let (adapter, error) = interrupted(0xa7, burst).await;
            if burst == 32 {
                assert!(
                    matches!(error, Error::Printer(super::super::PrinterFault(7))),
                    "{error:?}"
                );
            } else {
                assert!(
                    matches!(error, Error::Transport(LinkError::Link(ref text)) if text == crate::diag!("printer.protocol.link.notification_loss")),
                    "{error:?}"
                );
            }
            assert_eq!(adapter.strips, 1);
            assert_eq!(adapter.printer.printed(), 0);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_overflow_supersedes_a_final_positive_already_in_the_notification_inbox() {
        let (adapter, error) = interrupted(0xf3, 256).await;
        assert!(
            matches!(error, Error::Transport(LinkError::Link(ref detail)) if detail == crate::diag!("printer.protocol.link.notification_loss"))
        );
        assert_eq!(adapter.printer.printed(), 1);
        assert_eq!(
            adapter.printer.log.iter().filter(|f| f.op == 0xf3).count(),
            1
        );
        assert!(adapter.printer.log.iter().all(|f| f.op != 0xda));
    }
}
