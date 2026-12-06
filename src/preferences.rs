//! Persisted preferences shared by the window and other entry points.
use crate::{Layout, Ribbon, Stock, labels::Custom, printers};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
const SETTINGS_VERSION: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Launch {
    /// Open on the projects library.
    #[default]
    Library,
    /// Reopen the design that was open last, if its file is still there.
    LastDesign,
}

/// Whether the windows are drawn dark or light.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// Follow the desktop's light or dark preference, live.
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    /// Whether to draw dark, given whether the desktop prefers dark.
    pub fn dark(self, system_dark: bool) -> bool {
        match self {
            Appearance::System => system_dark,
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectOrder {
    /// Pinned first, then the project used most recently.
    #[default]
    Recent,
    /// Pinned first, then alphabetical.
    Name,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Millimetres,
    Inches,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Variant,
    Master,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofView {
    /// The artwork as designed: smooth, from the original text, vectors and pictures, in the
    /// stock and ribbon colours.
    Artwork,
    /// The printed dots in the chosen stock and ribbon colours.
    #[default]
    Finish,
    /// Black dots on white, for inspecting fine detail.
    Plain,
}

impl ProofView {
    /// Whether the canvas shows the printed dots rather than the artwork.
    pub fn dots(self) -> bool {
        self != ProofView::Artwork
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportName {
    #[default]
    Variant,
    DesignAndVariant,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunCopies {
    /// Every label still to print for the proof.
    #[default]
    Remaining,
    /// One label, to check alignment first.
    One,
}

/// Parts of the app someone may not want in their everyday flow. Turning one off hides it;
/// nothing it recorded is deleted, and turning it back on shows it again.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Features {
    /// The Order workspace and CSV import.
    pub order: bool,
    /// The History workspace with saved versions.
    pub history: bool,
    /// The asset library.
    pub assets: bool,
    /// Stock and ribbon colours, for thermal-transfer labels. Off shows black dots on white.
    pub finishes: bool,
    /// Press's "Print one sample" step before the batch.
    pub sample_step: bool,
}

impl Default for Features {
    fn default() -> Self {
        Features {
            order: true,
            history: true,
            assets: true,
            finishes: true,
            sample_step: true,
        }
    }
}

/// What a new design starts with. Existing designs keep their own values.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelDefaults {
    pub width_mm: f32,
    pub height_mm: f32,
    pub stock: Stock,
    pub ribbon: Ribbon,
    pub layout: Layout,
    pub brand: String,
    pub quantity: u32,
}

impl Default for LabelDefaults {
    fn default() -> Self {
        Self {
            width_mm: 40.0,
            height_mm: 20.0,
            stock: Stock::White,
            ribbon: Ribbon::Black,
            layout: Layout::SolidHeader,
            brand: "YOUR BRAND".into(),
            quantity: 1,
        }
    }
}

/// The USB printer last verified, so Peelwell can find it and check it by itself after a restart
/// or a replug. Only a printer that matches it, and whose check reports the same model and
/// printhead, is trusted without the person pressing Verify.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct RememberedUsb {
    pub usb: crate::device::UsbFingerprint,
    pub model: String,
    pub head_dots: u32,
}

impl RememberedUsb {
    fn valid(&self) -> bool {
        self.usb.valid() && printers::named(&self.model).is_some() && self.head_dots > 0
    }
}

/// The operator's inspection of the first label from a new print routine.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleCheck {
    #[default]
    Needed,
    Printed,
    Accepted,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u8,
    // Library and startup
    pub appearance: Appearance,
    /// The interface language's id (`de`, `ja`), or `None` to follow the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub launch: Launch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usual_product: Option<String>,
    pub welcome_seen: bool,
    pub last_design: Option<PathBuf>,
    pub project_order: ProjectOrder,
    pub show_samples: bool,
    /// Look for a newer release when the window opens. Off until the owner turns it on; it
    /// only ever reports, never installs.
    pub check_updates_on_launch: bool,
    // Units and new labels
    pub units: Units,
    pub label: LabelDefaults,
    // Workspace
    pub open_scope: Scope,
    /// The arrow-key and stepper step for label sizes, in millimetres.
    pub size_step_mm: f32,
    pub proof_view: ProofView,
    // Files and export
    pub design_folder: Option<PathBuf>,
    pub export_name: ExportName,
    // Printing
    /// The printer model new designs are laid out for.
    pub printer_model: String,
    /// Offer models whose print routine is chosen at connection, and media other than gap labels.
    pub experimental: bool,
    /// Label sizes the user saved to the label library.
    pub labels: Vec<Custom>,
    /// Offer a virtual printer that saves what a printer would receive as an image.
    pub virtual_printer: bool,
    pub features: Features,
    /// Print density for the default printer model; other models start at their own default.
    pub density: u8,
    pub offsets: std::collections::BTreeMap<String, crate::profiles::Offset>,
    pub scan_on_press: bool,
    pub remember_printer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_usb_ids: Option<[u16; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_usb_printer: Option<RememberedUsb>,
    /// First samples, indexed by the verified printer model and print routine.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub routine_samples:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, SampleCheck>>,
    pub last_printer: Option<String>,
    /// The remembered printer's advertised name, for showing it before a scan.
    pub last_printer_name: Option<String>,
    /// When and what the last successful connection check reported, as shown to the user.
    pub last_verified: Option<String>,
    /// When that check happened, as Unix seconds.
    pub last_verified_at: Option<u64>,
    pub run_copies: RunCopies,
    /// The owner's own designs Press offers to print when lining up a new roll, instead of a
    /// test label of the job. The first one whose current proof matches the job's printer
    /// and label size is used. Absolute paths to design files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lineup_designs: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            appearance: Appearance::System,
            language: None,
            launch: Launch::Library,
            usual_product: None,
            welcome_seen: false,
            last_design: None,
            project_order: ProjectOrder::Recent,
            show_samples: true,
            check_updates_on_launch: false,
            units: Units::Millimetres,
            label: LabelDefaults::default(),
            open_scope: Scope::Variant,
            size_step_mm: 0.5,
            proof_view: ProofView::Finish,
            design_folder: None,
            export_name: ExportName::Variant,
            printer_model: printers::DEFAULT_MODEL.into(),
            experimental: false,
            labels: Vec::new(),
            virtual_printer: false,
            features: Features::default(),
            density: 3,
            offsets: Default::default(),
            scan_on_press: false,
            remember_printer: true,
            verified_usb_ids: None,
            last_usb_printer: None,
            routine_samples: Default::default(),
            last_printer: None,
            last_printer_name: None,
            last_verified: None,
            last_verified_at: None,
            run_copies: RunCopies::Remaining,
            lineup_designs: Vec::new(),
        }
    }
}

pub const SIZE_STEPS: [f32; 3] = [0.1, 0.5, 1.0];

/// Use the same language manifest as the window without linking the translated messages
/// into programs that only read preferences.
fn known_language(id: &str) -> bool {
    #[derive(Deserialize)]
    struct Language {
        id: String,
    }
    #[derive(Deserialize)]
    struct Manifest {
        locales: Vec<Language>,
    }

    static LANGUAGES: std::sync::LazyLock<Manifest> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../i18n/locales.json"))
            .expect("the language manifest is checked at build time")
    });
    LANGUAGES.locales.iter().any(|lang| lang.id == id)
}

impl Settings {
    pub fn choose_model(&mut self, model: crate::printers::Model) {
        if self.printer_model != model.name {
            self.usual_product = None;
        }
        self.printer_model = model.name.into();
        self.density = model.density_default;
    }

    /// Workspace preferences that may be restored without opting in to a device or granting file access.
    pub fn apply_workspace_preferences(&mut self, source: Self) {
        self.appearance = source.appearance;
        self.language = source.language;
        self.launch = source.launch;
        self.project_order = source.project_order;
        self.show_samples = source.show_samples;
        self.units = source.units;
        self.label = source.label;
        self.open_scope = source.open_scope;
        self.size_step_mm = source.size_step_mm;
        self.proof_view = source.proof_view;
        self.export_name = source.export_name;
        self.usual_product = source.usual_product;
        self.features = Features {
            sample_step: self.features.sample_step,
            ..source.features
        };
    }

    /// Replaces anything out of range with its default, so a hand-edited or older file can't
    /// put the app into an invalid state.
    pub fn sanitised(mut self) -> Self {
        let d = Settings::default();
        let size_ok = crate::units::label_side_ok;
        if !size_ok(self.label.width_mm) {
            self.label.width_mm = d.label.width_mm;
        }
        if !size_ok(self.label.height_mm) {
            self.label.height_mm = d.label.height_mm;
        }
        if crate::model::validate_text(
            crate::diag!("names.template_field.brand"),
            &self.label.brand,
            Some(crate::k!("validation.brand_empty")),
        )
        .is_err()
        {
            self.label.brand = d.label.brand;
        }
        if !crate::units::QUANTITY.contains(&self.label.quantity) {
            self.label.quantity = d.label.quantity;
        }
        if !SIZE_STEPS.contains(&self.size_step_mm) {
            self.size_step_mm = d.size_step_mm;
        }
        // An unknown model, or an experimental one after the opt-in was turned off, falls back.
        match printers::named(&self.printer_model).filter(|m| m.printable(self.experimental)) {
            Some(m) => {
                self.printer_model = m.name.to_string();
                if !(m.density_min..=m.density_max).contains(&self.density) {
                    self.density = m.density_default;
                }
            }
            None => {
                // The density belonged to the model that's no longer usable.
                self.printer_model = d.printer_model;
                self.density = d.density;
            }
        }
        if self
            .language
            .as_deref()
            .is_some_and(|id| !known_language(id))
        {
            self.language = None;
        }
        self.labels.retain(Custom::valid);
        self.labels.truncate(crate::units::MAX_SAVED_SIZES);
        if self
            .last_printer
            .as_ref()
            .is_some_and(|p| p.is_empty() || p.len() > crate::units::PRINTER_ID_BYTES)
        {
            self.last_printer = None;
        }
        if self.last_usb_printer.as_ref().is_some_and(|r| !r.valid()) {
            self.last_usb_printer = None;
        }
        let mut seen = std::collections::BTreeSet::new();
        self.lineup_designs
            .retain(|path| path.is_absolute() && seen.insert(path.clone()));
        self.lineup_designs
            .truncate(crate::units::MAX_LINEUP_DESIGNS);
        self.version = SETTINGS_VERSION;
        self
    }
}

/// Why the settings file couldn't be read.
#[derive(Debug)]
pub enum Unreadable {
    TooLarge,
    /// A newer Peelwell wrote it.
    Newer,
    Invalid(String),
    Io(String),
}

impl From<io::Error> for Unreadable {
    fn from(e: io::Error) -> Self {
        Unreadable::Io(e.to_string())
    }
}

impl From<serde_json::Error> for Unreadable {
    fn from(e: serde_json::Error) -> Self {
        Unreadable::Invalid(e.to_string())
    }
}

/// An unknown display choice can use its default for this session. Other kinds of
/// settings, especially production settings, still use their ordinary strict parser.
struct DisplayChoice<T>(Option<T>);

impl<T: Default> Default for DisplayChoice<T> {
    fn default() -> Self {
        Self(Some(T::default()))
    }
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for DisplayChoice<T> {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let value = String::deserialize(input)?;
        let value = serde::de::value::StringDeserializer::<D::Error>::new(value);
        Ok(Self(T::deserialize(value).ok()))
    }
}

impl<T> DisplayChoice<T> {
    fn apply(self, field: &'static str, value: &mut T, unknown: &mut Vec<&'static str>) {
        match self.0 {
            Some(choice) => *value = choice,
            None => unknown.push(field),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StoredPreferences {
    appearance: DisplayChoice<Appearance>,
    project_order: DisplayChoice<ProjectOrder>,
    units: DisplayChoice<Units>,
    open_scope: DisplayChoice<Scope>,
    proof_view: DisplayChoice<ProofView>,
    #[serde(flatten)]
    settings: Settings,
}

pub struct Loaded {
    pub settings: Settings,
    pub unknown_display: Vec<&'static str>,
}

pub fn read(path: &Path) -> Result<Option<Settings>, Unreadable> {
    read_with_status(path).map(|loaded| loaded.map(|item| item.settings))
}

pub fn read_with_status(path: &Path) -> Result<Option<Loaded>, Unreadable> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let bytes = crate::dirs::read_bounded(
        file,
        crate::units::PREFERENCES_BYTES,
        "Settings exceed the file size limit.",
    )
    .map_err(|err| {
        if err.kind() == io::ErrorKind::InvalidData {
            Unreadable::TooLarge
        } else {
            err.into()
        }
    })?;
    #[derive(Deserialize)]
    struct Header {
        #[serde(default)]
        version: u64,
    }
    let header: Header = serde_json::from_slice(&bytes)?;
    if header.version > u64::from(SETTINGS_VERSION) {
        return Err(Unreadable::Newer);
    }
    let stored: StoredPreferences = serde_json::from_slice(&bytes)?;
    let mut settings = stored.settings;
    let mut unknown_display = Vec::new();
    stored
        .appearance
        .apply("appearance", &mut settings.appearance, &mut unknown_display);
    stored.project_order.apply(
        "project_order",
        &mut settings.project_order,
        &mut unknown_display,
    );
    stored
        .units
        .apply("units", &mut settings.units, &mut unknown_display);
    stored
        .open_scope
        .apply("open_scope", &mut settings.open_scope, &mut unknown_display);
    stored
        .proof_view
        .apply("proof_view", &mut settings.proof_view, &mut unknown_display);
    Ok(Some(Loaded {
        settings: settings.sanitised(),
        unknown_display,
    }))
}

#[cfg(test)]
mod format_tests {
    use super::*;

    #[test]
    fn future_version_takes_precedence_over_unknown_field_shapes() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("settings.json");
        fs::write(&file, br#"{"version":2,"density":{}}"#).unwrap();
        assert!(matches!(read(&file), Err(Unreadable::Newer)));
        fs::write(&file, br#"{"version":1,"density":{}}"#).unwrap();
        assert!(matches!(read(&file), Err(Unreadable::Invalid(_))));
    }

    #[test]
    fn the_remembered_usb_printer_loads_from_older_files_and_drops_bad_values() {
        let old: Settings =
            serde_json::from_str(r#"{"version":1,"last_printer":"/dev/ttyACM0"}"#).unwrap();
        assert_eq!(old.sanitised().last_usb_printer, None);

        let remembered = RememberedUsb {
            usb: crate::device::UsbFingerprint {
                ids: [0x3513, 0x0002],
                serial: Some("M3-TEST0001".into()),
                port: Some("1-2".into()),
            },
            model: "M3".into(),
            head_dots: 576,
        };
        let saved = Settings {
            last_usb_printer: Some(remembered.clone()),
            ..Settings::default()
        };
        let text = serde_json::to_string(&saved).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.sanitised().last_usb_printer, Some(remembered.clone()));

        for broken in [
            RememberedUsb {
                model: "Not a printer".into(),
                ..remembered.clone()
            },
            RememberedUsb {
                head_dots: 0,
                ..remembered.clone()
            },
            RememberedUsb {
                usb: crate::device::UsbFingerprint {
                    serial: Some("x".repeat(crate::units::USB_DESCRIPTOR_BYTES + 1)),
                    ..remembered.usb.clone()
                },
                ..remembered.clone()
            },
        ] {
            let settings = Settings {
                last_usb_printer: Some(broken),
                ..Settings::default()
            };
            assert_eq!(settings.sanitised().last_usb_printer, None);
        }
    }
}
