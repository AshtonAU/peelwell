//! Linux USB CDC ACM byte transport. Listing ports never opens them.
#[cfg(test)]
use std::fs::OpenOptions;
use std::fs::{self, File};
use std::io;
#[cfg(test)]
use std::io::{Read, Write};
use std::os::unix::fs::FileTypeExt;
#[cfg(test)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

#[cfg(test)]
use rustix::fs::OFlags;
use rustix::fs::{FlockOperation, flock};
use rustix::termios::{
    ControlModes, InputModes, OptionalActions, QueueSelector, tcflush, tcgetattr, tcsetattr,
};
use tokio::io::unix::AsyncFd;

use super::{Error, Wire};
use crate::device::Device;
use crate::link::Error as LinkError;

pub fn is_port(path: &str) -> bool {
    path.strip_prefix("/dev/ttyACM")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

const NIIMBOT_VENDOR: u16 = 0x3513;

pub(crate) fn supported_maker(ids: [u16; 2]) -> bool {
    ids[0] == NIIMBOT_VENDOR
}

fn product_name(dir: &Path) -> io::Result<Option<String>> {
    let value = match fs::read_to_string(dir.join("product")) {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let value = value.trim();
    Ok((!value.is_empty() && !value.chars().any(char::is_control)).then(|| value.to_owned()))
}

fn descriptor_dir(path: &str) -> Option<std::path::PathBuf> {
    is_port(path).then(|| {
        Path::new("/sys/class/tty")
            .join(&path[5..])
            .join("device/..")
    })
}

pub fn usb_ids(path: &str) -> Option<[u16; 2]> {
    if crate::link::hardware_blocked() {
        return None;
    }
    crate::link::usblp::usb_ids(&descriptor_dir(path)?)
}

fn describe(
    path: &str,
    dir: &Path,
    node: &fs::Metadata,
    preferred: Option<[u16; 2]>,
) -> io::Result<Option<(u8, Device)>> {
    // Audio interfaces and other USB devices also use short product names like "M2".
    let Some((identity, product)) = crate::link::usblp::discovered(node, dir, |device, ids| {
        if !supported_maker(ids) {
            return Ok(None);
        }
        Ok(Some(
            product_name(device)?.unwrap_or_else(|| "USB serial port".into()),
        ))
    })?
    else {
        return Ok(None);
    };
    let ids @ [_, pid] = identity.ids();
    let rank = if Some(ids) == preferred {
        0
    } else if product.to_ascii_uppercase().contains("NIIMBOT")
        || crate::device::niimbot_model(&product).is_some()
    {
        1
    } else {
        2
    };
    let name = format!("{product} · {NIIMBOT_VENDOR:04x}:{pid:04x}");
    Ok(Some((
        rank,
        Device {
            id: path.to_owned(),
            name,
            model: None,
            rssi: None,
            usb_identity: Some(identity),
        },
    )))
}

pub fn ports(preferred: Option<[u16; 2]>) -> io::Result<Vec<Device>> {
    if crate::link::hardware_blocked() {
        return Ok(Vec::new());
    }
    let mut ports = Vec::new();
    for entry in fs::read_dir("/dev")? {
        let entry = entry?;
        let path = entry.path();
        let Some(path) = path.to_str().filter(|p| is_port(p)) else {
            continue;
        };
        let node = match fs::symlink_metadata(path) {
            Ok(node) if node.file_type().is_char_device() => node,
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let dir = match crate::link::usblp::sys_device(&node, "cdc_acm") {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if let Some(candidate) = describe(path, &dir, &node, preferred)? {
            ports.push(candidate);
        }
    }
    ports.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.id.cmp(&y.id)));
    Ok(ports.into_iter().map(|(_, device)| device).collect())
}

pub struct SerialWire(Option<AsyncFd<File>>);

impl SerialWire {
    pub(crate) fn open(
        path: &str,
        expected: Option<crate::device::UsbIdentity>,
    ) -> Result<Self, Error> {
        if crate::link::hardware_blocked() {
            return Err(LinkError::Link(crate::link::HARDWARE_BLOCKED.into()).into());
        }
        if !is_port(path) {
            return Err(LinkError::Link(
                crate::diag!("printer.protocol.link.serial_select").into(),
            )
            .into());
        }
        crate::link::usblp::open_serial(Path::new(path), expected)
            .and_then(Self::configure)
            .map_err(|error| {
                let mut detail = crate::diag!(
                    "printer.protocol.link.serial_open",
                    path = path,
                    error = error
                );
                if error.kind() == io::ErrorKind::PermissionDenied {
                    detail.push(' ');
                    detail.push_str(crate::diag!("printer.protocol.link.serial_permission"));
                }
                LinkError::Link(detail).into()
            })
    }

    fn configure(file: File) -> io::Result<Self> {
        flock(&file, FlockOperation::NonBlockingLockExclusive)?;
        rustix::termios::ioctl_tiocexcl(&file)?;
        let mut settings = tcgetattr(&file)?;
        settings.make_raw();
        settings
            .input_modes
            .remove(InputModes::IXOFF | InputModes::IXANY);
        settings
            .control_modes
            .insert(ControlModes::CLOCAL | ControlModes::CREAD);
        settings
            .control_modes
            .remove(ControlModes::CSTOPB | ControlModes::CRTSCTS);
        settings.set_speed(115_200)?;
        tcsetattr(&file, OptionalActions::Now, &settings)?;
        tcflush(&file, QueueSelector::IFlush)?;
        // SAFETY: AsyncFd owns the File and its descriptor until both are dropped.
        unsafe { AsyncFd::register(file) }
            .map(|fd| Self(Some(fd)))
            .map_err(Into::into)
    }
}

impl SerialWire {
    fn release(&mut self) -> Option<String> {
        let fd = self.0.take()?;
        // The job has finished or failed. Discard unsent bytes before close can wait on them.
        tcflush(fd.get_ref(), QueueSelector::OFlush)
            .err()
            .map(|error| crate::diag!("printer.usb.flush_failed", error = error))
    }
}

impl Drop for SerialWire {
    fn drop(&mut self) {
        if let Some(warning) = self.release() {
            eprintln!("{warning}");
        }
    }
}

impl Wire for SerialWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        crate::link::fd::send(
            self.0.as_ref().ok_or(LinkError::Disconnected)?,
            bytes,
            Duration::from_secs(5),
            "USB serial",
        )
        .await
    }
    async fn wait_after_backpressure(&mut self) -> Result<(), LinkError> {
        let fd = self.0.as_ref().ok_or(LinkError::Disconnected)?;
        // A fault can wake a blocked sender before any output capacity becomes available.
        let interests = tokio::io::Interest::READABLE | tokio::io::Interest::WRITABLE;
        drop(
            fd.ready(interests)
                .await
                .map_err(|e| LinkError::Link(e.to_string()))?,
        );
        Ok(())
    }

    async fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> Result<usize, LinkError> {
        let fd = self.0.as_ref().ok_or(LinkError::Disconnected)?;
        let n = crate::link::fd::try_send(fd, bytes, "USB serial")?;
        if n > 0 {
            submitted();
        }
        Ok(n)
    }
    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        crate::link::fd::recv(
            self.0.as_ref().ok_or(LinkError::Disconnected)?,
            wait,
            "USB serial",
        )
        .await
    }
    async fn close(&mut self) -> Option<String> {
        self.release()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::niimbot::request::Density;
    use crate::niimbot::session::{Job, Routine, Session, Timing};
    use crate::niimbot::{Rows, simulated::SimulatedPrinter};
    use rustix::pty::{self, OpenptFlags};
    use std::os::unix::ffi::OsStrExt;

    #[tokio::test]
    async fn a_job_over_a_pseudoterminal_arrives_dot_for_dot() {
        let mut master = File::from(pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap());
        pty::grantpt(&master).unwrap();
        pty::unlockpt(&master).unwrap();
        let name = pty::ptsname(&master, Vec::new()).unwrap();
        let path = Path::new(std::ffi::OsStr::from_bytes(name.as_bytes())).to_owned();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags((OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::NOFOLLOW).bits() as i32)
            .open(&path)
            .unwrap();
        let mut wire = SerialWire::configure(file).unwrap();
        // The port is held exclusively.
        let second = OpenOptions::new().read(true).write(true).open(&path);
        assert_eq!(
            second.unwrap_err().raw_os_error(),
            Some(rustix::io::Errno::BUSY.raw_os_error())
        );
        assert_eq!(wire.recv(Duration::from_millis(2)).await.unwrap(), None);
        // The printer runs on its own thread, at the far end of the terminal.
        let peer = std::thread::spawn(move || {
            let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
            let mut buf = [0; 256];
            loop {
                let n = match master.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) => {
                        break;
                    }
                    Err(e) => panic!("terminal read: {e}"),
                };
                printer.feed(&buf[..n]);
                while let Some(out) = printer.drain() {
                    master.write_all(&out).unwrap();
                }
            }
            printer
        });
        // Real time here, so the waits are shortened.
        let timing = Timing {
            reply: Duration::from_millis(300),
            settle: Duration::from_millis(5),
            poll: Duration::from_millis(5),
            ..Timing::default()
        };
        let mut session = Session::with_timing(wire, timing);
        let id = session.identify().await.unwrap();
        assert_eq!(id.model.unwrap().name, "M3");
        let mask = crate::Mask {
            width: 16,
            height: 3,
            dpi: 300,
            bits: vec![0xA5, 0x01, 0, 0, 0xFF, 0xFF],
        };
        let rows = Rows::from_mask(&mask, crate::printers::Direction::Top);
        let job = Job {
            rows: &rows,
            copies: 2,
            density: Density::for_model(3, "M3").unwrap(),
            label_type: 1,
            head_dots: u32::from(id.reported_head.unwrap()),
            fast: false,
        };
        session.print(&id, &job).await.unwrap();
        assert_eq!(session.close().await, None);
        let printer = peer.join().unwrap();
        assert!(printer.violations.is_empty(), "{:?}", printer.violations);
        assert_eq!(printer.printed(), 2);
        assert_eq!(printer.pages.len(), 1);
        assert_eq!(printer.pages[0].rows, rows.rows);
    }

    // Exercise the serial write syscalls on a bounded local socket. Setup and cleanup
    // use the simulated M3; the peer can withhold output space without touching a port.
    #[tokio::test(start_paused = true)]
    async fn blocked_serial_submissions_service_faults_and_release_known_zero_intent() {
        use crate::niimbot::{PrinterFault, frame::Frame, session::PrintControl};
        use std::os::{fd::OwnedFd, unix::net::UnixStream};

        #[derive(Clone, Copy)]
        enum Wake {
            Fault,
            Silence,
            Disconnect,
        }
        struct Port {
            printer: SimulatedPrinter,
            serial: SerialWire,
            peer: UnixStream,
            submitted: usize,
            prefix: usize,
            wake: Wake,
            blocked: bool,
        }
        impl Port {
            fn fill_output(&self) {
                let mut writer = self.serial.0.as_ref().unwrap().get_ref();
                loop {
                    match writer.write(&[0x99; 4096]) {
                        Ok(n) => assert!(n > 0),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                        Err(e) => panic!("socket write: {e}"),
                    }
                }
            }
        }
        impl Wire for Port {
            async fn send(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
                assert_eq!(self.submitted, 0, "control inside unfinished raster");
                self.printer.send(bytes).await
            }
            async fn send_with(
                &mut self,
                bytes: &[u8],
                submitted: impl FnOnce(),
            ) -> Result<usize, LinkError> {
                let bytes = &bytes[..bytes.len().min(self.prefix.max(1))];
                let n = self.serial.send_with(bytes, submitted).await?;
                self.submitted += n;
                if n > 0 {
                    assert!(!self.blocked, "raster after the pending fault");
                    self.fill_output();
                }
                Ok(n)
            }
            async fn wait_after_backpressure(&mut self) -> Result<(), LinkError> {
                self.blocked = true;
                if matches!(self.wake, Wake::Disconnect) {
                    self.peer.shutdown(std::net::Shutdown::Write).unwrap();
                } else if matches!(self.wake, Wake::Fault) {
                    self.peer
                        .write_all(&Frame::new(0xdb, vec![7]).encode())
                        .unwrap();
                    let mut outgoing = Vec::new();
                    assert_eq!(
                        self.peer.read_to_end(&mut outgoing).unwrap_err().kind(),
                        io::ErrorKind::WouldBlock
                    );
                    assert!(outgoing.len() > self.prefix);
                }
                self.serial.wait_after_backpressure().await
            }
            async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, LinkError> {
                if let Some(data) = self.serial.recv(Duration::ZERO).await? {
                    return Ok(Some(data));
                }
                self.printer.recv(wait).await
            }
            async fn close(&mut self) -> Option<String> {
                self.printer.close().await
            }
        }

        for (prefix, wake) in [
            (0, Wake::Fault),
            (7, Wake::Fault),
            (0, Wake::Silence),
            (7, Wake::Disconnect),
        ] {
            let (socket, peer) = UnixStream::pair().unwrap();
            socket.set_nonblocking(true).unwrap();
            peer.set_nonblocking(true).unwrap();
            // SAFETY: the registered File owns this socket descriptor until drop.
            let fd = unsafe { AsyncFd::register(File::from(OwnedFd::from(socket))) }.unwrap();
            drop(fd.writable().await.unwrap());
            let port = Port {
                serial: SerialWire(Some(fd)),
                peer,
                submitted: 0,
                prefix,
                blocked: false,
                wake,
                printer: SimulatedPrinter::new("M3", Routine::WholeImage),
            };
            if prefix == 0 {
                port.fill_output();
            }
            let mut session = Session::new(port);
            let identity = session.identify().await.unwrap();
            let counts = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let observed = counts.clone();
            let mut control = PrintControl::new(|_| {});
            control.set_checkpoint(move |c| {
                observed.lock().unwrap().push(c.pending);
                Ok(())
            });
            session.set_print_control(Some(control));
            let rows = Rows {
                width: 472,
                rows: vec![vec![0x55; 59]; 20],
            };
            let job = Job {
                rows: &rows,
                copies: 1,
                density: Density::for_model(3, "M3").unwrap(),
                label_type: 1,
                head_dots: 850,
                fast: false,
            };
            let failure = session.print(&identity, &job).await.unwrap_err();
            assert_eq!(failure.dispatched, prefix > 0);
            let port = session.into_wire();
            assert!(port.blocked);
            assert_eq!(port.submitted, prefix);
            assert_eq!(port.printer.printed(), 0);
            assert_eq!(
                failure.error,
                match wake {
                    Wake::Fault => Error::Printer(PrinterFault(7)),
                    Wake::Silence => Error::Transport(LinkError::Timeout),
                    Wake::Disconnect => Error::Transport(LinkError::Disconnected),
                }
            );
            assert_eq!(
                counts.lock().unwrap().as_slice(),
                if prefix == 0 { &[1, 0][..] } else { &[1][..] }
            );
        }
    }

    #[test]
    fn usb_descriptors_rank_previously_verified_ids_first() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let node = fs::metadata(dir).unwrap();
        fs::write(dir.join("busnum"), "1").unwrap();
        fs::write(dir.join("devnum"), "3").unwrap();
        fs::write(dir.join("idVendor"), "3513\n").unwrap();
        fs::write(dir.join("idProduct"), "0042\n").unwrap();
        fs::write(dir.join("product"), "Thermal printer\n").unwrap();
        let (rank, port) = describe("/dev/ttyACM9", dir, &node, Some([0x3513, 0x42]))
            .unwrap()
            .unwrap();
        assert_eq!(rank, 0);
        assert_eq!(port.usb_identity.unwrap().ids(), [NIIMBOT_VENDOR, 0x42]);
        assert_eq!(port.name, "Thermal printer · 3513:0042");
        assert_eq!(port.model, None);
        assert_eq!(
            describe("/dev/ttyACM9", dir, &node, None)
                .unwrap()
                .unwrap()
                .0,
            2
        );
        fs::write(dir.join("product"), "NIIMBOT M3").unwrap();
        assert_eq!(
            describe("/dev/ttyACM9", dir, &node, None)
                .unwrap()
                .unwrap()
                .0,
            1
        );
    }

    #[test]
    fn matching_names_and_saved_ids_never_list_unrelated_serial_ports() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let node = fs::metadata(dir).unwrap();
        fs::write(dir.join("busnum"), "1").unwrap();
        fs::write(dir.join("devnum"), "3").unwrap();
        fs::write(dir.join("idProduct"), "000b").unwrap();
        fs::write(dir.join("idVendor"), "07fd").unwrap();
        for name in ["M2", "MOTU M Series", "NIIMBOT M3"] {
            fs::write(dir.join("product"), name).unwrap();
            assert!(
                describe("/dev/ttyACM1", dir, &node, Some([0x07fd, 0x000b]))
                    .unwrap()
                    .is_none()
            );
        }
        fs::remove_file(dir.join("idVendor")).unwrap();
        assert!(
            describe("/dev/ttyACM1", dir, &node, None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn simulation_never_reads_system_usb_descriptors() {
        assert!(crate::link::hardware_blocked());
        assert_eq!(usb_ids("/dev/ttyACM0"), None);
        assert!(ports(Some([NIIMBOT_VENDOR, 1])).unwrap().is_empty());
    }

    #[test]
    fn port_selection_only_accepts_numbered_acm_devices() {
        assert!(is_port("/dev/ttyACM01"));
        for path in [
            "/dev/ttyACM",
            "/dev/ttyACM0/../ttyS1",
            "/dev/ttyUSB0",
            "/tmp/ttyACM0",
        ] {
            assert!(!is_port(path));
        }
    }
}
