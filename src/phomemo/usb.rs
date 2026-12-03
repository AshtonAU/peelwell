//! Bidirectional Linux printer-class ports for the M-series and shipping printer.
use crate::device::Device;
use crate::link::{Error, Wire, usblp};
use crate::printers::{self, Model};
use std::{
    fs::{self, File},
    io,
    path::Path,
    time::Duration,
};
use tokio::io::unix::AsyncFd;

pub use super::USB_PREFIX as PREFIX;

const KNOWN_BRIDGES: &[([u16; 2], &str)] =
    &[([0x0493, 0x8760], "M110"), ([0x2e3c, 0x5750], "PM-241-BT")];

fn identity(sys: &Path) -> Option<(Model, Option<[u16; 2]>)> {
    // Stop at the USB device, before reaching any upstream hub descriptors.
    let device = usblp::descriptor_dir(sys)?;
    let attribute = |name: &str| match fs::read_to_string(device.join(name)) {
        Ok(value) => Some(value.trim().to_owned()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(String::new()),
        Err(_) => None,
    };
    let manufacturer = attribute("manufacturer")?;
    if !manufacturer.is_empty() && !manufacturer.eq_ignore_ascii_case("Phomemo") {
        return None;
    }

    let product = attribute("product")?;
    let (prefix, rest) = product
        .split_once(char::is_whitespace)
        .unwrap_or((&product, ""));
    let branded_product = prefix.eq_ignore_ascii_case("Phomemo");
    let product_name = if branded_product {
        rest.trim()
    } else {
        &product
    };
    // A bridge ID cannot override a descriptor naming a different printer or revision.
    let generic = [
        "",
        "printer",
        "label printer",
        "thermal printer",
        "usb printer",
    ]
    .iter()
    .any(|word| product_name.eq_ignore_ascii_case(word));
    let explicit = if generic {
        None
    } else {
        Some(
            printers::named(product_name)
                .or_else(|| super::catalog::from_advertised(product_name))?,
        )
    };
    let serial = super::catalog::from_serial(&attribute("serial")?);
    let ids = usblp::usb_ids(device);
    let id_model = KNOWN_BRIDGES
        .iter()
        .find(|(known, _)| Some(*known) == ids)
        .and_then(|(_, name)| printers::named(name));
    // Without Phomemo's name on the device, a serial alone could belong to anything: it
    // needs a known Phomemo bridge ID that agrees with it as well.
    if manufacturer.is_empty() && !branded_product && (serial.is_none() || id_model.is_none()) {
        return None;
    }
    // Query the serial again through the actual port before dispatch. USB descriptors alone
    // cannot distinguish every product revision, especially on generic bridge chips.
    let mut descriptors = [explicit, serial, id_model].into_iter().flatten();
    let model = descriptors.next()?;
    (super::catalog::supports_usb(&model) && descriptors.all(|other| other == model))
        .then_some((model, ids))
}

fn identify(sys: &Path) -> Option<Model> {
    let (model, Some([vendor, _])) = identity(sys)? else {
        return None;
    };
    KNOWN_BRIDGES
        .iter()
        .any(|([known, _], _)| *known == vendor)
        .then_some(model)
}

pub fn discover() -> io::Result<Vec<Device>> {
    usblp::discover(PREFIX, identify)
}

pub struct UsbWire(AsyncFd<File>);

pub(crate) fn open(
    id: &str,
    expected: Option<crate::device::UsbIdentity>,
) -> io::Result<(Model, UsbWire)> {
    let (model, file) = usblp::open(id, PREFIX, expected, identify)?;
    // SAFETY: the nonblocking descriptor is exclusively owned by the registration.
    let fd = unsafe { AsyncFd::register(file) }?;
    Ok((model, UsbWire(fd)))
}

impl Wire for UsbWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        crate::link::fd::send(&self.0, bytes, Duration::from_secs(30), "USB printer").await
    }
    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        crate::link::fd::recv(&self.0, wait, "USB printer").await
    }
    async fn close(&mut self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_the_nearest_device_descriptors_and_ignores_charge_only_printers() {
        let root = tempfile::tempdir().unwrap();
        let device = root.path().join("device");
        let port = device.join("interface/lp0");
        fs::create_dir_all(&port).unwrap();
        fs::write(root.path().join("idVendor"), "0493").unwrap();
        fs::write(root.path().join("idProduct"), "8760").unwrap();
        fs::write(device.join("idVendor"), "0000").unwrap();
        fs::write(device.join("product"), "M220").unwrap();
        assert_eq!(identify(&port), None);
        fs::write(device.join("manufacturer"), "Phomemo").unwrap();
        assert!(identify(&port).is_none());
        fs::write(device.join("idVendor"), "0493").unwrap();
        fs::write(device.join("idProduct"), "8760").unwrap();
        assert!(identify(&port).is_none(), "M110 bridge conflicts with M220");
        fs::write(device.join("idProduct"), "9999").unwrap();
        assert_eq!(identify(&port).unwrap().name, "M220");
        fs::write(device.join("serial"), "Q00200000000042").unwrap();
        assert_eq!(
            identify(&port),
            None,
            "M110 serial conflicts with M220 product"
        );
        fs::remove_file(device.join("serial")).unwrap();
        fs::write(device.join("product"), "D35").unwrap();
        assert_eq!(identify(&port), None);
    }

    #[test]
    fn a_brand_name_does_not_advertise_an_unknown_usb_vendor() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        fs::write(dir.join("idProduct"), "000b").unwrap();
        fs::write(dir.join("manufacturer"), "Phomemo").unwrap();
        fs::write(dir.join("product"), "Phomemo M220").unwrap();
        fs::write(dir.join("idVendor"), "07fd").unwrap();
        assert_eq!(identify(dir), None);
        fs::write(dir.join("idVendor"), "0493").unwrap();
        assert_eq!(identify(dir).unwrap().name, "M220");
    }

    #[test]
    fn shared_bridge_ids_need_independent_consistent_descriptors() {
        for (vendor, product_id, name, serial) in [
            ("0493", "8760", "M110", "Q00200000000042"),
            ("2e3c", "5750", "PM-241-BT", "Q10300000000042"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            fs::write(dir.join("idVendor"), vendor).unwrap();
            fs::write(dir.join("idProduct"), product_id).unwrap();
            assert!(
                identify(dir).is_none(),
                "The IDs alone cannot identify {name}."
            );
            fs::write(dir.join("product"), "USB Printer").unwrap();
            assert!(identify(dir).is_none());
            fs::write(dir.join("serial"), serial).unwrap();
            assert_eq!(identify(dir).unwrap().name, name);
            fs::write(dir.join("manufacturer"), "Other vendor").unwrap();
            assert!(identify(dir).is_none());
            fs::write(dir.join("manufacturer"), "Phomemo").unwrap();
            fs::write(dir.join("product"), "Unrelated desktop printer").unwrap();
            assert!(identify(dir).is_none());
            fs::write(dir.join("product"), "M120").unwrap();
            assert!(identify(dir).is_none());
            fs::write(dir.join("product"), format!("Phomemo {name}")).unwrap();
            fs::remove_file(dir.join("manufacturer")).unwrap();
            fs::remove_file(dir.join("serial")).unwrap();
            assert_eq!(identify(dir).unwrap().name, name);
            fs::write(dir.join("serial"), "Q00900000000042").unwrap();
            assert!(identify(dir).is_none());
        }
    }

    #[test]
    fn an_unbranded_device_needs_both_a_serial_and_an_agreeing_phomemo_id() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        fs::write(dir.join("idVendor"), "1a86").unwrap();
        fs::write(dir.join("idProduct"), "7523").unwrap();
        fs::write(dir.join("serial"), "Q10300000000042").unwrap();
        assert!(identify(dir).is_none(), "a serial on an unknown bridge");
        fs::write(dir.join("idVendor"), "0493").unwrap();
        fs::write(dir.join("idProduct"), "8760").unwrap();
        assert!(
            identify(dir).is_none(),
            "a shipping serial on an M110 bridge"
        );
        fs::write(dir.join("idVendor"), "2e3c").unwrap();
        fs::write(dir.join("idProduct"), "5750").unwrap();
        assert_eq!(identify(dir).unwrap().name, "PM-241-BT");
        fs::write(dir.join("serial"), "Q1030").unwrap();
        assert!(identify(dir).is_none(), "a short serial");
    }
}
