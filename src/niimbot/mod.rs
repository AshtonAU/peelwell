#![cfg_attr(not(test), deny(clippy::cast_possible_truncation))]
//! Peelwell's NIIMBOT driver.
//!
//! An independent implementation, written for interoperability with NIIMBOT printers. The
//! protocol facts it relies on (frame layout, opcodes, reply layouts, print sequences and each
//! model's technical details) were worked out from NIIMBOT's SDK documentation and the
//! behaviour of its SDKs, and checked against a real M3 where possible. No NIIMBOT code,
//! documentation text or data files are included. Whole-image frames are sent the same way on
//! both transports, and every approved row is preserved at strip boundaries.
//!
//! | Module | Holds |
//! | --- | --- |
//! | `frame` | Frame encoding, checksums and the receive-side reassembler. |
//! | `request` | Every request the driver can send. Nothing else produces outgoing bytes. |
//! | `reply` | Parsers for the printer's replies and notices. |
//! | `rows` | A proof turned into printhead rows, and the row frames for one batch. |
//! | `session` | The handshake, routine choice and the print routines. |
//! | `catalog` | Each NIIMBOT model's technical facts. |
//! | `ble`, `serial` | The Bluetooth LE and USB serial transports, over the shared [`Wire`]. USB is unverified: no vendor material covers it, so it carries the same frames by assumption. |
//! | `simulated` | A printer for tests that checks every command and decodes every dot. |
pub mod ble;
pub mod catalog;
pub mod frame;
pub mod image_block;
mod m3_capture;
pub mod reply;
#[cfg(test)]
mod reply_properties;
pub mod request;
pub mod rows;
#[cfg(target_os = "linux")]
pub mod serial;
pub mod session;
pub mod simulated;
#[cfg(test)]
mod tests;

pub use reply::{PrinterFault, Roll};
pub use rows::Rows;
pub use session::{Identity, Job, Session};

/// The byte link a session runs over; shared with the other printer drivers.
pub use crate::link::Wire;

/// Why the driver stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Transport(crate::link::Error),
    /// The device has none of the services and characteristics NIIMBOT printers use.
    NotAPrinter(usize),
    /// The printer never answered this step.
    NoAnswer(&'static str),
    /// The printer said it doesn't know the command for this step.
    NotSupported(&'static str),
    /// The printer kept refusing this step.
    Refused(&'static str),
    /// The stock setter returned its documented rejection of this label type.
    StockRefused,
    /// The operator requested a stop.
    Stopped,
    /// A reply was too short or out of range for this step.
    Garbled(&'static str),
    /// The printer said it's busy with something else.
    Busy,
    /// The printer answered the connection request from its firmware-recovery state.
    FirmwareRecovery,
    /// The printer speaks only the oldest protocol, which the Bluetooth SDK refuses as well.
    OldProtocol,
    /// The printer reported a fault.
    Printer(PrinterFault),
    /// Printing stopped making progress.
    Stalled,
    /// The job ran past the time it could reasonably take.
    Overdue,
    /// The job can't be described to this printer: too wide, too long, or an unusable setting.
    Job(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Transport(error) => error.fmt(f),
            Error::NotAPrinter(count) => {
                f.write_str(&crate::diag!("printer.protocol.not_printer", count = count))
            }
            Error::NoAnswer(step) => {
                f.write_str(&crate::diag!("printer.protocol.no_answer", step = step))
            }
            Error::NotSupported(step) => f.write_str(&crate::diag!(
                "printer.protocol.step_unsupported",
                step = step
            )),
            Error::StockRefused => f.write_str(crate::diag!("printer.protocol.stock_refused")),
            Error::Stopped => f.write_str(crate::diag!("press.live.stopped_reason")),
            Error::Refused(step) => {
                f.write_str(&crate::diag!("printer.protocol.refused", step = step))
            }
            Error::Garbled(step) => {
                f.write_str(&crate::diag!("printer.protocol.unreadable", step = step))
            }
            Error::Busy => f.write_str(crate::diag!("printer.protocol.busy")),
            Error::FirmwareRecovery => {
                f.write_str(crate::diag!("printer.protocol.firmware_recovery"))
            }
            Error::OldProtocol => f.write_str(crate::diag!("printer.protocol.old_protocol")),
            Error::Printer(fault) => f.write_str(&crate::diag!(
                "printer.protocol.fault",
                fault = fault.words()
            )),
            Error::Stalled => f.write_str(crate::diag!("printer.protocol.stalled")),
            Error::Overdue => f.write_str(crate::diag!("printer.protocol.overdue")),
            Error::Job(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<crate::link::Error> for Error {
    fn from(e: crate::link::Error) -> Error {
        Self::Transport(e)
    }
}
