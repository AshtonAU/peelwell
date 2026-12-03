//! Linux printer-class USB ports (`/dev/usb/lpN`), shared by the drivers that use them. The
//! kernel's usblp driver owns the interface exclusively while the character device is open.
//!
//! A port is only listed or opened when its character device belongs to usblp and the driver's
//! own descriptor check names a supported model. Opening checks the port again through the
//! open descriptor, so a hotplug that reuses the path in between can't redirect a job.
use crate::device::{Device, UsbFingerprint, UsbIdentity};
use crate::printers::{self, Model};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn name_valid(name: &str) -> bool {
    name.strip_prefix("lp")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Resolve the device number of the opened descriptor, independent of its pathname.
pub(crate) fn sys_device(metadata: &fs::Metadata, driver_name: &str) -> io::Result<PathBuf> {
    if !metadata.file_type().is_char_device() {
        return Err(changed_device());
    }
    let id = metadata.rdev();
    let sys = fs::canonicalize(format!(
        "/sys/dev/char/{}:{}",
        rustix::fs::major(id),
        rustix::fs::minor(id)
    ))?;
    let driver = fs::canonicalize(sys.join("device/driver"))?;
    if driver
        .file_name()
        .is_none_or(|n| n.as_bytes() != driver_name.as_bytes())
    {
        return Err(changed_device());
    }
    Ok(sys)
}

fn usb_identity(node: &fs::Metadata, sys: &Path) -> io::Result<UsbIdentity> {
    let device = descriptor_dir(sys).ok_or_else(changed_device)?;
    let ids = usb_ids(device).ok_or_else(changed_device)?;
    identity_at(node, device, ids)
}

fn identity_at(node: &fs::Metadata, device: &Path, ids: [u16; 2]) -> io::Result<UsbIdentity> {
    let number = |name| -> io::Result<u64> {
        fs::read_to_string(device.join(name))?
            .trim()
            .parse()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    };
    Ok(UsbIdentity {
        ids,
        node: (node.dev(), node.ino(), node.rdev()),
        enumeration: (number("busnum")?, number("devnum")?),
    })
}

/// Pair the device description with the enumeration that supplied it, despite hotplug during scan.
pub(crate) fn discovered<T>(
    node: &fs::Metadata,
    sys: &Path,
    describe: impl FnOnce(&Path, [u16; 2]) -> io::Result<Option<T>>,
) -> io::Result<Option<(UsbIdentity, T)>> {
    // The port may disappear during any descriptor read. A different port in the
    // same scan still has a usable identity.
    let read = || {
        let Some(dir) = descriptor_dir(sys) else {
            return Ok(None);
        };
        let Some(ids) = usb_ids(dir) else {
            return Ok(None);
        };
        let before = identity_at(node, dir, ids)?;
        let Some(description) = describe(dir, ids)? else {
            return Ok(None);
        };
        let Some(current) = usb_ids(dir) else {
            return Ok(None);
        };
        Ok((identity_at(node, dir, current)? == before).then_some((before, description)))
    };
    match read() {
        Err(e) if vanished(&e) => Ok(None),
        other => other,
    }
}

fn vanished(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
        || error.raw_os_error().is_some_and(|n| {
            n == rustix::io::Errno::NODEV.raw_os_error()
                || n == rustix::io::Errno::NXIO.raw_os_error()
        })
}

fn port_error(error: io::Error) -> io::Error {
    if vanished(&error) {
        changed_device()
    } else {
        error
    }
}

fn changed_device() -> io::Error {
    io::Error::other(crate::diag!("printer.usb.changed"))
}

/// Take a snapshot before the read-only handshake. Both the verify open and every
/// dispatch open must still match the snapshot through their actual file descriptor.
pub(crate) fn verification_identity(id: &str) -> io::Result<Option<UsbIdentity>> {
    if super::hardware_blocked() {
        return Ok(None);
    }
    let (path, driver) = if crate::niimbot::serial::is_port(id) {
        (id, "cdc_acm")
    } else if let Some(path) = id
        .strip_prefix(crate::phomemo::USB_PREFIX)
        .or_else(|| id.strip_prefix("usb:"))
        && path.strip_prefix("/dev/usb/").is_some_and(name_valid)
    {
        (path, "usblp")
    } else {
        return Ok(None);
    };
    let metadata = fs::symlink_metadata(path).map_err(port_error)?;
    let sys = sys_device(&metadata, driver).map_err(port_error)?;
    usb_identity(&metadata, &sys).map(Some).map_err(port_error)
}

fn checked_open<T: PartialEq>(
    path: &Path,
    expected: Option<UsbIdentity>,
    mut inspect: impl FnMut(&fs::Metadata) -> io::Result<(UsbIdentity, T)>,
) -> io::Result<(T, fs::File)> {
    let expected = expected
        .ok_or_else(|| io::Error::other(crate::diag!("workflow.print.blocker.verify_usb")))?;
    let (before, device) =
        inspect(&fs::symlink_metadata(path).map_err(port_error)?).map_err(port_error)?;
    if before != expected {
        return Err(changed_device());
    }
    let flags =
        rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NOCTTY;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
        .map_err(port_error)?;
    let (opened, current) = inspect(&file.metadata().map_err(port_error)?).map_err(port_error)?;
    if opened != expected || current != device {
        return Err(changed_device());
    }
    Ok((device, file))
}

pub(crate) fn open_serial(path: &Path, expected: Option<UsbIdentity>) -> io::Result<fs::File> {
    if super::hardware_blocked() {
        return Err(io::Error::other(super::HARDWARE_BLOCKED));
    }
    checked_open(path, expected, |metadata| {
        let sys = sys_device(metadata, "cdc_acm")?;
        Ok((usb_identity(metadata, &sys)?, ()))
    })
    .map(|(_, file)| file)
}

/// The nearest device carrying USB identity. A parent hub never supplies a missing field.
pub(crate) fn descriptor_dir(sys: &Path) -> Option<&Path> {
    sys.ancestors().find(|dir| dir.join("idVendor").is_file())
}

pub(crate) fn usb_ids(dir: &Path) -> Option<[u16; 2]> {
    let read =
        |key: &str| u16::from_str_radix(fs::read_to_string(dir.join(key)).ok()?.trim(), 16).ok();
    Some([read("idVendor")?, read("idProduct")?])
}

/// What identifies the USB device behind serial port `tty` across a replug. `None` unless the
/// device is still the enumeration `identity` names, so a port reused in between can't lend
/// another device's serial number.
pub(crate) fn fingerprint(tty: &str, identity: UsbIdentity) -> Option<UsbFingerprint> {
    if super::hardware_blocked() || !crate::niimbot::serial::is_port(tty) {
        return None;
    }
    let name = tty.strip_prefix("/dev/")?;
    let interface = fs::canonicalize(Path::new("/sys/class/tty").join(name).join("device")).ok()?;
    fingerprint_at(descriptor_dir(&interface)?, identity)
}

fn fingerprint_at(dir: &Path, identity: UsbIdentity) -> Option<UsbFingerprint> {
    let enumeration = || -> Option<([u16; 2], (u64, u64))> {
        let number = |name: &str| fs::read_to_string(dir.join(name)).ok()?.trim().parse().ok();
        Some((usb_ids(dir)?, (number("busnum")?, number("devnum")?)))
    };
    let expected = (identity.ids, identity.enumeration);
    if enumeration()? != expected {
        return None;
    }
    let text = |value: &str| {
        let value = value.trim();
        UsbFingerprint::text_ok(value).then(|| value.to_owned())
    };
    let serial = match fs::read_to_string(dir.join("serial")) {
        Ok(value) => text(&value),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        // Unreadable rather than absent: not recognisable, so never checked by itself.
        Err(_) => return None,
    };
    let port = dir.file_name().and_then(|n| n.to_str()).and_then(text);
    // A replug while reading would pair one device's serial number with another's enumeration.
    (enumeration()? == expected).then_some(UsbFingerprint {
        ids: identity.ids,
        serial,
        port,
    })
}

/// Every usblp port whose descriptors `identify` accepts, with IDs of the form
/// `{prefix}/dev/usb/lpN`. Nothing is opened.
pub(crate) fn discover(
    prefix: &str,
    identify: impl Fn(&Path) -> Option<Model>,
) -> io::Result<Vec<Device>> {
    if super::hardware_blocked() {
        return Ok(Vec::new());
    }
    let entries = match fs::read_dir("/dev/usb") {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut devices = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(name_valid) {
            continue;
        }
        let metadata = match fs::symlink_metadata(entry.path()) {
            Ok(metadata) if metadata.file_type().is_char_device() => metadata,
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let sys = match sys_device(&metadata, "usblp") {
            Ok(sys) => sys,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if let Some((identity, model)) = discovered(&metadata, &sys, |dir, _| Ok(identify(dir)))? {
            devices.push(Device {
                id: format!("{prefix}{}", entry.path().display()),
                name: format!("{} (USB)", printers::display_name(model.name)),
                model: Some(model.name),
                rssi: None,
                usb_identity: Some(identity),
            });
        }
    }
    Ok(devices)
}

/// Opens a port listed by [`discover`] for reading and writing, without blocking. The model
/// comes from the port's descriptors, read before and after opening; they must agree.
pub(crate) fn open(
    id: &str,
    prefix: &str,
    expected: Option<UsbIdentity>,
    identify: impl Fn(&Path) -> Option<Model>,
) -> io::Result<(Model, fs::File)> {
    let name = id
        .strip_prefix(prefix)
        .and_then(|p| p.strip_prefix("/dev/usb/"))
        .filter(|n| name_valid(n))
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Invalid USB printer selection")
        })?;
    if super::hardware_blocked() {
        return Err(io::Error::other(super::HARDWARE_BLOCKED));
    }
    let path = Path::new("/dev/usb").join(name);
    checked_open(&path, expected, |metadata| {
        let sys = sys_device(metadata, "usblp")?;
        let identity = usb_identity(metadata, &sys)?;
        let model = identify(&sys).ok_or_else(changed_device)?;
        Ok((identity, model))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_rejects_a_recycled_usb_node_before_any_protocol_write() {
        use std::io::Write;

        for (replace_on, vendor, address) in [(1, "07fd", "3"), (2, "3513", "4")] {
            let root = tempfile::tempdir().unwrap();
            let sys = root.path();
            for (key, value) in [
                ("idVendor", "3513"),
                ("idProduct", "0042"),
                ("busnum", "1"),
                ("devnum", "3"),
            ] {
                fs::write(sys.join(key), value).unwrap();
            }
            let port = sys.join("port");
            fs::File::create(&port).unwrap();
            let verified = usb_identity(&fs::metadata(&port).unwrap(), sys).unwrap();
            let mut reads = 0;
            let result = checked_open(&port, Some(verified), |node| {
                reads += 1;
                if reads == replace_on {
                    fs::write(sys.join("idVendor"), vendor)?;
                    fs::write(sys.join("devnum"), address)?;
                }
                Ok((usb_identity(node, sys)?, ()))
            })
            .and_then(|(_, mut file)| file.write_all(b"handshake"));
            assert!(result.unwrap_err().to_string().contains("device changed"));
            assert_eq!(reads, replace_on);
            assert!(fs::read(&port).unwrap().is_empty());
        }
    }

    #[test]
    fn selection_refuses_replacement_before_configuration_or_protocol_for_every_usb_family() {
        use std::io::Write;
        let families = [
            ("3513", "0042", "/dev/ttyACM7"),
            ("04f9", "209b", "usb:/dev/usb/lp7"),
            ("0493", "8760", "usb:phomemo:/dev/usb/lp7"),
        ];
        for (vendor, product, selected) in families {
            let root = tempfile::tempdir().unwrap();
            let sys = root.path();
            let port = sys.join("port");
            fs::File::create(&port).unwrap();
            for (key, value) in [
                ("idVendor", vendor),
                ("idProduct", product),
                ("busnum", "1"),
                ("devnum", "42"),
            ] {
                fs::write(sys.join(key), value).unwrap();
            }
            let (identity, _) =
                discovered(&fs::metadata(&port).unwrap(), sys, |_, ids| Ok(Some(ids)))
                    .unwrap()
                    .unwrap();
            let target = crate::device::PrintDestination::new(selected, Some(identity));
            // A replacement of the same brand, model and kernel device number is still a new device.
            fs::write(sys.join("devnum"), "43").unwrap();
            let mut configured = 0;
            let mut written = 0;
            let mut verify = || {
                checked_open(&port, target.usb, |metadata| {
                    Ok((usb_identity(metadata, sys)?, ()))
                })
                .and_then(|(_, mut file)| {
                    configured += 1;
                    written += file.write(b"identify")?;
                    Ok(())
                })
            };
            assert_eq!(
                verify().unwrap_err().to_string(),
                crate::diag!("printer.usb.changed"),
                "{selected}"
            );
            fs::remove_file(&port).unwrap();
            assert_eq!(
                verify().unwrap_err().to_string(),
                crate::diag!("printer.usb.changed"),
                "{selected}"
            );
            assert_eq!((configured, written), (0, 0), "{selected}");
        }
    }

    #[test]
    fn a_disappearing_descriptor_leaves_stable_ports_available_and_replug_can_be_verified() {
        let root = tempfile::tempdir().unwrap();
        let mut selected = Vec::new();
        for number in [1, 2] {
            let dir = root.path().join(number.to_string());
            fs::create_dir(&dir).unwrap();
            for (k, v) in [
                ("idVendor", "3513"),
                ("idProduct", "0042"),
                ("devnum", "3"),
                ("busnum", "1"),
            ] {
                fs::write(dir.join(k), v).unwrap();
            }
            let node = dir.join("port");
            fs::write(&node, []).unwrap();
            let meta = fs::metadata(&node).unwrap();
            let (before, _) = discovered(&meta, &dir, |_, _| Ok(Some(())))
                .unwrap()
                .unwrap();
            if number == 1 {
                let gone = discovered(&meta, &dir, |sys, _| {
                    fs::remove_file(sys.join("devnum"))?;
                    Ok(Some(()))
                })
                .unwrap();
                assert!(gone.is_none());
                fs::write(dir.join("devnum"), "4").unwrap();
                let stale = checked_open(&node, Some(before), |meta| {
                    Ok((usb_identity(meta, &dir)?, ()))
                });
                assert_eq!(
                    stale.unwrap_err().to_string(),
                    crate::diag!("printer.usb.changed")
                );
            }
            let (fresh, _) = discovered(&meta, &dir, |_, _| Ok(Some(())))
                .unwrap()
                .unwrap();
            let (_, opened) = checked_open(&node, Some(fresh), |meta| {
                Ok((usb_identity(meta, &dir)?, ()))
            })
            .unwrap();
            selected.push((fresh.enumeration, opened.metadata().unwrap().ino()));
        }
        assert_eq!((selected[0].0, selected[1].0), ((1, 4), (1, 3)));
        assert_ne!(selected[0].1, selected[1].1);
    }

    #[test]
    fn a_fingerprint_names_the_serial_and_port_of_the_enumeration_it_was_listed_with() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("1-2");
        fs::create_dir(&dir).unwrap();
        for (key, value) in [
            ("idVendor", "3513"),
            ("idProduct", "0002"),
            ("busnum", "1"),
            ("devnum", "7"),
            ("serial", "M3-TEST0001\n"),
        ] {
            fs::write(dir.join(key), value).unwrap();
        }
        let node = dir.join("port");
        fs::write(&node, []).unwrap();
        let (identity, _) = discovered(&fs::metadata(&node).unwrap(), &dir, |_, _| Ok(Some(())))
            .unwrap()
            .unwrap();
        let seen = fingerprint_at(&dir, identity).unwrap();
        assert_eq!(
            seen,
            UsbFingerprint {
                ids: [0x3513, 0x0002],
                serial: Some("M3-TEST0001".into()),
                port: Some("1-2".into()),
            }
        );

        // No serial number: still listed, recognisable by maker, product and the check's model.
        fs::remove_file(dir.join("serial")).unwrap();
        assert_eq!(fingerprint_at(&dir, identity).unwrap().serial, None);
        // A control character isn't a serial number Peelwell keeps.
        fs::write(dir.join("serial"), "M3\u{7}").unwrap();
        assert_eq!(fingerprint_at(&dir, identity).unwrap().serial, None);

        // Replugged: a new enumeration isn't the one the listing saw.
        fs::write(dir.join("devnum"), "8").unwrap();
        assert_eq!(fingerprint_at(&dir, identity), None);
        assert_eq!(
            fingerprint("/dev/ttyACM0", identity),
            None,
            "tests never read sysfs"
        );
    }

    #[test]
    fn only_lp_ports_with_a_number_are_selectable() {
        assert!(name_valid("lp0") && name_valid("lp12"));
        for bad in ["lp", "lpx", "lp1a", "ttyACM0", "../lp0"] {
            assert!(!name_valid(bad), "{bad}");
        }
        let never = |_: &Path| -> Option<Model> { None };
        for id in [
            "usb:/dev/usb/../lp0",
            "usb:/dev/usb/lp",
            "usb:/tmp/lp0",
            "/dev/usb/lp0",
        ] {
            assert_eq!(
                open(id, "usb:", None, never).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{id}"
            );
        }
    }
}
