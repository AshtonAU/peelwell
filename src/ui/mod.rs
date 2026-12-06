//! Peelwell's application state and every workflow the window drives: documents (new, open,
//! import, save, export), editing, proof approval, printer discovery and print runs.
//!
//! Safety rules this module enforces:
//! - A document with unsaved edits is never replaced or closed without asking.
//! - A proof is approved only from a saved revision: approving saves first, records the
//!   approval on a copy, saves that copy, and only then adopts it.
//! - Nothing is sent to a printer except from the Print confirmation the user presses, for an
//!   approval that is current, saved, and matches the variant's artwork and material.
//! - The sent count is written to disk before the job starts. A failed or unanswered job is
//!   never retried; its labels stay "sent, unconfirmed" until the user reconciles them.

use std::path::{Path, PathBuf};

use peelwell::{Identity, Layout, Mask, Media, Project, Ribbon, Stock, printers};
use rune::{AppHandle, FileDialogOptions, TextEdit, Tx};

pub const PROJECT_EXT: &str = peelwell::dirs::DESIGN_EXT;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Artwork,
    Order,
    Press,
    History,
}

/// Something that replaces or ends the current document, so it asks about unsaved edits first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    New,
    StartGallery,
    Open,
    Import,
    OpenRecent,
    Sample,
    SampleVariant(usize),
    VersionCopy(usize),
    Duplicate,
    /// Start a design from the template chosen in the asset library.
    Template,
    Quit,
    /// Quit, then start the update installed from Settings ▸ About.
    Restart,
}

/// What runs once a save succeeds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AfterSave {
    Nothing,
    Run(Action),
    Approve,
    Version,
    ReviewOrder,
}

pub enum Prompt {
    ExportPages(peelwell::export::Options),
    Unsaved(Action),
    RestoreArtwork {
        name: String,
        when: String,
    },
    RemoveVariant(usize),
    UpgradeRenderer,
    HiddenArtwork,
    ApproveOrder(Box<order_approval::Review>),
    ChooseSeries {
        error: Option<String>,
    },
    /// Approve the selected proof again in another print mode, for the labels still to print.
    ApprovePrintMode {
        approval: u64,
        mode: peelwell::PrintMode,
    },
    ConfirmPrint {
        approval: u64,
        copies: u32,
    },
    ExtraRun(u64),
    Reconcile {
        approval: u64,
    },
    /// Record printed labels of the approval that came out crooked or unusable.
    Misprints {
        approval: u64,
    },
    QuitWhilePrinting,
    /// Choose or create the project a design is filed under.
    FileDesign(Target),
    /// File existing designs under this project.
    AddDesigns(String),
    DeleteGroup(String),
    RemoveDesign(String),
    RenameDesign(String),
    /// Confirm returning every preference to its default.
    ResetSettings,
    RestoreBackup(PathBuf),
    WritingBackup,
    RestoringBackup,
    Welcome(crate::settings_view::WelcomeStep),
    /// The opened file shares its identity with another existing file.
    IdentityConflict {
        id: String,
        original: PathBuf,
    },
    /// Choose the printer model the open design is laid out for.
    ChooseModel,
    /// Choose a label size from the label library, or save the current one.
    ChooseLabel,
    ChooseRibbon,
    JobCard,
    BulkEdit,
    BulkStock,
    BulkRibbon,
    /// Confirm deleting an asset from the asset library.
    DeleteAsset(String),
}

/// The design a project choice applies to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Target {
    /// The document on the bench, saved or not.
    Current,
    /// A catalogue record, by identity.
    Record(String),
}

/// An open in-window menu. Linux has no native pop-up menus, so these are drawn by the view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Layer(usize),
    AddArtwork,
    /// Add ▸ Table's rows × columns picker.
    TableSize,
    /// The chosen cells' actions, opened on a table cell.
    Table(usize),
    Zoom,
    GridStep,
    /// The top bar's ⋯: document actions.
    Document,
    /// The inspector's ⋯: actions on the selected variant.
    Variant,
    /// Press's printer chip: the adapter, scan results, density and verify.
    Printer,
    Calibration,
    /// The label field a spreadsheet column fills, in the import review.
    ImportColumn(usize),
    /// The print queue's list of this design's proofs to add.
    QueueAdd,
    /// The dot check's findings, opened from the status line under the label.
    DotCheck,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Info,
    Good,
    Warn,
    Bad,
}

pub struct Notice {
    pub filing: Option<crate::library::FilingMove>,
    /// A file the notice is about, offered with Show in folder.
    pub file: Option<PathBuf>,
    pub tone: Tone,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ApprovalStatus {
    /// Matches the saved artwork and material of its variant.
    Current,
    /// The variant's artwork or material changed after approval.
    Superseded,
    /// No variant carries this name any more.
    Missing,
}

pub struct Printer {
    pub id: String,
    pub name: String,
    /// The model discovery suggests. The handshake confirms the model before anything is
    /// sent.
    pub model: Option<&'static str>,
    pub rssi: Option<i16>,
    /// The physical USB enumeration observed during discovery.
    pub usb_identity: Option<peelwell::device::UsbIdentity>,
}

impl From<peelwell::device::Device> for Printer {
    fn from(d: peelwell::device::Device) -> Self {
        Self {
            id: d.id,
            name: d.name,
            model: d.model,
            rssi: d.rssi,
            usb_identity: d.usb_identity,
        }
    }
}

impl Printer {
    pub fn is_virtual(&self) -> bool {
        self.id == VIRTUAL_PRINTER
    }

    pub fn model(&self) -> Option<printers::Model> {
        self.model.and_then(printers::named)
    }

    /// Whether Peelwell can print to it at all: a known model whose print routine it implements.
    pub fn supported(&self, experimental: bool) -> bool {
        self.is_virtual() || self.model().is_some_and(|m| m.printable(experimental))
    }
}

#[derive(PartialEq)]
struct PendingSend {
    request: String,
    preparing: bool,
    assignment: (Option<u64>, Option<u64>),
    approval: u64,
    copies: u32,
    /// A one-label sample, counted on its own so the batch's copies field keeps its value.
    sample: bool,
    settings: peelwell::profiles::AppliedProfile,
    print_mode: peelwell::PrintMode,
    printer: String,
    usb_identity: Option<peelwell::device::UsbIdentity>,
    roll: Option<peelwell::roll::ExpectedRoll>,
    /// The person ticked that the approved stock is loaded, for a printer that can't say.
    stock_confirmed: bool,
    remainder: u32,
    /// One test label on a newly loaded roll, recorded as a misprint once it prints.
    test: bool,
}

pub struct Job {
    _stock_print_guard: std::fs::File,
    pub control: Option<peelwell::device::PrintControl>,
    pub observed: std::sync::Arc<std::sync::atomic::AtomicU32>,
    pub started: std::time::Instant,
    remainder: u32,
    pub approval: u64,
    pub copies: u32,
    pub printer: String,
    endpoint: String,
    queued: bool,
    saved_at_dispatch: std::sync::Arc<std::sync::Mutex<print::DispatchSnapshot>>,
    /// A test label after a roll change.
    test: bool,
}

/// Every editable field in the window, each bound to a native Rune text field.
pub struct Fields {
    pub title: TextEdit,
    pub brand: TextEdit,
    pub footer: TextEdit,
    pub width: TextEdit,
    pub height: TextEdit,
    pub name: TextEdit,
    pub detail: TextEdit,
    pub quantity: TextEdit,
    pub copies: TextEdit,
    pub reprint_number: TextEdit,
    pub series_prefix: TextEdit,
    pub series_suffix: TextEdit,
    pub series_start: TextEdit,
    pub reconcile: TextEdit,
    /// Search in the printer model picker.
    pub model_query: TextEdit,
    /// Name for a label size being saved to the library.
    pub preset_name: TextEdit,
    pub offset_x: TextEdit,
    pub offset_y: TextEdit,
    pub quality_density: TextEdit,
    pub quality_widths: [TextEdit; 4],
    pub quality_stock: TextEdit,
    pub quality_ribbon: TextEdit,
    pub profile_note: TextEdit,
    pub profile_photo: TextEdit,
}

/// Numeric entries that don't parse or fall outside their range. The project keeps its last
/// valid value meanwhile.
#[derive(Default)]
pub struct FieldErrors {
    pub width: Option<String>,
    pub height: Option<String>,
    pub quantity: Option<String>,
    pub copies: Option<String>,
    pub reconcile: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Numeric {
    Width,
    Height,
    Quantity,
    Copies,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CalibrationPage {
    #[default]
    Compare,
    Record,
    Profile,
}

pub struct Studio {
    /// Global preferences. They're defaults for new work, never applied to saved designs.
    pub prefs: crate::settings::Store,
    pub settings_open: bool,
    /// The print view Ctrl+Y returns to from the artwork: dots in the label's colours or in
    /// black on white.
    pub print_view: crate::settings::ProofView,
    /// The canvas's smooth drawing of the artwork, for the Artwork view.
    pub artwork: artwork::ArtworkView,
    /// Draw the printable-edge guide over the canvas. View only.
    pub edge_guide: bool,
    pub settings_page: crate::settings_view::Page,
    pub sf: crate::settings_view::Fields,
    pub master_inspector: bool,
    pub expired_mapping_edit: TextEdit,
    pub order_field_edits: std::collections::BTreeMap<String, TextEdit>,
    pub business: crate::order_view::business::Business,
    pub csv_import: Option<crate::order_view::CsvImport>,
    pub library: crate::library::Library,
    pub assets: peelwell::assets::Library,
    pub stock_ui: crate::stock_view::State,
    pub asset_ui: crate::asset_view::State,
    pub gallery: crate::gallery::Gallery,
    pub library_open: bool,
    pub project: Project,
    pub queue: queue::Queue,
    pending_send: Option<PendingSend>,
    pub layer_panel: bool,
    pub copied_artwork: Option<String>,
    pub canvas: crate::canvas::Canvas,
    #[cfg(feature = "background-removal")]
    pub background: crate::background_view::Background,
    pub properties: crate::layer_view::Properties,
    recovery: recovery::Recovery,
    history: history::History,
    print_tiles: std::cell::RefCell<print_pixels::PrintTiles>,
    pub path: Option<PathBuf>,
    /// The catalogue record for the open document. `None` until it's saved, or while an
    /// identity conflict is unresolved.
    pub doc_id: Option<String>,
    conflicting_original: Option<PathBuf>,
    /// The project chosen for a document that hasn't been saved yet.
    pub group_draft: Option<String>,
    pub(crate) rev: u64,
    saved_rev: u64,
    pub selected: usize,
    pub tab: Tab,
    pub f: Fields,
    pub errors: FieldErrors,
    pub(crate) proof_revision: u64,
    pub(crate) proof_context: Option<peelwell::fields::Context>,
    pub proof_mask: Option<Mask>,
    pub proof_issue_layer: Option<usize>,
    pub proof_error: Option<String>,
    /// The approval matching the current proof exactly (artwork, stock and ribbon).
    pub proof_approval: Option<u64>,
    pub statuses: Vec<(u64, ApprovalStatus)>,
    pub notice: Option<Notice>,
    pub prompt: Option<Prompt>,
    pub menu: Option<Menu>,
    /// Where a context menu opened by a right-click hangs, in window points, and the element
    /// focus returns to. `None` hangs the open menu under its ⋯ button.
    pub menu_at: Option<([f32; 2], String)>,
    /// "Approve and print sample" is under way: once the approval is saved, one label goes to
    /// the print confirmation.
    pub sample_after_approval: bool,
    /// The approval whose sample waits for a printer to be found or chosen in the open
    /// printer panel.
    pub sample_waiting: Option<u64>,
    /// A run carried across a roll change after its labels ran out.
    pub roll_change: Option<roll_change::RollChange>,
    /// A test label printed outside a roll change, waiting for the owner to say whether it
    /// printed straight. The run it was for still has every label to print.
    pub test_check: Option<roll_change::TestCheck>,
    /// The queued run waiting for a roll or ribbon change before it prints.
    pub supply_change: Option<supply_change::SupplyChange>,
    /// A line-up label printing from its own design, with the job's design to open again.
    pub lineup: Option<lineup::Trip>,
    /// The line-up designs listed in Settings, as last read.
    pub lineup_designs: Vec<lineup::Candidate>,
    /// The first new quick label this session said where it's kept.
    pub quick_label_explained: bool,
    /// The label font picker in the Design inspector.
    pub label_fonts: crate::font_picker::Picker,
    /// Small proofs of every variant for the variant list.
    pub thumbs: thumbs::Thumbs,
    /// The dot check of the proof on the canvas.
    pub refinement: refinement::Refinement,
    pub dot_check: dot_check::DotCheck,
    pub selected_approval: Option<u64>,
    pub printers: Vec<Printer>,
    pub printer: Option<String>,
    pub usb_selected: bool,
    pub scanning: bool,
    pub scan_error: Option<peelwell::device::LinkError>,
    pub scanned_at: Option<u64>,
    /// The running scan or connection check: when it started on the window clock, whole
    /// seconds since, and a token its answer must carry. Cancelling or giving up changes the
    /// token, so a late answer is dropped.
    pub radio_since: Option<f64>,
    pub radio_elapsed: u32,
    pub radio_token: u64,
    pub adapter: AdapterView,
    pub link: Link,
    /// The USB serial ports as last listed, and the remembered printer's quiet reconnection.
    pub usb_watch: printer::UsbWatch,
    /// The density chosen in Press, and the model it was chosen for. Another model never
    /// inherits it.
    pub density: u8,
    pub saved_profile: Option<peelwell::profiles::MediaProfile>,
    pub media_profile: Option<peelwell::profiles::MediaProfile>,
    pub calibration_page: CalibrationPage,
    pub quality_spread: Option<peelwell::KnockoutSpread>,
    pub profile_feedback: String,
    pub density_model: &'static str,
    pub job: Option<Job>,
    pub handle: Option<AppHandle<Studio>>,
    /// Settings ▸ About's update check and install.
    pub updates: crate::settings_view::Updates,
    last_title: String,
    /// The open file as last seen on disk, to notice another program saving it.
    conflicts: sync::ConflictWatch,
    disk_stamp: bridge::DiskStamp,
    /// Counts documents opened in this window, so a file dialog answered after another
    /// design was opened never acts on that one.
    pub(crate) generation: u64,
}

pub(crate) fn word_boundary(edit: &TextEdit) -> bool {
    edit.text
        .get(..edit.focus)
        .is_some_and(|before| before.ends_with(char::is_whitespace))
}

/// Replaces a field's text when the model changed under it, keeping its focus. The edit
/// history goes with it: undo must not carry another variant's text into this one.
fn reset(field: &mut TextEdit, text: &str) {
    if field.text != text {
        let focused = field.focused;
        *field = TextEdit::new(text);
        field.focused = focused;
    }
}

/// A length in the unit chosen in Settings, without the unit. Stored values stay in mm.
pub fn fmt_mm(mm: f32) -> String {
    crate::settings::fmt_len(mm)
}

pub use crate::settings::{fmt_size, unit};

pub fn stock_name(stock: Stock) -> &'static str {
    match stock {
        Stock::Gold => t!("app.stock.gold"),
        Stock::Silver => t!("app.stock.silver"),
        Stock::White => t!("app.stock.white"),
    }
}

pub fn ribbon_name(ribbon: Ribbon) -> &'static str {
    match ribbon {
        Ribbon::Black => t!("app.ribbon.black"),
        Ribbon::Green => t!("app.ribbon.green"),
        Ribbon::Blue => t!("app.ribbon.blue"),
        Ribbon::Gold => t!("app.ribbon.gold"),
        Ribbon::White => t!("app.ribbon.white"),
        Ribbon::Red => t!("app.ribbon.red"),
        Ribbon::BlackRed => t!("app.ribbon.black_red"),
    }
}

/// The stock's colour inside a sentence: "gold" in "Black on gold".
pub fn stock_in_sentence(stock: Stock) -> &'static str {
    match stock {
        Stock::Gold => t!("app.stock_in_sentence.gold"),
        Stock::Silver => t!("app.stock_in_sentence.silver"),
        Stock::White => t!("app.stock_in_sentence.white"),
    }
}

/// The ribbon's colour inside a sentence: "black" in "Load gold stock and black ribbon".
pub fn ribbon_in_sentence(ribbon: Ribbon) -> &'static str {
    match ribbon {
        Ribbon::Black => t!("app.ribbon_in_sentence.black"),
        Ribbon::Green => t!("app.ribbon_in_sentence.green"),
        Ribbon::Blue => t!("app.ribbon_in_sentence.blue"),
        Ribbon::Gold => t!("app.ribbon_in_sentence.gold"),
        Ribbon::White => t!("app.ribbon_in_sentence.white"),
        Ribbon::Red => t!("app.ribbon_in_sentence.red"),
        Ribbon::BlackRed => t!("app.ribbon_in_sentence.black_red"),
    }
}

fn parse_mm(text: &str) -> Option<f32> {
    crate::settings::parse_len(text)
}

use peelwell::units::parse_count;

fn with_extension(mut path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    path
}

fn file_stem(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Nearest-neighbour upscale so the proof's dots stay crisp under the GPU's bilinear filter.
pub(crate) fn upscale(rgba: &[u8], w: u32, h: u32, k: u32) -> Vec<u8> {
    if k <= 1 {
        return rgba.to_vec();
    }
    let (w, h, k) = (w as usize, h as usize, k as usize);
    let row_out = w * k * 4;
    let mut out = vec![0u8; row_out * h * k];
    for y in 0..h {
        let src = &rgba[y * w * 4..(y + 1) * w * 4];
        let first = y * k * row_out;
        {
            let dst = &mut out[first..first + row_out];
            for x in 0..w {
                let px = &src[x * 4..x * 4 + 4];
                for i in 0..k {
                    dst[(x * k + i) * 4..(x * k + i) * 4 + 4].copy_from_slice(px);
                }
            }
        }
        for r in 1..k {
            out.copy_within(first..first + row_out, first + r * row_out);
        }
    }
    out
}

/// Finish file work before the next scripted frame. Interactive windows always run it
/// off-thread. Streaming inputs can also stay asynchronous in a headless session.
pub(crate) fn file_task(
    name: &str,
    stream: bool,
    job: impl FnOnce() + Send + 'static,
) -> std::io::Result<()> {
    if rune::tooling::is_headless() && !stream {
        job();
        Ok(())
    } else {
        std::thread::Builder::new()
            .name(name.into())
            .spawn(job)
            .map(drop)
    }
}

/// Run this test in its own process so every preference, log and socket lookup is private.
#[cfg(test)]
fn in_studio_sandbox() -> bool {
    let thread = std::thread::current();
    let name = thread.name().expect("named Studio test");
    if std::env::var("PEELWELL_STUDIO_TEST").as_deref() == Ok(name) {
        return true;
    }
    let sandbox = tempfile::tempdir().unwrap();
    let home = sandbox.path();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name])
        .env("PEELWELL_STUDIO_TEST", name)
        .env("PEELWELL_STUDIO_HOME", home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("AppData/Roaming"))
        .env("LOCALAPPDATA", home.join("AppData/Local"))
        .env("XDG_RUNTIME_DIR", home)
        .env("PEELWELL_CONTROL_SOCKET", home.join("test.sock"))
        .env("PEELWELL_SIMULATED_PRINTER", "ok")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_STATE_HOME")
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{name}: {status}");
            return false;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("{name} timed out");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

impl Studio {
    pub fn boot() -> Studio {
        #[cfg(test)]
        {
            assert_eq!(
                std::env::var("PEELWELL_STUDIO_TEST").ok().as_deref(),
                std::thread::current().name(),
                "Studio tests require a private home"
            );
            let home = std::path::PathBuf::from(
                std::env::var_os("PEELWELL_STUDIO_HOME").expect("missing private Studio home"),
            );
            assert_eq!(peelwell::dirs::home_dir().as_deref(), Some(home.as_path()));
            for path in [
                peelwell::dirs::config_dir(),
                peelwell::dirs::data_dir(),
                peelwell::dirs::state_dir(),
            ] {
                assert!(
                    path.is_some_and(|p| p.starts_with(&home)),
                    "Studio test storage escaped its sandbox"
                );
            }
            #[cfg(unix)]
            assert_eq!(
                peelwell::control::socket_path(),
                Some(home.join("test.sock"))
            );
        }
        let prefs = crate::settings::Store::load();
        crate::i18n::apply(prefs.settings.language.as_deref());
        let sf = crate::settings_view::Fields::from(&prefs.settings);
        let mut project = Project::demo();
        project
            .assign_variant_ids()
            .expect("sample variants fit the identity range");
        let f = Fields {
            title: TextEdit::new(&project.title),
            brand: TextEdit::new(&project.master.brand),
            footer: TextEdit::new(&project.master.footer),
            width: TextEdit::new(fmt_mm(project.master.width_mm)),
            height: TextEdit::new(fmt_mm(project.master.height_mm)),
            name: TextEdit::new(""),
            detail: TextEdit::new(""),
            quantity: TextEdit::new(""),
            copies: TextEdit::new(""),
            reprint_number: TextEdit::new(""),
            series_prefix: TextEdit::new(""),
            series_suffix: TextEdit::new(""),
            series_start: TextEdit::new(""),
            reconcile: TextEdit::new(""),
            model_query: TextEdit::new(""),
            preset_name: TextEdit::new(""),
            offset_x: TextEdit::new(""),
            offset_y: TextEdit::new(""),
            quality_density: TextEdit::new(""),
            quality_widths: std::array::from_fn(|_| TextEdit::new("")),
            quality_stock: TextEdit::new(""),
            quality_ribbon: TextEdit::new(""),
            profile_note: TextEdit::new(""),
            profile_photo: TextEdit::new(""),
        };
        let density = prefs.settings.density;
        let density_model = printers::named(&prefs.settings.printer_model)
            .map_or(printers::DEFAULT_MODEL, |m| m.name);
        let print_view = match prefs.settings.proof_view {
            crate::settings::ProofView::Artwork => crate::settings::ProofView::Finish,
            view => view,
        };
        let mut s = Studio {
            prefs,
            print_view,
            artwork: artwork::ArtworkView::default(),
            edge_guide: true,
            settings_open: false,
            settings_page: crate::settings_view::Page::default(),
            sf,
            master_inspector: false,
            expired_mapping_edit: TextEdit::new(""),
            order_field_edits: Default::default(),
            business: Default::default(),
            csv_import: None,
            library: crate::library::Library::load(),
            assets: peelwell::assets::Library::load(),
            stock_ui: crate::stock_view::State::default(),
            asset_ui: crate::asset_view::State::default(),
            gallery: Default::default(),
            library_open: true,
            recovery: Default::default(),
            history: history::History::new(&project),
            project,
            layer_panel: false,
            copied_artwork: None,
            #[cfg(feature = "background-removal")]
            background: Default::default(),
            properties: Default::default(),
            canvas: Default::default(),
            pending_send: None,
            queue: queue::Queue::default(),
            print_tiles: Default::default(),
            path: None,
            doc_id: None,
            conflicting_original: None,
            group_draft: None,
            rev: 0,
            saved_rev: 0,
            selected: 0,
            tab: Tab::Artwork,
            f,
            errors: FieldErrors::default(),
            proof_revision: 0,
            proof_context: None,
            proof_mask: None,
            proof_issue_layer: None,
            proof_error: None,
            proof_approval: None,
            statuses: Vec::new(),
            notice: None,
            prompt: None,
            menu: None,
            menu_at: None,
            sample_after_approval: false,
            sample_waiting: None,
            roll_change: None,
            test_check: None,
            supply_change: None,
            lineup: None,
            lineup_designs: Vec::new(),
            quick_label_explained: false,
            label_fonts: crate::font_picker::Picker::default(),
            thumbs: thumbs::Thumbs::default(),
            refinement: Default::default(),
            dot_check: dot_check::DotCheck::default(),
            selected_approval: None,
            printers: Vec::new(),
            printer: None,
            usb_selected: false,
            scanning: false,
            scan_error: None,
            scanned_at: None,
            radio_since: None,
            radio_elapsed: 0,
            radio_token: 0,
            adapter: AdapterView::Unknown,
            link: Link::Unchecked,
            usb_watch: Default::default(),
            density,
            density_model,
            media_profile: None,
            saved_profile: None,
            calibration_page: CalibrationPage::Compare,
            quality_spread: None,
            profile_feedback: String::new(),
            job: None,
            handle: None,
            updates: Default::default(),
            last_title: String::new(),
            conflicts: Default::default(),
            disk_stamp: None,
            generation: 0,
        };
        if s.prefs.settings.remember_printer {
            s.printer = s.prefs.settings.last_printer.clone();
            s.usb_selected = s
                .printer
                .as_deref()
                .is_some_and(|id| printer::usb_id(id) || peelwell::device::printer_port(id));
            // Restore a physical USB selection only after discovery has checked its maker.
            if s.printer.as_deref().is_some_and(printer::physical_usb_id) {
                s.printer = None;
            }
        }
        s.sync_virtual();
        s.load_fields();
        s.refresh_proof();
        s.refresh_statuses();
        s
    }

    /// The first state, with the handle background work reports through, opening the
    /// project named on the command line if there is one.
    pub fn launch(handle: AppHandle<Studio>, open: Option<PathBuf>) -> Studio {
        let mut s = Studio::boot();
        s.prefs.reword_problem();
        s.handle = Some(handle);
        s.check_adapter();
        crate::settings_view::check_updates_on_launch(&mut s);
        let reopen = (s.prefs.settings.launch == crate::settings::Launch::LastDesign)
            .then(|| s.prefs.settings.last_design.clone())
            .flatten()
            .filter(|p| p.is_file());
        if let Some(path) = open.or(reopen) {
            s.open_path(&path);
        } else {
            s.offer_recovery();
            if s.prompt.is_none()
                && s.prefs.path().is_some_and(|p| !p.exists())
                && s.library.designs.is_empty()
            {
                s.change_settings(|st| st.welcome_seen = true);
                s.prompt = Some(Prompt::Welcome(crate::settings_view::WelcomeStep::Printer));
            }
        }
        if let Some(dir) = peelwell::dirs::state_dir() {
            match queue::Queue::restore(dir.join("queue.json")) {
                Ok(q) => {
                    if !q.entries.is_empty() {
                        s.say(Tone::Info, t!("workflow.queue.restored"));
                    }
                    s.queue = q;
                    s.follow_queue_files();
                }
                Err(e) => {
                    s.queue = queue::Queue::unread(dir.join("queue.json"));
                    s.say(Tone::Bad, t!("workflow.queue.load_failed", error = e));
                }
            }
        }
        s
    }

    // ---- Document state ------------------------------------------------------------------

    /// A size or quantity field holds text that isn't a valid value, so the design still has
    /// its previous value and Save is refused until it's corrected.
    pub fn has_invalid_fields(&self) -> bool {
        self.properties.input_error.is_some()
            || self.errors.width.is_some()
            || self.errors.height.is_some()
            || self.errors.quantity.is_some()
    }

    /// Whether the document's content differs from what was last saved. Looking around
    /// (selection, zoom, views, tabs and inspectors) never does; a canvas gesture does only
    /// once it has moved something.
    pub fn dirty(&self) -> bool {
        self.history.differs(self.saved_rev)
            || (self.canvas.active_edit() && !self.history.holds(&self.project))
    }

    pub fn doc_name(&self) -> String {
        match &self.path {
            Some(p) => file_stem(p),
            None => t!("app.document.unsaved_name", title = self.project.title),
        }
    }

    pub fn window_title(&self) -> String {
        if self.gallery.open {
            return t!("app.window_title.new_design").into();
        }
        if self.settings_open {
            return t!("app.window_title.settings").into();
        }
        if self.library_open {
            return t!("app.window_title.projects").into();
        }
        if self.dirty() {
            t!("app.window_title.document_edited", name = self.doc_name())
        } else {
            t!("app.window_title.document", name = self.doc_name())
        }
    }

    /// Called before every frame: keeps the window title in step with the document.
    pub fn sync_title(&mut self, tx: &mut Tx) {
        let title = self.window_title();
        if title != self.last_title {
            tx.set_title(title.clone());
            self.last_title = title;
        }
    }

    pub fn say(&mut self, tone: Tone, text: impl Into<String>) {
        self.notice = Some(Notice {
            filing: None,
            file: None,
            tone,
            text: text.into(),
        });
    }

    pub(super) fn say_unless_warning(&mut self, tone: Tone, text: impl Into<String>) {
        if self
            .notice
            .as_ref()
            .is_none_or(|n| !matches!(n.tone, Tone::Warn | Tone::Bad))
        {
            self.say(tone, text);
        }
    }

    /// A notice about a saved file, with Show in folder.
    pub fn say_saved(&mut self, text: impl Into<String>, file: PathBuf) {
        self.notice = Some(Notice {
            filing: None,
            file: Some(file),
            tone: Tone::Good,
            text: text.into(),
        });
    }

    pub(crate) fn touch(&mut self) {
        self.record_edit(None);
    }

    pub(crate) fn end_typing(&mut self) {
        self.history.end_typing();
    }

    pub(crate) fn touch_text(&mut self, field: &str, boundary: bool) {
        self.record_edit(Some((field, self.selected, boundary)));
    }

    fn record_edit(&mut self, typing: Option<(&str, usize, bool)>) {
        if let Err(error) = self.project.assign_variant_ids() {
            self.say(Tone::Bad, error);
        }
        self.rev += 1;
        self.history.record(
            &self.project,
            self.rev,
            typing,
            self.saved_rev,
            std::time::Instant::now(),
        );
        self.refresh_proof();
    }

    fn replace_project(&mut self, mut project: Project, path: Option<PathBuf>, dirty: bool) {
        self.clear_recovery();
        self.queue.cancel_review();
        self.gallery = Default::default();
        // A confirmation shown for the previous document must never send this one's proof.
        self.prompt = None;
        self.menu = None;
        self.label_fonts.close();
        self.pending_send = None;
        self.master_inspector = self.prefs.settings.open_scope == crate::settings::Scope::Master;
        self.csv_import = None;
        self.business = Default::default();
        self.library.has_workspace = true;
        self.library_open = false;
        self.tab = Tab::Artwork;
        self.doc_id = None;
        self.conflicting_original = None;
        self.group_draft = None;
        // Establish row identities before capturing history so undo across a save or an
        // approval keeps each row attached to its frozen proof.
        if let Err(error) = project.assign_variant_ids() {
            self.say(Tone::Bad, error);
        }
        self.history = history::History::new(&project);
        self.canvas = Default::default();
        self.layer_panel = false;
        self.properties = Default::default();
        self.refinement.open = false;
        self.project = project;
        self.path = path;
        self.refresh_stock_usage();
        self.generation += 1;
        self.rev += 1;
        self.saved_rev = if dirty { u64::MAX } else { self.history.id() };
        self.selected = 0;
        self.errors = FieldErrors::default();
        self.selected_approval = self.project.approvals.last().map(|a| a.id);
        self.load_fields();
        self.refresh_proof();
        self.refresh_statuses();
        self.reset_copies();
    }

    pub fn load_fields(&mut self) {
        self.sync_layer_fields();
        let m = &self.project.master;
        reset(&mut self.f.title, &self.project.title);
        reset(&mut self.f.brand, &m.brand);
        reset(&mut self.f.footer, &m.footer);
        reset(&mut self.f.width, &fmt_mm(m.width_mm));
        reset(&mut self.f.height, &fmt_mm(m.height_mm));
        self.load_variant_fields();
    }

    fn load_variant_fields(&mut self) {
        self.order_field_edits.clear();
        if let Some(v) = self.project.variants.get(self.selected) {
            for key in self.project.variants.iter().flat_map(|v| v.fields.keys()) {
                self.order_field_edits
                    .entry(key.clone())
                    .or_insert_with(|| TextEdit::new(v.fields.get(key).map_or("", String::as_str)));
            }
            let (name, detail, qty) = (v.name.clone(), v.detail.clone(), v.quantity.to_string());
            reset(&mut self.f.name, &name);
            reset(&mut self.f.detail, &detail);
            reset(&mut self.f.quantity, &qty);
        }
        self.errors.quantity = None;
    }

    // ---- Proof -------------------------------------------------------------------------------

    pub fn refresh_proof(&mut self) {
        self.proof_revision += 1;
        if self.proof_view().dots() {
            self.print_view = self.proof_view();
        }
        self.proof_approval = None;
        self.proof_issue_layer = None;
        self.proof_context = None;
        let Some(variant) = self.project.variants.get(self.selected) else {
            self.proof_mask = None;
            self.proof_error = Some(t!("app.proof.no_variant").into());
            return;
        };
        let context = peelwell::fields::Context::now(variant);
        match self.project.editing_proof_at(self.selected, &context) {
            Ok(peelwell::EditingProof {
                mask,
                layer,
                reason,
            }) => {
                if !self.proof_view().dots() || self.proof_mask.as_ref() != Some(&mask) {
                    self.print_tiles.get_mut().clear();
                }
                if reason.is_none() {
                    self.proof_approval = self.matching_approval(&mask, &context);
                }
                self.proof_issue_layer = layer;
                self.proof_error = reason;
                self.proof_context = Some(context);
                self.proof_mask = Some(mask);
                if !self.proof_view().dots() {
                    self.request_artwork();
                }
            }
            Err(e) => {
                self.proof_mask = None;
                self.proof_error = Some(e);
            }
        }
    }

    /// The selected variant's latest approval, if it still matches the design exactly.
    fn matching_approval(&self, mask: &Mask, context: &peelwell::fields::Context) -> Option<u64> {
        self.project
            .matching_preview(self.selected, context, mask)
            .map(|a| a.id)
    }

    pub(crate) fn refresh_variant_status(&mut self) {
        // refresh_statuses constructs these in approval order; an edit cannot add proofs.
        for (a, (_, status)) in self.project.approvals.iter().zip(&mut self.statuses) {
            match self.project.variant_of(a) {
                None => *status = ApprovalStatus::Missing,
                Some(i) if i == self.selected => {
                    *status = if self.proof_approval == Some(a.original_id()) {
                        ApprovalStatus::Current
                    } else {
                        ApprovalStatus::Superseded
                    };
                }
                _ => {}
            }
        }
    }

    pub fn refresh_statuses(&mut self) {
        let p = &self.project;
        let current = p.current_approvals();
        self.statuses = p
            .approvals
            .iter()
            .map(|a| {
                let status = match p.variant_of(a) {
                    None => ApprovalStatus::Missing,
                    Some(i) if current[i] == Some(a.original_id()) => ApprovalStatus::Current,
                    Some(_) => ApprovalStatus::Superseded,
                };
                (a.id, status)
            })
            .collect();
    }

    pub fn status_of(&self, id: u64) -> ApprovalStatus {
        self.statuses
            .iter()
            .find(|(i, _)| *i == id)
            .map_or(ApprovalStatus::Superseded, |(_, s)| *s)
    }

    /// Index of approval `id` in `project.approvals`.
    pub fn approval_ix(&self, id: u64) -> Option<usize> {
        self.project.approvals.iter().position(|a| a.id == id)
    }

    /// Approvals Press can start a run from now; the Press tab's badge and its panel both show
    /// this count.
    pub fn ready_count(&self) -> usize {
        self.project
            .approvals
            .iter()
            .filter(|a| self.proof_ready(a, 1).is_ok())
            .count()
    }

    /// Runs with labels sent but not yet counted, outside the job printing now. They wait for
    /// the user to record a count, so they aren't ready to print.
    pub fn awaiting_count(&self) -> usize {
        self.project
            .approvals
            .iter()
            .filter(|a| {
                a.unconfirmed() > 0 && self.job.as_ref().is_none_or(|job| job.approval != a.id)
            })
            .count()
    }

    /// Labels sent to a printer that it never confirmed.
    pub fn unconfirmed_of(&self, id: u64) -> u32 {
        self.approval_ix(id).map_or(0, |i| {
            let a = &self.project.approvals[i];
            a.unconfirmed()
        })
    }

    /// Labels still to print for the approved quantity.
    pub fn remaining_of(&self, id: u64) -> u32 {
        self.approval_ix(id).map_or(0, |i| {
            let a = &self.project.approvals[i];
            a.remaining()
        })
    }

    pub fn open_tab(&mut self, tab: Tab) {
        self.switch_tab(tab, true);
    }

    fn switch_tab(&mut self, tab: Tab, check_hardware: bool) {
        let f = self.features();
        let tab = match tab {
            Tab::Order if !f.order => Tab::Artwork,
            Tab::History if !f.history => Tab::Artwork,
            other => other,
        };
        self.library_open = false;
        self.settings_open = false;
        if matches!(tab, Tab::Press | Tab::Order) {
            self.refresh_stock_usage();
        }
        if tab == self.tab {
            return;
        }
        self.menu = None;
        self.tab = tab;
        if tab == Tab::Press {
            self.refresh_statuses();
            self.refresh_lineup();
            if !check_hardware {
                return;
            }
            self.check_adapter();
            if self.prefs.settings.scan_on_press
                && self.printers.is_empty()
                && !self.scanning
                && self.job.is_none()
            {
                self.scan();
            }
        }
    }

    /// The Design workspace, with its variant rail, is on screen.
    pub fn design_shown(&self) -> bool {
        !self.gallery.open
            && !self.settings_open
            && !self.library_open
            && match self.tab {
                Tab::Artwork => true,
                Tab::Order => !self.features().order,
                Tab::History => !self.features().history,
                Tab::Press => false,
            }
    }

    /// The selected variant is on screen: in Design, or in Order's list and inspector while
    /// no CSV import is being reviewed. Actions on it (approving it) are offered only then.
    pub fn selected_variant_shown(&self) -> bool {
        self.design_shown()
            || (!self.gallery.open
                && !self.settings_open
                && !self.library_open
                && self.tab == Tab::Order
                && self.csv_import.is_none())
    }

    /// Counts documents opened in this window. Caches of a document's frozen approvals key on
    /// it, since approval numbers restart in every document.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn experimental(&self) -> bool {
        self.prefs.settings.experimental
    }

    pub fn features(&self) -> crate::settings::Features {
        self.prefs.settings.features
    }

    /// The canvas shows black on white: chosen, or because finishes are turned off.
    pub fn plain_proof(&self) -> bool {
        self.proof_view() == crate::settings::ProofView::Plain || !self.features().finishes
    }
}

/// The printer id a scripted, headless verification run can use in place of hardware.
pub const SIMULATED_PRINTER: &str = "simulated-m3";

/// The virtual printer: it saves what a printer would receive as an image. Nothing is sent.
pub const VIRTUAL_PRINTER: &str = "virtual";

/// Where the virtual printer saves its images.
pub fn virtual_prints_dir() -> Option<PathBuf> {
    peelwell::dirs::data_dir().map(|d| d.join("virtual-prints"))
}

mod artwork;
mod dot_check;
mod print_pixels;
mod production;
mod refinement;
mod sync;
mod thumbs;
pub(crate) use thumbs::RAIL_PITCH;
pub(crate) use thumbs::shrink;

pub mod printer;

pub(crate) mod approval;
pub mod bridge;
mod calibration;
#[cfg(unix)]
mod canvas_control;
#[cfg(unix)]
mod document_control;
mod documents;
mod editing;
mod history;
pub(crate) mod lineup;
pub(crate) mod media;
pub mod order_approval;
pub(crate) mod print;
pub mod queue;
mod recovery;
pub(crate) mod roll_change;
pub(crate) mod supply_change;
pub use print::RollSize;
pub use printer::{AdapterView, Link, Next};
pub(crate) use recovery::install_panic_report;
