#![cfg_attr(not(test), deny(clippy::cast_possible_truncation))]
//! Blocking printer operations for a worker thread. Printing always re-identifies the
//! selected peripheral and waits for the printer to report the job done.
use crate::niimbot::ble::{BleWire, Radio};
use crate::niimbot::request::Density;
#[cfg(target_os = "linux")]
use crate::niimbot::serial::SerialWire;
#[cfg(target_os = "linux")]
pub use crate::niimbot::serial::{is_port as is_usb_port, ports as usb_devices, usb_ids};
use crate::niimbot::{self, Identity, Roll, Rows, Session, Wire};
use crate::printers::Vendor;
use crate::{Mask, Media, printers};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tokio::runtime::{Builder, Runtime};
use tokio::time::timeout;

pub use crate::niimbot::session::{PrintControl, names_media_fault};
pub use crate::printers::Model;

mod phomemo;
mod scenario;
pub use scenario::{
    CHANGED_ROLL_LINK, NEW_ROLL, PROGRESS_LINK, RUNS_OUT_ROLL, Scenario,
    run_out as simulated_run_out,
};

const SCAN_TIME: Duration = Duration::from_secs(6);
static RADIO: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// The model discovery suggests. A fresh handshake confirms it before every job.
    pub model: Option<&'static str>,
    pub rssi: Option<i16>,
    /// The physical USB enumeration observed during discovery.
    pub usb_identity: Option<UsbIdentity>,
}

#[cfg(not(target_os = "linux"))]
pub fn is_usb_port(_: &str) -> bool {
    false
}
#[cfg(not(target_os = "linux"))]
pub fn usb_devices(_: Option<[u16; 2]>) -> std::io::Result<Vec<Device>> {
    Ok(Vec::new())
}
/// Why a Bluetooth step couldn't finish, so the app can say what to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// The system Bluetooth service didn't answer.
    NoService,
    NoAdapter,
    /// The adapter is powered off.
    AdapterOff,
    /// The adapter is blocked by rfkill (a hardware switch or airplane mode).
    AdapterBlocked,
    /// Another Peelwell scan, check or print is using Bluetooth.
    Busy,
    /// The printer wasn't advertising: asleep, off, out of range or connected elsewhere.
    NotFound,
    Timeout,
    /// The device has no NIIMBOT serial characteristic.
    NotNiimbot,
    /// An unsupported printer or an unexpected print profile.
    Unsupported,
    /// A print stopped part-way; labels may have come out.
    Interrupted,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkError {
    pub problem: Problem,
    pub detail: String,
}

impl LinkError {
    pub(crate) fn new(problem: Problem, detail: impl Into<String>) -> Self {
        Self {
            problem,
            detail: detail.into(),
        }
    }

    /// Worth one more attempt: the printer may have been waking up or briefly out of range.
    pub fn retryable(&self) -> bool {
        matches!(self.problem, Problem::NotFound | Problem::Timeout)
    }
}

impl From<String> for LinkError {
    fn from(detail: String) -> Self {
        Self::new(Problem::Failed, detail)
    }
}
impl From<&str> for LinkError {
    fn from(detail: &str) -> Self {
        Self::new(Problem::Failed, detail)
    }
}
impl From<crate::link::Error> for LinkError {
    fn from(error: crate::link::Error) -> Self {
        link(error.into())
    }
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

/// What the app should suggest for a driver error. Transport failures arrive in the
/// platform's own words, so those are sorted by the few phrases that name a cause.
fn problem_of(e: &niimbot::Error) -> Problem {
    use niimbot::Error as E;
    match e {
        E::Transport(crate::link::Error::NoAdapter) => Problem::NoAdapter,
        E::Transport(crate::link::Error::Gone) => Problem::NotFound,
        E::Transport(crate::link::Error::Timeout) | E::NoAnswer(_) | E::Stalled | E::Overdue => {
            Problem::Timeout
        }
        E::NotAPrinter(_) => Problem::NotNiimbot,
        E::Stopped => Problem::Interrupted,
        E::Busy | E::Transport(crate::link::Error::Busy) => Problem::Busy,
        E::OldProtocol | E::FirmwareRecovery | E::NotSupported(_) | E::Job(_) => {
            Problem::Unsupported
        }
        E::Transport(crate::link::Error::Disconnected | crate::link::Error::PairingRequired)
        | E::Refused(_)
        | E::StockRefused
        | E::Garbled(_)
        | E::Printer(_) => Problem::Failed,
        E::Transport(crate::link::Error::Link(words)) => {
            let w = words.to_ascii_lowercase();
            if w.contains("dbus") || w.contains("d-bus") {
                Problem::NoService
            } else if w.contains("powered") || w.contains("not ready") {
                Problem::AdapterOff
            } else {
                Problem::Failed
            }
        }
    }
}

/// The Bluetooth adapter Peelwell uses: the first one the system lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Adapter {
    Ready { name: String },
    Off { blocked: Option<Block> },
    Missing,
    Unavailable(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    /// A hardware switch or firmware control.
    Hardware,
    /// rfkill, airplane mode or the desktop's Bluetooth switch.
    Software,
}

/// The kernel's rfkill state for Bluetooth radios, read without changing anything.
#[cfg(target_os = "linux")]
fn rfkill_block() -> Option<Block> {
    let entries = std::fs::read_dir("/sys/class/rfkill").ok()?;
    let mut soft = false;
    for e in entries.flatten() {
        let read = |f: &str| std::fs::read_to_string(e.path().join(f)).unwrap_or_default();
        if read("type").trim() != "bluetooth" {
            continue;
        }
        if read("hard").trim() == "1" {
            return Some(Block::Hardware);
        }
        soft |= read("soft").trim() == "1";
    }
    soft.then_some(Block::Software)
}

/// Reads the adapter's state through the system Bluetooth service. It never powers the adapter on or changes system
/// settings.
pub fn adapter_status() -> Adapter {
    if crate::link::hardware_blocked() {
        return Adapter::Unavailable(crate::link::HARDWARE_BLOCKED.into());
    }
    use btleplug::api::{Central as _, CentralState, Manager as _};
    let Ok(rt) = runtime() else {
        return Adapter::Unavailable("Couldn't start the Bluetooth worker.".into());
    };
    rt.block_on(async {
        timeout(Duration::from_secs(5), async {
            let manager = match btleplug::platform::Manager::new().await {
                Ok(m) => m,
                Err(e) => return Adapter::Unavailable(e.to_string()),
            };
            let adapters = match manager.adapters().await {
                Ok(a) => a,
                Err(e) => return Adapter::Unavailable(e.to_string()),
            };
            let Some(adapter) = adapters.into_iter().next() else {
                return Adapter::Missing;
            };
            match adapter.adapter_state().await {
                Ok(CentralState::PoweredOn) => Adapter::Ready {
                    name: adapter
                        .adapter_info()
                        .await
                        .ok()
                        .and_then(|i| i.split_whitespace().next().map(str::to_string))
                        .unwrap_or_else(|| "Bluetooth adapter".into()),
                },
                Ok(CentralState::PoweredOff) => Adapter::Off {
                    #[cfg(target_os = "linux")]
                    blocked: rfkill_block(),
                    #[cfg(not(target_os = "linux"))]
                    blocked: None,
                },
                Ok(CentralState::Unknown) => Adapter::Unavailable(
                    "Check Bluetooth access in system settings and try again.".into(),
                ),
                Err(e) => Adapter::Unavailable(e.to_string()),
            }
        })
        .await
        .unwrap_or_else(|_| Adapter::Unavailable("The Bluetooth service didn't answer.".into()))
    })
}

pub(crate) fn adapter_error(adapter: &Adapter) -> Option<LinkError> {
    Some(match adapter {
        Adapter::Ready { .. } => return None,
        Adapter::Off {
            blocked: Some(Block::Hardware),
        } => LinkError::new(
            Problem::AdapterBlocked,
            "A hardware switch has Bluetooth turned off.",
        ),
        Adapter::Off {
            blocked: Some(Block::Software),
        } => LinkError::new(
            Problem::AdapterBlocked,
            "Bluetooth is switched off in the system, or airplane mode is on.",
        ),
        Adapter::Off { blocked: None } => LinkError::new(
            Problem::AdapterOff,
            "Bluetooth is off. Turn it on to continue.",
        ),
        Adapter::Missing => LinkError::new(
            Problem::NoAdapter,
            "This computer has no Bluetooth adapter.",
        ),
        Adapter::Unavailable(why) => LinkError::new(
            Problem::NoService,
            format!("The system's Bluetooth service can't be reached: {why}"),
        ),
    })
}

/// A USB enumeration and character node captured during the read-only check.
/// It only lives for this process. Reconnecting the printer requires verifying again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbIdentity {
    pub(crate) ids: [u16; 2],
    #[cfg(target_os = "linux")]
    pub(crate) node: (u64, u64, u64),
    #[cfg(target_os = "linux")]
    pub(crate) enumeration: (u64, u64),
}

impl UsbIdentity {
    pub fn ids(self) -> [u16; 2] {
        self.ids
    }
}

/// What identifies a USB printer across unplugging and plugging it back in, read from its
/// descriptors without opening it: maker and product, its serial number and the hub port it's
/// in, where the system exposes them. Unlike [`UsbIdentity`] it survives a replug, so it only
/// decides whether Peelwell may check a printer by itself. The check still reads the printer's
/// identity, and every print still opens the enumeration that check verified.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsbFingerprint {
    pub ids: [u16; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// The USB topology path, such as `1-2.3`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
}

impl UsbFingerprint {
    /// A serial number or port as the system reports it: short, printable text.
    pub fn text_ok(value: &str) -> bool {
        !value.is_empty()
            && value.len() <= crate::units::USB_DESCRIPTOR_BYTES
            && !value.chars().any(char::is_control)
    }

    pub fn valid(&self) -> bool {
        self.serial.as_deref().is_none_or(Self::text_ok)
            && self.port.as_deref().is_none_or(Self::text_ok)
    }

    /// Whether this is the device `remembered` describes, as far as descriptors can tell: the
    /// same maker and product, and the same serial number when one was remembered. A device
    /// without a serial number can't be told from another of its kind, so the check that
    /// follows must also report the remembered model and printhead. The hub port doesn't
    /// count: moving the cable to another socket is still the same printer.
    pub fn same_device(&self, remembered: &Self) -> bool {
        self.ids == remembered.ids
            && match (&remembered.serial, &self.serial) {
                (Some(known), Some(serial)) => known == serial,
                (Some(_), None) => false,
                (None, _) => true,
            }
    }
}

/// A USB serial port found by [`usb_ports`], with what identifies its device across a replug
/// when the system could read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPort {
    pub device: Device,
    pub fingerprint: Option<UsbFingerprint>,
}

/// The NIIMBOT USB serial ports, for following a printer being plugged in and out. Like
/// discovery it only reads `/dev` and sysfs: nothing is opened. Empty in tests and simulated
/// sessions.
pub fn usb_ports(preferred: Option<[u16; 2]>) -> Result<Vec<UsbPort>, LinkError> {
    let devices = usb_devices(preferred)
        .map_err(|error| LinkError::new(Problem::Failed, error.to_string()))?;
    Ok(devices
        .into_iter()
        .map(|device| UsbPort {
            fingerprint: usb_fingerprint(&device.id, device.usb_identity),
            device,
        })
        .collect())
}

/// The lasting identity of the USB device on serial port `id`, while it's still the
/// enumeration `usb` names. `None` in tests and simulated sessions.
pub fn usb_fingerprint(id: &str, usb: Option<UsbIdentity>) -> Option<UsbFingerprint> {
    #[cfg(target_os = "linux")]
    return crate::link::usblp::fingerprint(id, usb?);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (id, usb);
        None
    }
}

/// The selected endpoint and, for physical USB, the device verified on that endpoint.
#[derive(Clone, Copy)]
pub struct PrintDestination<'a> {
    pub(crate) id: &'a str,
    pub(crate) usb: Option<UsbIdentity>,
}

impl<'a> PrintDestination<'a> {
    pub fn new(id: &'a str, usb: Option<UsbIdentity>) -> Self {
        Self { id, usb }
    }

    fn for_verification(id: &'a str) -> Result<Self, LinkError> {
        #[cfg(target_os = "linux")]
        let usb = crate::link::usblp::verification_identity(id)
            .map_err(|e| LinkError::new(Problem::Failed, e.to_string()))?;
        #[cfg(not(target_os = "linux"))]
        let usb = None;
        Ok(Self::new(id, usb))
    }

    fn known_usb_maker(self) -> Result<Self, LinkError> {
        #[cfg(target_os = "linux")]
        if let Some(identity) = self.usb
            && is_usb_port(self.id)
            && !niimbot::serial::supported_maker(identity.ids())
        {
            return Err(LinkError::new(
                Problem::Unsupported,
                crate::diag!(
                    "printer.usb.unknown_maker",
                    vendor = format!("{:04x}", identity.ids()[0]),
                    id = self.id
                ),
            ));
        }
        Ok(self)
    }

    /// Recheck the USB enumeration before reserving labels for an already reviewed job.
    pub fn check_reviewed_usb(self) -> Result<(), LinkError> {
        if physical_usb_id(self.id)
            && (self.usb.is_none() || Self::for_verification(self.id)?.usb != self.usb)
        {
            return Err(LinkError::new(
                Problem::Failed,
                crate::diag!("printer.usb.changed"),
            ));
        }
        Ok(())
    }
}

impl<'a, T: AsRef<str> + ?Sized> From<&'a T> for PrintDestination<'a> {
    fn from(id: &'a T) -> Self {
        Self::new(id.as_ref(), None)
    }
}

/// What a read-only connection check learned from the printer itself.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Verified {
    pub model: String,
    pub model_id: u16,
    #[serde(skip)]
    pub usb_identity: Option<UsbIdentity>,
    pub protocol: u8,
    /// The printer lists a high speed mode, so a proof approved for Speed can print on it.
    pub high_speed: bool,
    /// First-use sample confirmation is scoped to this routine and printer model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_routine: Option<String>,
    /// Something about the connection to check before going on, such as a change to the
    /// system's Bluetooth pairing. The check or print itself succeeded.
    pub connection_warning: Option<String>,
    pub firmware: Option<String>,
    pub hardware: Option<String>,
    pub battery: Option<u8>,
    pub head_dots: u32,
    /// The loaded roll's tag, when the printer could read it: used and total labels.
    pub roll: Option<(u16, u16)>,
    pub stock_code: Option<String>,
    pub roll_tag: Option<[u8; 8]>,
    /// The loaded roll's label type number from its tag, when read.
    pub roll_type: Option<u8>,
    /// Labels Peelwell printed on the roll since the printer reported its used count, already
    /// added to `roll`. The printer's own count is `roll`'s used count less these.
    #[serde(default)]
    pub roll_printed: u16,
    /// The physical reading before this dispatch, independent of later tag updates.
    #[serde(skip)]
    pub starting_roll: Option<crate::roll::RollStatus>,
    /// How many connection attempts it took.
    pub attempts: u8,
}

const VERIFY_HANDSHAKE: Duration = Duration::from_secs(20);
const RETRY_PAUSE: Duration = Duration::from_secs(2);

fn radio_guard() -> Result<MutexGuard<'static, ()>, LinkError> {
    try_radio(&RADIO).map_err(|detail| LinkError::new(Problem::Busy, detail))
}

fn try_radio(radio: &std::sync::Mutex<()>) -> Result<MutexGuard<'_, ()>, String> {
    match radio.try_lock() {
        Ok(guard) => Ok(guard),
        Err(std::sync::TryLockError::Poisoned(error)) => Ok(error.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => {
            Err("Peelwell is already using Bluetooth for a scan, check or print.".into())
        }
    }
}

fn runtime() -> Result<Runtime, LinkError> {
    // The caller runs the transaction, including synchronous receipt saves. Keep a
    // worker available to drain native notifications even while a save is on disk.
    Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|e| LinkError::new(Problem::Failed, e.to_string()))
}

fn link(e: niimbot::Error) -> LinkError {
    LinkError::new(problem_of(&e), e.to_string())
}

/// A shared-transport error, sorted like the driver's own.
fn transport(e: crate::link::Error) -> LinkError {
    e.into()
}

/// The NIIMBOT model an advertised name starts with ("M3_1A2B", "D110-…"). Names that don't
/// start with a known model, such as remotes and headphones, are left out.
pub fn niimbot_model(name: &str) -> Option<&'static str> {
    printers::from_advertised(name)
        .filter(|m| m.vendor == Vendor::Niimbot)
        .map(|m| m.name)
}

/// A simulated-printer session, where discovery never reaches real hardware.
pub fn simulation() -> Option<std::ffi::OsString> {
    std::env::var_os("PEELWELL_SIMULATED_PRINTER")
}

pub use crate::brother::SIMULATED_PREFIX as SIMULATED_BROTHER_PREFIX;
pub use crate::phomemo::RFCOMM_PREFIX;

/// Experimental drivers whose endpoints stay entirely inside the simulated transport.
pub fn simulated_driver(id: &str) -> bool {
    id.starts_with(crate::brother::SIMULATED_PREFIX) || id.starts_with(phomemo::SIMULATED)
}

/// A Linux printer-class USB endpoint, including vendor-tagged and simulated ports.
pub fn printer_port(id: &str) -> bool {
    id.starts_with("usb:")
}

/// A physical USB endpoint that must still match the verified device before a job.
pub fn physical_usb_id(id: &str) -> bool {
    is_usb_port(id) || (printer_port(id) && !simulated_driver(id))
}

/// The printer family a saved printer ID belongs to. Phomemo IDs name their vendor; Brother
/// USB ports are `usb:/dev/usb/lpN`; everything else is a NIIMBOT Bluetooth address or serial
/// port.
pub fn endpoint_vendor(id: &str) -> Vendor {
    if phomemo::is_endpoint(id) {
        Vendor::Phomemo
    } else if printer_port(id) {
        Vendor::Brother
    } else {
        Vendor::Niimbot
    }
}

/// Phomemo printers for a target with experimental printers allowed: Linux printer-class USB
/// ports when `usb`, otherwise Bluetooth LE advertisements and, on Linux, serial printers
/// already paired with the system. Nothing is opened or paired.
pub fn scan_phomemo(experimental: bool, usb: bool) -> Result<Vec<Device>, LinkError> {
    if !experimental {
        return Err(LinkError::new(
            Problem::Unsupported,
            "Allow experimental printers in Settings to find Phomemo printers.",
        ));
    }
    if let Some(scenario) = Scenario::configured() {
        let found =
            phomemo::simulated_devices(scenario.map_err(|e| LinkError::new(Problem::Failed, e))?);
        return Ok(found
            .into_iter()
            .filter(|d| {
                !usb || d
                    .model
                    .and_then(printers::named)
                    .is_some_and(|m| m.supports_printer_usb())
            })
            .collect());
    }
    if usb {
        #[cfg(target_os = "linux")]
        return crate::phomemo::usb::discover()
            .map_err(|e| LinkError::new(Problem::Failed, format!("USB printer discovery: {e}")));
        #[cfg(not(target_os = "linux"))]
        return Ok(Vec::new());
    }
    if let Some(e) = adapter_error(&adapter_status()) {
        return Err(e);
    }
    let _guard = radio_guard()?;
    let rt = runtime()?;
    rt.block_on(async {
        let heard = async {
            let radio = Radio::open().await.map_err(transport)?;
            let heard = radio
                .listen(SCAN_TIME, None, |name| {
                    crate::phomemo::ble::model_of(name).is_some()
                })
                .await
                .map_err(transport)?;
            Ok::<_, LinkError>(
                heard
                    .into_iter()
                    .filter_map(|p| {
                        let model = crate::phomemo::ble::model_of(&p.name)?;
                        Some(Device {
                            id: format!("{}{}", crate::phomemo::ble::PREFIX, p.id),
                            name: p.name,
                            model: Some(model.name),
                            rssi: p.rssi,
                            usb_identity: None,
                        })
                    })
                    .collect::<Vec<_>>(),
            )
        };
        #[cfg(target_os = "linux")]
        let mut devices =
            with_paired(heard, crate::phomemo::rfcomm::discover(), PAIRED_WAIT).await?;
        #[cfg(not(target_os = "linux"))]
        let mut devices = heard.await?;
        devices.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        Ok(devices)
    })
}

/// How long the list of paired printers may take before discovery goes on without it.
#[cfg(target_os = "linux")]
const PAIRED_WAIT: Duration = Duration::from_secs(5);

/// Advertising printers together with paired ones. Either list alone is enough; a failure
/// is reported only when nothing was found.
#[cfg(target_os = "linux")]
async fn with_paired(
    heard: impl Future<Output = Result<Vec<Device>, LinkError>>,
    paired: impl Future<Output = Result<Vec<Device>, crate::link::Error>>,
    wait: Duration,
) -> Result<Vec<Device>, LinkError> {
    let paired = async {
        timeout(wait, paired)
            .await
            .map_err(|_| {
                LinkError::new(
                    Problem::Timeout,
                    "Reading the paired Bluetooth printers timed out.",
                )
            })?
            .map_err(|e| LinkError::new(Problem::Failed, e.to_string()))
    };
    match tokio::join!(heard, paired) {
        (Ok(mut heard), Ok(paired)) => {
            heard.extend(paired);
            Ok(heard)
        }
        (Err(_), Ok(paired)) if !paired.is_empty() => Ok(paired),
        (Ok(heard), Err(e)) if heard.is_empty() => Err(e),
        (Ok(heard), Err(_)) => Ok(heard),
        (Err(e), _) => Err(e),
    }
}

/// Lists the selected family's devices on the requested transport.
pub fn discover(
    vendor: Vendor,
    usb: bool,
    experimental: bool,
    preferred: Option<[u16; 2]>,
) -> Result<Vec<Device>, LinkError> {
    match vendor {
        Vendor::Brother => usb_printers(),
        Vendor::Phomemo => scan_phomemo(experimental, usb),
        Vendor::Niimbot if usb => usb_devices(preferred)
            .map_err(|error| LinkError::new(Problem::Failed, error.to_string())),
        Vendor::Niimbot => scan(),
    }
}

/// Lists supported Brother USB ports on Linux. Other platforms return an empty list.
pub fn usb_printers() -> Result<Vec<Device>, LinkError> {
    if simulation().is_some() {
        return Ok(Vec::new());
    }
    crate::brother::discover()
}

/// Returns nearby NIIMBOT printers, supported models first. A scan only listens to
/// advertisements: it doesn't connect, pair or change anything.
pub fn scan() -> Result<Vec<Device>, LinkError> {
    if simulation().is_some() {
        return Ok(Vec::new());
    }
    if let Some(e) = adapter_error(&adapter_status()) {
        return Err(e);
    }
    let _guard = radio_guard()?;
    let rt = runtime()?;
    rt.block_on(async {
        let radio = Radio::open().await.map_err(transport)?;
        let heard = radio
            .listen(SCAN_TIME, None, |name| niimbot_model(name).is_some())
            .await
            .map_err(transport)?;
        let mut devices: Vec<_> = heard
            .into_iter()
            .map(|p| Device {
                model: niimbot_model(&p.name),
                id: p.id,
                name: p.name,
                rssi: p.rssi,
                usb_identity: None,
            })
            .collect();
        devices.sort_by(|a, b| {
            let rank = |d: &Device| {
                d.model
                    .and_then(printers::named)
                    .map_or(9, |m| m.tier as u8)
            };
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(devices)
    })
}

/// Connects to the printer, runs the read-only handshake (model, firmware, battery, roll tag)
/// and disconnects. Nothing is printed or fed. Retries at most `max_attempts` times, and only
/// when the printer wasn't found or timed out.
pub fn verify(id: &str, max_attempts: u8, experimental: bool) -> Result<Verified, LinkError> {
    verify_selected(
        PrintDestination::for_verification(id)?,
        max_attempts,
        experimental,
    )
}

/// Verify the enumeration selected from discovery. The open uses this snapshot even on a retry.
pub fn verify_selected(
    target: PrintDestination<'_>,
    max_attempts: u8,
    experimental: bool,
) -> Result<Verified, LinkError> {
    let target = target.known_usb_maker()?;
    let id = target.id;
    let mut attempt = 1;
    loop {
        let result = match endpoint_vendor(id) {
            Vendor::Brother => crate::brother::verify(target, experimental),
            Vendor::Phomemo => phomemo::verify(target, experimental),
            Vendor::Niimbot => verify_niimbot(target, experimental),
        };
        match result {
            Ok(mut v) => {
                v.attempts = attempt;
                v.usb_identity = target.usb;
                return Ok(v);
            }
            Err(e) if e.retryable() && attempt < max_attempts.max(1) => {
                attempt += 1;
                std::thread::sleep(RETRY_PAUSE);
            }
            Err(e) => return Err(e),
        }
    }
}

fn verify_niimbot(target: PrintDestination, experimental: bool) -> Result<Verified, LinkError> {
    let (mut info, warning) = read_niimbot(target, |identity| {
        let (model, head) = identify(identity, experimental)?;
        Ok(verified(identity, model, head))
    })?;
    info.connection_warning = warning;
    Ok(info)
}

fn read_niimbot<T>(
    target: PrintDestination,
    inspect: impl FnOnce(&Identity) -> Result<T, LinkError>,
) -> Result<(T, Option<String>), LinkError> {
    let id = target.id;
    if id.trim().is_empty() {
        return Err(LinkError::new(
            Problem::Failed,
            crate::diag!("workflow.printer.choose_first"),
        ));
    }
    if !is_usb_port(id)
        && image_simulation(id).is_none()
        && let Some(e) = adapter_error(&adapter_status())
    {
        return Err(e);
    }
    let _guard = (!is_usb_port(id) && image_simulation(id).is_none())
        .then(radio_guard)
        .transpose()?;
    let rt = runtime()?;
    rt.block_on(async {
        let mut session = Session::new(open_link(target).await?);
        let result = match timeout(VERIFY_HANDSHAKE, session.identify()).await {
            Ok(Ok(identity)) => inspect(&identity),
            Ok(Err(e)) => Err(link(e)),
            Err(_) => Err(LinkError::new(
                Problem::Timeout,
                crate::diag!("printer.protocol.identify_timeout"),
            )),
        };
        close_result(result.map_err(PrintFailure::from), session.close())
            .await
            .map_err(LinkError::from)
    })
}

/// What the printer said about itself, checked against the catalogue. Returns the model and
/// the widest image it takes: the printable width, or what the printer reports if narrower.
fn identify(info: &Identity, experimental: bool) -> Result<(Model, u32), LinkError> {
    let model_id = info.model_id;
    let entry = info.model.ok_or_else(|| {
        LinkError::new(
            Problem::Unsupported,
            crate::diag!("workflow.print.blocker.unknown_identity", id = model_id),
        )
    })?;
    let model = printers::describe(entry);
    if !model.printable(experimental) {
        let mut detail = crate::diag!(
            "printer.protocol.unsupported_model",
            printer = model.name,
            tier = crate::i18n::names::tier(&model)
        );
        if model.tier == printers::Tier::Experimental {
            detail.push(' ');
            detail.push_str(crate::diag!("printer.protocol.enable_experimental"));
        }
        return Err(LinkError::new(Problem::Unsupported, detail));
    }
    info.print_routine()
        .map_err(|detail| LinkError::new(Problem::Unsupported, detail))?;
    if let Some(dpi) = info.reported_dpi
        && dpi != model.dpi
    {
        return Err(LinkError::new(
            Problem::Unsupported,
            crate::diag!(
                "workflow.print.blocker.wrong_dpi",
                actual = dpi,
                printer = model.name,
                expected = model.dpi
            ),
        ));
    }
    let reported = info.reported_head.filter(|&x| x > 0).map(u32::from);
    if reported.is_none() && model.printhead_dots.is_none() {
        return Err(LinkError::new(
            Problem::Unsupported,
            crate::diag!("workflow.print.blocker.missing_head", printer = model.name),
        ));
    }
    match printers::id_match(model_id, &model) {
        printers::IdMatch::Exact => {}
        printers::IdMatch::Ambiguous => {
            return Err(LinkError::new(
                Problem::Unsupported,
                crate::diag!("workflow.print.blocker.ambiguous_identity", id = model_id),
            ));
        }
        printers::IdMatch::NeedsHead if reported.is_none() => {
            return Err(LinkError::new(
                Problem::Unsupported,
                crate::diag!("workflow.print.blocker.ambiguous_head", id = model_id),
            ));
        }
        printers::IdMatch::NeedsHead => {}
    }
    if let Some(r) = reported
        && !model.head_matches(r)
    {
        return Err(LinkError::new(
            Problem::Unsupported,
            crate::diag!(
                "workflow.print.blocker.wrong_head",
                actual = r,
                printer = model.name,
                expected = model.head_dots
            ),
        ));
    }
    Ok((
        model,
        reported.map_or(model.head_dots, |r| r.min(model.head_dots)),
    ))
}

/// Reads the identification handshake even when the table will refuse a job.
pub fn verify_details(id: &str) -> Result<String, LinkError> {
    detail_report(PrintDestination::for_verification(id)?.known_usb_maker()?)
}

/// An explicit diagnostic for an unrecognised CDC device named by the operator.
pub fn probe_unknown_usb_details(id: &str) -> Result<String, LinkError> {
    if !is_usb_port(id) {
        return Err(LinkError::new(
            Problem::Unsupported,
            crate::diag!("workflow.print.blocker.verify_usb"),
        ));
    }
    detail_report(PrintDestination::for_verification(id)?)
}

fn detail_report(target: PrintDestination<'_>) -> Result<String, LinkError> {
    let id = target.id;
    if endpoint_vendor(id) != Vendor::Niimbot {
        return Err(LinkError::new(
            Problem::Unsupported,
            crate::diag!("printer.protocol.details_maker"),
        ));
    }
    let (mut report, warning) = read_niimbot(target, |info| Ok(niimbot::session::details(info)))?;
    if let Some(message) = warning {
        report.push_str(&message);
        report.push('\n');
    }
    Ok(report)
}

/// Closes a connection and keeps any warning it leaves with the outcome: on a result as its
/// connection warning, on a failure in its words. A failure with a warning is never retried
/// by itself, and whether labels may have printed is kept as it was.
async fn finish_connection(
    result: Result<Verified, PrintFailure>,
    close: impl Future<Output = Option<String>>,
) -> Result<Verified, PrintFailure> {
    let (mut info, warning) = close_result(result, close).await?;
    info.connection_warning = warning.or(info.connection_warning);
    Ok(info)
}

pub(crate) async fn close_result<T>(
    result: Result<T, PrintFailure>,
    close: impl Future<Output = Option<String>>,
) -> Result<(T, Option<String>), PrintFailure> {
    let warning = timeout(Duration::from_secs(5), close)
        .await
        .unwrap_or_else(|_| Some(crate::diag!("workflow.printer.warning.close_timeout").into()));
    let Some(warning) = warning else {
        return result.map(|v| (v, None));
    };
    match result {
        Ok(value) => Ok((value, Some(warning))),
        Err(mut error) => {
            if !error.detail.contains(&warning) {
                error.detail.push(' ');
                error.detail.push_str(&warning);
            }
            if matches!(error.problem, Problem::Timeout | Problem::NotFound) {
                error.problem = Problem::Failed;
            }
            Err(error)
        }
    }
}

fn verified(info: &Identity, model: Model, head: u32) -> Verified {
    let mut result = Verified {
        model: model.name.to_string(),
        model_id: info.model_id,
        protocol: info.generation(),
        high_speed: info.high_speed(),
        usb_identity: None,
        sample_routine: info.sample_routine().map(str::to_owned),
        connection_warning: None,
        firmware: info.firmware.clone(),
        hardware: info.hardware.clone(),
        battery: info.battery,
        head_dots: head,
        stock_code: None,
        roll_tag: None,
        roll: None,
        roll_type: None,
        roll_printed: 0,
        starting_roll: None,
        attempts: 1,
    };
    if let Some(roll) = &info.roll {
        result.observe_roll(roll);
    }
    result
}

impl Verified {
    fn observe_roll(&mut self, roll: &Roll) {
        self.roll = Some((roll.used, roll.total));
        self.roll_tag = Some(roll.tag);
        self.roll_type = Some(roll.label_type).filter(|&t| t != 0);
        self.stock_code = Some(roll.stock_code.clone()).filter(|s| !s.is_empty());
        self.roll_printed = 0;
    }

    pub fn roll_status(&self) -> Option<crate::roll::RollStatus> {
        let (used, total) = self.roll?;
        crate::roll::RollStatus::from_tag(self.roll_tag?, self.roll_type?, used, total)
    }

    /// The roll a print on this printer should find, from this observation.
    pub fn expected_roll(&self) -> Option<crate::roll::ExpectedRoll> {
        let tag = self.roll_tag?;
        let balance = self.roll_status();
        if balance.is_none() && tag == [0; 8] && self.stock_code.is_none() {
            return None;
        }
        Some(crate::roll::ExpectedRoll {
            tag,
            code: self.stock_code.clone(),
            label_type: self.roll_type?,
            total: balance.map_or(0, |r| r.total),
            reported_used: balance.map_or(0, |r| r.used.saturating_sub(self.roll_printed)),
        })
    }
}

/// Whether a label `width` × `height` dots fits `model`: no wider across the printhead than it
/// prints, and no longer than it feeds. Approvals and every print use this one rule.
pub fn check_fit(model: &Model, width: u32, height: u32) -> Result<(), Refusal> {
    let across = model.across(width, height);
    if across > model.head_dots {
        return Err(Refusal::TooWide {
            model: model.name,
            across,
            head: model.head_dots,
        });
    }
    // The protocol counts rows in 16 bits; a documented feed limit is stricter.
    let longest = model
        .max_feed_dots
        .unwrap_or(u32::from(u16::MAX))
        .min(u32::from(u16::MAX));
    let along = model.along(width, height);
    if along > longest {
        return Err(Refusal::TooLong {
            model: model.name,
            along,
            longest,
        });
    }
    Ok(())
}

/// Why a label can't be approved or a job can't go to the printer: its size, or what the
/// connected printer and its roll say against it. The window words it in the interface's
/// language; [`std::fmt::Display`] is the English the library, the command-line tools and
/// agents use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refusal {
    /// The label is wider across the printhead than the model prints.
    TooWide {
        model: &'static str,
        across: u32,
        head: u32,
    },
    /// The label is longer than the model feeds.
    TooLong {
        model: &'static str,
        along: u32,
        longest: u32,
    },
    /// The connected printer is another model than the proof was approved for.
    WrongModel {
        connected: &'static str,
        approved: &'static str,
    },
    /// The connected printer's head is narrower than the proof.
    NarrowHead { head: u32, across: u32 },
    /// The loaded roll's tag names another kind of media.
    WrongMedia { tagged: u8, approved: Media },
    /// The loaded roll's tag names another label size.
    WrongRollSize {
        roll: crate::labels::Preset,
        label: crate::labels::Preset,
    },
    /// Fewer labels are left on the loaded roll than the job needs.
    RollTooShort { left: u32 },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::labels::describe;
        match *self {
            Refusal::TooWide {
                model,
                across,
                head,
            } => write!(
                f,
                "The label is {across} dots across the printhead; the {model} has {head}."
            ),
            Refusal::TooLong {
                model,
                along,
                longest,
            } => write!(
                f,
                "The label is {along} dots long; the {model} takes at most {longest}."
            ),
            Refusal::WrongModel {
                connected,
                approved,
            } => write!(
                f,
                "The connected printer is a {}; this proof was approved for the {}.",
                printers::display_name(connected),
                printers::display_name(approved)
            ),
            Refusal::NarrowHead { head, across } => write!(
                f,
                "The printer reports a {head}-dot head. The proof is {across} dots across."
            ),
            Refusal::WrongMedia { tagged, approved } => write!(
                f,
                "The loaded roll's tag says label type {tagged}, but this proof was approved for {}. Load matching labels.",
                approved.name().to_lowercase()
            ),
            Refusal::WrongRollSize { roll, label } => {
                let label = describe(label.across_mm, label.along_mm);
                write!(
                    f,
                    "The loaded roll is {}; this proof is {label}. Load {label} labels.",
                    describe(roll.across_mm, roll.along_mm)
                )
            }
            Refusal::RollTooShort { left } => write!(
                f,
                "Only {left} labels left on this roll. Verify the roll and split the run or load matching labels."
            ),
        }
    }
}

/// Reasons a frozen job cannot run. Interface callers translate these before display.
#[derive(Debug)]
pub enum JobIssue {
    Fit(Refusal),
    Resolution(u16, Model),
    Copies,
    Density(Model),
    Unsupported(Model),
    Media(Model, Media),
    Experimental(Media),
    Detail(String),
}

impl std::fmt::Display for JobIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fit(r) => r.fmt(f),
            Self::Resolution(dpi, m) => write!(
                f,
                "This proof is {dpi} dpi; the {} prints at {} dpi.",
                printers::display_name(m.name),
                m.dpi
            ),
            Self::Copies => write!(
                f,
                "Choose between {} copies.",
                crate::units::range_text(&crate::units::COPIES)
            ),
            Self::Density(m) => write!(
                f,
                "The {} takes print density {} to {}.",
                m.name, m.density_min, m.density_max
            ),
            Self::Unsupported(m) => write!(
                f,
                "The {}: {}.",
                printers::display_name(m.name),
                m.tier_words()
            ),
            Self::Media(m, media) => {
                let takes: Vec<_> = m.media().iter().map(|m| m.short_name()).collect();
                write!(
                    f,
                    "The {} doesn't take {}. ",
                    m.name,
                    media.name().to_lowercase()
                )?;
                if takes.is_empty() {
                    f.write_str("It takes no media Peelwell can print yet.")
                } else {
                    write!(f, "It takes {}.", takes.join(", "))
                }
            }
            Self::Experimental(media) => write!(
                f,
                "{} are experimental. Turn on experimental printers and media in Settings to print them.",
                media.name()
            ),
            Self::Detail(detail) => f.write_str(detail),
        }
    }
}

impl From<String> for JobIssue {
    fn from(detail: String) -> Self {
        Self::Detail(detail)
    }
}

fn job_geometry(model: &Model, mask: &Mask, copies: u32, density: u8) -> Result<(), JobIssue> {
    mask.validate()?;
    if mask.dpi != model.dpi {
        return Err(JobIssue::Resolution(mask.dpi, *model));
    }
    check_fit(model, mask.width, mask.height).map_err(JobIssue::Fit)?;
    if !crate::units::COPIES.contains(&copies) {
        return Err(JobIssue::Copies);
    }
    model
        .check_density(density)
        .map_err(|_| JobIssue::Density(*model))?;
    Ok(())
}

#[cfg(test)]
fn validate_job(model: &Model, mask: &Mask, copies: u32, density: u8) -> Result<(), String> {
    job_geometry(model, mask, copies, density).map_err(|e| e.to_string())
}

enum PrinterWire {
    Bluetooth(Box<BleWire>),
    #[cfg(target_os = "linux")]
    Usb(SerialWire),
    /// The simulated printer, to test the wrapper itself.
    Simulated(Box<crate::niimbot::simulated::SimulatedPrinter>),
}

impl Wire for PrinterWire {
    async fn send(&mut self, bytes: &[u8]) -> Result<(), crate::link::Error> {
        match self {
            Self::Bluetooth(link) => link.send(bytes).await,
            #[cfg(target_os = "linux")]
            Self::Usb(link) => link.send(bytes).await,
            Self::Simulated(link) => link.send(bytes).await,
        }
    }

    async fn wait_after_backpressure(&mut self) -> Result<(), crate::link::Error> {
        match self {
            Self::Bluetooth(link) => link.wait_after_backpressure().await,
            #[cfg(target_os = "linux")]
            Self::Usb(link) => link.wait_after_backpressure().await,
            Self::Simulated(link) => link.wait_after_backpressure().await,
        }
    }

    async fn send_with(
        &mut self,
        bytes: &[u8],
        submitted: impl FnOnce(),
    ) -> Result<usize, crate::link::Error> {
        match self {
            Self::Bluetooth(link) => link.send_with(bytes, submitted).await,
            #[cfg(target_os = "linux")]
            Self::Usb(link) => link.send_with(bytes, submitted).await,
            Self::Simulated(link) => link.send_with(bytes, submitted).await,
        }
    }

    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        match self {
            Self::Bluetooth(link) => link.recv(wait).await,
            #[cfg(target_os = "linux")]
            Self::Usb(link) => link.recv(wait).await,
            Self::Simulated(link) => link.recv(wait).await,
        }
    }

    async fn close(&mut self) -> Option<String> {
        match self {
            Self::Bluetooth(link) => link.close().await,
            #[cfg(target_os = "linux")]
            Self::Usb(link) => link.close().await,
            Self::Simulated(link) => link.close().await,
        }
    }

    /// The link's own write limit, so the driver sizes and paces its writes, and allows for
    /// them in the job's deadline, as the link requires.
    fn max_write(&self) -> Option<usize> {
        match self {
            Self::Bluetooth(link) => link.max_write(),
            #[cfg(target_os = "linux")]
            Self::Usb(link) => link.max_write(),
            Self::Simulated(link) => link.max_write(),
        }
    }
}

/// Only the explicitly selected in-memory scenario can supply this endpoint.
fn image_simulation(id: &str) -> Option<Scenario> {
    if !crate::link::hardware_blocked() {
        return None;
    }
    match Scenario::configured() {
        Some(Ok(s @ (Scenario::M3 | Scenario::M3Disconnect { .. }))) if s.link() == Some(id) => {
            Some(s)
        }
        _ => None,
    }
}

async fn open_link(target: PrintDestination<'_>) -> Result<PrinterWire, LinkError> {
    let id = target.id;
    if let Some(scenario) = image_simulation(id) {
        let mut printer =
            niimbot::simulated::SimulatedPrinter::new("M3", niimbot::session::Routine::WholeImage);
        printer.profile.roll = Some(niimbot::simulated::SimRoll {
            tag: [7, 1, 2, 3, 4, 5, 6, 8],
            total: 200,
            used: 14,
            code: "50x30".into(),
            label_type: 1,
        });
        if let Scenario::M3Disconnect { after_pages } = scenario {
            printer.fault = Some(niimbot::simulated::Fault::DisconnectBlock { after_pages });
        }
        return Ok(PrinterWire::Simulated(Box::new(printer)));
    }
    #[cfg(target_os = "linux")]
    if is_usb_port(id) {
        return SerialWire::open(id, target.usb)
            .map(PrinterWire::Usb)
            .map_err(link);
    }
    let endpoint = crate::link::ble::Endpoint::claim(id).map_err(transport)?;
    let radio = Radio::open().await.map_err(transport)?;
    let heard = radio
        .listen(Duration::from_secs(12), Some(id), |name| {
            niimbot_model(name).is_some()
        })
        .await
        .map_err(transport)?;
    if !heard.iter().any(|p| p.id == id) {
        return Err(LinkError::new(
            Problem::NotFound,
            "Peelwell couldn't hear the printer. Switch it on, press its button to wake it, and bring it closer.",
        ));
    }
    radio
        .connect(endpoint, Duration::from_secs(35))
        .await
        .map(|wire| PrinterWire::Bluetooth(Box::new(wire)))
        .map_err(link)
}

/// A production refusal independent of the selected connection.
#[derive(Debug)]
pub enum Readiness {
    Inventory(String),
    Supplies(crate::stock::usage::RunRefusal),
    Observed(Refusal),
    Speed,
    StaleDate(String),
    Superseded,
    Unconfirmed,
    Copies,
    Numbering(String),
}

impl std::fmt::Display for Readiness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Inventory(s) | Self::StaleDate(s) | Self::Numbering(s) => s,
            Self::Supplies(why) => return why.fmt(f),
            Self::Observed(why) => return why.fmt(f),
            Self::Speed => "The verified printer does not support the frozen Speed mode.",
            Self::Superseded => "This approval is superseded. Approve the current artwork.",
            Self::Unconfirmed => "Count the outstanding submission before printing again.",
            Self::Copies => {
                "Choose a valid number of copies within the remaining approval balance."
            }
        })
    }
}

/// Check the durable proof and its counts. The window has already computed currentness
/// for its saved revision; callers opening a file compute it from the loaded design.
pub fn ready(
    project: &crate::Project,
    proof: &crate::Approval,
    current: bool,
    copies: u32,
) -> Result<Option<crate::numbering::SerialRange>, Readiness> {
    if let Some(why) = proof.date_blocker() {
        return Err(Readiness::StaleDate(why));
    }
    if !current {
        return Err(Readiness::Superseded);
    }
    if proof.unconfirmed() != 0 {
        return Err(Readiness::Unconfirmed);
    }
    if !crate::units::COPIES.contains(&copies) || copies > proof.remaining() {
        return Err(Readiness::Copies);
    }
    project
        .check_numbered_balance(proof)
        .map_err(Readiness::Numbering)?;
    project
        .next_range(proof, copies)
        .map_err(Readiness::Numbering)
}

#[cfg(test)]
mod readiness_tests {
    use super::{Readiness, ready};

    #[test]
    fn only_current_runs_with_labels_left_and_nothing_uncounted_are_ready() {
        let mut project = crate::Project::demo();
        project.approve(0).unwrap();
        let mut proof = project.approvals[0].clone();
        assert!(ready(&project, &proof, true, 1).is_ok());
        assert!(matches!(
            ready(&project, &proof, false, 1),
            Err(Readiness::Superseded)
        ));

        proof.sent = 10;
        proof.confirmed = 10;
        assert!(ready(&project, &proof, true, 1).is_ok());

        proof.sent = 12;
        assert!(matches!(
            ready(&project, &proof, true, 1),
            Err(Readiness::Unconfirmed)
        ));

        proof.sent = proof.quantity;
        proof.confirmed = proof.quantity;
        assert!(matches!(
            ready(&project, &proof, true, 1),
            Err(Readiness::Copies)
        ));
    }
}

/// The inventory assignment is keyed by the physical endpoint, independently of its model.
#[derive(Clone, Copy)]
pub struct Supplies<'a> {
    pub inventory: &'a crate::stock::Stock,
    pub endpoint: &'a str,
    pub verified: Option<&'a Verified>,
}

impl Supplies<'_> {
    pub fn labels_left(self) -> Option<u32> {
        self.verified
            .and_then(Verified::roll_status)
            .map(|roll| roll.left())
            .or_else(|| {
                self.inventory
                    .loaded_roll(self.endpoint)
                    .map(|(_, roll)| roll.remaining)
            })
    }
}

pub struct PlannedRun {
    pub copies: u32,
    pub serials: Option<crate::numbering::SerialRange>,
}

/// Validate a requested batch before choosing its next segment. Missing hardware observations
/// are checked again by the driver before sending any page.
pub fn plan_run(
    project: &crate::Project,
    proof: &crate::Approval,
    current: bool,
    copies: u32,
    supplies: Option<Supplies<'_>>,
    split: bool,
) -> Result<PlannedRun, Readiness> {
    let serials = ready(project, proof, current, copies)?;
    let Some(supplies) = supplies else {
        return Ok(PlannedRun { copies, serials });
    };
    let model = proof.target_model().map_err(Readiness::Inventory)?;
    if let Some(info) = supplies.verified {
        let connected = printers::named(&info.model)
            .ok_or_else(|| Readiness::Inventory("Unknown verified printer.".into()))?;
        check_observed_target(
            &model,
            &proof.mask,
            proof.media(),
            &connected,
            info.head_dots,
            info.roll_type,
            info.stock_code.as_deref(),
        )
        .map_err(Readiness::Observed)?;
        if proof.print_mode == crate::PrintMode::Speed && !info.high_speed {
            return Err(Readiness::Speed);
        }
    }
    let segment = if split && let Some(left) = supplies.labels_left().filter(|&n| n > 0) {
        copies.min(left)
    } else {
        copies
    };
    supplies
        .inventory
        .check_run(
            supplies.endpoint,
            proof,
            segment,
            supplies
                .verified
                .and_then(Verified::roll_status)
                .map(|roll| roll.left()),
        )
        .map_err(Readiness::Supplies)?;
    let serials = if segment == copies {
        serials
    } else {
        project
            .next_range(proof, segment)
            .map_err(Readiness::Numbering)?
    };
    Ok(PlannedRun {
        copies: segment,
        serials,
    })
}

fn check_roll_size(model: &Model, mask: &Mask, stock_code: Option<&str>) -> Result<(), Refusal> {
    let label = crate::labels::mask_size(model, mask);
    if let crate::labels::RollMatch::Differs { roll, label } =
        crate::labels::roll_match(model, stock_code, label)
    {
        return Err(Refusal::WrongRollSize { roll, label });
    }
    Ok(())
}

pub fn density_for(model: &Model, saved_model: &str, saved: u8, selected: Option<u8>) -> u8 {
    selected
        .unwrap_or(if model.name == saved_model {
            saved
        } else {
            model.density_default
        })
        .clamp(model.density_min, model.density_max)
}

/// One approved job: the immutable mask and what it was approved for.
#[derive(Debug, Clone, Copy)]
pub struct Job<'a> {
    pub model: Model,
    /// The print mode frozen with the proof.
    pub print_mode: crate::PrintMode,
    pub media: Media,
    pub mask: &'a Mask,
    pub copies: u32,
    pub density: u8,
    pub offset: crate::profiles::Offset,
    /// The user turned on experimental printers and media.
    pub experimental: bool,
}

impl Job<'_> {
    fn rows(&self) -> Result<Rows, String> {
        let mask = self.offset.shifted(self.mask, self.model.direction)?;
        Ok(Rows::from_mask(&mask, self.model.direction))
    }

    pub fn image(&self) -> Result<Mask, String> {
        match self.model.vendor {
            Vendor::Niimbot => Ok(self.rows()?.to_mask(self.mask.dpi)),
            Vendor::Brother => Ok(crate::brother::Layout::for_job(self)?.image(self)),
            Vendor::Phomemo => crate::phomemo::image(self),
        }
    }
}

/// Why a job can't go to the printer, checked before Bluetooth is touched.
pub fn validate(job: &Job) -> Result<(), String> {
    validate_proof_job(job).map_err(|e| e.to_string())
}

pub fn validate_proof_job(job: &Job) -> Result<(), JobIssue> {
    if !job.model.has_geometry() {
        return Err(JobIssue::Unsupported(job.model));
    }
    job_geometry(&job.model, job.mask, job.copies, job.density)?;
    if job.model.vendor != Vendor::Phomemo {
        job.offset.check_mask(job.mask, job.model.direction)?;
    }
    if !job.model.printable(job.experimental) {
        return Err(JobIssue::Unsupported(job.model));
    }
    if !job.model.accepts(job.media) {
        return Err(JobIssue::Media(job.model, job.media));
    }
    job.print_mode.check(&job.model, job.experimental)?;
    match job.model.vendor {
        Vendor::Brother => {
            crate::brother::Layout::for_job(job)?;
        }
        Vendor::Phomemo => crate::phomemo::validate(job)?,
        Vendor::Niimbot => {}
    }
    if !job.media.allowed(job.experimental) {
        return Err(JobIssue::Experimental(job.media));
    }
    Ok(())
}

/// Counts attributable to this run. The rest of its reservation never reached an image write.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransferCounts {
    pub confirmed: u32,
    pub pending: u32,
}

/// Why a print didn't complete.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintFailure {
    pub problem: Problem,
    pub detail: String,
    /// The job reached the printer, so labels may have come out. When false, nothing was
    /// sent to print: the printer was never found, never identified, or refused before
    /// printing.
    pub uncertain: bool,
    pub transfers: Option<TransferCounts>,
    /// What refused the job before anything was sent, for the window to word.
    pub refusal: Option<Refusal>,
}

impl PrintFailure {
    fn before_printing(problem: Problem, detail: impl Into<String>) -> PrintFailure {
        PrintFailure {
            problem,
            detail: detail.into(),
            uncertain: false,
            transfers: None,
            refusal: None,
        }
    }

    /// Refused before anything was sent, because the printer or its roll doesn't match.
    fn refused(problem: Problem, refusal: Refusal) -> PrintFailure {
        PrintFailure {
            refusal: Some(refusal),
            ..PrintFailure::before_printing(problem, refusal.to_string())
        }
    }
}

impl From<PrintFailure> for LinkError {
    fn from(error: PrintFailure) -> Self {
        Self::new(error.problem, error.detail)
    }
}

impl From<LinkError> for PrintFailure {
    fn from(e: LinkError) -> PrintFailure {
        PrintFailure::before_printing(e.problem, e.detail)
    }
}

impl std::fmt::Display for PrintFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

/// Submit one approved mask to the specified printer. The printer must identify itself as the
/// model the proof was approved for, and a readable roll tag must match the approved media.
/// A failed in-flight job is never retried: the caller must reconcile its physical copies.
#[cfg(test)]
fn print(id: &str, job: &Job) -> Result<(), PrintFailure> {
    print_controlled_pages(id, job, None, None, None, false, None).map(drop)
}

pub(crate) fn local_day() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

pub(crate) fn check_page_date(
    date: Option<&crate::numbering::FrozenDate>,
    today: impl FnOnce() -> chrono::NaiveDate,
) -> Result<(), String> {
    if let Some(date) = date.filter(|d| d.stale_on(today())) {
        return Err(format!("{} Approve today’s date.", date.caption()));
    }
    Ok(())
}

/// Dispatch the same page buffers that passed preflight before their ledger reservation.
pub fn print_controlled_pages<'a>(
    destination: impl Into<PrintDestination<'a>>,
    job: &Job,
    expected: Option<crate::roll::ExpectedRoll>,
    numbered: Option<&PreparedNumbered>,
    date: Option<&crate::numbering::FrozenDate>,
    stock_confirmed: bool,
    control: Option<niimbot::session::PrintControl>,
) -> Result<Verified, PrintFailure> {
    crate::print_log::record(job.model.name, || {
        let target = destination.into();
        let mut result = dispatch(
            target,
            job,
            expected,
            numbered,
            date,
            stock_confirmed,
            control,
        )?;
        result.usb_identity = target.usb;
        Ok(result)
    })
}

fn dispatch(
    target: PrintDestination,
    job: &Job,
    expected: Option<crate::roll::ExpectedRoll>,
    numbered: Option<&PreparedNumbered>,
    date: Option<&crate::numbering::FrozenDate>,
    stock_confirmed: bool,
    control: Option<niimbot::session::PrintControl>,
) -> Result<Verified, PrintFailure> {
    let id = target.id;
    if numbered.is_some_and(|prepared| !prepared.matches_job(job)) {
        return Err(PrintFailure::before_printing(
            Problem::Unsupported,
            "The job changed after numbered preflight.",
        ));
    }
    let masks = numbered.map(|p| p.masks.as_slice());
    validate(job).map_err(|e| PrintFailure::before_printing(Problem::Unsupported, e))?;
    if endpoint_vendor(id) != job.model.vendor {
        return Err(PrintFailure::before_printing(
            Problem::Unsupported,
            crate::diag!("printer.protocol.family"),
        ));
    }
    if job.model.vendor != Vendor::Niimbot && expected.is_some() {
        return Err(PrintFailure::before_printing(
            Problem::Unsupported,
            "This printer cannot verify a tagged roll.",
        ));
    }
    if job.model.requires_stock_confirmation() && !stock_confirmed {
        return Err(PrintFailure::before_printing(
            Problem::Unsupported,
            format!(
                "Confirm that {} are loaded in the {} before printing.",
                job.media.name().to_lowercase(),
                printers::display_name(job.model.name)
            ),
        ));
    }
    check_page_date(date, local_day)
        .map_err(|e| PrintFailure::before_printing(Problem::Failed, e))?;
    match job.model.vendor {
        Vendor::Brother => return crate::brother::print(target, job, masks, date),
        Vendor::Phomemo => return phomemo::print(target, job, masks, date),
        Vendor::Niimbot => {}
    }
    if id.trim().is_empty() {
        return Err(PrintFailure::before_printing(
            Problem::Failed,
            "Select a discovered printer.",
        ));
    }
    if matches!(id, PROGRESS_LINK | CHANGED_ROLL_LINK) && crate::link::hardware_blocked() {
        let progress = control.clone();
        let rt = runtime()?;
        return rt.block_on(print_transfers(
            job,
            expected.as_ref(),
            masks,
            date,
            control,
            async || {
                use niimbot::session::Routine;
                let routine = if job.model.name == "D11" {
                    Routine::Paged
                } else {
                    Routine::SelfDescribed
                };
                let mut printer =
                    niimbot::simulated::SimulatedPrinter::new(job.model.name, routine);
                printer.profile.notices_instead_of_status = routine == Routine::Paged;
                printer.profile.roll = expected.as_ref().map(|r| niimbot::simulated::SimRoll {
                    tag: r.tag,
                    total: r.total,
                    used: r.reported_used,
                    code: r.code.clone().unwrap_or_default(),
                    label_type: r.label_type,
                });
                if id == CHANGED_ROLL_LINK
                    && let Some(roll) = &mut printer.profile.roll
                {
                    roll.tag[0] ^= 1;
                }
                if id == PROGRESS_LINK
                    && let Some(control) = progress.clone()
                {
                    printer.hold_after(3, control);
                }
                Ok(Session::with_timing(
                    printer,
                    niimbot::session::Timing {
                        poll: std::time::Duration::from_millis(25),
                        // Preserve the normal 30-second idle deadline at this simulated poll rate.
                        idle_polls: 1_200,
                        ..Default::default()
                    },
                ))
            },
        ));
    }
    #[cfg(target_os = "linux")]
    if is_usb_port(id) {
        if crate::link::hardware_blocked() {
            return Err(PrintFailure::before_printing(
                Problem::Failed,
                crate::link::HARDWARE_BLOCKED,
            ));
        }
        if !target
            .usb
            .is_some_and(|usb| niimbot::serial::supported_maker(usb.ids))
        {
            return Err(PrintFailure::before_printing(
                Problem::Unsupported,
                crate::diag!("printer.usb.verify_niimbot"),
            ));
        }
    }
    let _guard = (!is_usb_port(id) && image_simulation(id).is_none())
        .then(radio_guard)
        .transpose()?;
    let rt = runtime()?;
    rt.block_on(print_transfers(
        job,
        expected.as_ref(),
        masks,
        date,
        control,
        async || {
            let mut session = Session::new(open_link(target).await?);
            session
                .send_page_start_always(std::env::var_os("PEELWELL_NIIMBOT_PAGE_START").is_some());
            Ok(session)
        },
    ))
}

pub struct PreparedNumbered {
    masks: Vec<Mask>,
    pub(crate) range: crate::numbering::SerialRange,
    template: blake3::Hash,
    original: blake3::Hash,
    model: Model,
    print_mode: crate::PrintMode,
    media: Media,
    offset: crate::profiles::Offset,
    density: u8,
}

impl PreparedNumbered {
    fn fingerprint(template: &crate::numbering::NumberedTemplate) -> Result<blake3::Hash, String> {
        let mut digest = blake3::Hasher::new();
        serde_json::to_writer(&mut digest, template).map_err(|e| e.to_string())?;
        Ok(digest.finalize())
    }

    pub(crate) fn new(
        job: &Job,
        template: &crate::numbering::NumberedTemplate,
        range: crate::numbering::SerialRange,
    ) -> Result<Self, String> {
        Ok(Self {
            masks: numbered_masks(job, template, range)?,
            range,
            template: Self::fingerprint(template)?,
            original: blake3::hash(&job.mask.bits),
            model: job.model,
            print_mode: job.print_mode,
            media: job.media,
            offset: job.offset,
            density: job.density,
        })
    }

    pub(crate) fn matches_template(
        &self,
        template: &crate::numbering::NumberedTemplate,
    ) -> Result<bool, String> {
        Ok(self.template == Self::fingerprint(template)?)
    }

    pub(crate) fn matches_job(&self, job: &Job) -> bool {
        self.masks.len() == job.copies as usize
            && self.model == job.model
            && self.print_mode == job.print_mode
            && self.media == job.media
            && self.offset == job.offset
            && self.density == job.density
            && self.original == blake3::hash(&job.mask.bits)
            && self.masks.first().is_some_and(|m| {
                (m.width, m.height, m.dpi) == (job.mask.width, job.mask.height, job.mask.dpi)
            })
    }
}

/// Render the complete range once. Keep the validated masks until dispatch so a later
/// typeface change or render failure cannot interrupt a partially sent run.
pub fn numbered_masks(
    job: &Job,
    template: &crate::numbering::NumberedTemplate,
    range: crate::numbering::SerialRange,
) -> Result<Vec<Mask>, String> {
    validate(job)?;
    let bytes =
        (job.mask.bits.len() as u64 + std::mem::size_of::<Mask>() as u64) * u64::from(job.copies);
    if bytes > crate::units::MAX_NUMBERED_RUN_BYTES {
        return Err(
            "These numbered proofs exceed the run memory limit. Choose a smaller batch.".into(),
        );
    }
    if template.mask(template.variant.counter.start)? != *job.mask {
        return Err(
            "The numbered template no longer matches the approved dots. Approve again.".into(),
        );
    }
    let (dx, dy) = job.offset.translation(job.model.direction);
    if dx != 0 || dy != 0 {
        for layer in template
            .master
            .layers
            .iter()
            .filter(|l| !l.hidden && matches!(l.kind, crate::LayerKind::Code { .. }))
        {
            if !crate::layers::Placement::of(layer).fits(job.mask.width, job.mask.height, dx, dy) {
                return Err(format!(
                    "{}: the calibration moves a code outside the label.",
                    layer.name
                ));
            }
        }
    }
    (0..job.copies)
        .map(|i| {
            let number = range.at(i)?;
            let mask = template
                .mask(number)
                .map_err(|e| format!("Serial {number}: {e}"))?;
            validate(&Job {
                mask: &mask,
                copies: 1,
                ..*job
            })?;
            Ok(mask)
        })
        .collect()
}

#[cfg(test)]
pub(crate) async fn print_in_session<W: Wire>(
    session: &mut Session<W>,
    job: &Job<'_>,
    expected: Option<crate::roll::ExpectedRoll>,
) -> Result<Verified, PrintFailure> {
    send_transfers(session, job, expected.as_ref(), None, None).await
}

/// Independent page jobs share the verified transport. The session establishes the quiet
/// boundary before a new start, while progress and the reservation span the entire run.
pub(crate) async fn print_transfers<W: Wire>(
    job: &Job<'_>,
    expected: Option<&crate::roll::ExpectedRoll>,
    masks: Option<&[Mask]>,
    date: Option<&crate::numbering::FrozenDate>,
    control: Option<PrintControl>,
    open: impl AsyncFnOnce() -> Result<Session<W>, PrintFailure>,
) -> Result<Verified, PrintFailure> {
    if job.copies == 0 || masks.is_some_and(|pages| pages.len() != job.copies as usize) {
        return Err(PrintFailure::before_printing(
            Problem::Unsupported,
            crate::diag!("workflow.print.blocker.invalid_copies"),
        ));
    }
    check_run_ready(control.as_ref())?;
    let mut session = open().await?;
    session.set_print_control(control);
    let result = send_transfers(&mut session, job, expected, masks, date).await;
    finish_connection(result, session.close()).await
}

fn check_run_ready(control: Option<&PrintControl>) -> Result<(), PrintFailure> {
    if control.is_some_and(PrintControl::stopping) {
        return Err(PrintFailure::before_printing(
            Problem::Interrupted,
            crate::diag!("press.live.stopped_reason"),
        ));
    }
    if let Some(control) = control {
        control
            .check_reservation()
            .map_err(|error| PrintFailure::before_printing(Problem::Failed, error))?;
    }
    Ok(())
}

fn check_run_roll(
    expected: &crate::roll::ExpectedRoll,
    roll: Option<&Roll>,
) -> Result<(), PrintFailure> {
    roll.ok_or(crate::roll::RollChange::Different)
        .and_then(|r| expected.check(r.tag, &r.stock_code, r.label_type, r.used, r.total))
        .map_err(|change| PrintFailure::before_printing(Problem::Failed, change.to_string()))
}

async fn send_transfers<W: Wire>(
    session: &mut Session<W>,
    job: &Job<'_>,
    expected: Option<&crate::roll::ExpectedRoll>,
    masks: Option<&[Mask]>,
    date: Option<&crate::numbering::FrozenDate>,
) -> Result<Verified, PrintFailure> {
    let info = timeout(Duration::from_secs(75), session.identify())
        .await
        .map_err(|_| {
            PrintFailure::before_printing(
                Problem::Timeout,
                crate::diag!(
                    "printer.protocol.job_unsent",
                    failure = crate::diag!("printer.protocol.identify_timeout")
                ),
            )
        })?
        .map_err(|e| PrintFailure::from(link(e)))?;
    crate::print_log::firmware(info.firmware.as_deref());
    let (model, head) = identify(&info, job.experimental)?;
    check_identity(job, &model, head, info.roll.as_ref()).map_err(refused)?;
    if !session.matches_review(model.name, info.sample_routine(), job.copies) {
        let reason = if info.sample_routine().is_some() {
            crate::diag!("press.sample.verify_again", printer = model.name)
        } else {
            crate::diag!("printer.protocol.routine_changed", printer = model.name)
        };
        return Err(PrintFailure::before_printing(Problem::Unsupported, reason));
    }
    if job.print_mode == crate::PrintMode::Speed && !info.high_speed() {
        return Err(PrintFailure::before_printing(
            Problem::Unsupported,
            crate::diag!(
                "printer.protocol.speed_unavailable",
                printer = printers::display_name(model.name)
            ),
        ));
    }
    if let Some(expected) = expected {
        check_run_roll(expected, info.roll.as_ref())?;
    }
    let mut result = verified(&info, model, head);
    result.starting_roll = result.roll_status();
    let mut bound_roll = result.expected_roll().or_else(|| expected.cloned());
    let mut estimated_used = result.roll.map_or(0, |(used, _)| used);
    if let Some(masks) = masks {
        for mask in masks {
            check_identity(
                &Job {
                    mask,
                    copies: 1,
                    ..*job
                },
                &model,
                head,
                info.roll.as_ref(),
            )
            .map_err(refused)?;
        }
    }
    let density = Density::for_model(job.density, model.name).ok_or_else(|| {
        PrintFailure::before_printing(
            Problem::Unsupported,
            crate::diag!(
                "workflow.refusal.density",
                printer = model.name,
                min = model.density_min,
                max = model.density_max
            ),
        )
    })?;
    // Ink is counted against the physical printhead, as the printer reports it or the
    // catalogue gives it. Identification already refused anything else.
    let head_dots = info
        .reported_head
        .map(u32::from)
        .or(model.printhead_dots)
        .ok_or_else(|| {
            PrintFailure::before_printing(
                Problem::Unsupported,
                crate::diag!("printer.protocol.head_unknown"),
            )
        })?;
    let page_error = |detail: String| PrintFailure::before_printing(Problem::Unsupported, detail);
    // Record physical progress even for a caller without a live Press observer.
    let control = session
        .print_control()
        .cloned()
        .unwrap_or_else(|| PrintControl::new(|_| {}));
    let initial_count = control.observed();
    session.set_print_control(Some(control.clone()));
    let mut balance = TransferCounts::default();
    while balance.confirmed < job.copies {
        let done = balance.confirmed;
        let result: Result<(), PrintFailure> = async {
            check_run_ready(Some(&control))?;
            let page = Job {
                mask: masks.map_or(job.mask, |pages| &pages[done as usize]),
                copies: if masks.is_some() {
                    1
                } else {
                    job.copies - done
                },
                ..*job
            };
            validate(&page).map_err(page_error)?;
            let rows = page.rows().map_err(page_error)?;
            let remaining = u16::try_from(page.copies)
                .map_err(|_| page_error(crate::diag!("printer.protocol.copy_limit").into()))?;
            let copies = info.copies_per_transfer(rows.len(), remaining);
            if done != 0 && (info.can_read_tags() || bound_roll.is_some()) {
                let current = if bound_roll.is_some() {
                    session.read_roll().await
                } else {
                    session.read_roll_once().await
                }
                .map_err(|e| PrintFailure::from(link(e)))?;
                if let Some(bound) = &bound_roll {
                    check_run_roll(bound, current.as_ref())?;
                }
                if let Some(mut current) = current {
                    estimated_used = if bound_roll.is_some() {
                        estimated_used.max(current.used)
                    } else {
                        current.used
                    };
                    result.observe_roll(&current);
                    bound_roll = result.expected_roll();
                    // The tag may lag physical printing. Keep its actual reading for
                    // identity, but account for confirmed labels when checking room.
                    if result.roll_status().is_some() {
                        current.used = estimated_used.min(current.total);
                    }
                    check_identity(
                        &Job {
                            copies: copies.into(),
                            ..page
                        },
                        &model,
                        head,
                        Some(&current),
                    )
                    .map_err(refused)?;
                }
            }
            check_page_date(date, local_day).map_err(page_error)?;
            let driver_job = niimbot::Job {
                rows: &rows,
                copies,
                density,
                label_type: job.media.label_type(),
                head_dots,
                fast: job.print_mode == crate::PrintMode::Speed,
            };
            session.print(&info, &driver_job).await.map_err(|e| {
                if e.dispatched {
                    let observed = control.observed().saturating_sub(initial_count);
                    balance.confirmed = observed.clamp(done, done + u32::from(copies));
                    balance.pending = done + u32::from(copies) - balance.confirmed;
                    PrintFailure {
                        problem: Problem::Interrupted,
                        detail: crate::diag!("printer.protocol.job_interrupted", failure = e),
                        uncertain: true,
                        transfers: None,
                        refusal: None,
                    }
                } else {
                    PrintFailure::before_printing(
                        problem_of(&e.error),
                        crate::diag!("printer.protocol.job_unsent", failure = e),
                    )
                }
            })?;
            balance.confirmed += u32::from(copies);
            estimated_used = estimated_used.saturating_add(copies);
            Ok(())
        }
        .await;
        if let Err(mut failure) = result {
            if done > 0 {
                failure.detail = crate::diag!(
                    "printer.protocol.earlier_transfers",
                    count = done,
                    failure = failure.detail
                );
            }
            failure.transfers = Some(balance);
            return Err(failure);
        }
    }
    // A tag can stop advancing. Keep the estimate inside the reported capacity so
    // that an empty roll retains its last actual reading for the next verification.
    if let Some(balance) = result.roll_status() {
        estimated_used = estimated_used.min(balance.total);
    }
    if let Some((used, _)) = &mut result.roll {
        let reported = *used;
        *used = estimated_used;
        result.roll_printed = *used - reported;
    }
    Ok(result)
}

/// A file name stem for one numbered label: as much of `stem` as fits before the whole
/// number, so a long name is shortened rather than the number that tells the files apart.
fn numbered_stem(stem: &str, number: &str) -> String {
    let limit = crate::units::FILE_STEM_CHARS;
    let digits = number.chars().count();
    let number: String = number
        .chars()
        .skip(digits.saturating_sub(limit - 1))
        .collect();
    let keep = limit - 1 - number.chars().count();
    format!("{}-{number}", stem.chars().take(keep).collect::<String>())
}

/// Unnumbered virtual jobs share one image. Numbered jobs write one image per number.
pub fn virtual_run(
    job: &Job,
    dir: &std::path::Path,
    stem: &str,
    numbered: Option<(
        &crate::numbering::NumberedTemplate,
        crate::numbering::SerialRange,
    )>,
) -> Result<Vec<std::path::PathBuf>, String> {
    validate(job)?;
    let Some((template, range)) = numbered else {
        return Ok(vec![virtual_print(job, dir, stem)?]);
    };
    let masks = numbered_masks(job, template, range)?;
    let mut files = Vec::with_capacity(masks.len());
    let result: Result<(), String> = (|| {
        for (i, mask) in masks.iter().enumerate() {
            let number = range.at(u32::try_from(i).map_err(|_| "Too many numbered labels.")?)?;
            files.push(virtual_print(
                &Job {
                    mask,
                    copies: 1,
                    ..*job
                },
                dir,
                &numbered_stem(stem, &number.to_string()),
            )?);
        }
        Ok(())
    })();
    if let Err(mut reason) = result {
        for path in &files {
            if let Err(error) = std::fs::remove_file(path) {
                reason.push_str(&format!(" {}: {error}", path.display()));
            }
        }
        return Err(reason);
    }
    Ok(files)
}

/// A refusal from the printer's own answers. A roll that doesn't match is a problem with the
/// printer's setup; anything else means this printer can't take the proof.
fn refused(refusal: Refusal) -> PrintFailure {
    let problem = match refusal {
        Refusal::WrongMedia { .. }
        | Refusal::WrongRollSize { .. }
        | Refusal::RollTooShort { .. } => Problem::Failed,
        _ => Problem::Unsupported,
    };
    PrintFailure::refused(problem, refusal)
}

fn check_observed_target(
    model: &Model,
    mask: &Mask,
    media: Media,
    connected: &Model,
    head: u32,
    roll_type: Option<u8>,
    stock_code: Option<&str>,
) -> Result<(), Refusal> {
    if connected.name != model.name {
        return Err(Refusal::WrongModel {
            connected: connected.name,
            approved: model.name,
        });
    }
    let across = model.across(mask.width, mask.height);
    if across > head {
        return Err(Refusal::NarrowHead { head, across });
    }
    if let Some(tag) = roll_type.filter(|&t| t != 0)
        && tag != media.label_type()
    {
        return Err(Refusal::WrongMedia {
            tagged: tag,
            approved: media,
        });
    }
    check_roll_size(model, mask, stock_code)
}

/// The connected printer must be the model the proof was approved for, its head must fit the
/// mask, and a readable roll tag must name the approved media and the proof's label size.
fn check_identity(job: &Job, model: &Model, head: u32, roll: Option<&Roll>) -> Result<(), Refusal> {
    check_observed_target(
        &job.model,
        job.mask,
        job.media,
        model,
        head,
        roll.map(|r| r.label_type),
        roll.map(|r| r.stock_code.as_str()),
    )?;
    if let Some(balance) =
        roll.and_then(|r| crate::roll::RollStatus::from_tag(r.tag, r.label_type, r.used, r.total))
    {
        let left = balance.left();
        if job.copies > left {
            return Err(Refusal::RollTooShort { left });
        }
    }
    Ok(())
}

/// The image exactly as the printer receives it (turned for sideways printers, lines padded
/// to whole bytes), as a mask whose width runs across the printhead and whose height runs
/// along the feed.
#[cfg(test)]
pub(crate) fn printer_image(model: &Model, mask: &Mask) -> Mask {
    Rows::from_mask(mask, model.direction).to_mask(mask.dpi)
}

/// A print to the virtual printer: the job is checked exactly as for a real printer, then the
/// image the printer would receive is saved as a PNG in `dir`. Nothing is sent anywhere.
pub fn virtual_print(
    job: &Job,
    dir: &std::path::Path,
    stem: &str,
) -> Result<std::path::PathBuf, String> {
    validate(job)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let clean = crate::dirs::safe_file_stem(stem);
    // Never overwrite an earlier virtual print, even within the same millisecond.
    let png = job.image()?.png()?;
    for n in 0..1000u32 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let path = dir.join(format!(
            "{clean}-{}-{}x-{stamp}{suffix}.png",
            job.model.name, job.copies
        ));
        match crate::dirs::atomic_create_new(&path, |file| std::io::Write::write_all(file, &png)) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Couldn't create {}: {e}", path.display())),
        }
    }
    Err("Too many virtual prints with the same name; clear the folder.".into())
}

/// How a mask sits against a printer profile. Everything here comes from the true 1-bit mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    /// Dots beyond the printhead's width; Peelwell refuses to send such a mask.
    pub head_excess: u32,
    /// Dots beyond the longest label the printer feeds.
    pub feed_excess: u32,
    /// The inked area as `[left, top, right, bottom]`, inclusive, or `None` for a blank mask.
    pub ink: Option<[u32; 4]>,
    /// The smallest distance in dots from ink to any label edge.
    pub margin_dots: Option<u32>,
}

pub fn fit(model: &Model, mask: &Mask) -> Fit {
    let ink = mask.ink_bounds();
    let margin_dots = ink.map(|[l, t, r, b]| {
        l.min(t)
            .min(mask.width.saturating_sub(1 + r))
            .min(mask.height.saturating_sub(1 + b))
    });
    Fit {
        head_excess: model
            .across(mask.width, mask.height)
            .saturating_sub(model.head_dots),
        feed_excess: model.max_feed_dots.map_or(0, |max| {
            model.along(mask.width, mask.height).saturating_sub(max)
        }),
        ink,
        margin_dots,
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;
    use crate::niimbot::Error as E;

    #[test]
    fn driver_errors_suggest_the_right_next_step() {
        let cases = [
            (crate::link::Error::NoAdapter.into(), Problem::NoAdapter),
            (crate::link::Error::Gone.into(), Problem::NotFound),
            (crate::link::Error::Timeout.into(), Problem::Timeout),
            (E::NoAnswer("connection"), Problem::Timeout),
            (E::NotAPrinter(0), Problem::NotNiimbot),
            (E::Busy, Problem::Busy),
            (E::OldProtocol, Problem::Unsupported),
            (E::FirmwareRecovery, Problem::Unsupported),
            (
                E::Printer(niimbot::PrinterFault::COVER_OPEN),
                Problem::Failed,
            ),
            (
                crate::link::Error::Link("org.freedesktop.DBus.Error.ServiceUnknown".into()).into(),
                Problem::NoService,
            ),
            (
                crate::link::Error::Link("Resource Not Ready".into()).into(),
                Problem::AdapterOff,
            ),
            (
                crate::link::Error::Link("le-connection-abort-by-local".into()).into(),
                Problem::Failed,
            ),
        ];
        for (error, problem) in cases {
            assert_eq!(link(error.clone()).problem, problem, "{error:?}");
            assert!(!link(error).detail.is_empty());
        }
        // Only a missing or slow printer is worth trying again by itself.
        assert!(LinkError::new(Problem::NotFound, "").retryable());
        assert!(LinkError::new(Problem::Timeout, "").retryable());
        assert!(!LinkError::new(Problem::Unsupported, "").retryable());
        assert!(!LinkError::new(Problem::AdapterOff, "").retryable());
    }

    #[test]
    fn a_blocked_checkpoint_does_not_stall_the_bluetooth_subscriber() {
        use btleplug::api::ValueNotification;
        use futures::{StreamExt, stream};
        let channel = uuid::Uuid::from_u128(1);
        let fault = niimbot::frame::Frame::new(0xdb, vec![7]).encode();
        runtime().unwrap().block_on(async {
            let (peripheral, native) = tokio::sync::oneshot::channel::<ValueNotification>();
            let (drained, waiting_for_disk) = std::sync::mpsc::channel();
            let stream = stream::once(async move { native.await.unwrap() }).chain(stream::once(
                async move {
                    // Asking for another frame proves the previous one reached Peelwell's inbox.
                    drained.send(()).unwrap();
                    std::future::pending().await
                },
            ));
            let mut inbox =
                crate::link::ble::Inbox::listen(stream.boxed(), vec![(channel, channel)]);
            peripheral
                .send(ValueNotification {
                    service_uuid: channel,
                    uuid: channel,
                    value: fault.clone(),
                })
                .unwrap();
            waiting_for_disk
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            assert_eq!(
                inbox.recv(Duration::ZERO).await.unwrap(),
                Some((channel, fault))
            );
        });
    }

    #[test]
    fn a_job_goes_only_to_a_connection_of_its_printer_family() {
        assert_eq!(endpoint_vendor("usb:/dev/usb/lp0"), Vendor::Brother);
        assert_eq!(endpoint_vendor("/dev/ttyACM0"), Vendor::Niimbot);
        assert_eq!(
            endpoint_vendor("hci0/dev_AA_BB_CC_DD_EE_FF"),
            Vendor::Niimbot
        );
        let mut mask = Mask::blank(343, 472);
        mask.dpi = 300;
        mask.rect(40, 50, 1, 1, true);
        let ql = printers::named("QL-800").unwrap();
        let job = Job {
            print_mode: Default::default(),
            model: ql,
            media: Media::Continuous,
            mask: &mask,
            copies: 1,
            density: 1,
            offset: Default::default(),
            experimental: true,
        };
        validate(&job).unwrap();
        // A Brother proof never reaches a NIIMBOT address; nothing is opened to find out.
        let refused = print("hci0/dev_AA_BB_CC_DD_EE_FF", &job).unwrap_err();
        assert!(refused.detail.contains("approved family") && !refused.uncertain);
    }

    #[test]
    fn scans_keep_only_names_that_begin_with_a_model() {
        assert_eq!(niimbot_model("D11-H0042"), Some("D11"));
        assert_eq!(niimbot_model("b21s_c2b-77"), Some("B21S_C2B"));
        for other in [
            "Living Room Speaker",
            "MX Keys",
            "M3X",
            "4C-55-AA-01-02-03",
            "",
        ] {
            assert_eq!(niimbot_model(other), None, "{other}");
        }
    }

    #[test]
    fn adapter_states_map_to_guidance() {
        assert!(
            adapter_error(&Adapter::Ready {
                name: "hci0".into()
            })
            .is_none()
        );
        assert_eq!(
            adapter_error(&Adapter::Off {
                blocked: Some(Block::Hardware)
            })
            .unwrap()
            .problem,
            Problem::AdapterBlocked
        );
        assert_eq!(
            adapter_error(&Adapter::Off { blocked: None })
                .unwrap()
                .problem,
            Problem::AdapterOff
        );
        assert_eq!(
            adapter_error(&Adapter::Missing).unwrap().problem,
            Problem::NoAdapter
        );
    }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    fn mask(width: u32, height: u32, dots: &[(u32, u32)]) -> Mask {
        let stride = width.div_ceil(8);
        let mut bits = vec![0; (stride * height) as usize];
        for &(x, y) in dots {
            bits[(y * stride + x / 8) as usize] |= 0x80 >> (x % 8);
        }
        Mask {
            bits,
            width,
            height,
            dpi: 300,
        }
    }

    fn m3() -> Model {
        printers::named("M3").unwrap()
    }

    #[test]
    fn fit_reports_ink_margins_and_head_overflow() {
        let narrow = fit(&m3(), &mask(236, 472, &[(10, 20), (200, 400)]));
        assert_eq!(narrow.head_excess, 0);
        assert_eq!(narrow.ink, Some([10, 20, 200, 400]));
        assert_eq!(narrow.margin_dots, Some(10));
        let wide = fit(&m3(), &mask(1181, 354, &[(0, 5)]));
        assert_eq!(wide.head_excess, 1181 - 851);
        assert_eq!(wide.margin_dots, Some(0));
        let blank = fit(&m3(), &mask(100, 100, &[]));
        assert_eq!((blank.ink, blank.margin_dots), (None, None));
        let long = fit(&m3(), &mask(400, 4200, &[]));
        assert_eq!(long.feed_excess, 4200 - 4134);
    }

    #[test]
    fn left_feeding_printers_measure_the_height_across_the_head() {
        let d11 = printers::named("D11").unwrap();
        let mut label = mask(320, 96, &[]);
        label.dpi = 203;
        assert_eq!(fit(&d11, &label).head_excess, 0);
        assert!(validate_job(&d11, &label, 1, d11.density_default).is_ok());
        label = mask(96, 320, &[]);
        label.dpi = 203;
        assert_eq!(fit(&d11, &label).head_excess, 320 - 96);
        assert!(validate_job(&d11, &label, 1, 2).is_err());
        assert_eq!(fit(&d11, &mask(900, 96, &[])).feed_excess, 101);
    }

    #[test]
    fn jobs_are_checked_against_the_approved_model() {
        let m3 = m3();
        let label = mask(531, 295, &[]);
        assert!(validate_job(&m3, &label, 1, 3).is_ok());
        assert!(validate_job(&m3, &label, 0, 3).is_err());
        assert!(validate_job(&m3, &label, 65_536, 3).is_err());
        assert!(validate_job(&m3, &label, 65_535, 3).is_ok());
        assert!(validate_job(&m3, &label, 1, 0).is_err());
        assert!(validate_job(&m3, &label, 1, 6).is_err());
        let d11 = printers::named("D11").unwrap();
        // A 300 dpi proof never goes to a 203 dpi printer.
        assert!(
            validate_job(&d11, &mask(96, 96, &[]), 1, 2)
                .unwrap_err()
                .contains("dpi")
        );
        // Density follows the model's own range, not the M3's.
        let mut small = mask(96, 96, &[]);
        small.dpi = 203;
        assert!(validate_job(&d11, &small, 1, d11.density_max + 1).is_err());
    }

    #[test]
    fn non_gap_media_needs_the_experimental_opt_in() {
        let label = mask(531, 295, &[]);
        let mut job = Job {
            print_mode: Default::default(),
            model: m3(),
            media: Media::Continuous,
            mask: &label,
            copies: 1,
            density: 3,
            offset: Default::default(),
            experimental: false,
        };
        assert!(
            validate(&job).unwrap_err().contains("doesn't take"),
            "the M3 takes no continuous tape"
        );
        job.media = Media::Transparent;
        assert!(validate(&job).unwrap_err().contains("experimental"));
        job.experimental = true;
        assert!(validate(&job).is_ok());
        job.media = Media::Gap;
        job.experimental = false;
        assert!(validate(&job).is_ok());
    }

    /// The image the virtual printer saves is the one the driver sends: padded to whole bytes
    /// and turned for sideways printers.
    #[test]
    fn the_printer_image_is_the_proof_turned_and_padded() {
        let label = mask(851, 40, &[(0, 0), (850, 39), (425, 20)]);
        let sent = printer_image(&m3(), &label);
        assert_eq!((sent.width, sent.height), (856, 40));
        assert!(sent.ink(0, 0) && sent.ink(850, 39) && sent.ink(425, 20));
        assert_eq!(sent.bits.iter().map(|b| b.count_ones()).sum::<u32>(), 3);
        // Sideways: a D11 label turns a quarter clockwise, so its left edge feeds first and its
        // top edge ends up at the far side of the head.
        let mut side = mask(320, 96, &[(0, 0), (319, 95)]);
        side.dpi = 203;
        let sent = printer_image(&printers::named("D11").unwrap(), &side);
        assert_eq!((sent.width, sent.height), (96, 320));
        assert!(sent.ink(95, 0) && sent.ink(0, 319));
        assert_eq!(sent.bits.iter().map(|b| b.count_ones()).sum::<u32>(), 2);
    }

    #[test]
    fn a_virtual_print_saves_what_the_printer_would_get_and_checks_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let label = mask(531, 295, &[(10, 10)]);
        let mut job = Job {
            print_mode: Default::default(),
            model: m3(),
            media: Media::Gap,
            mask: &label,
            copies: 2,
            density: 3,
            offset: Default::default(),
            experimental: false,
        };
        let path = virtual_print(&job, dir.path(), "Cumin / ground").unwrap();
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("Cumin___ground-M3-2x-")
        );
        assert!(path.exists());
        let again = virtual_print(&job, dir.path(), "Cumin / ground").unwrap();
        assert_ne!(again, path, "a second print never overwrites the first");
        assert!(path.exists() && again.exists());
        job.density = 9;
        assert!(
            virtual_print(&job, dir.path(), "x").is_err(),
            "the same checks as a real job"
        );
    }

    /// What a printer of `model` might say in the handshake: protocol 3.01 with a capability
    /// table, so every printable model has a routine.
    fn said(model: &str, head: Option<u16>) -> Identity {
        let entry = niimbot::catalog::by_name(model);
        Identity {
            agreement: 3,
            transfer: niimbot::reply::Transfer {
                version: Some((3, 1)),
                ..Default::default()
            },
            capabilities: niimbot::reply::Capabilities::parse(&niimbot::frame::Frame {
                op: 0xBF,
                data: vec![13, 1, 2],
            }),
            model_id: entry.map_or(0, |e| e.ids[0]),
            model: entry,
            firmware: Some("1.21".into()),
            hardware: None,
            battery: Some(50),
            reported_head: head,
            reported_dpi: entry.map(|e| e.dpi),
            write_size: None,
            roll: None,
            live: None,
            notice: None,
        }
    }

    #[test]
    fn a_printer_must_be_the_model_and_printhead_the_catalogue_describes() {
        let (model, head) = identify(&said("M3", Some(856)), false).unwrap();
        assert_eq!(
            (model.name, head),
            ("M3", 851),
            "the printable width caps the job"
        );
        assert_eq!(identify(&said("M3", Some(848)), false).unwrap().1, 848);
        // With no width from the printer or the catalogue, nothing is guessed.
        for (model, experimental) in [("M3", false), ("B1_PRO", true), ("D11_H", true)] {
            let unknown = identify(&said(model, None), experimental).unwrap_err();
            assert!(
                unknown.detail.contains("won't guess"),
                "{model}: {}",
                unknown.detail
            );
        }
        assert_eq!(identify(&said("B1_PRO", Some(576)), true).unwrap().1, 567);
        // A catalogue width is enough when the printer doesn't report one.
        assert_eq!(identify(&said("D11", None), false).unwrap().1, 96);
        let wrong_head = identify(&said("M3", Some(576)), false).unwrap_err();
        assert_eq!(wrong_head.problem, Problem::Unsupported);
        assert!(wrong_head.detail.contains("576"));
        // A known printhead has to match it, not the printable width.
        assert_eq!(identify(&said("B32", Some(864)), true).unwrap().1, 851);
        assert!(identify(&said("B32", Some(851 + 40)), true).is_err());
        let unknown = identify(&said("NOT-A-MODEL", None), true).unwrap_err();
        assert!(unknown.detail.contains("model 0"));
        let experimental = printers::named("B21").unwrap();
        assert_eq!(experimental.tier, printers::Tier::Experimental);
        assert!(
            identify(&said("B21", None), false)
                .unwrap_err()
                .detail
                .contains("experimental")
        );
        assert!(identify(&said("B21", None), true).is_ok());
        // OEM models never print, whatever they say.
        assert!(identify(&said("T2S", None), true).is_err());
        // A resolution other than the model's means another printer.
        let mut sharper = said("M3", None);
        sharper.reported_dpi = Some(203);
        assert!(
            identify(&sharper, false)
                .unwrap_err()
                .detail
                .contains("203 dpi")
        );
        // A self-describing printer wanting compressed data has no routine.
        let mut compressed = said("M3", None);
        compressed.capabilities = niimbot::reply::Capabilities::parse(&niimbot::frame::Frame {
            op: 0xBF,
            data: vec![30, 2, 0, 1],
        });
        assert!(
            identify(&compressed, false)
                .unwrap_err()
                .detail
                .contains("Key 30")
        );
        // A shared ID is accepted only where the models sharing it are interchangeable.
        let mut a8 = said("A8", None);
        a8.model_id = 256;
        assert!(identify(&a8, true).unwrap_err().detail.contains("256"));
    }

    #[test]
    fn a_print_refuses_another_model_or_a_roll_that_contradicts_the_approval() {
        // 50 × 30 mm at 300 dpi, the size the test roll's tag names.
        let label = mask(591, 354, &[]);
        let job = Job {
            print_mode: Default::default(),
            model: m3(),
            media: Media::Gap,
            mask: &label,
            copies: 1,
            density: 3,
            offset: Default::default(),
            experimental: false,
        };
        let d110 = printers::named("D110").unwrap();
        assert_eq!(
            check_identity(&job, &d110, 96, None),
            Err(Refusal::WrongModel {
                connected: "D110",
                approved: "M3"
            })
        );
        assert!(
            check_identity(&job, &d110, 96, None)
                .unwrap_err()
                .to_string()
                .contains("D110")
        );
        assert!(check_identity(&job, &m3(), 851, None).is_ok());
        assert!(
            check_identity(&job, &m3(), 500, None)
                .unwrap_err()
                .to_string()
                .contains("500")
        );
        let roll = |label_type, used, total| Roll {
            tag: [9; 8],
            stock_code: "50x30".into(),
            total,
            used,
            label_type,
        };
        assert!(check_identity(&job, &m3(), 851, Some(&roll(1, 14, 200))).is_ok());
        assert!(
            check_identity(&job, &m3(), 851, Some(&roll(2, 14, 200)))
                .unwrap_err()
                .to_string()
                .contains("label type 2")
        );
        assert_eq!(
            check_identity(&job, &m3(), 851, Some(&roll(1, 200, 200))),
            Err(Refusal::RollTooShort { left: 0 })
        );
        assert!(
            check_identity(&job, &m3(), 851, Some(&roll(1, 200, 200)))
                .unwrap_err()
                .to_string()
                .contains("0 labels left")
        );
        // A tag without a type, without a count, or with an impossible one decides nothing.
        for odd in [roll(0, 5, 200), roll(1, 0, 0), roll(1, 30, 10)] {
            assert!(check_identity(&job, &m3(), 851, Some(&odd)).is_ok());
            let mut identity = said("M3", None);
            identity.roll = Some(odd);
            assert!(verified(&identity, m3(), 851).roll_status().is_none());
        }
        let mut identity = said("M3", Some(856));
        identity.roll = Some(roll(1, 14, 200));
        let v = verified(&identity, m3(), 851);
        assert_eq!(
            (v.roll, v.stock_code.as_deref(), v.protocol),
            (Some((14, 200)), Some("50x30"), 4)
        );
    }

    #[test]
    fn a_roll_tagged_with_another_size_is_refused_within_half_a_millimetre() {
        fn job(label: &Mask) -> Job<'_> {
            Job {
                print_mode: Default::default(),
                model: m3(),
                media: Media::Gap,
                mask: label,
                copies: 1,
                density: 3,
                offset: Default::default(),
                experimental: false,
            }
        }
        let tagged = |code: &str| Roll {
            tag: [9; 8],
            stock_code: code.into(),
            total: 200,
            used: 14,
            label_type: 1,
        };
        // 40 × 30 mm against a 50 × 30 mm roll, by size and by catalogue number.
        let small = mask(472, 354, &[]);
        for code in ["50x30", "NB591"] {
            let refusal =
                check_identity(&job(&small), &m3(), 851, Some(&tagged(code))).unwrap_err();
            let Refusal::WrongRollSize { roll, label } = refusal else {
                panic!("{code}: {refusal:?}");
            };
            assert_eq!((roll.across_mm, roll.along_mm), (50.0, 30.0));
            assert!((label.across_mm - 40.0).abs() < 0.1, "{label:?}");
            assert_eq!(
                refusal.to_string(),
                "The loaded roll is 50 × 30 mm; this proof is 40 × 30 mm. Load 40 × 30 mm labels."
            );
        }
        // Within 0.5 mm on either side is the same label; more is not.
        let near = mask(591 + 5, 354 - 5, &[]);
        assert!(check_identity(&job(&near), &m3(), 851, Some(&tagged("50x30"))).is_ok());
        let off = mask(591 + 8, 354, &[]);
        assert!(check_identity(&job(&off), &m3(), 851, Some(&tagged("50x30"))).is_err());
        // A tag whose code isn't a known size can't be checked, so it decides nothing.
        for code in ["", "SKU-7731", "33x21"] {
            assert!(check_identity(&job(&small), &m3(), 851, Some(&tagged(code))).is_ok());
        }
    }

    #[test]
    fn a_sideways_printer_compares_the_roll_width_with_the_label_height() {
        let d11 = printers::named("D11").unwrap();
        assert!(d11.direction.sideways());
        // A 40 × 12 mm design is a 12 mm roll with 40 mm labels on the D11.
        let label = Mask {
            dpi: 203,
            ..mask(319, 96, &[])
        };
        let size = crate::labels::mask_size(&d11, &label);
        assert!((size.across_mm - 12.0).abs() < 0.1 && (size.along_mm - 40.0).abs() < 0.1);
        // NB103 is a 12 × 40 mm D-series roll.
        assert!(matches!(
            crate::labels::roll_match(&d11, Some("NB103"), size),
            crate::labels::RollMatch::Matches(_)
        ));
        let turned = crate::labels::Preset {
            across_mm: 40.0,
            along_mm: 12.0,
        };
        assert!(matches!(
            crate::labels::roll_match(&d11, Some("NB103"), turned),
            crate::labels::RollMatch::Differs { .. }
        ));
    }
}

// Numbered fixtures retain each closed receiver for independent pixel and trace checks.
#[cfg(test)]
impl Wire for &mut crate::niimbot::simulated::SimulatedPrinter {
    async fn send(&mut self, data: &[u8]) -> Result<(), crate::link::Error> {
        (**self).send(data).await
    }
    async fn recv(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, crate::link::Error> {
        (**self).recv(wait).await
    }
    async fn close(&mut self) -> Option<String> {
        (**self).close().await
    }
    fn max_write(&self) -> Option<usize> {
        (**self).max_write()
    }
}

#[cfg(test)]
mod page_failure_tests {
    use super::*;
    use crate::niimbot::session::Routine;
    use crate::niimbot::simulated::SimulatedPrinter;

    #[tokio::test(start_paused = true)]
    async fn changing_to_a_new_routine_at_dispatch_requires_its_own_checked_sample() {
        let mask = crate::Project::demo().render(0).unwrap();
        let job = Job {
            print_mode: Default::default(),
            mask: &mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies: 2,
            density: 2,
            experimental: false,
            offset: Default::default(),
        };
        let review = |name, accepted: Option<&str>| {
            let mut control = PrintControl::new(|_| {});
            control.set_reviewed_sample(
                name,
                accepted.map(|r| (r, crate::preferences::SampleCheck::Accepted)),
            );
            Some(control)
        };
        for control in [
            None,
            Some(PrintControl::new(|_| {})),
            review("M3", None),
            review("M3", Some("other")),
            review("B1", Some("sauto")),
        ] {
            let mut session = Session::new(SimulatedPrinter::new("M3", Routine::WholeImage));
            session.set_print_control(control);
            let err = print_in_session(&mut session, &job, None)
                .await
                .unwrap_err();
            assert_eq!(
                err.detail,
                crate::diag!("press.sample.verify_again", printer = "M3")
            );
            assert!(!err.uncertain);
            assert!(
                session
                    .into_wire()
                    .log
                    .iter()
                    .all(|frame| !matches!(frame.op, 0x23 | 0x21 | 0x01 | 0x13 | 0xa7))
            );
        }
        for copies in [1, 2] {
            let mut session = Session::new(SimulatedPrinter::new("M3", Routine::SelfDescribed));
            session.set_print_control(review("M3", Some("sauto")));
            let failure = print_in_session(&mut session, &Job { copies, ..job }, None)
                .await
                .unwrap_err();
            assert!(!failure.uncertain);
            assert!(
                session
                    .into_wire()
                    .log
                    .iter()
                    .all(|f| !matches!(f.op, 0x23 | 0x21 | 0x01 | 0x13))
            );
        }
        let mut session = Session::new(SimulatedPrinter::new("M3", Routine::WholeImage));
        session.set_print_control(review("M3", Some("sauto")));
        print_in_session(&mut session, &job, None).await.unwrap();
        assert_eq!(session.into_wire().printed(), 2);
    }

    #[test]
    fn region_refusal_contains_the_reported_key_and_reason_in_japanese() {
        // The interface locale is process-wide; other tests keep their own source language.
        const CHILD: &str = "PEELWELL_JAPANESE_REFUSAL_TEST";
        if std::env::var_os(CHILD).is_none() {
            let sandbox = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(CHILD, "1")
                .env("HOME", sandbox.path())
                .env("PEELWELL_SIMULATED_PRINTER", "ok")
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("XDG_STATE_HOME")
                .env_remove("XDG_DATA_HOME")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        crate::i18n::apply(Some("ja"));
        let rt = Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        let mut session = Session::new(niimbot::simulated::SimulatedPrinter::new(
            "M3",
            niimbot::session::Routine::WholeImage,
        ));
        let mut identity = rt.block_on(session.identify()).unwrap();
        identity.capabilities =
            niimbot::reply::Capabilities::parse(&niimbot::frame::Frame::new(0xbf, vec![29, 1, 1]));
        let refused = identify(&identity, true).unwrap_err();
        assert_eq!(refused.problem, Problem::Unsupported);
        assert_eq!(
            refused.detail,
            "NIIMBOT M3: キー 29 が領域単位の更新を要求しています。 peelwell-device verify <id> --details を実行し、機能一覧と印刷方式の判定結果を送ってください。"
        );
        let mask = crate::Project::demo().render(0).unwrap();
        let job = Job {
            print_mode: Default::default(),
            mask: &mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies: 1,
            density: 2,
            experimental: false,
            offset: Default::default(),
        };
        let mut session = Session::new(
            SimulatedPrinter::new("M3", Routine::WholeImage)
                .with_fault(niimbot::simulated::Fault::StaleInitialCount),
        );
        let failure = runtime()
            .unwrap()
            .block_on(print_in_session(&mut session, &job, None))
            .unwrap_err();
        assert_eq!(
            failure.detail,
            "1 枚のジョブで、プリンターは 1 枚印刷したと報告しています。画像をすべて送信したのは 0 枚分です。続行する前に、実際に印刷された枚数を数えてください。 ラベルは印刷されていません。"
        );
        let mut session = Session::new(
            SimulatedPrinter::new("M3", Routine::WholeImage)
                .with_fault(niimbot::simulated::Fault::RejectEveryBlock),
        );
        let failure = rt
            .block_on(print_in_session(&mut session, &job, None))
            .unwrap_err();
        assert!(failure.uncertain);
        assert_eq!(
            failure.detail,
            "プリンターがこの手順を拒否しました（画像ブロックの繰り返し拒否）。 一部のラベルが印刷された可能性があります。"
        );
    }

    #[test]
    fn a_page_refused_before_image_leaves_the_completed_prefix_and_an_untouched_suffix() {
        let p = crate::Project::demo();
        let mask = p.render(0).unwrap();
        let mut wrong_dpi = mask.clone();
        wrong_dpi.dpi += 1;
        let job = Job {
            print_mode: Default::default(),
            mask: &mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies: 2,
            density: 2,
            experimental: false,
            offset: Default::default(),
        };
        // Virtual time: the simulated printer's waits pass instantly.
        let rt = Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        for (pages, printed) in [
            (vec![mask.clone(), wrong_dpi.clone()], 1),
            (vec![wrong_dpi.clone(), wrong_dpi], 0),
        ] {
            let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
            let session = Session::new(&mut printer);
            let err = rt
                .block_on(print_transfers(
                    &job,
                    None,
                    Some(&pages),
                    None,
                    None,
                    move || std::future::ready(Ok(session)),
                ))
                .unwrap_err();
            assert!(err.detail.contains("dpi"), "{err}");
            assert_eq!(printer.pages.len(), printed);
            assert!(!err.uncertain);
            assert_eq!(
                err.transfers,
                Some(TransferCounts {
                    confirmed: printed as u32,
                    pending: 0
                })
            );
            assert_eq!(printer.log.iter().filter(|f| f.op == 0xC1).count(), 1);
        }
    }
}

#[cfg(test)]
mod roll_size_tests {
    use super::*;
    use crate::niimbot::session::Routine;
    use crate::niimbot::simulated::SimulatedPrinter;

    #[tokio::test(start_paused = true)]
    async fn historical_approval_reaches_the_simulator_with_its_original_dots() {
        let p: crate::Project =
            serde_json::from_str(include_str!("../tests/fixtures/pantry-jars.peelwell")).unwrap();
        let a = &p.approvals[0];
        let job = a.job(1, None, Default::default(), false).unwrap();
        let mut session = Session::new(SimulatedPrinter::new("M3", Routine::SelfDescribed));
        send_transfers(&mut session, &job, None, None, a.date.as_ref())
            .await
            .unwrap();
        let sim = session.into_wire();
        assert_eq!(sim.pages.len(), 1);
        let page = &sim.pages[0];
        assert_eq!((page.cols, page.rows.len(), page.copies), (591, 354, 1));
        let mut digest = blake3::Hasher::new();
        for row in &page.rows {
            let mut padded = [0u8; 74];
            padded[..row.len()].copy_from_slice(row);
            digest.update(&padded);
        }
        assert_eq!(
            digest.finalize().to_hex().as_str(),
            "23ebc6a572c28351bc9b3d23542436f3221ac6e5c1cd8dfb9c2acb476fbe7ecd"
        );
    }

    fn print_on(printer: SimulatedPrinter, mask: &Mask) -> (Result<Verified, PrintFailure>, usize) {
        let job = Job {
            print_mode: Default::default(),
            mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies: 1,
            density: 3,
            experimental: false,
            offset: Default::default(),
        };
        let rt = Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        let mut session = Session::new(printer);
        let result = rt.block_on(print_in_session(&mut session, &job, None));
        (result, session.into_wire().pages.len())
    }

    fn label(width_mm: f32, height_mm: f32) -> Mask {
        let mut p = crate::Project::demo();
        p.master.width_mm = width_mm;
        p.master.height_mm = height_mm;
        p.render(0).unwrap()
    }

    #[test]
    fn the_simulated_printer_refuses_a_proof_for_another_roll_size_before_sending() {
        // The simulated roll's tag says 50 × 30 mm.
        let roll = || SimulatedPrinter::new("M3", Routine::SelfDescribed).with_roll(14, 200, 1);
        let (result, pages) = print_on(roll(), &label(40.0, 30.0));
        let failure = result.unwrap_err();
        assert_eq!(pages, 0, "nothing reached the printer");
        assert!(!failure.uncertain, "the run is released, not left to count");
        assert!(matches!(
            failure.refusal,
            Some(Refusal::WrongRollSize { .. })
        ));
        assert!(failure.detail.contains("50 × 30 mm"), "{}", failure.detail);
        // The matching size prints.
        let (result, pages) = print_on(roll(), &label(50.0, 30.0));
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(pages, 1);
        // A roll without a tag can't be checked, and prints as before.
        let (result, pages) = print_on(
            SimulatedPrinter::new("M3", Routine::SelfDescribed),
            &label(40.0, 30.0),
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(pages, 1);
    }
}

#[cfg(test)]
mod roll_identity_tests {
    use super::*;
    use crate::niimbot::session::Routine;
    use crate::niimbot::simulated::SimulatedPrinter;
    use crate::roll::ExpectedRoll;

    /// An M3 whose 50 × 30 mm roll has `used` of 200 labels gone.
    fn m3(used: u16) -> SimulatedPrinter {
        SimulatedPrinter::new("M3", Routine::SelfDescribed).with_roll(used, 200, 1)
    }

    fn print(
        printer: SimulatedPrinter,
        copies: u32,
        expected: Option<ExpectedRoll>,
    ) -> (Result<Verified, PrintFailure>, usize) {
        let mut p = crate::Project::demo();
        p.master.width_mm = 50.0;
        p.master.height_mm = 30.0;
        let mask = p.render(0).unwrap();
        let job = Job {
            print_mode: Default::default(),
            mask: &mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies,
            density: 3,
            experimental: false,
            offset: Default::default(),
        };
        let rt = Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        let mut session = Session::new(printer);
        let result = rt.block_on(print_in_session(&mut session, &job, expected));
        (result, session.into_wire().pages.len())
    }

    /// The roll the next print expects after printing 3 labels on a roll that had 14 used.
    fn after_first_print() -> ExpectedRoll {
        let (result, pages) = print(m3(14), 3, None);
        let info = result.unwrap();
        assert_eq!(pages, 1);
        assert_eq!(
            info.roll,
            Some((17, 200)),
            "Peelwell adds the copies it sent"
        );
        assert_eq!(info.roll_printed, 3);
        let expected = info.expected_roll().unwrap();
        assert_eq!(expected.reported_used, 14, "the printer's own count");
        assert_eq!(expected.code.as_deref(), Some("50x30"));
        expected
    }

    #[test]
    fn the_same_roll_prints_again_however_its_counter_advanced() {
        let expected = after_first_print();
        // Exactly the copies sent, more (labels printed elsewhere, or a counter that counts
        // feeds), fewer, or a tag that doesn't count at all.
        for used in [17, 19, 30, 16, 15, 14] {
            let (result, pages) = print(m3(used), 2, Some(expected.clone()));
            let info = result.unwrap_or_else(|e| panic!("used {used}: {}", e.detail));
            assert_eq!(pages, 1, "used {used}");
            // The next prediction starts from what the printer reported.
            assert_eq!(info.roll, Some((used + 2, 200)));
            assert_eq!(info.expected_roll().unwrap().reported_used, used);
        }
    }

    #[test]
    fn a_tag_still_identifies_the_reviewed_roll_without_a_balance() {
        let without_count = || {
            let mut printer = m3(0);
            printer.profile.roll.as_mut().unwrap().total = 0;
            printer
        };
        let (first, _) = print(without_count(), 1, None);
        let observed = first.unwrap();
        assert!(observed.roll_status().is_none());
        let expected = observed.expected_roll().unwrap();
        let (same, pages) = print(without_count(), 1, Some(expected.clone()));
        assert!(same.is_ok());
        assert_eq!(pages, 1);
        let mut printer = without_count();
        printer.profile.roll.as_mut().unwrap().tag = [9; 8];
        let (changed, pages) = print(printer, 1, Some(expected));
        assert!(changed.unwrap_err().detail.contains("The roll changed."));
        assert_eq!(pages, 0);
    }

    #[test]
    fn another_roll_or_a_count_that_went_back_is_refused_before_sending() {
        let expected = after_first_print();
        let mut other = m3(17);
        if let Some(roll) = &mut other.profile.roll {
            roll.tag = [9, 9, 9, 9, 9, 9, 9, 9];
        }
        let mut other_size = m3(17);
        if let Some(roll) = &mut other_size.profile.roll {
            roll.total = 300;
        }
        for (printer, words) in [
            (other, "The roll changed."),
            (other_size, "The roll changed."),
            (m3(13), "went back from 14 to 13"),
            (
                SimulatedPrinter::new("M3", Routine::SelfDescribed),
                "The roll changed.",
            ),
        ] {
            let (result, pages) = print(printer, 2, Some(expected.clone()));
            let failure = result.unwrap_err();
            assert_eq!(pages, 0, "nothing reached the printer");
            assert!(!failure.uncertain, "the run is released, not left to count");
            assert!(failure.detail.contains(words), "{}", failure.detail);
        }
    }
}

#[cfg(test)]
mod speed_tests {
    use super::*;
    use crate::PrintMode;
    use crate::niimbot::session::Routine;
    use crate::niimbot::simulated::SimulatedPrinter;

    fn run(
        printer: SimulatedPrinter,
        job: &Job,
    ) -> (Result<Verified, PrintFailure>, SimulatedPrinter) {
        let rt = Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        let mut session = Session::new(printer);
        let result = rt.block_on(print_in_session(&mut session, job, None));
        (result, session.into_wire())
    }

    #[test]
    fn a_speed_proof_prints_only_with_the_opt_in_on_a_printer_listing_high_speed() {
        let p = crate::Project::demo();
        let mask = p.render(0).unwrap();
        let mut job = Job {
            print_mode: PrintMode::Speed,
            mask: &mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies: 2,
            density: 3,
            experimental: false,
            offset: Default::default(),
        };
        assert!(validate(&job).unwrap_err().contains("experimental"));
        job.experimental = true;
        validate(&job).unwrap();
        for (modes, listed) in [(None, false), (Some(1u8), false), (Some(3), true)] {
            let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
            printer.profile.extra_capabilities = modes.map(|m| (27, vec![m])).into_iter().collect();
            let (result, printer) = run(printer, &job);
            assert!(printer.violations.is_empty(), "{:?}", printer.violations);
            match result {
                Ok(info) => {
                    assert!(listed && info.high_speed);
                    let start = printer.log.iter().find(|f| f.op == 0x01).unwrap();
                    assert_eq!(start.data[7], 1);
                }
                Err(refused) => {
                    assert!(!listed, "{refused}");
                    assert!(!refused.uncertain && refused.detail.contains("Quality"));
                    assert!(printer.pages.is_empty());
                    assert!(
                        !printer
                            .log
                            .iter()
                            .any(|f| matches!(f.op, 0x01 | 0x21 | 0x23))
                    );
                }
            }
        }
        // A Quality proof on the same printer keeps the quality byte at zero.
        job.print_mode = PrintMode::Quality;
        let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
        printer.profile.extra_capabilities = vec![(27, vec![3])];
        let (result, printer) = run(printer, &job);
        result.unwrap();
        assert_eq!(
            printer.log.iter().find(|f| f.op == 0x01).unwrap().data[7],
            0
        );
    }
}

#[cfg(test)]
mod phomemo_tests {
    use super::*;

    fn shipping_job(mask: &Mask) -> Job<'_> {
        let model = printers::named("PM-241-BT").unwrap();
        Job {
            model,
            print_mode: Default::default(),
            media: Media::Gap,
            mask,
            copies: 1,
            density: model.density_default,
            offset: Default::default(),
            experimental: true,
        }
    }

    #[test]
    fn phomemo_connections_are_told_apart_from_brother_and_niimbot() {
        for id in [
            "ble:phomemo:hci0/dev_AA_BB_CC_DD_EE_FF",
            "usb:phomemo:/dev/usb/lp0",
            "rfcomm:phomemo:hci0/AA:BB:CC:DD:EE:FF",
            "phomemo:simulated:M110",
        ] {
            assert_eq!(endpoint_vendor(id), Vendor::Phomemo, "{id}");
        }
        assert_eq!(endpoint_vendor("usb:/dev/usb/lp0"), Vendor::Brother);
        assert_eq!(niimbot_model("Q00200000000042"), None);
    }

    #[test]
    fn shipping_stock_must_be_confirmed_before_any_connection_opens() {
        let mut mask = Mask::blank(160, 160);
        mask.dpi = 203;
        mask.rect(1, 1, 1, 1, true);
        let job = shipping_job(&mask);
        validate(&job).unwrap();
        let refused = print("ble:phomemo:hci0/dev_AA_BB_CC_DD_EE_FF", &job).unwrap_err();
        assert!(refused.detail.contains("Confirm") && refused.detail.contains("gap"));
        assert!(!refused.uncertain);
        // A NIIMBOT ID never receives a Phomemo job either.
        let refused =
            print_controlled_pages("hci0/dev_AA", &job, None, None, None, true, None).unwrap_err();
        assert!(refused.detail.contains("approved family") && !refused.uncertain);
    }

    #[test]
    fn models_without_known_geometry_never_validate() {
        let model = printers::named("M02").unwrap();
        let mask = Mask::blank(8, 8);
        let job = Job {
            model,
            print_mode: Default::default(),
            media: Media::Gap,
            mask: &mask,
            copies: 1,
            density: 1,
            offset: Default::default(),
            experimental: true,
        };
        assert!(validate(&job).unwrap_err().contains("Not supported"));
        assert!(
            scan_phomemo(false, false)
                .unwrap_err()
                .detail
                .contains("experimental")
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_stalled_paired_listing_is_bounded_and_either_list_is_enough() {
        let found = || Device {
            id: "ble:phomemo:simulated".into(),
            name: "Q00200000000042".into(),
            model: Some("M110"),
            rssi: None,
            usb_identity: None,
        };
        let wait = Duration::from_millis(1);
        let heard = with_paired(async { Ok(vec![found()]) }, std::future::pending(), wait)
            .await
            .unwrap();
        assert_eq!(heard, [found()]);
        let nothing = with_paired(async { Ok(Vec::new()) }, std::future::pending(), wait)
            .await
            .unwrap_err();
        assert_eq!(nothing.problem, Problem::Timeout);
        let paired = with_paired(
            async { Err(LinkError::new(Problem::AdapterOff, "off")) },
            async { Ok(vec![found()]) },
            wait,
        )
        .await
        .unwrap();
        assert_eq!(paired.len(), 1);
    }

    #[tokio::test]
    async fn a_connection_warning_keeps_counts_and_uncertainty_and_stops_retries() {
        let warning = "Bluetooth pairing warning: the printer became paired during the connection.";
        let info = Verified {
            model: "M110".into(),
            model_id: 0,
            protocol: 0,
            high_speed: false,
            usb_identity: None,
            sample_routine: None,
            connection_warning: None,
            firmware: None,
            hardware: None,
            battery: None,
            head_dots: 384,
            roll: None,
            stock_code: None,
            roll_tag: None,
            roll_type: None,
            roll_printed: 0,
            starting_roll: None,
            attempts: 1,
        };
        let kept = finish_connection(Ok(info), async { Some(warning.to_owned()) })
            .await
            .unwrap();
        assert_eq!(kept.connection_warning.as_deref(), Some(warning));
        for uncertain in [true, false] {
            let failure = PrintFailure {
                problem: Problem::Timeout,
                detail: "The printer timed out.".into(),
                uncertain,
                transfers: None,
                refusal: None,
            };
            let failure = finish_connection(Err(failure), async { Some(warning.to_owned()) })
                .await
                .unwrap_err();
            assert_eq!(failure.uncertain, uncertain);
            assert_eq!(failure.problem, Problem::Failed);
            assert!(failure.detail.contains(warning));
            assert!(!LinkError::new(failure.problem, failure.detail).retryable());
        }
    }
}

#[cfg(test)]
mod wrapper_tests {
    use super::*;
    use crate::niimbot::session::Routine;
    use crate::niimbot::simulated::SimulatedPrinter;

    #[test]
    fn a_small_link_limit_sizes_every_write_through_the_wrapper() {
        let p = crate::Project::demo();
        let mask = p.render(0).unwrap();
        let job = Job {
            print_mode: Default::default(),
            mask: &mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies: 2,
            density: 3,
            experimental: false,
            offset: Default::default(),
        };
        let rt = Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        // A default ATT MTU of 23: 20-byte writes, and a printer that asks for the same.
        let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
        printer.profile.write_size = Some(20);
        let wire = PrinterWire::Simulated(Box::new(printer));
        assert_eq!(wire.max_write(), Some(20));
        let mut session = Session::new(wire);
        rt.block_on(print_in_session(&mut session, &job, None))
            .unwrap();
        let PrinterWire::Simulated(printer) = session.into_wire() else {
            unreachable!("the wire is the simulated printer");
        };
        assert!(printer.violations.is_empty(), "{:?}", printer.violations);
        assert_eq!(printer.pages.len(), 1);
        assert!(
            printer.largest_write <= 20,
            "a {}-byte write on a 20-byte link",
            printer.largest_write
        );
    }
}

#[cfg(test)]
mod hardware_guard_tests {
    use super::*;
    use crate::link::HARDWARE_BLOCKED;

    #[test]
    fn a_panicked_worker_releases_the_radio_for_the_next_worker() {
        let radio = std::sync::Mutex::new(());
        let _ = std::panic::catch_unwind(|| {
            let _held = radio.lock().unwrap();
            panic!("worker exited");
        });
        let recovered = try_radio(&radio).unwrap();
        assert!(try_radio(&radio).is_err());
        drop(recovered);
        assert!(try_radio(&radio).is_ok());
    }

    fn blocked(detail: &str) -> bool {
        detail.contains(HARDWARE_BLOCKED)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn normal_verification_will_not_probe_an_unknown_serial_maker() {
        let id = "/dev/ttyACM7";
        let audio = UsbIdentity {
            ids: [0x07fd, 0x000b],
            node: (1, 2, 3),
            enumeration: (1, 4),
        };
        let refused =
            verify_selected(PrintDestination::new(id, Some(audio)), 2, false).unwrap_err();
        assert_eq!(refused.problem, Problem::Unsupported);
        assert!(
            refused.detail.contains("--probe-unknown-usb"),
            "{}",
            refused.detail
        );
        assert!(refused.detail.contains("07fd") && refused.detail.contains(id));
    }

    #[test]
    fn a_replaced_usb_printer_is_not_the_remembered_one() {
        let remembered = UsbFingerprint {
            ids: [0x3513, 0x0002],
            serial: Some("M3-A".into()),
            port: Some("1-2".into()),
        };
        let moved = UsbFingerprint {
            port: Some("3-1.4".into()),
            ..remembered.clone()
        };
        assert!(
            moved.same_device(&remembered),
            "another socket, same printer"
        );
        for other in [
            UsbFingerprint {
                serial: Some("M3-B".into()),
                ..remembered.clone()
            },
            UsbFingerprint {
                serial: None,
                ..remembered.clone()
            },
            UsbFingerprint {
                ids: [0x3513, 0x0003],
                ..remembered.clone()
            },
        ] {
            assert!(!other.same_device(&remembered), "{other:?}");
        }
        // Without a remembered serial number only maker and product can match; the check's
        // model and printhead decide the rest.
        let anonymous = UsbFingerprint {
            serial: None,
            port: None,
            ..remembered.clone()
        };
        assert!(remembered.same_device(&anonymous));
        assert!(
            !UsbFingerprint {
                ids: [0x07fd, 0x000b],
                ..anonymous.clone()
            }
            .same_device(&anonymous)
        );
        assert!(remembered.valid());
        assert!(
            !UsbFingerprint {
                serial: Some(String::new()),
                ..remembered
            }
            .valid()
        );
    }

    #[test]
    fn no_test_reaches_a_real_adapter_port_or_printer() {
        assert!(crate::link::hardware_blocked());
        assert_eq!(
            adapter_status(),
            Adapter::Unavailable(HARDWARE_BLOCKED.into())
        );
        // Discovery finds nothing and listens to nothing.
        if simulation().is_some() {
            assert!(scan().unwrap().is_empty());
        } else {
            assert!(blocked(&scan().unwrap_err().detail));
        }
        assert!(usb_printers().unwrap().is_empty());
        assert!(usb_devices(None).unwrap().is_empty());
        assert!(
            usb_ports(None).unwrap().is_empty(),
            "the port watch lists nothing"
        );
        if simulation().is_none() {
            assert!(blocked(&scan_phomemo(true, false).unwrap_err().detail));
            assert!(scan_phomemo(true, true).unwrap().is_empty());
        }
        let rt = runtime().unwrap();
        let radio = rt.block_on(Radio::open());
        assert!(matches!(radio, Err(crate::link::Error::Link(why)) if blocked(&why)));
        // Every connection is refused before it opens.
        for id in [
            "hci0/dev_AA_BB_CC_DD_EE_FF",
            "/dev/ttyACM0",
            "usb:/dev/usb/lp0",
            "ble:phomemo:hci0/dev_AA_BB_CC_DD_EE_FF",
            "usb:phomemo:/dev/usb/lp0",
            "rfcomm:phomemo:hci0/AA:BB:CC:DD:EE:FF",
        ] {
            let refused = verify(id, 1, true).unwrap_err();
            match (simulation().is_some(), endpoint_vendor(id)) {
                (true, Vendor::Brother) => assert_eq!(refused.problem, Problem::Failed),
                (true, Vendor::Phomemo) => assert_eq!(refused.problem, Problem::Unsupported),
                _ => assert!(blocked(&refused.detail), "{id}: {}", refused.detail),
            }
        }
        let mask = crate::Project::demo().render(0).unwrap();
        let job = Job {
            print_mode: Default::default(),
            mask: &mask,
            model: printers::named("M3").unwrap(),
            media: Media::Gap,
            copies: 1,
            density: 3,
            experimental: false,
            offset: Default::default(),
        };
        for id in ["hci0/dev_AA_BB_CC_DD_EE_FF", "/dev/ttyACM0"] {
            let refused = print(id, &job).unwrap_err();
            assert!(blocked(&refused.detail) && !refused.uncertain, "{id}");
        }
    }
}
