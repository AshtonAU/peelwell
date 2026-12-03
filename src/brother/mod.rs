#![cfg_attr(not(test), deny(clippy::cast_possible_truncation))]
//! Monochrome USB raster printing. The status, tape geometry and commands come
//! from the two Brother Raster Command References listed in printer-connections.md.
use std::io::{Read, Write};

use crate::device::{Device, Job, LinkError, PrintDestination, PrintFailure, Problem, Verified};
use crate::printers::{Direction, Model, Tier, Vendor};
use crate::{Mask, Media, units::mm_to_dots};

mod simulated;
#[cfg(test)]
mod tests;
#[cfg(target_os = "linux")]
mod usb;

pub(crate) const MODELS: [Model; 2] = [PT, QL];

pub(crate) const PT: Model = Model {
    vendor: Vendor::Brother,
    name: "PT-P750W",
    ids: &[0x68],
    dpi: 180,
    direction: Direction::Left,
    head_dots: 128,
    density_min: 1,
    density_max: 1,
    density_default: 1,
    max_feed_dots: Some(7086),
    label_types: &[3],
    tier: Tier::Experimental,
    simulated_tests: true,
    printhead_dots: None,
    oem: None,
};
pub(crate) const QL: Model = Model {
    name: "QL-800",
    ids: &[0x38],
    dpi: 300,
    direction: Direction::Top,
    head_dots: 720,
    max_feed_dots: Some(11811),
    label_types: &[1, 3],
    ..PT
};

fn error(detail: impl Into<String>) -> LinkError {
    LinkError {
        problem: Problem::Failed,
        detail: detail.into(),
    }
}

pub const SIMULATED_PREFIX: &str = "usb:simulated:";

pub(crate) fn discover() -> Result<Vec<Device>, LinkError> {
    #[cfg(target_os = "linux")]
    {
        usb::discover().map_err(|e| error(format!("USB printer discovery: {e}")))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(Vec::new())
    }
}

trait Port: Read + Write {}
impl<T: Read + Write> Port for T {}

fn check_transport(id: &str, simulation: bool) -> Result<(), LinkError> {
    match (id.starts_with(SIMULATED_PREFIX), simulation) {
        (true, false) => Err(error(
            "A simulated printer can only run in an explicit simulator session.",
        )),
        (false, true) => Err(error(
            "Physical USB printers are unavailable during simulation.",
        )),
        _ => Ok(()),
    }
}

fn open(target: PrintDestination, experimental: bool) -> Result<(Model, Box<dyn Port>), LinkError> {
    let id = target.id;
    if !experimental {
        return Err(error(
            "Enable experimental printers in Settings to use Brother USB.",
        ));
    }
    let scenario = crate::device::Scenario::configured()
        .transpose()
        .map_err(error)?;
    check_transport(id, scenario.is_some())?;
    if let Some(name) = id.strip_prefix(SIMULATED_PREFIX) {
        let model = MODELS
            .into_iter()
            .find(|m| m.name == name)
            .ok_or_else(|| error("Unknown simulated Brother printer"))?;
        let mut receiver = simulated::Simulated::new(model);
        receiver.fail_after_page = scenario == Some(crate::device::Scenario::BrotherInterrupted);
        return Ok((model, Box::new(receiver)));
    }
    #[cfg(target_os = "linux")]
    {
        usb::open(id, target.usb)
            .map(|(model, port)| (model, Box::new(port) as Box<dyn Port>))
            .map_err(|e| error(format!("Could not open the selected USB printer: {e}")))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(error("Brother USB printing requires Linux with usblp."))
    }
}

const STATUS_QUERY: &[u8] = b"\x1biS";
const INITIALIZE_RASTER: &[u8] = b"\x1b@\x1bia\x01";
const DISABLE_AUTOMATIC_STATUS: &[u8] = b"\x1bi!\0";
const PRINT_INFORMATION: &[u8] = b"\x1biz";
const CUT_OPTIONS: &[u8] = b"\x1biM\x40\x1biA\x01\x1biK\x08";
const SET_MARGIN: &[u8] = b"\x1bid";
const END_PAGE: u8 = 0x1a;
const DEFAULT_TAPE_LENGTH_MM: u8 = 40;
const MAX_PAGE_NOTIFICATIONS: usize = 64;

struct Status([u8; 32]);

impl Status {
    const MODEL_ID: usize = 4;
    const ERROR_1: usize = 8;
    const ERROR_2: usize = 9;
    const MEDIA_WIDTH: usize = 10;
    const MEDIA_TYPE: usize = 11;
    const MEDIA_LENGTH: usize = 17;
    const STATUS_TYPE: usize = 18;
    const PHASE_TYPE: usize = 19;
    const AFTER_PHASE: usize = 22;

    fn media_type(&self) -> u8 {
        self.0[Self::MEDIA_TYPE]
    }

    fn size_mm(&self) -> (u8, u8) {
        (self.0[Self::MEDIA_WIDTH], self.0[Self::MEDIA_LENGTH])
    }

    fn read(link: &mut impl Read, expected: &Model) -> Result<Self, String> {
        let mut bytes = [0; 32];
        link.read_exact(&mut bytes)
            .map_err(|e| format!("Reading Brother status: {e}"))?;
        crate::print_log::frame("RX", &bytes, false);
        let series = if *expected == PT { b'0' } else { b'4' };
        if bytes[..4] != [0x80, 32, b'B', series]
            || u16::from(bytes[Self::MODEL_ID]) != expected.ids[0]
        {
            return Err(format!(
                "Status does not identify the chosen Brother {}.",
                expected.name
            ));
        }
        if bytes[Self::ERROR_1] != 0
            || bytes[Self::ERROR_2] != 0
            || matches!(bytes[Self::STATUS_TYPE], 2..=4)
        {
            return Err(format!(
                "Brother {} reported an error (status {}, flags {:02x}/{:02x}).",
                expected.name,
                bytes[Self::STATUS_TYPE],
                bytes[Self::ERROR_1],
                bytes[Self::ERROR_2]
            ));
        }
        Ok(Self(bytes))
    }

    fn query(link: &mut (impl Read + Write), model: &Model) -> Result<Self, String> {
        crate::print_log::frame("TX", STATUS_QUERY, false);
        link.write_all(STATUS_QUERY).map_err(|e| e.to_string())?;
        let status = Self::read(link, model)?;
        if status.0[Self::STATUS_TYPE..Self::AFTER_PHASE] != [0; 4] {
            return Err("The printer did not report an idle status response.".into());
        }
        Ok(status)
    }
}

pub(crate) fn verify(target: PrintDestination, experimental: bool) -> Result<Verified, LinkError> {
    let (model, mut link) = open(target, experimental)?;
    let status = Status::query(&mut link, &model).map_err(error)?;
    Ok(verified(model, status.media_type()))
}

fn verified(model: Model, media: u8) -> Verified {
    Verified {
        model: model.name.into(),
        model_id: model.ids[0],
        protocol: 0,
        high_speed: false,
        usb_identity: None,
        sample_routine: None,
        connection_warning: None,
        firmware: None,
        hardware: None,
        battery: None,
        head_dots: model.head_dots,
        roll: None,
        stock_code: None,
        roll_tag: None,
        roll_type: match (model, media) {
            (PT, 1 | 3) | (QL, 0x4a) => Some(3),
            (QL, 0x4b) => Some(1),
            _ => None,
        },
        roll_printed: 0,
        starting_roll: None,
        attempts: 1,
    }
}

// Status dimensions in mm, usable pins, right-hand pin offset, label edge to first printable dot.
// Keep only rectangular media for which a full Peelwell canvas fits the head.
const PT_TAPE: &[(u8, u32, u32, u32)] = &[
    (6, 32, 48, 5),
    (9, 50, 39, 7),
    (12, 70, 29, 7),
    (18, 112, 8, 8),
];
const QL_TAPE: &[(u8, u32, u32, u32)] = &[
    (12, 106, 29, 18),
    (29, 306, 6, 18),
    (38, 413, 12, 18),
    (50, 554, 12, 18),
];
// Die-cut width and length in mm, usable pins, right-hand offset, printable rows.
const QL_LABEL: &[(u8, u8, u32, u32, u32)] = &[
    (17, 54, 165, 0, 566),
    (17, 87, 165, 0, 956),
    (23, 23, 236, 42, 202),
    (29, 42, 306, 6, 425),
    (29, 90, 306, 6, 991),
    (38, 90, 413, 12, 991),
    (39, 48, 425, 6, 495),
];

pub(crate) fn sizes(model: &Model, media: Media) -> Option<Vec<(u8, u8)>> {
    let table = match (*model, media) {
        (PT, Media::Continuous) => PT_TAPE,
        (QL, Media::Continuous) => QL_TAPE,
        (QL, Media::Gap) => return Some(QL_LABEL.iter().map(|r| (r.0, r.1)).collect()),
        _ => return None,
    };
    Some(
        table
            .iter()
            .map(|r| (r.0, DEFAULT_TAPE_LENGTH_MM))
            .collect(),
    )
}

pub(crate) struct Layout {
    width: u8,
    length: u8,
    pins: u32,
    right: u32,
    edge: u32,
    start: u32,
    rows: u32,
    margin: u8,
}

impl Layout {
    pub(crate) fn for_job(job: &Job) -> Result<Self, String> {
        if job.offset != Default::default() {
            return Err("Set both calibration offsets to zero for Brother raster printing.".into());
        }
        let model = job.model;
        let across = model.across(job.mask.width, job.mask.height);
        let along = model.along(job.mask.width, job.mask.height);
        let dots = |mm: u8| mm_to_dots(f32::from(mm), model.dpi);
        let layout = if job.media == Media::Continuous {
            let (table, margin, min) = if model == PT {
                (PT_TAPE, 14u8, 31)
            } else {
                (QL_TAPE, 35, 150)
            };
            let &(width, pins, right, edge) = table
                .iter()
                .find(|(w, ..)| dots(*w) == across)
                .ok_or_else(|| {
                    format!(
                        "Choose a supported {} tape width: {} mm.",
                        model.name,
                        table
                            .iter()
                            .map(|r| r.0.to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
            if along < min {
                return Err("The label is shorter than the minimum tape length.".into());
            }
            Self {
                width,
                length: 0,
                pins,
                right,
                edge,
                start: margin.into(),
                rows: along - 2 * u32::from(margin),
                margin,
            }
        } else if model == QL && job.media == Media::Gap {
            let &(width, length, pins, right, rows) = QL_LABEL
                .iter()
                .find(|(w, l, ..)| dots(*w) == across && dots(*l) == along)
                .ok_or("Choose a supported rectangular QL-800 die-cut label size.")?;
            Self {
                width,
                length,
                pins,
                right,
                edge: 18,
                start: 35,
                rows,
                margin: 0,
            }
        } else {
            return Err("This Brother printer does not accept the approved media.".into());
        };
        if let Some([l, t, r, b]) = job.mask.ink_bounds() {
            let (left, right, first, last) = if model.direction == Direction::Top {
                (l, r, t, b)
            } else {
                (across - 1 - b, across - 1 - t, l, r)
            };
            if left < layout.edge
                || right >= layout.edge + layout.pins
                || first < layout.start
                || last >= layout.start + layout.rows
            {
                return Err("Ink falls in the tape's unprintable margins. Move the artwork inward and approve again.".into());
            }
        }
        Ok(layout)
    }

    pub(crate) fn image(&self, job: &Job) -> Mask {
        let mut image = Mask::blank(job.model.head_dots, self.rows);
        image.dpi = job.mask.dpi;
        let stride = image.width / 8;
        for y in 0..self.rows {
            for x in 0..self.pins {
                let across = self.edge + x;
                let along = self.start + y;
                let (sx, sy) = job.model.direction.source_dot(job.mask, across, along);
                if job.mask.ink(sx, sy) {
                    // Both references put the right-hand margin in the first byte.
                    let pin = self.right + self.pins - 1 - x;
                    image.bits[(y * stride + pin / 8) as usize] |= 0x80 >> (pin % 8);
                }
            }
        }
        image
    }

    fn media_command(&self, status: &Status, model: Model) -> Result<u8, String> {
        if status.size_mm() != (self.width, self.length) {
            return Err(format!(
                "Loaded media reports {} × {} mm. Load the approved width and label type.",
                status.size_mm().0,
                status.size_mm().1
            ));
        }
        match (model, self.length, status.media_type()) {
            (PT, 0, kind @ (1 | 3)) => Ok(kind),
            (QL, 0, 0x4a) => Ok(0x0a),
            (QL, 1.., 0x4b) => Ok(0x0b),
            _ => Err("The loaded media type does not match the approval.".into()),
        }
    }

    fn page(&self, job: &Job, kind: u8, image: &Mask) -> Vec<u8> {
        let pt = job.model == PT;
        let mut out = vec![0; if pt { 100 } else { 400 }];
        out.extend_from_slice(INITIALIZE_RASTER);
        if !pt {
            out.extend_from_slice(DISABLE_AUTOMATIC_STATUS);
        }
        out.extend_from_slice(PRINT_INFORMATION);
        // Width, length and kind are all mandatory; leave printer-side recovery off.
        out.extend_from_slice(&[0x0e, kind, self.width, self.length]);
        out.extend_from_slice(&self.rows.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(CUT_OPTIONS);
        out.extend_from_slice(SET_MARGIN);
        out.extend_from_slice(&[self.margin, 0]);
        if pt {
            out.extend_from_slice(b"M\0");
        }
        for row in image.bits.chunks_exact((image.width / 8) as usize) {
            out.extend_from_slice(if pt { b"G\x10\0" } else { b"g\0\x5a" });
            out.extend_from_slice(row);
        }
        out.push(END_PAGE);
        out
    }
}

fn run(
    link: &mut (impl Read + Write),
    connected: Model,
    job: &Job,
    numbered: Option<&[Mask]>,
    date: Option<&crate::numbering::FrozenDate>,
    mut today: impl FnMut() -> chrono::NaiveDate,
) -> Result<Verified, PrintFailure> {
    if connected != job.model {
        return Err(error("The selected USB printer differs from the approved printer.").into());
    }
    let layout = Layout::for_job(job).map_err(error)?;
    if numbered.is_some_and(|masks| masks.len() != job.copies as usize) {
        return Err(error("The number of prepared labels differs from the approved run.").into());
    }
    let fixed_image = layout.image(job);
    let mut started = false;
    let result = (|| -> Result<Verified, String> {
        let mut last = None;
        for index in 0..job.copies as usize {
            let status = Status::query(link, &connected)?;
            let kind = layout.media_command(&status, connected)?;
            let prepared_image;
            let image = match numbered {
                Some(masks) => {
                    prepared_image = layout.image(&Job {
                        mask: &masks[index],
                        ..*job
                    });
                    &prepared_image
                }
                None => &fixed_image,
            };
            let page = layout.page(job, kind, image);
            crate::device::check_page_date(date, &mut today)?;
            started = true;
            crate::print_log::frame("TX", &page, true);
            link.write_all(&page)
                .map_err(|e| format!("Writing Brother page: {e}"))?;
            let mut complete = false;
            let mut ready = false;
            for _ in 0..MAX_PAGE_NOTIFICATIONS {
                let status = Status::read(link, &connected)?;
                match status.0[Status::STATUS_TYPE] {
                    1 => complete = true,
                    6 if status.0[Status::PHASE_TYPE..Status::AFTER_PHASE] == [0; 3]
                        && complete =>
                    {
                        ready = true;
                        break;
                    }
                    5 | 6 => {}
                    _ => return Err("Unexpected status while waiting for the printed page.".into()),
                }
            }
            if !ready {
                return Err("Printer did not confirm completion and return to idle.".into());
            }
            last = Some(verified(connected, status.media_type()));
        }
        last.ok_or_else(|| "Choose at least one copy.".into())
    })();
    result.map_err(|detail| PrintFailure {
        problem: if started {
            Problem::Interrupted
        } else {
            Problem::Failed
        },
        detail,
        uncertain: started,
        transfers: None,
        refusal: None,
    })
}

pub(crate) fn print(
    target: PrintDestination,
    job: &Job,
    masks: Option<&[Mask]>,
    date: Option<&crate::numbering::FrozenDate>,
) -> Result<Verified, PrintFailure> {
    let (model, mut link) = open(target, job.experimental)?;
    run(&mut link, model, job, masks, date, crate::device::local_day)
}
