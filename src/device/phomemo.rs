//! Phomemo connections: open the selected transport once, then identify and print on that same
//! channel, and close it with any warning it leaves.
use super::{
    Device, Job, LinkError, Model, PrintDestination, PrintFailure, Problem, Verified,
    finish_connection, radio_guard, runtime, transport,
};
use crate::link::Wire;
use crate::phomemo::{self, session, simulated::Simulated};
use crate::printers::{Tier, Vendor};
use crate::{Mask, numbering::FrozenDate};

/// IDs of the simulated printers, which exist only while `PEELWELL_SIMULATED_PRINTER` is set.
pub(super) const SIMULATED: &str = "phomemo:simulated:";

/// Whether a saved printer ID is a Phomemo connection.
pub(super) fn is_endpoint(id: &str) -> bool {
    [
        SIMULATED,
        phomemo::ble::PREFIX,
        phomemo::USB_PREFIX,
        phomemo::RFCOMM_PREFIX,
    ]
    .into_iter()
    .any(|prefix| id.starts_with(prefix))
}

/// During simulation, one simulated printer per experimental model when a Phomemo scenario is
/// running, and none otherwise. `None` outside simulation.
pub(super) fn simulated_devices(scenario: super::Scenario) -> Vec<Device> {
    if !matches!(scenario, super::Scenario::Phomemo(_)) {
        return Vec::new();
    }
    phomemo::catalog::MODELS
        .iter()
        .filter(|m| m.tier == Tier::Experimental)
        .map(|m| Device {
            id: format!("{SIMULATED}{}", m.name),
            name: format!("Phomemo {} (simulated)", m.name),
            model: Some(m.name),
            rssi: None,
            usb_identity: None,
        })
        .collect()
}

fn verified(model: Model, state: session::Status) -> Verified {
    Verified {
        model: model.name.into(),
        model_id: 0,
        protocol: 0,
        high_speed: false,
        usb_identity: None,
        sample_routine: None,
        connection_warning: None,
        firmware: state.firmware,
        hardware: None,
        battery: state.battery,
        head_dots: model.head_dots,
        roll: None,
        stock_code: None,
        roll_tag: None,
        roll_type: state.media.map(|m| m.label_type()),
        roll_printed: 0,
        starting_roll: None,
        attempts: 1,
    }
}

/// What a connection is for: a read-only check, or a counted job.
#[derive(Clone, Copy)]
enum Task<'a> {
    Verify,
    Print {
        job: &'a Job<'a>,
        pages: Option<&'a [Mask]>,
        date: Option<&'a FrozenDate>,
    },
}

async fn operate(
    mut wire: impl Wire,
    model: Model,
    task: Task<'_>,
) -> Result<Verified, PrintFailure> {
    let state = match task {
        Task::Print { job, pages, date } => {
            session::print(&mut wire, model, job, pages, date).await
        }
        Task::Verify => session::identify(&mut wire, model)
            .await
            .map_err(PrintFailure::from),
    };
    finish_connection(state.map(|status| verified(model, status)), wire.close()).await
}

fn run(
    target: PrintDestination,
    experimental: bool,
    task: Task<'_>,
) -> Result<Verified, PrintFailure> {
    let id = target.id;
    let refuse = |detail: &str| PrintFailure::before_printing(Problem::Unsupported, detail);
    if !experimental {
        return Err(refuse(
            "Allow experimental printers in Settings to use Phomemo printers.",
        ));
    }
    let simulation = super::Scenario::configured()
        .transpose()
        .map_err(|message| refuse(&message))?;
    match (id.strip_prefix(SIMULATED), simulation) {
        (Some(name), Some(scenario)) => {
            let model = crate::printers::named(name)
                .filter(|m| m.vendor == Vendor::Phomemo && m.printable(experimental))
                .ok_or_else(|| refuse("Choose a simulated Phomemo printer."))?;
            let super::Scenario::Phomemo(fault) = scenario else {
                return Err(refuse("This simulation has no Phomemo printer."));
            };
            let rt = runtime()?;
            return rt.block_on(operate(Simulated::new(model, fault), model, task));
        }
        (Some(_), None) => {
            return Err(refuse(
                "A simulated printer runs only in a simulation session.",
            ));
        }
        (None, Some(_)) => {
            return Err(refuse(
                "Physical printers are unavailable during simulation.",
            ));
        }
        (None, None) => {}
    }
    let _guard = (!id.starts_with(phomemo::USB_PREFIX))
        .then(radio_guard)
        .transpose()?;
    let rt = runtime()?;
    rt.block_on(async {
        if id.starts_with(phomemo::ble::PREFIX) {
            let (model, wire) = phomemo::ble::open(id)
                .await
                .map_err(|e| PrintFailure::from(transport(e)))?;
            return operate(wire, model, task).await;
        }
        #[cfg(target_os = "linux")]
        {
            if id.starts_with(phomemo::USB_PREFIX) {
                let (model, wire) = phomemo::usb::open(id, target.usb).map_err(|e| {
                    PrintFailure::before_printing(
                        Problem::Failed,
                        format!("Couldn't open the selected USB printer: {e}"),
                    )
                })?;
                return operate(wire, model, task).await;
            }
            if id.starts_with(phomemo::RFCOMM_PREFIX) {
                let (model, wire) = phomemo::rfcomm::open(id)
                    .await
                    .map_err(|e| PrintFailure::from(transport(e)))?;
                return operate(wire, model, task).await;
            }
        }
        Err(refuse("This Phomemo connection isn't available here."))
    })
}

pub(super) fn verify(target: PrintDestination, experimental: bool) -> Result<Verified, LinkError> {
    run(target, experimental, Task::Verify).map_err(LinkError::from)
}

pub(super) fn print(
    target: PrintDestination,
    job: &Job<'_>,
    pages: Option<&[Mask]>,
    date: Option<&FrozenDate>,
) -> Result<Verified, PrintFailure> {
    run(target, job.experimental, Task::Print { job, pages, date })
}
