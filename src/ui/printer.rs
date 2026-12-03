//! Printer setup shared by Settings and Press: the Bluetooth adapter, scan results, the chosen
//! printer and the result of the last read-only connection check.
//!
//! Peelwell doesn't hold a printer session. A check connects, runs the read-only
//! handshake and disconnects. Each print opens its own session, re-identifies the printer and
//! is never retried by itself. A Bluetooth printer's state after a check is therefore
//! "Connection verified" with a time.
//!
//! USB serial ports are different: Peelwell lists them every couple of seconds while a USB
//! printer is chosen or remembered, without opening them, so it knows when the cable is
//! plugged in or out. A verified port that is still plugged in is "Connected"; a remembered
//! printer whose port is gone is "Disconnected". When the remembered printer's port appears,
//! Peelwell runs the same read-only check by itself, retrying quietly for a few seconds while
//! the printer starts up. Only a printer whose descriptors match the remembered one and whose
//! check reports the remembered model and printhead is trusted this way; any other device
//! waits for Verify.
use super::{Printer, Studio, Tone};
use crate::settings::RememberedUsb;
use peelwell::device::{
    Adapter, Block, LinkError, Problem, Scenario, UsbFingerprint, UsbIdentity, Verified,
};
use peelwell::printers::Vendor;

/// How long, in seconds, Peelwell keeps quietly trying the remembered USB printer after its
/// port appears. A printer often misses the first connection while it finishes starting up.
pub const QUIET_WINDOW: f64 = 5.0;
/// The pause between quiet attempts, in seconds.
const QUIET_PAUSE: f64 = 1.0;
/// Quiet attempts made before an error shows, however long the first one took.
const QUIET_ATTEMPTS: u8 = 2;
/// How often, in seconds, the USB serial ports are listed while a USB printer is chosen or
/// remembered.
pub const PORT_POLL: f64 = 2.0;

/// A USB serial port as last listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenPort {
    pub id: String,
    pub name: String,
    /// The enumeration discovery saw; a print only goes to the one its check verified.
    pub usb: Option<UsbIdentity>,
    /// What identifies the device across a replug, when the system could read it.
    pub fingerprint: Option<UsbFingerprint>,
}

impl SeenPort {
    fn ids(&self) -> Option<[u16; 2]> {
        self.fingerprint
            .as_ref()
            .map(|f| f.ids)
            .or_else(|| self.usb.map(UsbIdentity::ids))
    }
}

impl From<peelwell::device::UsbPort> for SeenPort {
    fn from(port: peelwell::device::UsbPort) -> Self {
        Self {
            id: port.device.id,
            name: port.device.name,
            usb: port.device.usb_identity,
            fingerprint: port.fingerprint,
        }
    }
}

impl From<SeenPort> for Printer {
    fn from(port: SeenPort) -> Self {
        Self {
            id: port.id,
            name: port.name,
            model: None,
            rssi: None,
            usb_identity: port.usb,
        }
    }
}

/// The remembered printer's quiet connection after its port appeared.
#[derive(Debug, Clone, PartialEq)]
pub struct Quiet {
    pub id: String,
    /// When the port appeared, on the window clock.
    since: f64,
    attempts: u8,
    /// The last attempt's error, while another attempt may still follow.
    failed: Option<LinkError>,
    retry_at: Option<f64>,
}

/// Following the USB serial ports while a USB printer is chosen or remembered.
#[derive(Debug, Default)]
pub struct UsbWatch {
    pub ports: Vec<SeenPort>,
    /// The window clock at the latest poll.
    clock: f64,
    /// When the ports are listed next, on the window clock.
    due: Option<f64>,
    /// A listing is running on a worker.
    listing: bool,
    pub quiet: Option<Quiet>,
    /// The remembered printer's port as it was when Peelwell last connected to it or tried,
    /// so a failure isn't retried at every listing. Unplugging it clears this.
    handled: Option<SeenPort>,
    /// A plugged-in printer of the remembered kind that isn't the remembered one. It's chosen
    /// but waits for Verify.
    pub stranger: Option<String>,
}

/// The adapter, as last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterView {
    Unknown,
    Checking,
    Known(Adapter),
}

/// The chosen printer's connection, as far as Peelwell knows it this session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Not checked since Peelwell started or the printer was chosen.
    Unchecked,
    Checking,
    /// A read-only check (or a print) connected, identified a supported model and disconnected.
    Verified {
        at: u64,
        info: Option<Verified>,
        by_print: bool,
    },
    Failed {
        at: u64,
        error: LinkError,
        interrupted_proof: Option<(std::path::PathBuf, u64)>,
    },
}

/// What Settings and Press both say about the printer, and the one next step.
pub struct Summary {
    pub tone: Tone,
    pub title: String,
    pub detail: String,
    pub next: Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    None,
    CheckAdapter,
    Scan,
    Choose,
    Verify,
    /// A scan or connection check is running and can be stopped.
    Cancel,
}

/// How long a scan may run before Peelwell stops waiting for it, in seconds.
pub const SCAN_LIMIT: f64 = 30.0;
/// How long a connection check may run, all attempts together, before Peelwell stops waiting.
pub const CHECK_LIMIT: f64 = 90.0;

fn read_adapter() -> Adapter {
    std::panic::catch_unwind(peelwell::device::adapter_status)
        .unwrap_or_else(|_| Adapter::Unavailable(t!("workflow.print.worker_stopped").into()))
}

fn stopped() -> LinkError {
    LinkError {
        problem: Problem::Failed,
        detail: t!("workflow.print.worker_stopped").into(),
    }
}

use peelwell::library::now;

/// A Unix time as a UTC date and time, for reports read on other machines.
fn utc_stamp(secs: u64) -> String {
    i64::try_from(secs)
        .ok()
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map_or_else(
            || secs.to_string(),
            |t| t.format("%Y-%m-%d %H:%M UTC").to_string(),
        )
}

/// How long ago `at` (a Unix time) was: "just now", "5 min ago".
pub fn ago(at: u64) -> String {
    crate::i18n::ago(now().saturating_sub(at))
}

/// What to do about each problem, in the user's terms.
pub fn guidance(e: &LinkError) -> (&'static str, String) {
    let (title, advice) = match e.problem {
        Problem::NoService => (
            k!("workflow.printer.problem.no_service.title"),
            if cfg!(target_os = "linux") {
                k!("workflow.printer.problem.no_service.advice_linux")
            } else {
                k!("workflow.printer.problem.no_service.advice")
            },
        ),
        Problem::NoAdapter => (
            k!("workflow.printer.problem.no_adapter.title"),
            if cfg!(target_os = "linux") {
                k!("workflow.printer.problem.no_adapter.advice_linux")
            } else {
                k!("workflow.printer.problem.no_adapter.advice")
            },
        ),
        Problem::AdapterOff => (
            k!("workflow.printer.problem.adapter_off.title"),
            k!("workflow.printer.problem.adapter_off.advice"),
        ),
        Problem::AdapterBlocked => (
            k!("workflow.printer.problem.adapter_blocked.title"),
            k!("workflow.printer.problem.adapter_blocked.advice"),
        ),
        Problem::Busy => (
            k!("workflow.printer.problem.busy.title"),
            k!("workflow.printer.problem.busy.advice"),
        ),
        Problem::NotFound => (
            k!("workflow.printer.problem.not_found.title"),
            k!("workflow.printer.problem.not_found.advice"),
        ),
        Problem::Timeout => (
            k!("workflow.printer.problem.timeout.title"),
            k!("workflow.printer.problem.timeout.advice"),
        ),
        Problem::NotNiimbot => (
            k!("workflow.printer.problem.not_niimbot.title"),
            k!("workflow.printer.problem.not_niimbot.advice"),
        ),
        Problem::Unsupported => (
            k!("workflow.printer.problem.unsupported.title"),
            k!("workflow.printer.problem.unsupported.advice"),
        ),
        Problem::Interrupted => (
            k!("workflow.printer.problem.interrupted.title"),
            k!("workflow.printer.problem.interrupted.advice"),
        ),
        Problem::Failed => (
            k!("workflow.printer.problem.failed.title"),
            k!("workflow.printer.problem.failed.advice"),
        ),
    };
    // The library's detail is English, so whether the advice already says it is decided on
    // the English advice (the catalogue's first language).
    let english = crate::i18n::english(advice);
    let advice = crate::i18n::tr(advice);
    // For these the advice says everything; the library's detail would only repeat it in
    // English.
    let advice_says_it = matches!(
        e.problem,
        Problem::NotFound
            | Problem::Timeout
            | Problem::Busy
            | Problem::AdapterOff
            | Problem::AdapterBlocked
            | Problem::NoAdapter
    );
    let detail = if advice_says_it
        || e.detail.is_empty()
        || english.contains(e.detail.trim_end_matches('.'))
    {
        advice.to_string()
    } else {
        t!(
            "workflow.printer.problem.detail_and_advice",
            detail = connection_detail(&e.detail).trim_end_matches('.'),
            advice = advice
        )
    };
    (crate::i18n::tr(title), detail)
}

fn adapter_problem(a: &Adapter) -> Option<LinkError> {
    let (problem, detail) = match a {
        Adapter::Ready { .. } => return None,
        Adapter::Off {
            blocked: Some(Block::Hardware),
        } => (
            Problem::AdapterBlocked,
            t!("workflow.printer.adapter_hardware_switch"),
        ),
        Adapter::Off {
            blocked: Some(Block::Software),
        } => (
            Problem::AdapterBlocked,
            t!("workflow.printer.adapter_software_switch"),
        ),
        Adapter::Off { blocked: None } => (Problem::AdapterOff, ""),
        Adapter::Missing => (Problem::NoAdapter, ""),
        Adapter::Unavailable(_) => (Problem::NoService, ""),
    };
    Some(LinkError {
        problem,
        detail: detail.into(),
    })
}

/// The connection library keeps warnings in English for diagnostics. A failure may carry
/// both its own reason and one or more warnings from closing the connection.
pub(super) fn connection_detail(detail: &str) -> String {
    let mut translated = detail.to_owned();
    for key in [
        k!("press.live.stopped_reason"),
        k!("workflow.printer.warning.close_timeout"),
        k!("workflow.printer.warning.disconnect"),
        k!("workflow.printer.warning.paired"),
        k!("workflow.printer.warning.unpaired"),
        k!("workflow.printer.warning.pairing_unknown"),
    ] {
        let source = crate::i18n::english(key);
        if translated.contains(source) {
            translated = translated.replace(source, crate::i18n::tr(key));
        }
    }
    translated
}

pub fn verified_note(info: &Option<Verified>) -> String {
    let Some(v) = info else {
        return t!("workflow.printer.note.identified_by_print").into();
    };
    let mut parts = vec![peelwell::printers::display_name(&v.model)];
    if let Some(f) = &v.firmware {
        let version = f.strip_suffix(" (simulated)").map_or_else(
            || f.clone(),
            |version| t!("workflow.printer.simulated.detail", value = version),
        );
        parts.push(t!("workflow.printer.note.firmware", version = version));
    }
    if let Some(b) = v.battery {
        parts.push(t!("workflow.printer.note.battery", percent = b));
    }
    if let Some((used, total)) = v.roll {
        parts.push(t!(
            "workflow.printer.note.roll",
            used = crate::i18n::count(used),
            total = crate::i18n::count(total)
        ));
    }
    parts.push(t!("workflow.printer.note.head", dots = v.head_dots));
    if v.attempts > 1 {
        parts.push(tn!("workflow.printer.note.attempts", v.attempts));
    }
    if let Some(warning) = &v.connection_warning {
        parts.push(connection_detail(warning));
    }
    parts.join(" · ")
}

/// Whether this process may reach real printers and adapters: never from the app's own unit
/// tests. The library refuses as well while a simulated printer is running.
pub(super) fn real_hardware() -> bool {
    !cfg!(test)
}

/// Simulated printers for headless scripted verification only. The mode names a scenario.
pub(super) fn simulation() -> Option<Result<Scenario, String>> {
    rune::tooling::headless_run()?;
    Scenario::configured()
}

/// A pairing change the simulated printer can report, for the `pairing-changed` scenario.
pub(super) const SIMULATED_PAIRING_WARNING: &str = "Bluetooth pairing warning: the printer became paired during the connection. Check the system's Bluetooth settings before continuing.";

/// The simulated NIIMBOT printers: the M3, or another model named in its ID.
pub(super) fn simulated_niimbot(id: &str) -> bool {
    id == super::SIMULATED_PRINTER || id == SIMULATED_USB || id.starts_with("simulated-niimbot:")
}

/// What a simulated NIIMBOT printer of `model` reports when it's checked: its own model ID
/// and printhead, and high speed where the model could list it.
pub(super) fn sim_verified(model: &peelwell::printers::Model, attempts: u8) -> Verified {
    Verified {
        model: model.name.into(),
        model_id: model.ids.first().copied().unwrap_or(0),
        protocol: 4,
        high_speed: model.offers_speed(),
        usb_identity: None,
        sample_routine: None,
        connection_warning: None,
        firmware: Some("1.21 (simulated)".into()),
        hardware: Some("1.0".into()),
        battery: Some(82),
        head_dots: model.head_dots,
        roll: Some((14, 200)),
        stock_code: Some("50x30".into()),
        roll_tag: Some([1; 8]),
        roll_type: Some(1),
        roll_printed: 0,
        starting_roll: None,
        attempts,
    }
}

/// Sets a simulated NIIMBOT printer's roll tag for `scenario`: the code of the catalogue roll
/// that matches `label`, the nearest other catalogue size for `wrong-roll`, no tag at all for
/// `untagged`, and a code that names no size when the catalogue has none that matches.
pub(super) fn dress_simulated_roll(
    info: &mut Verified,
    model: &peelwell::printers::Model,
    label: peelwell::labels::Preset,
    scenario: Scenario,
) {
    use peelwell::labels::{RollMatch, catalogue, roll_match};
    let code = |r: &peelwell::labels::RollStock| {
        if r.tail_mm > 0.0 {
            format!("{}x{}+{}", r.size.across_mm, r.size.along_mm, r.tail_mm)
        } else {
            format!("{}x{}", r.size.across_mm, r.size.along_mm)
        }
    };
    let matching = || {
        catalogue(model)
            .map(code)
            .find(|c| matches!(roll_match(model, Some(c), label), RollMatch::Matches(_)))
    };
    match scenario {
        Scenario::Untagged | Scenario::CountedUntagged => {
            info.roll = None;
            info.roll_tag = None;
            info.roll_type = None;
            info.stock_code = None;
        }
        // The nearest catalogue size that isn't the label's, as a mix-up would be.
        Scenario::WrongRoll => {
            info.stock_code = catalogue(model)
                .filter(|r| {
                    r.tail_mm == 0.0
                        && matches!(
                            roll_match(model, Some(&code(r)), label),
                            RollMatch::Differs { .. }
                        )
                })
                .min_by(|a, b| {
                    let off = |r: &peelwell::labels::RollStock| {
                        (r.size.across_mm - label.across_mm).abs()
                            + (r.size.along_mm - label.along_mm).abs()
                    };
                    off(a).total_cmp(&off(b))
                })
                .map(code);
        }
        _ => info.stock_code = Some(matching().unwrap_or_else(|| "SIM-ROLL".into())),
    }
}

pub const SIMULATED_USB: &str = "simulated-usb";

/// The simulated USB serial printer's lasting identity: an M3 with a serial number, or another
/// M3 for the `usb-replaced` scenario.
pub(super) fn simulated_fingerprint(replaced: bool) -> UsbFingerprint {
    UsbFingerprint {
        ids: [0x3513, 0x0002],
        serial: Some(
            if replaced {
                "SIM-M3-0002"
            } else {
                "SIM-M3-0001"
            }
            .into(),
        ),
        port: Some("1-2".into()),
    }
}

/// The USB serial ports the simulated printer offers: none for `usb-unplugged`.
fn simulated_ports(mode: &Result<Scenario, String>) -> Vec<SeenPort> {
    match mode {
        Ok(Scenario::UsbUnplugged) | Err(_) => Vec::new(),
        Ok(mode) => vec![SeenPort {
            id: SIMULATED_USB.into(),
            name: t!("workflow.printer.simulated.serial").into(),
            usb: None,
            fingerprint: Some(simulated_fingerprint(*mode == Scenario::UsbReplaced)),
        }],
    }
}

pub fn usb_id(id: &str) -> bool {
    id == SIMULATED_USB || peelwell::device::is_usb_port(id)
}

pub(super) use peelwell::device::physical_usb_id;

impl Studio {
    pub fn set_usb_selected(&mut self, usb: bool) {
        if self.usb_selected == usb
            || self.job.is_some()
            || self.scanning
            || self.link == Link::Checking
        {
            return;
        }
        self.usb_selected = usb;
        self.forget_printer();
        self.printers.clear();
        self.scan_error = None;
        self.scanned_at = None;
        self.sync_virtual();
        if usb {
            self.scan();
        } else {
            self.check_adapter();
        }
        self.notice = None;
    }

    pub fn selected_name(&self) -> Option<String> {
        let id = self.printer.as_ref()?;
        self.printers
            .iter()
            .find(|p| &p.id == id)
            .map(|p| p.name.clone())
            .or_else(|| {
                (self.prefs.settings.last_printer.as_ref() == Some(id))
                    .then(|| self.prefs.settings.last_printer_name.clone())
                    .flatten()
            })
            .or_else(|| Some(id.clone()))
    }

    fn discovery_model(&self) -> &str {
        if matches!(self.prompt, Some(super::Prompt::Welcome(_))) {
            return &self.prefs.settings.printer_model;
        }
        if self.tab == super::Tab::Press
            && let Some(ix) = self.selected_approval.and_then(|id| self.approval_ix(id))
        {
            return self.project.approvals[ix].printer_name();
        }
        self.project.master.printer_name()
    }

    /// The maker of the printer the open proof or design is for, which decides discovery.
    pub fn discovery_vendor(&self) -> Vendor {
        peelwell::printers::named(self.discovery_model()).map_or(Vendor::Niimbot, |m| m.vendor)
    }

    /// The Phomemo model the open proof or design is for has a printer-class USB port.
    pub fn phomemo_usb_available(&self) -> bool {
        self.discovery_vendor() == Vendor::Phomemo
            && peelwell::printers::named(self.discovery_model())
                .is_some_and(|m| m.supports_printer_usb())
    }

    /// Discovery lists Linux printer-class USB ports: always for Brother, and for Phomemo
    /// when USB is chosen.
    pub fn usb_target(&self) -> bool {
        match self.discovery_vendor() {
            Vendor::Niimbot => false,
            Vendor::Brother => true,
            Vendor::Phomemo => self.usb_selected && self.phomemo_usb_available(),
        }
    }

    /// Discovery lists USB serial ports, for a NIIMBOT printer connected by cable.
    pub fn serial_selected(&self) -> bool {
        self.usb_selected && self.discovery_vendor() == Vendor::Niimbot
    }

    /// The simulated NIIMBOT printer: the design's own NIIMBOT model, so a simulated check
    /// reports that model's printhead, or the M3 for other designs and the wrong-model
    /// scenario.
    fn simulated_target(&self, scenario: Scenario) -> peelwell::printers::Model {
        if !matches!(
            scenario,
            Scenario::WrongModel | Scenario::M3 | Scenario::M3Disconnect { .. }
        ) && let Some(model) = peelwell::printers::named(self.discovery_model())
            && model.vendor == Vendor::Niimbot
        {
            return model;
        }
        peelwell::printers::default_model()
    }

    /// The label size a simulated roll is dressed for: the selected proof's, when it's for
    /// `model`, else the design's.
    pub(super) fn simulated_label(
        &self,
        model: &peelwell::printers::Model,
    ) -> peelwell::labels::Preset {
        let proof = self
            .selected_approval
            .and_then(|id| self.approval_ix(id))
            .map(|i| &self.project.approvals[i])
            .filter(|a| a.printer_name() == model.name);
        match proof {
            Some(a) => peelwell::labels::mask_size(model, &a.mask),
            None => {
                let (across_mm, along_mm) = peelwell::labels::roll_size(
                    model,
                    self.project.master.width_mm,
                    self.project.master.height_mm,
                );
                peelwell::labels::Preset {
                    across_mm,
                    along_mm,
                }
            }
        }
    }

    /// Reads the adapter state in the background. Nothing on the system changes.
    pub fn check_adapter(&mut self) {
        if self.usb_target() || self.serial_selected() || self.adapter == AdapterView::Checking {
            return;
        }
        if let Some(mode) = simulation() {
            let a = match mode {
                Err(message) => Adapter::Unavailable(message),
                Ok(Scenario::AdapterOff) => Adapter::Off {
                    blocked: Some(Block::Software),
                },
                _ => Adapter::Ready {
                    name: t!("workflow.printer.simulated.detail", value = "hci0"),
                },
            };
            self.adapter = AdapterView::Known(a);
            return;
        }
        let Some(handle) = self.handle.clone().filter(|_| real_hardware()) else {
            return;
        };
        self.adapter = AdapterView::Checking;
        let spawned = std::thread::Builder::new()
            .name("peelwell-adapter".into())
            .spawn(move || {
                let a = read_adapter();
                handle.update(move |s: &mut Studio, _| s.adapter = AdapterView::Known(a));
            });
        if spawned.is_err() {
            self.adapter = AdapterView::Unknown;
        }
    }

    /// Listens for nearby NIIMBOT printers. The chosen printer stays chosen.
    pub fn scan(&mut self) {
        if self.scanning || self.link == Link::Checking || self.job.is_some() {
            return;
        }
        let serial = self.serial_selected();
        if serial && self.printer.as_deref().is_some_and(usb_id) {
            self.link = Link::Unchecked;
        }
        self.scanning = true;
        self.scan_error = None;
        self.radio_token += 1;
        if let Some(mode) = simulation() {
            let mode = match mode {
                Ok(mode) => mode,
                Err(detail) => {
                    return self.finish_scan(Err(LinkError {
                        problem: Problem::Failed,
                        detail,
                    }));
                }
            };
            let result = match mode {
                Scenario::ScanHang => return,
                _ if serial => Ok(simulated_ports(&Ok(mode))
                    .into_iter()
                    .map(Printer::from)
                    .collect()),
                _ if self.discovery_vendor() == Vendor::Phomemo => {
                    peelwell::device::scan_phomemo(self.experimental(), self.usb_target())
                        .map(|devices| devices.into_iter().map(Printer::from).collect())
                }
                _ if self.usb_target() => {
                    let model = peelwell::printers::named(self.discovery_model())
                        .expect("known Brother printer")
                        .name;
                    Ok(vec![Printer {
                        id: format!("{}{model}", peelwell::device::SIMULATED_BROTHER_PREFIX),
                        name: t!("workflow.printer.simulated.detail", value = model),
                        model: Some(model),
                        rssi: None,
                        usb_identity: None,
                    }])
                }
                Scenario::AdapterOff => Err(LinkError {
                    problem: Problem::AdapterBlocked,
                    detail: t!("workflow.printer.adapter_software_switch").into(),
                }),
                Scenario::None => Ok(Vec::new()),
                _ => Ok(vec![
                    {
                        let target = self.simulated_target(mode);
                        Printer {
                            id: if target.name == peelwell::printers::DEFAULT_MODEL {
                                super::SIMULATED_PRINTER.into()
                            } else {
                                format!("simulated-niimbot:{}", target.name)
                            },
                            name: t!("workflow.printer.simulated.name", printer = target.name),
                            model: Some(target.name),
                            rssi: Some(-58),
                            usb_identity: None,
                        }
                    },
                    Printer {
                        id: "simulated-b21".into(),
                        name: t!("workflow.printer.simulated.name", printer = "B21"),
                        model: Some("B21"),
                        rssi: Some(-71),
                        usb_identity: None,
                    },
                ]),
            };
            return self.finish_scan(result);
        }
        let Some(handle) = self.handle.clone().filter(|_| real_hardware()) else {
            self.scanning = false;
            return self.say(Tone::Bad, t!("workflow.printer.discovery_unavailable"));
        };
        let usb = self.usb_target();
        let vendor = self.discovery_vendor();
        let experimental = self.experimental();
        let usb_ids = self.prefs.settings.verified_usb_ids;
        let token = self.radio_token;
        let spawned = std::thread::Builder::new()
            .name("peelwell-scan".into())
            .spawn(move || {
                let result = super::print::worker(
                    || {
                        peelwell::device::discover(vendor, usb || serial, experimental, usb_ids)
                            .map_err(|mut error| {
                                if serial {
                                    error.detail = t!(
                                        "workflow.printer.usb_list_failed",
                                        error = error.detail
                                    );
                                }
                                error
                            })
                    },
                    stopped,
                )
                .map(|devices| devices.into_iter().map(Printer::from).collect::<Vec<_>>());
                let adapter = (!usb && !serial).then(read_adapter);
                handle.update(move |s: &mut Studio, _| {
                    if s.radio_token == token {
                        if let Some(adapter) = adapter {
                            s.adapter = AdapterView::Known(adapter);
                        }
                        s.finish_scan(result)
                    }
                });
            });
        if let Err(e) = spawned {
            self.finish_scan(Err(LinkError {
                problem: Problem::Failed,
                detail: t!("workflow.printer.discovery_failed", error = e),
            }));
        }
    }

    pub(super) fn finish_scan(&mut self, result: Result<Vec<Printer>, LinkError>) {
        self.scanning = false;
        self.radio_since = None;
        match result {
            Ok(printers) => {
                self.scan_error = None;
                // Linux can reuse a port number for an unrelated device between scans.
                if let Some(id) = self.printer.as_deref().filter(|id| physical_usb_id(id)) {
                    let replacement = printers.iter().find(|p| p.id == id);
                    if replacement.is_none() {
                        self.printer = None;
                        self.link = Link::Unchecked;
                    } else if self.selected_printer().and_then(|p| p.usb_identity)
                        != replacement.and_then(|p| p.usb_identity)
                    {
                        self.link = Link::Unchecked;
                    }
                }
                self.printers = printers;
                if self.printer.is_none() {
                    // A single usable printer in range is the obvious choice; several need the user.
                    let experimental = self.experimental();
                    let mut usable = self.printers.iter().filter(|p| p.supported(experimental));
                    let settings = &self.prefs.settings;
                    let remembered_usb = settings
                        .last_printer
                        .as_deref()
                        .filter(|id| settings.remember_printer && physical_usb_id(id))
                        .and_then(|id| self.printers.iter().find(|p| p.id == id));
                    let single = usable.next().filter(|_| usable.next().is_none());
                    if let Some(printer) = remembered_usb.or(single) {
                        let (id, name) = (printer.id.clone(), printer.name.clone());
                        self.choose_printer(&id, &name);
                    }
                }
                if self.printers.is_empty() {
                    self.scan_error = Some(LinkError {
                        problem: Problem::NotFound,
                        detail: if self.usb_target() {
                            t!("workflow.printer.none_found.usb")
                        } else if self.serial_selected() {
                            t!("workflow.printer.none_found.serial")
                        } else if self.discovery_vendor() == Vendor::Phomemo {
                            t!("workflow.printer.none_found.phomemo")
                        } else {
                            t!("workflow.printer.none_found.niimbot")
                        }
                        .into(),
                    });
                }
            }
            Err(e) => self.scan_error = Some(e),
        }
        self.sync_virtual();
        self.scanned_at = Some(now());
        self.continue_sample();
    }

    pub fn choose_printer(&mut self, id: &str, name: &str) {
        if self.job.is_some() || self.link == Link::Checking {
            return self.say(Tone::Warn, t!("workflow.printer.wait_for_print_or_check"));
        }
        if self.printer.as_deref() != Some(id) {
            self.link = Link::Unchecked;
        }
        self.printer = Some(id.to_string());
        if self.prefs.settings.remember_printer {
            let (id, name) = (id.to_string(), name.to_string());
            self.change_settings(|s| {
                if s.last_printer.as_deref() != Some(id.as_str()) {
                    s.last_verified = None;
                }
                s.last_printer = Some(id);
                s.last_printer_name = Some(name);
            });
        }
        self.continue_sample();
    }

    /// Forgets the chosen printer here and in preferences. Nothing changes in BlueZ.
    pub fn forget_printer(&mut self) {
        if self.job.is_some() || self.link == Link::Checking {
            return self.say(Tone::Warn, t!("workflow.printer.wait_for_print_or_check"));
        }
        self.printer = None;
        self.link = Link::Unchecked;
        self.usb_watch.quiet = None;
        self.usb_watch.handled = None;
        self.usb_watch.stranger = None;
        if let Err(reason) = self.prefs.change(|s| {
            s.last_usb_printer = None;
            s.last_printer = None;
            s.last_printer_name = None;
            s.last_verified = None;
        }) {
            return self.say(Tone::Warn, reason);
        }
        self.say(Tone::Info, t!("workflow.printer.forgotten"));
    }

    /// Connects to the chosen printer, reads its identity and disconnects. Nothing is
    /// printed. At most two attempts, and only when the printer wasn't found or timed out.
    pub fn verify_printer(&mut self) {
        let Some(id) = self.printer.clone() else {
            return self.say(Tone::Warn, t!("workflow.printer.choose_first"));
        };
        if id == super::VIRTUAL_PRINTER {
            return self.say(Tone::Info, t!("workflow.printer.virtual_needs_no_check"));
        }
        if self.job.is_some() || self.scanning || self.link == Link::Checking {
            return self.say(
                Tone::Warn,
                t!("workflow.printer.wait_for_scan_check_or_print"),
            );
        }
        if let Some(mode) = simulation() {
            match self.simulated_check(&id, mode) {
                Some(result) => self.finish_verify(&id, result),
                None => {
                    self.link = Link::Checking;
                    self.radio_token += 1;
                }
            }
            return;
        }
        let Some(handle) = self.handle.clone().filter(|_| real_hardware()) else {
            return;
        };
        self.link = Link::Checking;
        self.radio_token += 1;
        let token = self.radio_token;
        let usb_identity = self.selected_printer().and_then(|p| p.usb_identity);
        let experimental = self.experimental();
        let spawned = std::thread::Builder::new()
            .name("peelwell-verify".into())
            .spawn(move || {
                let usb = peelwell::device::printer_port(&id);
                let result = super::print::worker(
                    || {
                        peelwell::device::verify_selected(
                            peelwell::device::PrintDestination::new(&id, usb_identity),
                            2,
                            experimental,
                        )
                    },
                    stopped,
                );
                let adapter = (!usb && !usb_id(&id)).then(read_adapter);
                handle.update(move |s: &mut Studio, _| {
                    if s.radio_token == token {
                        if let Some(adapter) = adapter {
                            s.adapter = AdapterView::Known(adapter);
                        }
                        s.finish_verify(&id, result)
                    }
                });
            });
        if let Err(e) = spawned {
            self.link = Link::Failed {
                at: now(),
                interrupted_proof: None,
                error: LinkError {
                    problem: Problem::Failed,
                    detail: t!("workflow.printer.check_start_failed", error = e),
                },
            };
        }
    }

    /// What the simulated printer answers a read-only check of `id` with, or `None` while it
    /// never answers (the `hang` scenario).
    fn simulated_check(
        &self,
        id: &str,
        mode: Result<Scenario, String>,
    ) -> Option<Result<Verified, LinkError>> {
        let mode = match mode {
            Ok(mode) => mode,
            Err(detail) => {
                return Some(Err(LinkError {
                    problem: Problem::Failed,
                    detail,
                }));
            }
        };
        // The simulated printer the scan found, or the design's own model.
        let target = self
            .selected_printer()
            .and_then(Printer::model)
            .filter(|m| m.vendor == Vendor::Niimbot)
            .unwrap_or_else(|| self.simulated_target(mode));
        let result = match mode {
            Scenario::M3 | Scenario::M3Disconnect { .. }
                if simulated_niimbot(id)
                    && let Some(endpoint) = mode.link() =>
            {
                peelwell::device::verify(endpoint, 1, self.experimental())
            }
            _ if peelwell::device::simulated_driver(id) => {
                peelwell::device::verify(id, 1, self.experimental())
            }
            Scenario::Asleep => Err(LinkError {
                problem: Problem::NotFound,
                detail: "Peelwell couldn't hear the printer (2 attempts).".into(),
            }),
            Scenario::ShortRoll | Scenario::CountedUntagged => {
                let mut info = sim_verified(&target, 1);
                info.roll = Some((2, 5));
                if self.labels_left() == Some(0) {
                    info.roll = Some((0, 5));
                    info.roll_tag = Some([2; 8]);
                }
                Ok(info)
            }
            // Once the first roll has run out on the selected proof, the owner has changed it.
            Scenario::RunsOut if simulated_niimbot(id) => {
                let mut info = sim_verified(&target, 1);
                let spent = self.selected_proof().is_some_and(|a| {
                    a.segments.iter().any(|s| {
                        s.ran_out
                            && s.roll
                                .is_some_and(|r| r.tag == peelwell::device::RUNS_OUT_ROLL)
                    })
                });
                if spent {
                    info.roll = Some((0, 200));
                    info.roll_tag = Some(peelwell::device::NEW_ROLL);
                }
                Ok(info)
            }
            Scenario::Flaky => Ok(sim_verified(&target, 2)),
            Scenario::NoSpeed => Ok(Verified {
                high_speed: false,
                ..sim_verified(&target, 1)
            }),
            Scenario::PairingChanged => Ok(Verified {
                connection_warning: Some(SIMULATED_PAIRING_WARNING.into()),
                ..sim_verified(&target, 1)
            }),
            Scenario::OldFirmware => Ok(Verified {
                firmware: Some("1.29 (simulated)".into()),
                ..sim_verified(&target, 1)
            }),
            Scenario::Unsupported => Err(LinkError {
                problem: Problem::Unsupported,
                detail: t!(
                    "workflow.printer.unsupported_device",
                    printer = "NIIMBOT B21"
                ),
            }),
            Scenario::Hang => return None,
            _ if !simulated_niimbot(id) => Err(LinkError {
                problem: Problem::Unsupported,
                detail: t!(
                    "workflow.printer.unsupported_device",
                    printer = "NIIMBOT B21"
                ),
            }),
            _ => Ok(sim_verified(&target, 1)),
        };
        let label = self.simulated_label(&target);
        let result = result.map(|mut info| {
            if simulated_niimbot(id)
                && info.model == target.name
                && !matches!(mode, Scenario::M3 | Scenario::M3Disconnect { .. })
            {
                dress_simulated_roll(&mut info, &target, label, mode);
            }
            info
        });
        Some(result)
    }

    fn finish_verify(&mut self, id: &str, result: Result<Verified, LinkError>) {
        self.radio_since = None;
        if self.printer.as_deref() != Some(id) {
            // The user chose another printer meanwhile; this result is about the old one.
            if self.link == Link::Checking {
                self.link = Link::Unchecked;
            }
            return;
        }
        match result {
            Ok(info) => self.record_verified(id, info, true),
            Err(error) => {
                self.link = Link::Failed {
                    at: now(),
                    error,
                    interrupted_proof: None,
                };
            }
        }
    }

    /// A check of `id` passed: Peelwell shows it verified and remembers it, for a USB printer
    /// with what identifies it across a replug. `announce` says so in a notice; a quiet check
    /// only speaks up about a connection warning.
    fn record_verified(&mut self, id: &str, info: Verified, announce: bool) {
        let note = verified_note(&Some(info.clone()));
        if let Some(p) = self.printers.iter_mut().find(|p| p.id == id) {
            p.model = peelwell::printers::named(&info.model).map(|m| m.name);
        } else {
            self.printers.push(Printer {
                id: id.to_string(),
                name: self.selected_name().unwrap_or_else(|| id.to_string()),
                model: peelwell::printers::named(&info.model).map(|m| m.name),
                rssi: None,
                usb_identity: info.usb_identity,
            });
        }
        if announce {
            self.notice = None;
        }
        let remembered = usb_id(id)
            .then(|| self.fingerprint_of(id, info.usb_identity))
            .flatten()
            .map(|usb| RememberedUsb {
                usb,
                model: info.model.clone(),
                head_dots: info.head_dots,
            });
        if self.prefs.settings.remember_printer {
            let name = self.selected_name();
            self.change_settings(|s| {
                #[cfg(target_os = "linux")]
                if peelwell::device::is_usb_port(id) {
                    s.verified_usb_ids = info.usb_identity.map(|usb| usb.ids());
                }
                if let Some(remembered) = remembered {
                    // The port may have a new name since it was chosen; the check names it.
                    s.last_usb_printer = Some(remembered);
                    s.last_printer = Some(id.to_owned());
                    s.last_printer_name = name;
                }
                s.last_verified = Some(note);
                s.last_verified_at = Some(now());
            });
        }
        if self.usb_watch.stranger.as_deref() == Some(id) {
            self.usb_watch.stranger = None;
        }
        self.usb_watch.handled = self
            .usb_watch
            .ports
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .or(self.usb_watch.handled.take());
        let warning = info.connection_warning.clone();
        self.link = Link::Verified {
            at: now(),
            info: Some(info),
            by_print: false,
        };
        match warning {
            Some(warning) => self.say(Tone::Warn, connection_detail(&warning)),
            None if announce => {
                self.say_unless_warning(Tone::Good, t!("workflow.printer.verified_notice"))
            }
            None => {}
        }
    }

    /// What identifies the device on USB port `id` across a replug, while it's still the
    /// enumeration `usb`: from the latest listing, else read now.
    fn fingerprint_of(&self, id: &str, usb: Option<UsbIdentity>) -> Option<UsbFingerprint> {
        if let Some(seen) = self
            .usb_watch
            .ports
            .iter()
            .find(|p| p.id == id && p.usb == usb)
            .and_then(|p| p.fingerprint.clone())
        {
            return Some(seen);
        }
        if id == SIMULATED_USB {
            return match simulation() {
                Some(Ok(mode)) => Some(simulated_fingerprint(mode == Scenario::UsbReplaced)),
                _ => None,
            };
        }
        peelwell::device::usb_fingerprint(id, usb)
    }

    /// Stops waiting for the running scan or connection check. A check ends unchecked: nothing
    /// was learned, nothing was printed, and its late answer is dropped.
    pub fn cancel_radio_wait(&mut self) {
        self.end_radio_wait(false);
    }

    /// `timed_out`: Peelwell gave up after the limit, which a check reports as a timeout.
    fn end_radio_wait(&mut self, timed_out: bool) {
        if !self.scanning && self.link != Link::Checking {
            return;
        }
        self.radio_token += 1;
        self.radio_since = None;
        self.radio_elapsed = 0;
        self.sample_waiting = None;
        // A quiet reconnection stopped or timed out isn't tried again until the port reappears.
        self.usb_watch.quiet = None;
        if self.scanning {
            self.scanning = false;
            self.scanned_at = Some(now());
            if timed_out {
                self.scan_error = Some(LinkError {
                    problem: Problem::Timeout,
                    detail: String::new(),
                });
            }
            self.say(
                Tone::Info,
                if timed_out {
                    t!("workflow.printer.scan_gave_up")
                } else {
                    t!("workflow.printer.scan_cancelled")
                },
            );
            return;
        }
        if timed_out {
            self.link = Link::Failed {
                at: now(),
                interrupted_proof: None,
                error: LinkError {
                    problem: Problem::Timeout,
                    detail: String::new(),
                },
            };
            self.say(
                Tone::Warn,
                t!("workflow.printer.check_gave_up", seconds = CHECK_LIMIT),
            );
        } else {
            self.link = Link::Unchecked;
            self.say(Tone::Info, t!("workflow.printer.check_cancelled"));
        }
    }

    /// Follows the USB ports and the running scan or check. Returns whether anything shown
    /// changed.
    pub fn poll_printer(&mut self, clock: f64, tx: &mut rune::Tx) -> bool {
        let (usb, wake) = self.step_usb(clock);
        if let Some(at) = wake {
            tx.wake_at(at);
        }
        let radio = self.poll_radio_wait(clock, tx);
        usb || radio
    }

    /// Counts the running scan or check's seconds once a second, and gives up on it at its
    /// limit. Returns whether anything shown changed.
    fn poll_radio_wait(&mut self, clock: f64, tx: &mut rune::Tx) -> bool {
        if !self.scanning && self.link != Link::Checking {
            let shown = self.radio_since.take().is_some() || self.radio_elapsed != 0;
            self.radio_elapsed = 0;
            return shown;
        }
        let since = *self.radio_since.get_or_insert(clock);
        let limit = if self.scanning {
            SCAN_LIMIT
        } else {
            CHECK_LIMIT
        };
        let elapsed = (clock - since).max(0.0);
        if elapsed >= limit {
            self.end_radio_wait(true);
            return true;
        }
        tx.wake_at(since + elapsed.floor() + 1.0);
        let seconds = elapsed as u32;
        let changed = seconds != self.radio_elapsed;
        self.radio_elapsed = seconds;
        changed
    }

    /// The USB printer Peelwell remembers by what identifies it across a replug, when it
    /// remembers printers.
    pub fn remembered_usb(&self) -> Option<&RememberedUsb> {
        let s = &self.prefs.settings;
        s.last_usb_printer.as_ref().filter(|_| s.remember_printer)
    }

    /// A USB port remembered by an earlier Peelwell by its path alone. It's chosen again when
    /// it's plugged in, and verified by hand once so Peelwell learns what identifies it.
    fn remembered_port(&self) -> Option<&str> {
        let s = &self.prefs.settings;
        s.last_printer
            .as_deref()
            .filter(|id| s.remember_printer && s.last_usb_printer.is_none() && usb_id(id))
    }

    /// The remembered USB printer's name while it isn't plugged in. A port remembered only by
    /// its path isn't named: that name was never checked against the printer.
    pub fn disconnected_usb(&self) -> Option<String> {
        if self.printer.is_some() || !self.serial_selected() || self.remembered_usb().is_none() {
            return None;
        }
        self.prefs.settings.last_printer_name.clone().or_else(|| {
            self.remembered_usb()
                .map(|r| peelwell::printers::display_name(&r.model))
        })
    }

    /// The chosen USB printer is plugged in, with the enumeration its last check verified.
    pub fn usb_connected(&self) -> bool {
        let Some(id) = self.printer.as_deref().filter(|id| usb_id(id)) else {
            return false;
        };
        let Link::Verified {
            info: Some(info), ..
        } = &self.link
        else {
            return false;
        };
        self.usb_watch
            .ports
            .iter()
            .any(|p| p.id == id && p.usb == info.usb_identity)
    }

    /// Whether the USB ports need following: a USB serial printer is chosen or remembered, and
    /// nothing else is using the printer or the list.
    fn watching_usb(&self) -> bool {
        self.serial_selected()
            && self.job.is_none()
            && !self.scanning
            && (self.link != Link::Checking || self.usb_watch.quiet.is_some())
            && (self.remembered_usb().is_some()
                || self.remembered_port().is_some()
                || self.printer.as_deref().is_some_and(usb_id))
    }

    /// One step of the USB watch at `clock`: list the ports when due, retry or give up on a
    /// quiet connection. Returns whether anything shown changed, and when to step next.
    pub(super) fn step_usb(&mut self, clock: f64) -> (bool, Option<f64>) {
        self.usb_watch.clock = clock;
        let mut changed = false;
        let mut wake = None;
        if self.watching_usb() {
            let due = *self.usb_watch.due.get_or_insert(clock);
            if clock >= due && !self.usb_watch.listing {
                self.usb_watch.due = Some(clock + PORT_POLL);
                changed |= self.list_usb_ports();
            }
            wake = self.usb_watch.due;
        } else {
            self.usb_watch.due = None;
        }
        if let Some(quiet) = self.usb_watch.quiet.as_mut()
            && let Some(error) = quiet.failed.clone()
        {
            let retry = *quiet.retry_at.get_or_insert(clock + QUIET_PAUSE);
            if retry > quiet.since + QUIET_WINDOW && quiet.attempts >= QUIET_ATTEMPTS {
                // The printer had its chance to start up: now the error is worth reporting.
                self.usb_watch.quiet = None;
                self.radio_since = None;
                self.link = Link::Failed {
                    at: now(),
                    error,
                    interrupted_proof: None,
                };
                changed = true;
            } else if clock >= retry {
                self.quiet_attempt();
                changed = true;
            }
        }
        // An attempt that just failed (the simulated printer answers at once) waits its pause.
        if let Some(quiet) = self.usb_watch.quiet.as_mut()
            && quiet.failed.is_some()
        {
            let retry = *quiet.retry_at.get_or_insert(clock + QUIET_PAUSE);
            wake = Some(wake.map_or(retry, |w: f64| w.min(retry)));
        }
        (changed, wake)
    }

    /// Lists the USB serial ports: at once for the simulated printer, else on a worker.
    /// Nothing is opened. Returns whether anything shown changed.
    fn list_usb_ports(&mut self) -> bool {
        if let Some(mode) = simulation() {
            return self.observe_usb_ports(simulated_ports(&mode));
        }
        let Some(handle) = self.handle.clone().filter(|_| real_hardware()) else {
            return false;
        };
        let preferred = self
            .remembered_usb()
            .map(|r| r.usb.ids)
            .or(self.prefs.settings.verified_usb_ids);
        self.usb_watch.listing = true;
        let spawned = std::thread::Builder::new()
            .name("peelwell-ports".into())
            .spawn(move || {
                let listed = peelwell::device::usb_ports(preferred);
                handle.update_if(move |s: &mut Studio, _| {
                    s.usb_watch.listing = false;
                    match listed {
                        Ok(ports) => {
                            s.observe_usb_ports(ports.into_iter().map(SeenPort::from).collect())
                        }
                        Err(error) => s.port_list_failed(error),
                    }
                });
            });
        if let Err(e) = spawned {
            self.usb_watch.listing = false;
            return self.port_list_failed(LinkError {
                problem: Problem::Failed,
                detail: t!("workflow.printer.discovery_failed", error = e),
            });
        }
        false
    }

    /// The ports couldn't be listed. With nothing chosen, the status says why.
    fn port_list_failed(&mut self, mut error: LinkError) -> bool {
        error.detail = t!("workflow.printer.usb_list_failed", error = error.detail);
        if self.printer.is_some() || self.scan_error.as_ref() == Some(&error) {
            return false;
        }
        self.scan_error = Some(error);
        true
    }

    /// Takes in a listing of the USB serial ports: notices the chosen printer unplugged or
    /// replugged, and finds the remembered printer when it's plugged in. Returns whether
    /// anything shown changed.
    pub(super) fn observe_usb_ports(&mut self, ports: Vec<SeenPort>) -> bool {
        let before = (
            self.printer.clone(),
            self.link.clone(),
            self.usb_watch.stranger.clone(),
            self.usb_watch.quiet.is_some(),
        );
        let previous = std::mem::replace(&mut self.usb_watch.ports, ports);
        if self.job.is_some() || self.scanning {
            return previous != self.usb_watch.ports;
        }
        if let Some(id) = self.printer.clone().filter(|id| usb_id(id)) {
            match self.usb_watch.ports.iter().find(|p| p.id == id) {
                None => self.lose_usb_printer(),
                Some(port) if previous.iter().any(|old| old.id == id && old != port) => {
                    // Unplugged and plugged back in between listings: the same path, but
                    // another enumeration that hasn't been checked.
                    self.drop_quiet();
                    self.link = Link::Unchecked;
                    self.usb_watch.stranger = None;
                    self.usb_watch.handled = None;
                }
                Some(_) => {}
            }
        }
        if self.serial_selected() {
            let ports = &self.usb_watch.ports;
            self.printers.retain(|p| {
                !usb_id(&p.id)
                    || ports
                        .iter()
                        .any(|port| port.id == p.id && port.usb == p.usb_identity)
            });
            for port in ports {
                if !self.printers.iter().any(|p| p.id == port.id) {
                    self.printers.push(Printer::from(port.clone()));
                }
            }
            self.scanned_at = Some(now());
            if !ports.is_empty() {
                self.scan_error = None;
            }
        }
        self.recognise_usb();
        let after = (
            self.printer.clone(),
            self.link.clone(),
            self.usb_watch.stranger.clone(),
            self.usb_watch.quiet.is_some(),
        );
        before != after || previous != self.usb_watch.ports
    }

    /// Chooses the remembered USB printer when its port is plugged in and checks it quietly.
    /// Another printer of its kind is chosen too, but waits for Verify.
    fn recognise_usb(&mut self) {
        if self.job.is_some()
            || self.scanning
            || self.link == Link::Checking
            || !self.serial_selected()
        {
            return;
        }
        // Only a port nothing else is chosen over, and one not already checked or refused.
        let open = |s: &Studio, id: &str| match s.printer.as_deref() {
            None => true,
            Some(chosen) => {
                chosen == id
                    && s.link == Link::Unchecked
                    && s.usb_watch.stranger.as_deref() != Some(id)
            }
        };
        if let Some(remembered) = self.remembered_usb().cloned() {
            let same = self
                .usb_watch
                .ports
                .iter()
                .filter(|p| {
                    p.fingerprint
                        .as_ref()
                        .is_some_and(|f| f.same_device(&remembered.usb))
                })
                // Two printers that can't be told apart: the socket it was in decides.
                .max_by_key(|p| {
                    p.fingerprint.as_ref().and_then(|f| f.port.as_ref())
                        == remembered.usb.port.as_ref()
                })
                .cloned();
            if let Some(port) = same {
                if open(self, &port.id) && self.usb_watch.handled.as_ref() != Some(&port) {
                    self.usb_watch.handled = Some(port.clone());
                    self.select_port(&port.id);
                    self.begin_quiet(port.id);
                }
                return;
            }
            if let Some(port) = self
                .usb_watch
                .ports
                .iter()
                .find(|p| p.ids() == Some(remembered.usb.ids) && open(self, &p.id))
                .cloned()
            {
                self.select_port(&port.id);
                self.usb_watch.stranger = Some(port.id);
            }
            return;
        }
        if self.printer.is_none()
            && let Some(id) = self.remembered_port().map(str::to_owned)
            && let Some(port) = self.usb_watch.ports.iter().find(|p| p.id == id)
            && self
                .prefs
                .settings
                .verified_usb_ids
                .is_none_or(|ids| port.ids() == Some(ids))
        {
            self.select_port(&id);
        }
    }

    /// Chooses a port the watch found. It's remembered once a check passes.
    fn select_port(&mut self, id: &str) {
        if self.printer.as_deref() != Some(id) {
            self.link = Link::Unchecked;
        }
        self.printer = Some(id.to_owned());
        self.continue_sample();
    }

    /// The chosen USB printer was unplugged. Nothing is chosen until it's back, and then it's
    /// checked again before Press can print to it.
    fn lose_usb_printer(&mut self) {
        self.drop_quiet();
        self.printer = None;
        self.usb_watch.stranger = None;
        self.usb_watch.handled = None;
        // An interrupted print still has labels to count; that state stays until they are.
        if !matches!(
            self.link,
            Link::Failed {
                interrupted_proof: Some(_),
                ..
            }
        ) {
            self.link = Link::Unchecked;
        }
    }

    /// Stops a quiet connection; its late answer is dropped.
    fn drop_quiet(&mut self) {
        if self.usb_watch.quiet.take().is_some() {
            self.radio_token += 1;
            self.radio_since = None;
            if self.link == Link::Checking {
                self.link = Link::Unchecked;
            }
        }
    }

    fn begin_quiet(&mut self, id: String) {
        self.usb_watch.quiet = Some(Quiet {
            id,
            since: self.usb_watch.clock,
            attempts: 0,
            failed: None,
            retry_at: None,
        });
        self.quiet_attempt();
    }

    /// One read-only check of the remembered printer's port, the same check Verify runs.
    fn quiet_attempt(&mut self) {
        let Some(quiet) = self.usb_watch.quiet.as_mut() else {
            return;
        };
        quiet.attempts = quiet.attempts.saturating_add(1);
        quiet.failed = None;
        quiet.retry_at = None;
        let id = quiet.id.clone();
        self.link = Link::Checking;
        self.radio_token += 1;
        if let Some(mode) = simulation() {
            if let Some(result) = self.simulated_check(&id, mode) {
                self.finish_quiet(&id, result);
            }
            return;
        }
        // Without a window, as in the app's own tests, the answer comes through `finish_quiet`.
        let Some(handle) = self.handle.clone().filter(|_| real_hardware()) else {
            return;
        };
        let token = self.radio_token;
        let usb = self
            .usb_watch
            .ports
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.usb);
        let experimental = self.experimental();
        let spawned = std::thread::Builder::new()
            .name("peelwell-reconnect".into())
            .spawn(move || {
                let result = super::print::worker(
                    || {
                        peelwell::device::verify_selected(
                            peelwell::device::PrintDestination::new(&id, usb),
                            1,
                            experimental,
                        )
                    },
                    stopped,
                );
                handle.update(move |s: &mut Studio, _| {
                    if s.radio_token == token {
                        s.finish_quiet(&id, result);
                    }
                });
            });
        if let Err(e) = spawned {
            self.usb_watch.quiet = None;
            self.link = Link::Failed {
                at: now(),
                interrupted_proof: None,
                error: LinkError {
                    problem: Problem::Failed,
                    detail: t!("workflow.printer.check_start_failed", error = e),
                },
            };
        }
    }

    /// A quiet check's answer. The printer is trusted only when it reports the remembered
    /// model and printhead; otherwise it waits for Verify. A failure stays quiet while the
    /// retry window lasts.
    pub(super) fn finish_quiet(&mut self, id: &str, result: Result<Verified, LinkError>) {
        if self.usb_watch.quiet.as_ref().is_none_or(|q| q.id != id)
            || self.printer.as_deref() != Some(id)
        {
            return;
        }
        self.radio_since = None;
        match result {
            Ok(info)
                if self
                    .remembered_usb()
                    .is_some_and(|r| r.model == info.model && r.head_dots == info.head_dots) =>
            {
                self.usb_watch.quiet = None;
                self.record_verified(id, info, false);
            }
            Ok(_) => {
                // Its descriptors match, but it says it's another model or printhead.
                self.usb_watch.quiet = None;
                self.link = Link::Unchecked;
                self.usb_watch.stranger = Some(id.to_owned());
            }
            Err(error) if matches!(error.problem, Problem::Unsupported | Problem::NotNiimbot) => {
                self.usb_watch.quiet = None;
                self.link = Link::Failed {
                    at: now(),
                    error,
                    interrupted_proof: None,
                };
            }
            Err(error) => {
                // Still connecting as far as anyone can see; the next step retries or reports.
                if let Some(quiet) = self.usb_watch.quiet.as_mut() {
                    quiet.failed = Some(error);
                }
            }
        }
    }

    /// Turns on the virtual printer and chooses it, for trying Press without a printer.
    pub fn use_virtual_printer(&mut self) {
        if self.job.is_some() || self.scanning || self.link == Link::Checking {
            return self.say(Tone::Warn, t!("workflow.printer.wait_for_print_or_check"));
        }
        if !self.prefs.settings.virtual_printer {
            self.change_settings(|s| s.virtual_printer = true);
        }
        self.sync_virtual();
        self.choose_printer(
            super::VIRTUAL_PRINTER,
            t!("workflow.print.virtual_printer_name"),
        );
    }

    /// After a print the printer's own answer is the freshest evidence of the link.
    pub(super) fn record_print_link(
        &mut self,
        approval: u64,
        result: &Result<Verified, peelwell::device::PrintFailure>,
    ) {
        self.link = match result {
            Ok(v) => Link::Verified {
                at: now(),
                info: Some(v.clone()),
                by_print: true,
            },
            Err(failure) => Link::Failed {
                at: now(),
                interrupted_proof: self
                    .path
                    .clone()
                    .filter(|_| failure.uncertain)
                    .map(|path| (path, approval)),
                error: LinkError {
                    problem: failure.problem,
                    detail: super::print::failure_text(failure),
                },
            },
        };
    }

    /// A Markdown report of the last connection check, for a compatibility submission. The
    /// physical results are left for the person who printed to fill in.
    pub fn compatibility_report(&self) -> Option<String> {
        let latest = match peelwell::print_log::latest() {
            Ok(Some(log)) => format!("\n### Last print session\n\n```text\n{log}\n```\n"),
            Ok(None) => String::new(),
            Err(e) => format!("\nPrint log unavailable: {e}\n"),
        };
        if let Link::Failed { error, at, .. } = &self.link {
            return Some(format!(
                "## Peelwell compatibility report\n\n- Last connection failed at {}: {}\n{latest}",
                utc_stamp(*at),
                error
            ));
        }
        let Link::Verified {
            info: Some(v), at, ..
        } = &self.link
        else {
            return (!latest.is_empty()).then(|| format!("## Peelwell compatibility report\n\n- Peelwell {} on {}\n- No current connection check.\n{latest}", env!("CARGO_PKG_VERSION"), std::env::consts::OS));
        };
        let model = peelwell::printers::named(&v.model);
        let vendor = model.map(|m| m.vendor);
        let niimbot = vendor == Some(Vendor::Niimbot);
        let id = self.printer.as_deref().unwrap_or_default();
        let connection = if peelwell::device::printer_port(id) {
            "USB printer port"
        } else if id.starts_with(peelwell::device::RFCOMM_PREFIX) {
            "Bluetooth serial"
        } else if self.serial_selected() {
            "USB serial"
        } else {
            "Bluetooth LE"
        };
        let roll = match (v.roll, v.roll_type) {
            (None, Some(t)) if !niimbot => peelwell::printers::label_type_name(t).into(),
            (Some((used, total)), Some(t)) => format!(
                "label type {t} ({}), {used} of {total} used",
                peelwell::printers::label_type_name(t)
            ),
            (Some((used, total)), None) => format!("{used} of {total} used, type not reported"),
            _ if vendor == Some(Vendor::Phomemo) => "media type not reported".into(),
            _ => "no tag read".into(),
        };
        let warning = v
            .connection_warning
            .as_deref()
            .map_or(String::new(), |w| format!("\n- Connection warning: {w}"));
        let speed = if model.is_some_and(|m| m.offers_speed()) {
            format!(
                "- High speed mode: {}\n",
                if v.high_speed { "listed" } else { "not listed" }
            )
        } else {
            String::new()
        };
        Some(format!(
            "## Peelwell compatibility report\n\n\
             - Peelwell {} on {} ({})\n\
             - Printer: {}, identity {}{}\n\
             - Firmware {}, hardware {}\n\
             - Printhead: {} dots{}\n\
             - Roll: {roll}\n{speed}\
             - Connection: {connection}; read-only check passed {} after {} attempt(s){warning}\n\
             - Support tier in this build: {}\n\n\
             ### Physical print (fill in)\n\n\
             - Design size, media, stock and ribbon:\n\
             - Density:\n\
             - Printed: yes / no\n\
             - Orientation and position on the label correct: yes / no\n\
             - Margins measured (mm, left / right / top / bottom):\n\
             - Job finished without a reconnect or resend: yes / no\n\
             - Copies requested and copies that came out:\n\
             - Notes, and a photo of the label next to a ruler:\n{latest}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            peelwell::printers::display_name(&v.model),
            if vendor == Some(Vendor::Phomemo) {
                "by serial number".to_string()
            } else {
                v.model_id.to_string()
            },
            if !niimbot {
                String::new()
            } else {
                format!(", protocol {}", v.protocol)
            },
            v.firmware.as_deref().unwrap_or("not reported"),
            v.hardware.as_deref().unwrap_or("not reported"),
            v.head_dots,
            model.map_or(String::new(), |m| format!(" (table: {})", m.head_dots)),
            utc_stamp(*at),
            v.attempts,
            model.map_or("unknown model", |m| m.tier_words()),
        ))
    }

    /// `title` with the running scan or check's seconds so far.
    fn with_elapsed(&self, title: &str) -> String {
        if self.radio_elapsed == 0 {
            title.into()
        } else {
            t!(
                "workflow.printer.summary.elapsed",
                title = title,
                seconds = self.radio_elapsed
            )
        }
    }

    /// The single status both Settings and Press show.
    pub fn printer_summary(&self) -> Summary {
        if self.scanning {
            return Summary {
                tone: Tone::Info,
                title: self.with_elapsed(t!("workflow.printer.summary.scanning_title")),
                detail: if self.usb_target() {
                    t!("workflow.printer.summary.scanning_usb")
                } else {
                    t!("workflow.printer.summary.scanning_bluetooth")
                }
                .into(),
                next: Next::Cancel,
            };
        }
        if self.printer.as_deref() == Some(super::VIRTUAL_PRINTER) {
            return Summary {
                tone: Tone::Good,
                title: t!("workflow.printer.summary.virtual_title").into(),
                detail: match super::virtual_prints_dir() {
                    Some(d) => t!(
                        "workflow.printer.summary.virtual_detail_folder",
                        folder = crate::desktop::shown(&d)
                    ),
                    None => t!("workflow.printer.summary.virtual_detail").into(),
                },
                next: Next::None,
            };
        }
        let adapter_issue = match &self.adapter {
            AdapterView::Known(a) => adapter_problem(a),
            _ => None,
        };
        if self.link != Link::Checking
            && !self.serial_selected()
            && !self.usb_target()
            && !self
                .printer
                .as_deref()
                .is_some_and(peelwell::device::printer_port)
            && let Some(e) = adapter_issue
        {
            let (title, detail) = guidance(&e);
            return Summary {
                tone: Tone::Warn,
                title: title.into(),
                detail,
                next: Next::CheckAdapter,
            };
        }
        if let Some(name) = self.disconnected_usb() {
            return Summary {
                tone: Tone::Info,
                title: t!("workflow.printer.summary.disconnected_title").into(),
                detail: t!(
                    "workflow.printer.summary.disconnected_detail",
                    printer = name
                ),
                next: Next::None,
            };
        }
        let Some(name) = self.selected_name() else {
            if self.serial_selected() {
                return Summary {
                    tone: Tone::Info,
                    title: t!("workflow.printer.summary.choose_port_title").into(),
                    detail: self.scan_error.as_ref().map_or_else(
                        || t!("workflow.printer.summary.choose_port_detail").into(),
                        |e| e.detail.clone(),
                    ),
                    next: Next::None,
                };
            }
            let found = self
                .printers
                .iter()
                .any(|p| !p.is_virtual() && p.supported(self.experimental()));
            return if found {
                Summary {
                    tone: Tone::Warn,
                    title: t!("workflow.printer.summary.choose_title").into(),
                    detail: t!("workflow.printer.summary.choose_detail").into(),
                    next: Next::Choose,
                }
            } else {
                Summary {
                    tone: Tone::Warn,
                    title: t!("workflow.printer.summary.none_title").into(),
                    detail: match &self.scan_error {
                        Some(e) => guidance(e).1,
                        None if self.usb_target() => t!("workflow.printer.summary.none_usb").into(),
                        None => t!("workflow.printer.summary.none_bluetooth").into(),
                    },
                    next: Next::Scan,
                }
            };
        };
        match &self.link {
            Link::Unchecked
                if self.usb_watch.stranger.is_some() && self.usb_watch.stranger == self.printer =>
            {
                Summary {
                    tone: Tone::Warn,
                    title: t!("workflow.printer.summary.new_device_title").into(),
                    detail: t!(
                        "workflow.printer.summary.new_device_detail",
                        printer = name,
                        remembered = self
                            .remembered_usb()
                            .map(|r| peelwell::printers::display_name(&r.model))
                            .unwrap_or_default()
                    ),
                    next: Next::Verify,
                }
            }
            Link::Checking if self.usb_watch.quiet.is_some() => Summary {
                tone: Tone::Info,
                title: t!("workflow.printer.summary.connecting_title", printer = name),
                detail: t!("workflow.printer.summary.connecting_detail").into(),
                next: Next::Cancel,
            },
            Link::Unchecked => Summary {
                tone: Tone::Info,
                title: t!("workflow.printer.summary.unchecked_title", printer = name),
                detail: match (
                    &self.prefs.settings.last_verified,
                    self.prefs.settings.last_verified_at,
                ) {
                    (Some(note), Some(at)) => t!(
                        "workflow.printer.summary.last_verified_ago",
                        when = ago(at),
                        note = note
                    ),
                    (Some(note), None) => {
                        t!(
                            "workflow.printer.summary.last_verified_earlier",
                            note = note
                        )
                    }
                    (None, _) => t!("workflow.printer.summary.unchecked_detail").into(),
                },
                next: Next::Verify,
            },
            Link::Checking => Summary {
                tone: Tone::Info,
                title: self.with_elapsed(&t!(
                    "workflow.printer.summary.checking_title",
                    printer = name
                )),
                detail: t!(
                    "workflow.printer.summary.checking_detail",
                    seconds = CHECK_LIMIT
                ),
                next: Next::Cancel,
            },
            Link::Verified { at, info, by_print } => {
                if let Some(warning) = info.as_ref().and_then(|v| v.connection_warning.as_deref()) {
                    return Summary {
                        tone: Tone::Warn,
                        title: t!("workflow.printer.summary.warning_title", printer = name),
                        detail: connection_detail(warning),
                        next: Next::Verify,
                    };
                }
                let advisory = info.as_ref().and_then(|v| {
                    peelwell::printers::firmware_note(&v.model, v.firmware.as_deref()?)
                });
                Summary {
                    tone: if advisory.is_some() {
                        Tone::Warn
                    } else {
                        Tone::Good
                    },
                    title: if self.usb_connected() {
                        t!("workflow.printer.summary.connected_title").into()
                    } else {
                        t!("workflow.printer.summary.verified_title", when = ago(*at))
                    },
                    detail: {
                        let detail = if self.usb_connected() && !*by_print {
                            t!(
                                "workflow.printer.summary.connected_detail",
                                printer = name,
                                note = verified_note(info),
                                when = ago(*at)
                            )
                        } else if *by_print {
                            t!("workflow.printer.summary.verified_by_print", printer = name)
                        } else {
                            t!(
                                "workflow.printer.summary.verified_detail",
                                printer = name,
                                note = verified_note(info)
                            )
                        };
                        // The firmware advice is a sentence of its own.
                        match advisory {
                            Some(_) => {
                                format!("{detail} {}", t!("workflow.printer.m3_firmware_streaks"))
                            }
                            None => detail,
                        }
                    },
                    next: Next::Verify,
                }
            }
            Link::Failed { at, error, .. } => {
                let (title, detail) = guidance(error);
                Summary {
                    tone: Tone::Warn,
                    title: title.into(),
                    detail: t!(
                        "workflow.printer.summary.failed_detail",
                        printer = name,
                        when = ago(*at),
                        detail = detail
                    ),
                    next: Next::Verify,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::utc_stamp;

    #[test]
    fn the_app_s_own_tests_never_reach_real_hardware() {
        assert!(!super::real_hardware());
    }

    #[test]
    fn press_renders_the_localized_roll_refusal_in_its_attention_banner() {
        if !super::super::in_studio_sandbox() {
            return;
        }
        let mut studio = super::Studio::boot();
        studio.open_tab(super::super::Tab::Press);
        studio.printer = Some(super::super::SIMULATED_PRINTER.into());
        crate::i18n::apply(Some("fr"));
        studio.record_print_link(
            1,
            &Err(peelwell::device::PrintFailure {
                problem: super::Problem::Failed,
                detail: peelwell::roll::RollChange::Different.to_string(),
                uncertain: false,
                transfers: None,
                refusal: None,
            }),
        );

        let mut runtime = rune::Runtime::new(
            studio,
            crate::ui_view::view,
            (1440., 900.),
            rune::Env::default(),
        );
        runtime.frame(0.0);
        let detail = runtime
            .elements()
            .into_iter()
            .find(|e| e.path.ends_with("/printer-attention/text/body"))
            .and_then(|e| e.text)
            .expect("the refusal is visible in Press");
        let reason = t!("workflow.print.blocker.roll_changed");
        assert_ne!(
            reason,
            crate::i18n::english(k!("workflow.print.blocker.roll_changed"))
        );
        assert!(detail.contains(reason), "{detail}");
    }

    #[test]
    fn report_times_are_utc_dates() {
        assert_eq!(utc_stamp(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_stamp(951_782_400), "2000-02-29 00:00 UTC", "leap day");
        assert_eq!(utc_stamp(1_795_253_191), "2026-11-21 09:26 UTC");
        assert_eq!(utc_stamp(4_102_444_799), "2099-12-31 23:59 UTC");
    }
}

/// The USB watch: the remembered printer reconnecting by itself, and every other device
/// waiting for Verify.
#[cfg(test)]
mod watch_tests {
    use super::super::in_studio_sandbox;
    use super::*;

    fn fingerprint(serial: Option<&str>) -> UsbFingerprint {
        UsbFingerprint {
            ids: [0x3513, 0x0002],
            serial: serial.map(str::to_owned),
            port: Some("1-2".into()),
        }
    }

    fn plugged(serial: Option<&str>) -> Vec<SeenPort> {
        vec![SeenPort {
            id: SIMULATED_USB.into(),
            name: "M3 LABEL PRINTER · 3513:0002".into(),
            usb: None,
            fingerprint: Some(fingerprint(serial)),
        }]
    }

    fn model(name: &str) -> peelwell::printers::Model {
        peelwell::printers::named(name).unwrap()
    }

    fn answer(name: &str) -> Result<Verified, LinkError> {
        Ok(sim_verified(&model(name), 1))
    }

    fn no_answer() -> Result<Verified, LinkError> {
        Err(LinkError {
            problem: Problem::Timeout,
            detail: "The printer didn't answer in time.".into(),
        })
    }

    /// A window opened after an M3 with `serial` was verified in an earlier session.
    fn remembering(serial: Option<&str>) -> Studio {
        let mut first = Studio::boot();
        first
            .prefs
            .change(|s| {
                s.last_usb_printer = Some(RememberedUsb {
                    usb: fingerprint(serial),
                    model: "M3".into(),
                    head_dots: model("M3").head_dots,
                });
                s.last_printer = Some(SIMULATED_USB.into());
                s.last_printer_name = Some("M3 LABEL PRINTER".into());
            })
            .unwrap();
        drop(first);
        let mut studio = Studio::boot();
        assert!(studio.serial_selected(), "USB is chosen again at launch");
        studio.step_usb(0.0);
        studio
    }

    fn connected(studio: &Studio) -> bool {
        studio.usb_connected()
            && studio.printer_summary().title == t!("workflow.printer.summary.connected_title")
            && studio.printer_summary().tone == Tone::Good
    }

    #[test]
    fn the_same_usb_printer_is_verified_quietly_when_it_is_plugged_in() {
        if !in_studio_sandbox() {
            return;
        }
        let mut studio = remembering(Some("M3-A"));
        assert!(studio.observe_usb_ports(plugged(Some("M3-A"))));
        assert_eq!(studio.printer.as_deref(), Some(SIMULATED_USB));
        assert_eq!(studio.link, Link::Checking, "the read-only check runs");
        assert_eq!(
            studio.printer_summary().title,
            t!(
                "workflow.printer.summary.connecting_title",
                printer = "M3 LABEL PRINTER · 3513:0002"
            )
        );
        studio.finish_quiet(SIMULATED_USB, answer("M3"));
        assert!(connected(&studio));
        assert!(
            studio
                .notice
                .as_ref()
                .is_none_or(|n| n.text != t!("workflow.printer.verified_notice")),
            "a quiet check doesn't announce itself"
        );
        let (_, name, detail) = crate::printer_view::chip_words(&studio);
        assert_eq!(name, "M3 LABEL PRINTER · 3513:0002");
        assert!(
            detail.ends_with(t!("printers.chip.state.connected")),
            "{detail}"
        );
        // Further listings of the same port leave it alone.
        assert!(!studio.observe_usb_ports(plugged(Some("M3-A"))));
        assert!(connected(&studio));
    }

    #[test]
    fn a_different_usb_printer_waits_for_an_explicit_verify() {
        if !in_studio_sandbox() {
            return;
        }
        // Another serial number: never checked by itself.
        let mut studio = remembering(Some("M3-A"));
        studio.observe_usb_ports(plugged(Some("M3-B")));
        assert_eq!(studio.printer.as_deref(), Some(SIMULATED_USB));
        assert_eq!(studio.link, Link::Unchecked);
        assert!(studio.usb_watch.quiet.is_none());
        let summary = studio.printer_summary();
        assert_eq!(
            (summary.tone, summary.next, summary.title.as_str()),
            (
                Tone::Warn,
                Next::Verify,
                t!("workflow.printer.summary.new_device_title")
            )
        );
        studio.observe_usb_ports(plugged(Some("M3-B")));
        assert_eq!(
            studio.link,
            Link::Unchecked,
            "still waiting at the next listing"
        );
        // Verify trusts it, and it becomes the printer Peelwell remembers.
        studio.finish_verify(SIMULATED_USB, answer("M3"));
        assert!(connected(&studio));
        assert!(studio.usb_watch.stranger.is_none());
        let remembered = studio.remembered_usb().unwrap();
        assert_eq!(remembered.usb.serial.as_deref(), Some("M3-B"));

        // No serial number: maker and product match, but the check reports another model.
        let mut studio = remembering(None);
        studio.observe_usb_ports(plugged(None));
        assert_eq!(studio.link, Link::Checking);
        studio.finish_quiet(SIMULATED_USB, answer("D110"));
        assert_eq!(studio.link, Link::Unchecked, "its answer isn't trusted");
        assert_eq!(studio.usb_watch.stranger.as_deref(), Some(SIMULATED_USB));
        assert_eq!(studio.remembered_usb().unwrap().model, "M3");
        assert_eq!(studio.printer_summary().next, Next::Verify);
        // The same model with another printhead isn't the remembered printer either.
        let mut studio = remembering(None);
        studio.observe_usb_ports(plugged(None));
        let mut wider = sim_verified(&model("M3"), 1);
        wider.head_dots += 8;
        studio.finish_quiet(SIMULATED_USB, Ok(wider));
        assert_eq!(studio.link, Link::Unchecked);
        assert!(!studio.usb_connected());
        // Without a serial number, the same maker, product, model and printhead is enough.
        let mut studio = remembering(None);
        studio.observe_usb_ports(plugged(None));
        studio.finish_quiet(SIMULATED_USB, answer("M3"));
        assert!(connected(&studio));
    }

    #[test]
    fn unplugging_shows_disconnected_and_blocks_press_until_the_replug_is_checked() {
        if !in_studio_sandbox() {
            return;
        }
        let mut studio = remembering(Some("M3-A"));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("labels.peelwell");
        let mut project = peelwell::Project::demo();
        let approval = project.approve(0).unwrap();
        project.save(&path).unwrap();
        studio.replace_project(project, Some(path), false);
        studio.selected_approval = Some(approval);
        studio.observe_usb_ports(plugged(Some("M3-A")));
        studio.finish_quiet(SIMULATED_USB, answer("M3"));
        assert!(connected(&studio));
        let printer_blockers = [
            t!("workflow.print.blocker.choose_printer").to_string(),
            t!("workflow.print.blocker.verify_usb").to_string(),
            t!("workflow.print.blocker.checking").to_string(),
        ];
        let blocker = studio.print_blocker_for(Some(1)).unwrap_or_default();
        assert!(!printer_blockers.contains(&blocker), "{blocker}");

        assert!(studio.observe_usb_ports(Vec::new()));
        assert_eq!(
            studio.print_blocker_for(Some(1)).as_deref(),
            Some(t!("workflow.print.blocker.choose_printer"))
        );
        assert_eq!(studio.printer, None);
        assert_eq!(studio.link, Link::Unchecked);
        assert!(!studio.usb_connected());
        assert!(studio.selected_printer().is_none());
        let summary = studio.printer_summary();
        assert_eq!(
            (summary.tone, summary.title.as_str()),
            (
                Tone::Info,
                t!("workflow.printer.summary.disconnected_title")
            )
        );
        let (tone, name, detail) = crate::printer_view::chip_words(&studio);
        // The name the check saw is the one remembered.
        assert_eq!(
            (tone, name.as_str()),
            (Tone::Info, "M3 LABEL PRINTER · 3513:0002")
        );
        assert_eq!(
            detail,
            format!("M3 · {}", t!("printers.chip.state.disconnected"))
        );
        assert!(studio.printers.is_empty(), "the port left the list");

        // Plugged back in: the old check doesn't count, a new quiet one runs.
        studio.step_usb(30.0);
        studio.observe_usb_ports(plugged(Some("M3-A")));
        assert_eq!(studio.link, Link::Checking);
        assert!(!studio.usb_connected());
        assert_eq!(
            studio.print_blocker_for(Some(1)).as_deref(),
            Some(t!("workflow.print.blocker.checking"))
        );
        studio.finish_quiet(SIMULATED_USB, answer("M3"));
        assert!(connected(&studio));
    }

    #[test]
    fn a_replug_between_listings_needs_a_new_check() {
        if !in_studio_sandbox() {
            return;
        }
        let mut studio = remembering(Some("M3-A"));
        studio.observe_usb_ports(plugged(Some("M3-A")));
        studio.finish_quiet(SIMULATED_USB, answer("M3"));
        // The same path came back as another device before the next listing.
        studio.observe_usb_ports(plugged(Some("M3-B")));
        assert_eq!(studio.link, Link::Unchecked);
        assert_eq!(studio.usb_watch.stranger.as_deref(), Some(SIMULATED_USB));
        assert!(!studio.usb_connected());
    }

    #[test]
    fn the_first_connection_retries_quietly_for_five_seconds() {
        if !in_studio_sandbox() {
            return;
        }
        let attempts = |s: &Studio| s.usb_watch.quiet.as_ref().map(|q| q.attempts);
        let quiet = |s: &Studio| {
            s.link == Link::Checking
                && s.printer_summary().title
                    == t!(
                        "workflow.printer.summary.connecting_title",
                        printer = "M3 LABEL PRINTER · 3513:0002"
                    )
        };

        // Each failed attempt waits a second, then tries again, without a word.
        let mut studio = remembering(Some("M3-A"));
        studio.observe_usb_ports(plugged(Some("M3-A")));
        studio.finish_quiet(SIMULATED_USB, no_answer());
        let (_, wake) = studio.step_usb(0.1);
        assert_eq!(wake, Some(1.1));
        assert!(quiet(&studio));
        studio.step_usb(1.1);
        assert_eq!(attempts(&studio), Some(2));
        let mut clock = 1.1;
        while studio.usb_watch.quiet.is_some() {
            assert!(quiet(&studio), "nothing is reported at {clock} s");
            studio.finish_quiet(SIMULATED_USB, no_answer());
            clock += 0.1;
            studio.step_usb(clock);
            clock += 1.0;
            studio.step_usb(clock);
        }
        // Once the window has passed, the error shows.
        let Link::Failed { error, .. } = &studio.link else {
            panic!("{:?}", studio.link);
        };
        assert_eq!(error.problem, Problem::Timeout);
        assert!((4.0..=6.5).contains(&clock), "gave up at {clock} s");
        // It isn't retried at every listing; a replug tries again.
        studio.observe_usb_ports(plugged(Some("M3-A")));
        assert!(matches!(studio.link, Link::Failed { .. }));

        // A printer that answers on the second try connects with no error shown.
        let mut studio = remembering(Some("M3-A"));
        studio.observe_usb_ports(plugged(Some("M3-A")));
        studio.finish_quiet(SIMULATED_USB, no_answer());
        studio.step_usb(0.5);
        studio.step_usb(1.5);
        assert_eq!(attempts(&studio), Some(2));
        studio.finish_quiet(SIMULATED_USB, answer("M3"));
        assert!(connected(&studio));

        // A first attempt that outlasts the window still gets a second one.
        let mut studio = remembering(Some("M3-A"));
        studio.observe_usb_ports(plugged(Some("M3-A")));
        studio.step_usb(7.0);
        studio.finish_quiet(SIMULATED_USB, no_answer());
        studio.step_usb(7.1);
        assert!(quiet(&studio));
        studio.step_usb(8.1);
        assert_eq!(attempts(&studio), Some(2));
        studio.finish_quiet(SIMULATED_USB, no_answer());
        studio.step_usb(8.2);
        assert!(matches!(studio.link, Link::Failed { .. }));

        // An unsupported device is reported at once: waiting won't change it.
        let mut studio = remembering(Some("M3-A"));
        studio.observe_usb_ports(plugged(Some("M3-A")));
        studio.finish_quiet(
            SIMULATED_USB,
            Err(LinkError {
                problem: Problem::Unsupported,
                detail: "Not a label printer.".into(),
            }),
        );
        assert!(matches!(studio.link, Link::Failed { .. }));
    }

    #[test]
    fn forgetting_the_printer_stops_the_watch() {
        if !in_studio_sandbox() {
            return;
        }
        let mut studio = remembering(Some("M3-A"));
        studio.observe_usb_ports(Vec::new());
        assert!(studio.disconnected_usb().is_some());
        studio.forget_printer();
        assert!(studio.remembered_usb().is_none());
        assert!(studio.disconnected_usb().is_none());
        studio.observe_usb_ports(plugged(Some("M3-A")));
        assert_eq!(studio.link, Link::Unchecked, "nothing is checked by itself");
        assert!(studio.printer.is_none());
    }
}
