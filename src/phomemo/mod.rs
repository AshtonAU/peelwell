#![cfg_attr(not(test), deny(clippy::cast_possible_truncation))]
//! Peelwell's experimental Phomemo driver. A page only goes to a printer that has just
//! identified itself by its serial number and reported itself ready.
//!
//! | Module | Holds |
//! | --- | --- |
//! | `catalog` | The models, their geometry and the serial prefixes that identify them. |
//! | `escpos`, `tspl` | Pages for the label printers (ESC/POS `GS v 0` raster) and the shipping printer (TSPL). |
//! | `reply`, `session` | Status parsing, identification and the counted print routine. |
//! | `credits` | Bluetooth LE pacing by the printer's own packet credits. |
//! | `ble`, `rfcomm`, `usb` | Bluetooth LE, previously paired Bluetooth serial (Linux) and printer-class USB (Linux). |
//! | `simulated` | A printer for tests that paces credits and decodes every page. |
pub mod ble;
pub mod catalog;
pub mod credits;
mod escpos;
mod reply;
#[cfg(target_os = "linux")]
pub mod rfcomm;
pub mod session;
pub mod simulated;
mod tspl;
#[cfg(target_os = "linux")]
pub mod usb;

use crate::{Mask, device::Job, printers::Direction};

/// Printer IDs for printer-class USB ports and paired Bluetooth serial printers (Linux only).
pub const USB_PREFIX: &str = "usb:phomemo:";
pub const RFCOMM_PREFIX: &str = "rfcomm:phomemo:";

/// The calibration offset as this printer applies it. The D-series packs sideways rows from
/// the opposite edge to NIIMBOT's sideways printers, so its offset turns the other way.
pub fn effective_offset(
    model: &crate::printers::Model,
    offset: crate::profiles::Offset,
) -> Result<crate::profiles::Offset, String> {
    offset.validate()?;
    Ok(if model.direction == Direction::Left {
        crate::profiles::Offset {
            x: -offset.x,
            y: -offset.y,
        }
    } else {
        offset
    })
}

/// Checks only a Phomemo job needs, beyond the shared ones.
pub fn validate(job: &Job) -> Result<(), String> {
    if job.model.direction == Direction::Right {
        return Err("Phomemo printers feed the top or left edge first.".into());
    }
    if job.model.shipping() && job.mask.height < crate::units::mm_to_dots(10.0, job.model.dpi) {
        return Err("The PM-241-BT needs a label at least 10 mm long.".into());
    }
    effective_offset(&job.model, job.offset)?.check_mask(job.mask, job.model.direction)
}

/// The rows the printer receives, packed most significant bit first, as a mask whose width
/// runs across the printhead.
pub fn image(job: &Job) -> Result<Mask, String> {
    crate::device::validate(job)?;
    let source =
        effective_offset(&job.model, job.offset)?.shifted(job.mask, job.model.direction)?;
    let across = job.model.across(source.width, source.height);
    let along = job.model.along(source.width, source.height);
    let width = if job.model.shipping() {
        across.div_ceil(8) * 8
    } else {
        job.model.head_dots
    };
    let mut image = Mask::blank(width, along);
    image.dpi = source.dpi;
    let stride = width / 8;
    // M-series stock sits in the middle of the printhead. Place it pin by pin before packing,
    // so sub-byte and odd widths keep the same margins on both sides.
    let offset = if catalog::centred(&job.model) {
        (width - across) / 2
    } else {
        0
    };
    // On D-series tape the image is sent from the far edge of the clockwise turn.
    let wire_direction = if job.model.direction.sideways() {
        Direction::Right
    } else {
        Direction::Top
    };
    for row in 0..along {
        for column in 0..across {
            let (x, y) = wire_direction.source_dot(&source, column, row);
            if source.ink(x, y) {
                let pin = offset + column;
                image.bits[(row * stride + pin / 8) as usize] |= 0x80 >> (pin % 8);
            }
        }
    }
    Ok(image)
}
