//! usblp owns the interface exclusively while the character device is open.
use super::{Device, Model, PT, QL};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    time::{Duration, Instant},
};

fn identify(sys: &Path) -> Option<Model> {
    let dir = crate::link::usblp::descriptor_dir(sys)?;
    match crate::link::usblp::usb_ids(dir)? {
        [0x04f9, 0x2062] => Some(PT),
        [0x04f9, 0x209b] => Some(QL),
        _ => None,
    }
}

pub(super) fn discover() -> io::Result<Vec<Device>> {
    crate::link::usblp::discover("usb:", identify)
}

pub(super) fn open(
    id: &str,
    expected: Option<crate::device::UsbIdentity>,
) -> io::Result<(Model, Port)> {
    crate::link::usblp::open(id, "usb:", expected, identify)
        .map(|(model, file)| (model, Port(file)))
}

pub(super) struct Port(fs::File);

fn transfer(mut op: impl FnMut() -> io::Result<usize>) -> io::Result<usize> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match op() {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "USB printer did not respond",
                    ));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

impl Read for Port {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        transfer(|| self.0.read(b))
    }
}
impl Write for Port {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        transfer(|| self.0.write(b))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_requires_the_vendor_and_supported_product_on_the_same_device() {
        let root = tempfile::tempdir().unwrap();
        let device = root.path().join("device");
        let port = device.join("interface/usblp/lp2");
        fs::create_dir_all(&port).unwrap();
        // A matching parent hub must never identify its downstream printer.
        fs::write(root.path().join("idVendor"), "04f9\n").unwrap();
        fs::write(root.path().join("idProduct"), "2062\n").unwrap();
        fs::write(device.join("idVendor"), "0000\n").unwrap();
        fs::write(device.join("idProduct"), "209b\n").unwrap();
        assert_eq!(identify(&port), None);
        fs::write(device.join("idVendor"), "04f9\n").unwrap();
        assert_eq!(identify(&port), Some(QL));
        fs::write(device.join("idProduct"), "2062\n").unwrap();
        assert_eq!(identify(&port), Some(PT));
        fs::write(device.join("idProduct"), "ffff\n").unwrap();
        assert_eq!(identify(&port), None);
    }
}
