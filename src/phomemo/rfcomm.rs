//! SPP client for existing Linux bonds. Listing reads only BlueZ's cached records.
use crate::device::Device;
use crate::link::{Error, Wire};
use crate::printers::{self, Model, Vendor};
use bluer::{
    Address, Session,
    rfcomm::{Profile, ProfileHandle, ReqError, Role, Stream},
};
use futures::StreamExt;
use std::{collections::HashSet, fmt::Display, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};
use uuid::Uuid;

pub use super::RFCOMM_PREFIX as PREFIX;
const SPP: Uuid = Uuid::from_u128(0x00001101_0000_1000_8000_00805f9b34fb);

fn error(e: impl Display) -> Error {
    Error::Link(format!("Bluetooth serial: {e}"))
}

fn eligible(paired: bool, services: Option<&HashSet<Uuid>>, name: &str) -> Option<Model> {
    if !paired || !services.is_some_and(|s| s.contains(&SPP)) {
        return None;
    }
    printers::from_advertised(name).filter(|m| m.vendor == Vendor::Phomemo && m.printable(true))
}

async fn selected(device: &bluer::Device) -> bluer::Result<Option<Model>> {
    let paired = device.is_paired().await?;
    if !paired {
        return Ok(None);
    }
    Ok(eligible(
        paired,
        device.uuids().await?.as_ref(),
        &device.name().await?.unwrap_or_default(),
    ))
}

pub async fn discover() -> Result<Vec<Device>, Error> {
    if crate::link::hardware_blocked() {
        return Err(Error::Link(crate::link::HARDWARE_BLOCKED.into()));
    }
    let session = Session::new().await.map_err(error)?;
    let adapter = session.default_adapter().await.map_err(error)?;
    let mut found = Vec::new();
    for addr in adapter.device_addresses().await.map_err(error)? {
        let device = adapter.device(addr).map_err(error)?;
        if let Some(model) = selected(&device).await.map_err(error)? {
            found.push(Device {
                id: format!("{PREFIX}{}/{addr}", adapter.name()),
                name: format!("Phomemo {} (paired serial · {addr})", model.name),
                model: Some(model.name),
                rssi: None,
                usb_identity: None,
            });
        }
    }
    Ok(found)
}

pub struct RfcommWire {
    stream: Stream,
    // Dropping the handle releases this client's SPP registration.
    _profile: ProfileHandle,
    _session: Session,
}

pub async fn open(id: &str) -> Result<(Model, RfcommWire), Error> {
    if crate::link::hardware_blocked() {
        return Err(Error::Link(crate::link::HARDWARE_BLOCKED.into()));
    }
    let (adapter_name, addr) = id
        .strip_prefix(PREFIX)
        .and_then(|s| s.split_once('/'))
        .ok_or_else(|| error("Choose a paired Phomemo printer."))?;
    let addr: Address = addr.parse().map_err(error)?;
    let session = Session::new().await.map_err(error)?;
    let adapter = session.adapter(adapter_name).map_err(error)?;
    let device = adapter.device(addr).map_err(error)?;
    let model = selected(&device).await.map_err(error)?.ok_or_else(|| {
        error("This printer needs an existing system pairing and serial service.")
    })?;
    let mut profile = session
        .register_profile(Profile {
            uuid: SPP,
            name: Some("Peelwell serial client".into()),
            role: Some(Role::Client),
            require_authentication: Some(true),
            auto_connect: Some(false),
            ..Default::default()
        })
        .await
        .map_err(error)?;

    let accept = async {
        while let Some(request) = profile.next().await {
            if request.device() == addr {
                return request.accept().map_err(error);
            }
            request.reject(ReqError::Rejected);
        }
        Err(Error::Disconnected)
    };
    // BlueZ's ConnectProfile returns after the application accepts NewConnection.
    let connect = async { device.connect_profile(&SPP).await.map_err(error) };
    let (_, stream) = timeout(Duration::from_secs(30), async {
        tokio::try_join!(connect, accept)
    })
    .await
    .map_err(|_| Error::Timeout)??;
    Ok((
        model,
        RfcommWire {
            stream,
            _profile: profile,
            _session: session,
        },
    ))
}

impl Wire for RfcommWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        timeout(Duration::from_secs(30), self.stream.write_all(bytes))
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(error)
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        let mut bytes = [0; 1024];
        match timeout(wait, self.stream.read(&mut bytes)).await {
            Err(_) => Ok(None),
            Ok(Ok(0)) => Err(Error::Disconnected),
            Ok(Ok(n)) => Ok(Some(bytes[..n].to_vec())),
            Ok(Err(e)) => Err(error(e)),
        }
    }

    async fn close(&mut self) -> Option<String> {
        None
    } // The session drops both socket and profile handle.
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_paired_serial_printers_are_eligible() {
        let services = HashSet::from([SPP]);
        let advertised = "Q00200000000042";
        assert!(eligible(false, Some(&services), advertised).is_none());
        assert!(eligible(true, None, advertised).is_none());
        assert!(eligible(true, Some(&HashSet::new()), advertised).is_none());
        assert!(eligible(true, Some(&services), "D110-1234").is_none());
        assert_eq!(
            eligible(true, Some(&services), advertised).unwrap().name,
            "M110"
        );
    }
}
