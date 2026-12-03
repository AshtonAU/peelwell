//! Bluetooth LE through the printer's `ff00` bridge: writes without response on `ff02`, status
//! on `ff01` and packet credits on `ff03`. On Linux the system's pairing is read before
//! connecting and again after disconnecting, and an unpaired printer that refuses access for
//! want of a bond ends the attempt at once.
use super::credits::{Notifications, Paced};
use crate::link::ble::{BASE_TAIL, Endpoint, Inbox, Peer, Radio, write_limit};
use crate::link::{Error, Wire, pair_manually};
use crate::printers::{self, Model, Vendor};
use btleplug::api::{CharPropFlags, Characteristic, Peripheral as _, WriteType};
use std::collections::BTreeSet;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

const fn assigned(id: u16) -> Uuid {
    Uuid::from_u128(((id as u128) << 96) | BASE_TAIL)
}
const SERVICE: Uuid = assigned(0xff00);
const DATA: Uuid = assigned(0xff01);
const WRITE: Uuid = assigned(0xff02);
const FLOW: Uuid = assigned(0xff03);
pub const PREFIX: &str = "ble:phomemo:";
pub type BleWire = Paced<GattWire>;

/// A supported Phomemo model, from an advertised name.
pub fn model_of(name: &str) -> Option<Model> {
    printers::from_advertised(name).filter(|m| m.vendor == Vendor::Phomemo && m.printable(true))
}

fn channels(all: BTreeSet<Characteristic>) -> Result<(Characteristic, Vec<Characteristic>), Error> {
    let mut write = None;
    let mut notify = Vec::new();
    for c in all.into_iter().filter(|c| c.service_uuid == SERVICE) {
        match c.uuid {
            WRITE if c.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE) => {
                write = Some(c)
            }
            DATA | FLOW if c.properties.contains(CharPropFlags::NOTIFY) => notify.push(c),
            _ => (),
        }
    }
    match write {
        Some(c) if !notify.is_empty() => Ok((c, notify)),
        _ => Err(Error::Link(
            "The printer has no usable ff00 write and notification channels.".into(),
        )),
    }
}

/// Listens until the selected printer advertises, then connects to it and opens its bridge.
pub async fn open(id: &str) -> Result<(Model, BleWire), Error> {
    let id = id
        .strip_prefix(PREFIX)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Link("Choose a Phomemo Bluetooth printer.".into()))?;
    if crate::link::hardware_blocked() {
        return Err(Error::Link(crate::link::HARDWARE_BLOCKED.into()));
    }
    let endpoint = Endpoint::claim(id)?;
    let radio = Radio::open().await?;
    let heard = radio
        .listen(Duration::from_secs(12), Some(id), |name| {
            model_of(name).is_some()
        })
        .await?;
    let model = heard
        .iter()
        .find(|h| h.id == id)
        .and_then(|h| model_of(&h.name))
        .ok_or_else(|| {
            Error::Link("The selected Phomemo printer is no longer advertising.".into())
        })?;
    let peripheral = radio.peripheral(id).await?;
    let peer = Peer::connect(peripheral, endpoint, Duration::from_secs(35)).await?;
    let (write, notify) = match channels(peer.peripheral.characteristics()) {
        Ok(c) => c,
        Err(error) => return Err(peer.setup_error(error).await),
    };
    let mtu = write_limit(peer.peripheral.mtu());
    Ok((
        model,
        Paced::new(GattWire::subscribe(peer, write, &notify).await?, mtu),
    ))
}

/// Writes to the bridge and reads its notifications, tagged by characteristic. After a
/// refusal for want of pairing nothing more is written.
pub struct GattWire {
    peer: Peer,
    refused: bool,
    channel: Characteristic,
    notifications: Inbox,
}

impl GattWire {
    async fn subscribe(
        peer: Peer,
        channel: Characteristic,
        notify: &[Characteristic],
    ) -> Result<Self, Error> {
        // Listen before subscribing: the bridge can grant its first credits as soon as
        // notifications are on.
        let setup = async {
            let stream = peer.peripheral.notifications().await?;
            let inbox = Inbox::listen(
                stream,
                notify.iter().map(|c| (c.service_uuid, c.uuid)).collect(),
            );
            for characteristic in notify {
                peer.peripheral.subscribe(characteristic).await?;
            }
            Ok::<_, btleplug::Error>(inbox)
        };
        let until = tokio::time::Instant::now() + Duration::from_secs(10);
        let notifications = peer
            .setup(until, async {
                setup.await.map_err(|e| peer.pairing.error(e))
            })
            .await?;
        Ok(Self {
            peer,
            refused: false,
            channel,
            notifications,
        })
    }
}

impl Wire for GattWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.refused {
            return Err(Error::PairingRequired);
        }
        self.notifications.check()?;
        let result = timeout(
            Duration::from_secs(10),
            self.peer
                .peripheral
                .write(&self.channel, bytes, WriteType::WithoutResponse),
        )
        .await
        .map_err(|_| Error::Timeout)?
        .map_err(|e| self.peer.pairing.error(e));
        self.refused = matches!(result, Err(Error::PairingRequired));
        result
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.notification(wait).await?.map(|(_, bytes)| bytes))
    }

    async fn close(&mut self) -> Option<String> {
        let warning = self.peer.finish().await;
        if self.refused {
            Some(match warning {
                Some(change) => format!("{} {change}", pair_manually()),
                None => pair_manually().to_owned(),
            })
        } else {
            warning
        }
    }
}

impl Notifications for GattWire {
    async fn notification(&mut self, wait: Duration) -> Result<Option<(bool, Vec<u8>)>, Error> {
        if self.refused {
            return Err(Error::PairingRequired);
        }
        Ok(self
            .notifications
            .recv(wait)
            .await?
            .map(|(uuid, data)| (uuid == FLOW, data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use btleplug::api::ValueNotification;
    use futures::StreamExt;

    fn channel(service_uuid: Uuid, uuid: Uuid, properties: CharPropFlags) -> Characteristic {
        Characteristic {
            uuid,
            service_uuid,
            properties,
            descriptors: Default::default(),
        }
    }

    #[test]
    fn writes_and_notifications_must_share_the_bridge_service() {
        let write = channel(SERVICE, WRITE, CharPropFlags::WRITE_WITHOUT_RESPONSE);
        let status = channel(SERVICE, DATA, CharPropFlags::NOTIFY);
        let credits = channel(SERVICE, FLOW, CharPropFlags::NOTIFY);
        let other = channel(assigned(0xff10), FLOW, CharPropFlags::NOTIFY);
        assert!(channels([write.clone(), other].into()).is_err());
        let (_, selected) = channels([write, status, credits].into()).unwrap();
        assert_eq!(
            selected.iter().map(|c| c.uuid).collect::<Vec<_>>(),
            [DATA, FLOW]
        );
    }

    #[tokio::test]
    async fn a_matching_characteristic_on_another_service_is_ignored() {
        let service = Uuid::from_u128(10);
        let other = Uuid::from_u128(11);
        let uuid = Uuid::from_u128(20);
        let packet = |service_uuid, byte| ValueNotification {
            service_uuid,
            uuid,
            value: vec![byte],
        };
        let stream = futures::stream::iter([packet(other, 8), packet(service, 9)]).boxed();
        let mut inbox = Inbox::listen(stream, vec![(service, uuid)]);
        let next = inbox.recv(Duration::ZERO).await.unwrap();
        assert_eq!(next, Some((uuid, vec![9])));
    }
}
