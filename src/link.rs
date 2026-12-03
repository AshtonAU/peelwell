#![cfg_attr(not(test), deny(clippy::cast_possible_truncation))]
//! Byte channels shared by every printer driver, and the Linux checks for printer-class USB
//! ports. A driver speaks its own protocol over a [`Wire`]; the transport underneath (Bluetooth
//! LE, a serial port, a USB printer port or a simulated printer) is interchangeable.
use std::time::Duration;

pub(crate) mod ble;
#[cfg(target_os = "linux")]
pub(crate) mod fd;
pub(crate) mod pairing;
#[cfg(target_os = "linux")]
pub(crate) mod usblp;
pub(crate) use pairing::pair_manually;

/// Why a real adapter, port or printer wasn't touched.
pub(crate) const HARDWARE_BLOCKED: &str =
    "Real printers and adapters are unavailable in tests and simulated sessions.";

/// Whether real hardware is off limits: in unit tests, and whenever a simulated printer is
/// running (`PEELWELL_SIMULATED_PRINTER`). Every path that would reach BlueZ, btleplug, a
/// serial port or a USB printer port checks this first.
pub(crate) fn hardware_blocked() -> bool {
    cfg!(test) || crate::device::simulation().is_some()
}

/// How a printer reports progress while a page is still being transferred.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PageStatus {
    Framed,
    Silent,
}

/// A byte link to a printer. One write may hold part of a command or several commands, and one
/// read may return any number of bytes; each driver reassembles its own replies.
pub trait Wire {
    /// Sends bytes in order. A transport with a write limit splits them itself.
    fn send(&mut self, bytes: &[u8]) -> impl Future<Output = Result<(), Error>>;
    /// Wait for activity after backpressure. Input can wake a sender to inspect a fault.
    fn wait_after_backpressure(&mut self) -> impl Future<Output = Result<(), Error>> {
        std::future::ready(Ok(()))
    }
    /// Submit a raster prefix, calling `submitted` once a write could have reached the
    /// backend. Zero means backpressure: wait for readiness and check input again.
    fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> impl Future<Output = Result<usize, Error>> {
        async {
            submitted();
            self.send(bytes).await?;
            Ok(bytes.len())
        }
    }
    /// Sends one page. Paced links monitor any early status while waiting for credits.
    fn send_page(
        &mut self,
        bytes: &[u8],
        _status: PageStatus,
    ) -> impl Future<Output = Result<(), Error>> {
        self.send(bytes)
    }
    /// Waits up to `wait` for bytes. `None` means nothing arrived in time.
    fn recv(&mut self, wait: Duration) -> impl Future<Output = Result<Option<Vec<u8>>, Error>>;
    /// Disconnects. Returns a warning when the connection left something for the person to
    /// check, such as a change to the system's Bluetooth pairing.
    fn close(&mut self) -> impl Future<Output = Option<String>>;
    /// The largest single write the link carries, for links with one (Bluetooth LE).
    fn max_write(&self) -> Option<usize> {
        None
    }
}

/// Why a transport stopped. Each driver turns these into its own errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The transport failed, with the platform's own words.
    Link(String),
    /// A transport operation didn't finish in time.
    Timeout,
    NoAdapter,
    Busy,
    Disconnected,
    /// The chosen device isn't in range any more.
    Gone,
    /// An unpaired printer refused access for want of authentication or encryption.
    PairingRequired,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Link(why) => {
                f.write_str(&crate::diag!("printer.protocol.link.failed", error = why))
            }
            Error::Busy => f.write_str(crate::diag!("workflow.printer.problem.busy.advice")),
            Error::NoAdapter => f.write_str(crate::diag!("printer.protocol.link.no_adapter")),
            Error::Timeout => f.write_str(crate::diag!("printer.protocol.link.timeout")),
            Error::Disconnected => f.write_str(crate::diag!("printer.protocol.link.disconnected")),
            Error::Gone => f.write_str(crate::diag!("printer.protocol.link.gone")),
            Error::PairingRequired => f.write_str(pair_manually()),
        }
    }
}

impl std::error::Error for Error {}
