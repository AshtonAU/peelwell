mod misprint;
mod quantity;
mod run;
pub use misprint::Misprint;
pub use quantity::QuantityChange;
use run::Receipt;
pub use run::{DiskChange, Revision, TransferWriter};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::{Layer, LayerKind, Mask};
use serde_json::Value;

use crate::units::{MAX_DOCUMENT_BYTES, MAX_LOGO_DOTS, MAX_LOGO_SIDE};
const LEGACY_VERSION: u16 = 1;
const CANVAS_VERSION: u16 = 2;
const DATA_VERSION: u16 = 3;
const SERIES_VERSION: u16 = 4;
const PRINTED_VERSION: u16 = 5;
pub(crate) const COUNTER_VERSION: u16 = 6;
/// Table layers and Speed approvals. An earlier release can't read a table and would print a
/// Speed proof in its printer's default mode, so a file holding either says so.
const TABLE_SPEED_VERSION: u16 = 7;
const PRODUCT_VERSION: u16 = 8;
const WORKFLOW_VERSION: u16 = 9;
const SHARED_TYPE_VERSION: u16 = 10;
const RENDERER_VERSION: u16 = 11;
const QUALITY_VERSION: u16 = 12;
/// Type fitted to its printed dots and inverted boxes kept to their backing. An earlier
/// release would draw both differently.
const BOX_RULES_VERSION: u16 = 13;

const RUN_INCOMPLETE: &str = "Finish the existing run before repeating it.";
const EXTRA_RUN_UNCOUNTED: &str = "Count outstanding labels first.";
const DESTINATION_CHANGED: &str = "The destination already exists or changed since it was opened. Reopen the latest project, or save to a new filename.";
const EXTRA_RUN_MISMATCH: &str = "Extra copies differ from their original proof.";
const DUPLICATE_VERSION: &str = "The latest version already contains this artwork.";
const INVALID_TOTALS: &str = "Invalid approval or production totals.";

/// How a printer runs one job, frozen with the proof when it's approved. Speed is
/// experimental: it needs the user's opt-in, and the printer itself must say it has the mode
/// before each job.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintMode {
    #[default]
    Quality,
    Speed,
}

impl PrintMode {
    pub fn name(self) -> &'static str {
        match self {
            PrintMode::Quality => "Quality",
            PrintMode::Speed => "Speed",
        }
    }

    /// Whether a proof for `model` may be approved or printed in this mode.
    pub fn check(self, model: &crate::printers::Model, experimental: bool) -> Result<(), String> {
        if self == PrintMode::Speed {
            if !experimental {
                return Err(
                    "Speed is experimental. Allow experimental printers in Settings to use it."
                        .into(),
                );
            }
            if !model.offers_speed() {
                return Err(format!(
                    "The {} has no per-job speed mode.",
                    crate::printers::display_name(model.name)
                ));
            }
        }
        Ok(())
    }

    fn is_quality(&self) -> bool {
        *self == PrintMode::Quality
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    SolidHeader,
    OpenHeader,
}

impl Layout {
    pub const ALL: [Self; 2] = [Self::SolidHeader, Self::OpenHeader];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<crate::calibration::Sample>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "crate::fields::Counter::is_default")]
    pub counter: crate::fields::Counter,
    /// Assigned on first approval; never recycled after a variant is deleted.
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub stock: Stock,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_product: Option<crate::stock::Selection>,
    #[serde(default)]
    pub ribbon: Ribbon,
    pub name: String,
    pub detail: String,
    pub quantity: u32,
}

/// A self-contained, row-aligned monochrome logo. A set bit means ink.
/// Each row begins on a byte boundary, with its leftmost dot in bit 7.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Logo {
    pub width: u32,
    pub height: u32,
    #[serde(with = "crate::raster::byte_string")]
    pub bits: std::sync::Arc<[u8]>,
}

impl Logo {
    pub(crate) fn size_ok(w: u32, h: u32) -> bool {
        w > 0
            && h > 0
            && w <= MAX_LOGO_SIDE
            && h <= MAX_LOGO_SIDE
            && w.saturating_mul(h) <= MAX_LOGO_DOTS
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if !Self::size_ok(self.width, self.height)
            || self.bits.len() != self.width.div_ceil(8) as usize * self.height as usize
        {
            return Err(crate::diag!("validation.logo").into());
        }
        Ok(())
    }

    pub fn ink(&self, x: u32, y: u32) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let byte = self.bits[(y * self.width.div_ceil(8) + x / 8) as usize];
        byte & (0x80 >> (x % 8)) != 0
    }

    pub fn from_bytes(data: &[u8], threshold: u8, invert: bool) -> Result<Self, String> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("Cannot read logo: {e}"))?;
        let (w, h) = (reader.info().width, reader.info().height);
        if !Self::size_ok(w, h) {
            return Err(crate::diag!("validation.logo_limit").into());
        }
        let size = reader
            .output_buffer_size()
            .ok_or(crate::diag!("validation.logo_limit"))?;
        let mut decoded = vec![0; size];
        let frame = reader
            .next_frame(&mut decoded)
            .map_err(|e| format!("Bad PNG: {e}"))?;
        Self::from_pixels(
            w,
            h,
            &decoded[..frame.buffer_size()],
            frame.color_type.samples(),
            threshold,
            invert,
        )
    }

    pub(crate) fn from_pixels(
        w: u32,
        h: u32,
        pixels: &[u8],
        channels: usize,
        threshold: u8,
        invert: bool,
    ) -> Result<Self, String> {
        if !Self::size_ok(w, h)
            || !(1..=4).contains(&channels)
            || pixels.len() != (w * h) as usize * channels
        {
            return Err(crate::diag!("validation.logo").into());
        }
        let stride = w.div_ceil(8);
        let mut bits = vec![0; (stride * h) as usize];
        for (i, p) in pixels.chunks_exact(channels).enumerate() {
            let (r, g, b, a) = match p {
                [g] => (*g, *g, *g, 255),
                [g, a] => (*g, *g, *g, *a),
                [r, g, b] => (*r, *g, *b, 255),
                [r, g, b, a] => (*r, *g, *b, *a),
                _ => return Err("Unsupported logo colour format.".into()),
            };
            let luma = (54 * r as u32 + 183 * g as u32 + 19 * b as u32) / 256;
            if (luma * (a as u32) + 255 * (255 - a as u32) < u32::from(threshold) * 255) != invert {
                let x = i as u32 % w;
                crate::raster::set_dot(&mut bits, stride, x, i as u32 / w, true);
            }
        }
        Ok(Self {
            width: w,
            height: h,
            bits: bits.into(),
        })
    }
}

/// Missing on disk means the drawing rules used before version 11.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RendererRevision {
    #[default]
    Original,
    Crisp,
}

impl RendererRevision {
    fn original(&self) -> bool {
        *self == Self::Original
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Master {
    #[serde(default, skip_serializing_if = "RendererRevision::original")]
    pub renderer: RendererRevision,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dynamic_fields: bool,
    #[serde(default, with = "crate::arrange::stack")]
    pub layers: Vec<Layer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<Vec<Value>>,
    pub width_mm: f32,
    pub height_mm: f32,
    pub dpi: u16,
    pub layout: Layout,
    pub brand: String,
    pub footer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<Logo>,
    /// The greyscale picture `logo` was made from and how, so it can be made again. Logos
    /// from before Peelwell kept sources have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_source: Option<crate::ImageSource>,
    /// The printer model this design is laid out for. Files from before Peelwell supported
    /// other models have none and are M3 designs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer: Option<String>,
    /// The label media; gap labels when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<Media>,
    /// The font family of the built-in layout's brand, name, detail and footer. Empty is
    /// [`crate::fonts::DEFAULT_FAMILY`], as every design drew before it could be chosen.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label_font: String,
}

/// The kind of label roll, as the printer is told it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Media {
    #[default]
    Gap,
    BlackMark,
    Continuous,
    Transparent,
}

impl Media {
    pub fn allowed(self, experimental: bool) -> bool {
        self == Self::Gap || experimental
    }

    pub fn stored(self) -> Option<Self> {
        (self != Self::Gap).then_some(self)
    }

    pub const ALL: [Media; 4] = [
        Media::Gap,
        Media::BlackMark,
        Media::Continuous,
        Media::Transparent,
    ];

    /// The label type number sent with a print job.
    pub fn label_type(self) -> u8 {
        match self {
            Media::Gap => 1,
            Media::BlackMark => 2,
            Media::Continuous => 3,
            Media::Transparent => 5,
        }
    }

    /// A short name for tables and choices.
    pub fn short_name(self) -> &'static str {
        match self {
            Media::Gap => "gap",
            Media::BlackMark => "black mark",
            Media::Continuous => "continuous",
            Media::Transparent => "transparent",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Media::Gap => "Labels with gaps",
            Media::BlackMark => "Black-mark labels",
            Media::Continuous => "Continuous tape",
            Media::Transparent => "Transparent labels",
        }
    }
}

impl Master {
    pub fn unconverted(&self) -> &[serde_json::Value] {
        self.imported.as_deref().unwrap_or_default()
    }

    /// The printer model the design targets, by name.
    pub fn printer_name(&self) -> &str {
        crate::printers::legacy_name(self.printer.as_deref(), self.dpi)
    }

    pub fn printer_model(&self) -> Option<crate::printers::Model> {
        crate::printers::named(self.printer_name())
    }

    pub fn media(&self) -> Media {
        self.media.unwrap_or_default()
    }

    /// Lays the design out for another printer: the dpi follows the model and every layer is
    /// rescaled so the artwork keeps its physical size. Approvals are unaffected; they keep the
    /// mask they were approved with.
    pub fn retarget(&mut self, model: &crate::printers::Model) -> Result<(), String> {
        if self.dpi != model.dpi {
            let mut next = self.clone();
            next.dpi = model.dpi;
            for layer in &mut next.layers {
                layer.rescale(self.dpi, model.dpi)?;
            }
            next.refresh_logo()?;
            *self = next;
        }
        self.printer = Some(model.name.to_string());
        Ok(())
    }

    pub(crate) fn visit_font_faces(&self, mut add: impl FnMut(&str, u16, bool)) {
        if self.built_in_layout() {
            add(&self.label_font, crate::fonts::REGULAR, false);
            add(&self.label_font, crate::fonts::BOLD, false);
        }
        for layer in self.layers.iter().filter(|l| !l.hidden) {
            if matches!(layer.kind, LayerKind::Code { readable: true, .. }) {
                add(&self.label_font, crate::fonts::REGULAR, false);
            }
            if let LayerKind::Text {
                bold,
                weight,
                italic,
                font,
                ..
            } = &layer.kind
            {
                add(font, crate::text_weight(*bold, *weight), *italic);
            }
            if let LayerKind::Table { table } = &layer.kind {
                for (font, weight, italic) in table.faces(self.dpi) {
                    add(&font, weight, italic);
                }
            }
        }
    }

    /// Every font family the design draws with, the built-in layout's first, each once. An
    /// empty name stands for the default family.
    pub fn font_families(&self) -> Vec<&str> {
        let mut families: Vec<&str> = Vec::new();
        let layout = self.built_in_layout().then_some(self.label_font.as_str());
        let layers = self
            .layers
            .iter()
            .filter(|l| !l.hidden)
            .flat_map(|l| match &l.kind {
                crate::LayerKind::Text { font, .. } => vec![font.as_str()],
                crate::LayerKind::Code {
                    code,
                    readable: true,
                    ..
                } if code.supports_caption() => vec![self.label_font.as_str()],
                crate::LayerKind::Table { table } => table.families(),
                _ => Vec::new(),
            });
        for family in layout.into_iter().chain(layers) {
            if !families.iter().any(|f| f.eq_ignore_ascii_case(family)) {
                families.push(family);
            }
        }
        families
    }

    /// The families the design names that aren't bundled or installed here, so their text
    /// draws in the default family instead.
    pub fn missing_fonts(&self) -> Vec<String> {
        let mut missing = Vec::<String>::new();
        self.visit_font_faces(|family, weight, italic| {
            if crate::fonts::face(family, weight, italic).fallback
                && !missing.iter().any(|f| f.eq_ignore_ascii_case(family))
            {
                missing.push(family.to_owned());
            }
        });
        missing
    }

    /// A sentence naming the missing families and their stand-in, or `None` when every
    /// family is here.
    pub fn missing_fonts_warning(&self) -> Option<String> {
        let missing = self.missing_fonts();
        let names = match missing.as_slice() {
            [] => return None,
            [one] => format!("The font {one} isn't installed, so its text"),
            [first @ .., last] => format!(
                "The fonts {} and {last} aren't installed, so their text",
                first.join(", ")
            ),
        };
        Some(format!(
            "{names} is drawn in {}.",
            crate::fonts::DEFAULT_FAMILY
        ))
    }

    fn uses_knockout_spread(&self) -> bool {
        self.layers.iter().any(|l| matches!(&l.kind, crate::LayerKind::Text { knockout_spread, .. } if !knockout_spread.is_none()))
    }

    /// Whether a change to one variant can affect the size of text on another.
    pub fn uses_shared_type(&self) -> bool {
        self.layers.iter().any(|l| {
            matches!(
                l.kind,
                crate::LayerKind::Text {
                    uniform_size: true,
                    ..
                }
            )
        })
    }

    /// Whether the built-in layout (header band, brand, variant name and detail, footer and
    /// logo) is drawn under the layers. Hiding it leaves only the layers.
    pub fn built_in_layout(&self) -> bool {
        self.imported.is_none()
    }

    /// Drops unconverted imported objects: the one at `index`, or every one with `None`. The
    /// built-in layout stays hidden, as it was for the import. Returns how many went.
    pub fn remove_unconverted(&mut self, index: Option<usize>) -> Result<usize, String> {
        let objects = self
            .imported
            .as_mut()
            .filter(|v| !v.is_empty())
            .ok_or("There are no unconverted objects to remove.")?;
        match index {
            Some(i) if i < objects.len() => {
                objects.remove(i);
                Ok(1)
            }
            Some(_) => Err("That unconverted object doesn't exist.".into()),
            None => {
                let n = objects.len();
                objects.clear();
                Ok(n)
            }
        }
    }

    /// Shows or hides the built-in layout. Refused while unconverted imported objects remain,
    /// since they use the same field.
    pub fn set_built_in_layout(&mut self, shown: bool) -> Result<(), String> {
        if !self.unconverted().is_empty() {
            return Err("Resolve unsupported imported elements first.".into());
        }
        self.imported = if shown { None } else { Some(Vec::new()) };
        Ok(())
    }

    /// Sets the built-in layout's logo from a PNG, JPEG, WebP, BMP, GIF or SVG, keeping the
    /// picture so its conversion can change later.
    pub fn import_logo(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let source = crate::ImageSource::open(path.as_ref())?;
        self.set_logo_source(source)
    }

    /// Sets the logo's picture and makes its dots for the built-in layout's logo box.
    pub fn set_logo_source(&mut self, source: crate::ImageSource) -> Result<(), String> {
        source.validate()?;
        let previous = self.logo_source.replace(source);
        if let Err(e) = self.refresh_logo() {
            self.logo_source = previous;
            return Err(e);
        }
        Ok(())
    }

    /// Makes the logo's dots again from its picture, sized to the built-in layout's logo box
    /// (a fifth of the label's width by a third of its height).
    pub fn refresh_logo(&mut self) -> Result<(), String> {
        let Some(source) = &self.logo_source else {
            return Ok(());
        };
        let (w, h) = self.size_dots()?;
        let [width, height] = crate::template_layout::logo_slot(w as i32, h as i32);
        self.logo = Some(source.dots(width.max(1) as u32, height.max(1) as u32)?);
        Ok(())
    }

    /// Removes the logo and its picture.
    pub fn remove_logo(&mut self) -> bool {
        self.logo_source = None;
        self.logo.take().is_some()
    }

    /// Resizes the stock and re-renders the built-in logo at the new dot pitch.
    /// Damaged source data or invalid dimensions leave the design unchanged.
    pub fn set_size(&mut self, width_mm: f32, height_mm: f32) -> Result<(), String> {
        let before = (self.width_mm, self.height_mm);
        (self.width_mm, self.height_mm) = (width_mm, height_mm);
        let resized = self.size_dots().and_then(|_| {
            if before != (width_mm, height_mm) {
                self.refresh_logo()?;
            }
            Ok(())
        });
        if resized.is_err() {
            (self.width_mm, self.height_mm) = before;
        }
        resized
    }

    pub fn size_dots(&self) -> Result<(u32, u32), String> {
        if !crate::units::label_side_ok(self.width_mm)
            || !crate::units::label_side_ok(self.height_mm)
            || !crate::units::DPI.contains(&self.dpi)
        {
            return Err(crate::diag!("validation.label_size").into());
        }
        let dots = |mm: f32| crate::units::mm_to_dots(mm, self.dpi);
        let (w, h) = (dots(self.width_mm), dots(self.height_mm));
        if w.saturating_mul(h) > crate::units::MAX_DOTS {
            return Err(crate::diag!("validation.label_limit").into());
        }
        Ok((w, h))
    }
}

fn if_present<T>(result: std::io::Result<T>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn file_digest(path: &Path) -> Result<Option<blake3::Hash>, String> {
    if_present(crate::dirs::open_regular(path))?
        .as_ref()
        .map(digest_reader)
        .transpose()
}

fn digest_reader(file: &std::fs::File) -> Result<blake3::Hash, String> {
    use std::io::Read;
    let mut digest = blake3::Hasher::new();
    let bytes = std::io::copy(&mut file.take(MAX_DOCUMENT_BYTES + 1), &mut digest)
        .map_err(|e| e.to_string())?;
    if bytes > MAX_DOCUMENT_BYTES {
        return Err(DESTINATION_CHANGED.into());
    }
    Ok(digest.finalize())
}

#[derive(Debug, Default)]
struct FileState(Mutex<Option<Revision>>);

impl FileState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Revision>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Clone for FileState {
    fn clone(&self) -> Self {
        Self(Mutex::new(self.lock().clone()))
    }
}

// Observing a save does not change the artwork, approval or queue contents.
impl PartialEq for FileState {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

fn document_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_symlink()
        && let Some(message) = Revision::displaced(path, None)?
    {
        return Err(message);
    }
    match path.canonicalize() {
        Ok(resolved) => Ok(resolved),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            Ok(parent
                .canonicalize()
                .map_err(|e| e.to_string())?
                .join(path.file_name().ok_or("Missing project filename.")?))
        }
        Err(e) => Err(e.to_string()),
    }
}
/// A design's permanent identity in the local catalogue. Older files have none until
/// their next explicit save. `source` names the project this one was copied from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Identity {
    pub fn new(source: Option<String>) -> Self {
        Self {
            id: new_id(),
            source,
        }
    }
}

/// A 128-bit random identifier in lowercase hex. The standard library's per-process hash keys
/// are seeded from the operating system, mixed with the clock, process and a counter.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut digest = blake3::Hasher::new();
    for _ in 0..2 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        digest.update(&h.finish().to_le_bytes());
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    digest.update(&now.as_nanos().to_le_bytes());
    digest.update(&std::process::id().to_le_bytes());
    digest.finalize().to_hex()[..32].to_string()
}

fn valid_id(id: &str) -> bool {
    (16..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Editable artwork only. Production counters always belong to the original project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesignVersion {
    pub title: String,
    pub master: Master,
    pub variants: Vec<Variant>,
}

impl DesignVersion {
    fn editable_copy(&self) -> Project {
        Project {
            title: self.title.clone(),
            master: self.master.clone(),
            variants: self.variants.clone(),
            approvals: Vec::new(),
            serial_marks: Vec::new(),
            printed_ledger: Default::default(),
            versions: Vec::new(),
            version: LEGACY_VERSION,
            identity: None,
            job_card: None,
            file_state: FileState::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Project {
    #[serde(skip)]
    file_state: FileState,
    #[serde(default)]
    pub job_card: Option<crate::order::JobCard>,
    #[serde(default)]
    pub approvals: Vec<Approval>,
    #[serde(default)]
    pub(crate) serial_marks: Vec<crate::numbering::SerialMark>,
    #[serde(default)]
    pub(crate) printed_ledger: crate::numbering::PrintedLedger,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<DesignVersion>,
    pub version: u16,
    /// Absent in files saved before identities existed; embedded on the next explicit save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    pub title: String,
    pub master: Master,
    pub variants: Vec<Variant>,
}

impl Serialize for Project {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let Self {
            file_state: _,
            version: _,
            job_card,
            approvals,
            serial_marks,
            printed_ledger,
            versions,
            identity,
            title,
            master,
            variants,
        } = self;
        let mut wire = serializer.serialize_struct(
            "Project",
            5 + usize::from(job_card.is_some())
                + usize::from(!serial_marks.is_empty())
                + usize::from(!printed_ledger.is_empty())
                + usize::from(!versions.is_empty())
                + usize::from(identity.is_some()),
        )?;
        if let Some(card) = job_card {
            wire.serialize_field("job_card", card)?;
        }
        wire.serialize_field("approvals", approvals)?;
        if !serial_marks.is_empty() {
            wire.serialize_field("serial_marks", serial_marks)?;
        }
        if !printed_ledger.is_empty() {
            wire.serialize_field("printed_ledger", printed_ledger)?;
        }
        if !versions.is_empty() {
            wire.serialize_field("versions", versions)?;
        }
        wire.serialize_field("version", &self.wire_version())?;
        if let Some(identity) = identity {
            wire.serialize_field("identity", identity)?;
        }
        wire.serialize_field("title", title)?;
        wire.serialize_field("master", master)?;
        wire.serialize_field("variants", variants)?;
        wire.end()
    }
}

#[cfg(test)]
thread_local! { static FULL_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

impl Project {
    /// Crisp printed type in the live master, a saved version, a frozen numbered template or
    /// an approval.
    fn uses_crisp(&self) -> bool {
        std::iter::once(&self.master)
            .chain(self.versions.iter().map(|v| &v.master))
            .chain(
                self.approvals
                    .iter()
                    .filter_map(|a| a.numbered.as_ref().map(|t| &t.master)),
            )
            .any(|m| !m.renderer.original())
            || self.approvals.iter().any(|a| !a.renderer.original())
    }

    /// Earlier readers would ignore visibility and styled strokes. Mark both editable
    /// artwork and saved versions so they cannot be opened under the wrong drawing rules.
    fn wire_version(&self) -> u16 {
        if !(LEGACY_VERSION..=BOX_RULES_VERSION).contains(&self.version) {
            return self.version;
        }
        let mut masters = std::iter::once(&self.master)
            .chain(self.versions.iter().map(|v| &v.master))
            .chain(
                self.approvals
                    .iter()
                    .filter_map(|a| a.numbered.as_ref().map(|t| &t.master)),
            );
        if masters
            .clone()
            .any(|m| m.layers.iter().any(|l| l.kind.uses_box_rules()))
        {
            return BOX_RULES_VERSION;
        }
        if masters
            .clone()
            .any(|m| m.uses_knockout_spread() || crate::calibration::draws_legend(m))
            || self
                .variants
                .iter()
                .chain(self.versions.iter().flat_map(|v| &v.variants))
                .any(|v| v.calibration.is_some())
            || self
                .approvals
                .iter()
                .any(|a| a.calibration_density.is_some())
        {
            return QUALITY_VERSION;
        }
        if self.uses_crisp() {
            return RENDERER_VERSION;
        }
        if masters.clone().any(Master::uses_shared_type) {
            return SHARED_TYPE_VERSION;
        }
        if self.job_card.is_some()
            || self
                .approvals
                .iter()
                .any(|a| a.extra_of.is_some() || !a.changes.is_empty())
        {
            return WORKFLOW_VERSION;
        }
        if self
            .variants
            .iter()
            .chain(self.versions.iter().flat_map(|v| &v.variants))
            .any(|v| v.stock_product.is_some() || !v.ribbon.classic())
            || self.approvals.iter().any(|a| {
                !a.ribbon.classic()
                    || a.stock_product.is_some()
                    || a.segments.iter().any(|s| s.stock_usage.is_some())
            })
        {
            return PRODUCT_VERSION;
        }
        // Tables in any master, and Speed in any approval, need a reader that knows them.
        let tables = |m: &Master| {
            m.layers
                .iter()
                .any(|l| matches!(l.kind, crate::LayerKind::Table { .. }))
        };
        if masters.any(tables)
            || self
                .approvals
                .iter()
                .any(|a| a.print_mode == PrintMode::Speed)
        {
            return TABLE_SPEED_VERSION;
        }
        if !self.printed_ledger.is_empty()
            || self
                .variants
                .iter()
                .chain(self.versions.iter().flat_map(|v| &v.variants))
                .any(|v| !v.counter.id.is_empty())
            || self
                .approvals
                .iter()
                .any(|a| a.numbered.as_ref().is_some_and(|t| t.layout.is_some()))
        {
            return COUNTER_VERSION;
        }
        if !self.serial_marks.is_empty() {
            return SERIES_VERSION;
        }
        let uses_data = |m: &Master, vs: &[Variant]| {
            m.dynamic_fields
                || vs
                    .iter()
                    .any(|v| !v.fields.is_empty() || !v.counter.is_default())
                || m.layers.iter().any(|l| {
                    matches!(
                        l.kind,
                        crate::LayerKind::Image {
                            binding: Some(_),
                            ..
                        }
                    )
                })
        };
        if uses_data(&self.master, &self.variants)
            || self
                .versions
                .iter()
                .any(|v| uses_data(&v.master, &v.variants))
            || self
                .approvals
                .iter()
                .any(|a| a.numbered.is_some() || a.date.is_some() || a.reprint.is_some())
        {
            return DATA_VERSION;
        }
        let extended = std::iter::once(&self.master)
            .chain(self.versions.iter().map(|v| &v.master))
            .flat_map(|m| &m.layers)
            .any(|layer| {
                layer.group.is_some()
                    || layer.locked
                    || layer.hidden
                    || matches!(layer.kind, crate::LayerKind::Svg { .. })
                    || matches!(&layer.kind,crate::LayerKind::Shape {shape,options,..}
                    if !matches!(shape.as_str(),"rect"|"ellipse"|"line") || !options.is_default())
            });
        if extended {
            CANVAS_VERSION
        } else {
            LEGACY_VERSION
        }
    }
}

impl Project {
    #[cfg(test)]
    pub(crate) fn original_demo() -> Self {
        let mut p = Self::demo();
        p.master.renderer = RendererRevision::Original;
        p
    }

    pub fn demo() -> Self {
        Self {
            job_card: None,
            file_state: FileState::default(),
            version: LEGACY_VERSION,
            identity: None,
            approvals: Vec::new(),
            serial_marks: Vec::new(),
            printed_ledger: Default::default(),
            versions: Vec::new(),
            title: "Field collection".into(),
            master: Master {
                renderer: RendererRevision::Crisp,
                dynamic_fields: false,
                layers: Vec::new(),
                imported: None,
                width_mm: 40.0,
                height_mm: 20.0,
                dpi: crate::units::DEFAULT_DPI,
                layout: Layout::SolidHeader,
                brand: "FIELD STUDIES".into(),
                footer: "GEOLOGICAL ARCHIVE".into(),
                logo: None,
                logo_source: None,
                printer: None,
                media: None,
                label_font: String::new(),
            },
            variants: [
                ("Sandstone", "SPECIMEN 01", 100, Stock::Gold, Ribbon::Green),
                ("Basalt", "SPECIMEN 02", 50, Stock::Gold, Ribbon::Black),
                ("Quartzite", "SPECIMEN 03", 25, Stock::Silver, Ribbon::Green),
            ]
            .into_iter()
            .map(|(name, detail, quantity, stock, ribbon)| Variant {
                calibration: None,
                fields: Default::default(),
                counter: Default::default(),
                id: 0,
                name: name.into(),
                detail: detail.into(),
                quantity,
                stock_product: None,
                stock,
                ribbon,
            })
            .collect(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        #[cfg(test)]
        FULL_CHECKS.set(FULL_CHECKS.get() + 1);
        if !(LEGACY_VERSION..=BOX_RULES_VERSION).contains(&self.version) {
            return Err(format!("Unsupported project version {}.", self.version));
        }
        if let Some(identity) = &self.identity
            && (!valid_id(&identity.id) || identity.source.as_deref().is_some_and(|s| !valid_id(s)))
        {
            return Err("The project identity is malformed.".into());
        }
        if let Some(card) = &self.job_card {
            card.validate()?;
        }
        if self.versions.len() > crate::units::MAX_VERSIONS {
            return Err("A project can contain up to 256 saved versions.".into());
        }
        for v in &self.versions {
            Self::validate_artwork(&v.title, &v.master, &v.variants, true)?;
        }
        Self::validate_artwork(&self.title, &self.master, &self.variants, true)?;
        let mut stock_receipts = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for a in &self.approvals {
            if let Some(density) = a.calibration_density {
                a.target_model()?.check_density(density)?;
            }
            if let Some(p) = &a.stock_product {
                p.validate()?;
            }
            if let Some(original) = a.extra_of {
                let proof = self
                    .approvals
                    .iter()
                    .find(|p| p.id == original && p.id < a.id)
                    .ok_or("Missing original for extra copies.")?;
                if proof.original_id() != original
                    || a.reprint.is_some()
                    || a.variant_quantity.is_some()
                    || !crate::units::COPIES.contains(&a.quantity)
                    || !a.same_frozen_proof(proof)
                {
                    return Err(EXTRA_RUN_MISMATCH.into());
                }
            }
            if a.numbered
                .as_ref()
                .is_some_and(|t| t.master.renderer != a.renderer)
            {
                return Err(
                    "The numbered template and approval use different rendering revisions.".into(),
                );
            }
            a.mask.validate()?;
            a.validate_changes()?;
            a.validate_misprints()?;
            let mut settled = 0u64;
            let mut pending = 0u64;
            for segment in &a.segments {
                if segment
                    .stock_usage
                    .as_ref()
                    .is_some_and(|id| !valid_id(id) || !stock_receipts.insert(id))
                {
                    return Err("Invalid or duplicate stock receipt.".into());
                }
                if pending != 0
                    || segment.reserved == 0
                    || segment.reserved > a.quantity
                    || u64::from(segment.confirmed) + u64::from(segment.released)
                        > u64::from(segment.reserved)
                    || segment.roll.is_some_and(|r| segment.reserved > r.left())
                {
                    return Err("Invalid roll segment counts.".into());
                }
                settled += u64::from(segment.confirmed);
                pending += u64::from(segment.pending());
            }
            if settled > u64::from(a.confirmed)
                || (!a.segments.is_empty()
                    && pending != u64::from(a.sent.saturating_sub(a.confirmed)))
            {
                return Err("Roll segments disagree with the production counts.".into());
            }
            if a.mask.dpi != a.dpi
                || !crate::units::label_side_ok(a.width_mm)
                || !crate::units::label_side_ok(a.height_mm)
                || crate::units::mm_to_dots(a.width_mm, a.dpi) != a.mask.width
                || crate::units::mm_to_dots(a.height_mm, a.dpi) != a.mask.height
                || a.id == 0
                || !ids.insert(a.id)
                || a.quantity == 0
                || a.variant_quantity
                    .is_some_and(|q| q < a.ordered() || !crate::units::QUANTITY.contains(&q))
                || a.sent > a.quantity
                || a.confirmed > a.sent
            {
                return Err(INVALID_TOTALS.into());
            }
        }
        self.validate_numbering()
    }

    pub(crate) fn validate_artwork(
        title: &str,
        master: &Master,
        variants: &[Variant],
        require_text: bool,
    ) -> Result<(), String> {
        Self::validate_artwork_layers(title, master, variants, require_text, &[])
    }

    fn validate_artwork_layers(
        title: &str,
        master: &Master,
        variants: &[Variant],
        require_text: bool,
        previous: &[crate::Layer],
    ) -> Result<(), String> {
        master.size_dots()?;
        if master.layers.len() > crate::layer_limits::MAX_LAYERS {
            return Err(crate::diag!("validation.layer_limit").into());
        }
        let mut layer_dots = 0u64;
        for (i, layer) in master.layers.iter().enumerate() {
            if previous.get(i) != Some(layer) {
                layer.validate()?;
            }
            layer_dots += layer.width.ceil() as u64 * layer.height.ceil() as u64;
        }
        if layer_dots > crate::units::MAX_LAYER_AREA {
            return Err(crate::diag!("validation.layer_area").into());
        }
        if variants.is_empty() || variants.len() > crate::units::MAX_VARIANTS {
            return Err("A project needs between 1 and 1000 variants.".into());
        }
        for (label, text, empty) in [
            (
                crate::diag!("validation.field.title"),
                title,
                Some(crate::k!("validation.title_empty")),
            ),
            (
                crate::diag!("names.template_field.brand"),
                &master.brand,
                Some(crate::k!("validation.brand_empty")),
            ),
            (
                crate::diag!("names.template_field.footer"),
                &master.footer,
                None,
            ),
        ] {
            validate_text(label, text, empty.filter(|_| require_text))?;
        }
        if let Some(logo) = &master.logo {
            logo.validate()?;
        }
        crate::fonts::validate_family(&master.label_font)?;
        if let Some(source) = &master.logo_source {
            source.validate()?;
        }
        let mut variant_ids = std::collections::HashSet::new();
        for v in variants {
            if let Some(p) = &v.stock_product {
                p.validate()?;
            }
            if v.id != 0 && !variant_ids.insert(v.id) {
                return Err("Variant identifiers must be distinct.".into());
            }
            crate::fields::validate_fields(&v.fields)?;
            v.counter.validate()?;
            validate_text(
                crate::diag!("settings.files.export_name.variant"),
                &v.name,
                require_text.then_some(crate::k!("validation.variant_empty")),
            )?;
            validate_text(
                crate::diag!("validation.field.variant_detail"),
                &v.detail,
                None,
            )?;
            if !crate::units::QUANTITY.contains(&v.quantity) {
                return Err(crate::diag!("validation.quantity").into());
            }
        }
        crate::calibration::check_rows(master, variants)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = document_path(path.as_ref())?;
        let data = match crate::dirs::open_regular(&path)
            .map_err(|e| format!("Cannot open {}: {e}", path.display()))
            .and_then(crate::dirs::read_document_bytes)
        {
            Ok(data) => data,
            Err(error) => return Err(Revision::displaced(&path, None)?.unwrap_or(error)),
        };
        Self::from_file_bytes(path, &data)
    }

    pub(crate) fn load_managed(path: std::path::PathBuf) -> Result<Self, String> {
        let file = crate::dirs::open_regular(&path).map_err(|e| e.to_string())?;
        Self::from_file_bytes(path, &crate::dirs::read_document_bytes(file)?)
    }

    fn from_file_bytes(path: std::path::PathBuf, data: &[u8]) -> Result<Self, String> {
        let revision = Revision::load(path, blake3::hash(data))?;
        let mut project: Self =
            serde_json::from_slice(data).map_err(|e| format!("Invalid project: {e}"))?;
        // An older reader would ignore a crisp declaration in a file it otherwise accepts.
        if project.version < RENDERER_VERSION && project.uses_crisp() {
            return Err(crate::diag!(
                "validation.renderer_version",
                version = RENDERER_VERSION
            ));
        }
        project.validate()?;
        if project.version < PRINTED_VERSION {
            project.migrate_numbering();
        }
        if project.version < COUNTER_VERSION {
            project.migrate_counters();
        }
        let receipt = revision.receipt;
        *project.file_state.lock() = Some(revision);
        if let Some(receipt) = receipt {
            receipt.apply(&mut project)?;
        }
        Ok(project)
    }

    /// Protect the opened design, including files with a legacy or user-chosen extension.
    pub(crate) fn guard_export(&self, destination: &Path) -> Result<(), String> {
        let state = self.file_state.lock();
        crate::dirs::guard_export(
            destination,
            state.as_ref().map(|revision| revision.path.as_path()),
        )
        .map_err(|e| e.to_string())
    }

    /// Identifies the saved design and any transfer receipt a background reader observed.
    pub fn saved_digest(&self) -> Option<blake3::Hash> {
        self.file_state
            .lock()
            .as_ref()
            .map(Revision::visible_digest)
    }

    /// A background reader can retain an intermediate print checkpoint after a later
    /// transfer started. Only the revision currently on disk can settle its last receipt.
    pub(crate) fn check_saved_revision(&self) -> Result<(), String> {
        let state = self.file_state.lock();
        let expected = state.as_ref().ok_or(DESTINATION_CHANGED)?;
        if Revision::current(&expected.path)?.as_ref() != Some(expected) {
            return Err(DESTINATION_CHANGED.into());
        }
        Ok(())
    }

    /// The hidden lock file saving holds beside a design: `.<name>.lock`.
    pub fn lock_path(path: &Path) -> Result<PathBuf, String> {
        let mut name = std::ffi::OsString::from(".");
        name.push(path.file_name().ok_or("Missing project filename.")?);
        name.push(".lock");
        Ok(path.with_file_name(name))
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), String> {
        self.save_checked(path.as_ref(), |_| Ok(()))
    }

    pub(crate) fn save_checked(
        &self,
        path: &Path,
        check_destination: impl Fn(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        self.write_project(path, check_destination, None, None)
            .map(drop)
    }

    fn write_project(
        &self,
        path: &Path,
        check_destination: impl Fn(&Path) -> Result<(), String>,
        opening: Option<Receipt>,
        held_lock: Option<std::fs::File>,
    ) -> Result<std::fs::File, String> {
        self.validate()?;
        let mut data = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        data.push(b'\n');
        if data.len() as u64 > MAX_DOCUMENT_BYTES {
            return Err("Project exceeds the 64 MiB file limit.".into());
        }
        let path = document_path(path)?;
        check_destination(&path)?;
        let mut state = self.file_state.lock();
        // The lock is a stable sibling because atomic replacement changes the project inode.
        let lock = if let Some(held) = held_lock {
            held
        } else {
            let lock = crate::dirs::open_lock(Project::lock_path(&path)?)
                .map_err(|e| format!("Cannot open the project lock: {e}"))?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                match lock.try_lock() {
                    Ok(()) => break,
                    Err(std::fs::TryLockError::WouldBlock)
                        if std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(25))
                    }
                    Err(e) => return Err(format!("Cannot lock the project: {e}")),
                }
            }
            lock
        };
        let current = Revision::current(&path)?;
        let expected = state.as_ref().filter(|revision| revision.path == path);
        if expected != current.as_ref() {
            return Err(DESTINATION_CHANGED.into());
        }
        // A crash may leave the old siblings after the main file committed, or before
        // reservation publication. Retire them only when the main digest proves which won.
        if let Some(base) = &current
            && base.receipt.is_none()
            && base.transition_matches(base.digest)?
        {
            if let Some(digest) = file_digest(&base.reserve_path()?)? {
                Revision {
                    digest,
                    ..base.clone()
                }
                .retire_siblings()?;
            } else {
                std::fs::remove_file(base.transition_path()?).map_err(|e| e.to_string())?;
            }
        }
        check_destination(&path)?;
        let revision = Revision {
            path: path.clone(),
            digest: blake3::hash(&data),
            receipt: opening,
        };
        // The marker identifies the exact non-receipt revision that is legitimate
        // across either publication. Other replacement bytes require manual recovery.
        if let Some(receipt) = opening {
            if let Some(base) = &current {
                crate::dirs::atomic_write_direct(
                    &revision.transition_path()?,
                    base.digest.as_bytes(),
                )
                .map_err(|e| e.to_string())?;
            }
            crate::dirs::atomic_write_direct(&revision.reserve_path()?, &data)
                .map_err(|e| e.to_string())?;
            receipt.write(&revision.receipt_path()?)?;
        } else if let Some(base) = &current
            && base.receipt.is_some()
        {
            crate::dirs::atomic_write_direct(
                &revision.transition_path()?,
                revision.digest.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
        }
        let reserved =
            opening.is_some() || current.as_ref().is_some_and(|base| base.receipt.is_some());
        let write = |file: &mut std::fs::File| std::io::Write::write_all(file, &data);
        if reserved && let Some(base) = &current {
            // The digest checked under the lock does not identify the entry another program
            // may have installed since. Park that exact entry before comparing or publishing.
            let parked = base.reserve_path()?.with_extension("previous");
            let recovery = |error: String| -> String {
                match Revision::displaced(&path, None) {
                    Ok(Some(notice)) => format!("{notice} {error}"),
                    Ok(None) => error,
                    Err(read_error) => format!("{error} {read_error}"),
                }
            };
            let verify_parked = || {
                file_digest(&parked).and_then(|seen| {
                    if seen == Some(base.digest) {
                        Ok(())
                    } else {
                        Err(DESTINATION_CHANGED.to_owned())
                    }
                })
            };
            crate::dirs::create_after(
                &path,
                |file| {
                    write(file)?;
                    file.set_permissions(path.symlink_metadata()?.permissions())
                },
                || {
                    crate::dirs::move_without_replacing(&path, &parked)?;
                    if let Err(error) = verify_parked() {
                        return Err(std::io::Error::other(
                            match crate::dirs::move_without_replacing(&parked, &path) {
                                Ok(()) => error,
                                Err(e) => format!("{error} {e}"),
                            },
                        ));
                    }
                    Ok(())
                },
            )
            .map_err(|e| recovery(e.to_string()))?;
            // An editor may still have the old inode open while the successor reaches disk.
            verify_parked().map_err(recovery)?;
            std::fs::remove_file(&parked).map_err(|e| recovery(e.to_string()))?;
        } else if current.is_none() {
            crate::dirs::atomic_create_new(&path, write).map_err(|e| e.to_string())?;
        } else {
            crate::dirs::atomic_write_direct(&path, &data)
                .map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
        }
        *state = Some(revision.clone());
        if opening.is_some() {
            if let Some(base) = current {
                if base.receipt.is_some() && base.digest != revision.digest {
                    std::fs::remove_file(base.receipt_path()?).map_err(|e| e.to_string())?;
                }
                std::fs::remove_file(revision.transition_path()?).map_err(|e| e.to_string())?;
            }
        } else if let Some(base) = current.filter(|r| r.receipt.is_some()) {
            base.retire_siblings()?;
        }
        Ok(lock)
    }

    /// Reuse only layer validations for inputs equal to those checked on the preceding edit.
    /// Full document validation on load, save and approval is independent of this cache.
    pub(crate) fn validate_preview(
        title: &str,
        master: &Master,
        variant: &Variant,
        require_text: bool,
    ) -> Result<(), String> {
        thread_local! {
            static CHECKED: std::cell::RefCell<Vec<crate::Layer>> = const {std::cell::RefCell::new(Vec::new())};
        }
        CHECKED.with_borrow_mut(|previous| {
            Self::validate_artwork_layers(
                title,
                master,
                std::slice::from_ref(variant),
                require_text,
                previous,
            )?;
            if *previous != master.layers {
                previous.clone_from(&master.layers);
            }
            Ok(())
        })
    }

    /// The master at the printer pitch, with each shared type size fitted to all variants.
    /// Frozen approvals store the fitted master when subsequent numbered pages need it.
    pub fn fitted_master(
        &self,
        context: &crate::fields::Context,
    ) -> Result<std::borrow::Cow<'_, Master>, String> {
        let mut master = std::borrow::Cow::Borrowed(&self.master);
        for (index, layer) in self.master.layers.iter().enumerate() {
            if layer.hidden
                || !matches!(
                    layer.kind,
                    crate::LayerKind::Text {
                        uniform_size: true,
                        ..
                    }
                )
            {
                continue;
            }
            self.fit_shared_type(&mut master.to_mut().layers[index], context)?;
        }
        Ok(master)
    }

    /// Apply the shared size to one text layer, including a proposed layout edit.
    pub(crate) fn fit_shared_type(
        &self,
        layer: &mut crate::Layer,
        context: &crate::fields::Context,
    ) -> Result<(), String> {
        let mut fitting = layer.clone();
        if let crate::LayerKind::Text { wrap, .. } = &mut fitting.kind
            && *wrap == crate::Wrap::Wrap
        {
            *wrap = crate::Wrap::Fit;
        }
        let mut scale = 1.0_f32;
        for variant in &self.variants {
            let ctx = crate::fields::Context {
                number: variant.counter.start,
                ..*context
            };
            scale = scale.min(crate::raster::fitted_scale(
                &fitting,
                variant,
                &self.master,
                &ctx,
            )?);
        }
        if let crate::LayerKind::Text {
            font_size, spans, ..
        } = &mut layer.kind
        {
            *font_size = (*font_size * scale).max(1.);
            for span in spans {
                if let Some(size) = &mut span.font_size {
                    *size = (*size * scale).max(1.);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn render_variant(
        &self,
        variant: &Variant,
        context: &crate::fields::Context,
    ) -> Result<Mask, String> {
        crate::raster::render_at(self.fitted_master(context)?.as_ref(), variant, context)
    }

    /// The editing proof with dates and serials filled in from `context`.
    pub fn editing_proof_at(
        &self,
        index: usize,
        context: &crate::fields::Context,
    ) -> Result<crate::EditingProof, String> {
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        let validation = Self::validate_preview(&self.title, &self.master, v, true).err();
        if validation.is_some() {
            Self::validate_preview(&self.title, &self.master, v, false)?;
        }
        let (mask, issue) =
            crate::raster::preview(self.fitted_master(context)?.as_ref(), v, context)?;
        let (layer, reason) = issue.unzip();
        Ok(crate::EditingProof {
            mask,
            layer,
            reason: reason.or(validation),
        })
    }

    /// The dot check of a variant's editing proof, with dates and serials filled in from
    /// `context`. It never blocks approval.
    pub fn dot_check(
        &self,
        index: usize,
        context: &crate::fields::Context,
    ) -> Result<crate::dotcheck::Report, String> {
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        crate::dotcheck::check(self.fitted_master(context)?.as_ref(), v, context)
    }

    pub fn render_at(
        &self,
        index: usize,
        context: &crate::fields::Context,
    ) -> Result<Mask, String> {
        self.validate()?;
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        self.render_variant(v, context)
    }

    pub fn render(&self, index: usize) -> Result<Mask, String> {
        self.validate()?;
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        self.render_variant(v, &crate::fields::Context::now(v))
    }
}

pub(crate) fn validate_text(
    label: &str,
    text: &str,
    empty: Option<rune_i18n::Key>,
) -> Result<(), String> {
    if let Some(empty) = empty
        && text.trim().is_empty()
    {
        return Err(crate::i18n::diagnostic(empty).into());
    }
    if text.chars().count() > crate::units::LINE_CHARS || text.chars().any(char::is_control) {
        return Err(crate::diag!("order.import.problem.text", field = label));
    }
    Ok(())
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stock {
    #[default]
    Gold,
    Silver,
    White,
}
impl Stock {
    pub const ALL: [Self; 3] = [Self::Gold, Self::Silver, Self::White];
    pub fn name(self) -> &'static str {
        match self {
            Self::Gold => "Gold",
            Self::Silver => "Silver",
            Self::White => "White",
        }
    }

    pub fn from_name(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|stock| stock.name().eq_ignore_ascii_case(text.trim()))
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ribbon {
    #[default]
    Black,
    Green,
    Gold,
    Blue,
    Red,
    White,
    #[serde(rename = "Black+Red")]
    BlackRed,
}

impl Ribbon {
    pub const ALL: [Self; 7] = [
        Self::Black,
        Self::Green,
        Self::Gold,
        Self::Blue,
        Self::Red,
        Self::White,
        Self::BlackRed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Black => "Black",
            Self::Green => "Green",
            Self::Gold => "Gold",
            Self::Blue => "Blue",
            Self::Red => "Red",
            Self::White => "White",
            Self::BlackRed => "Black+Red",
        }
    }

    pub fn from_name(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some((a, b)) = text.split_once('+')
            && a.trim().eq_ignore_ascii_case("black")
            && b.trim().eq_ignore_ascii_case("red")
        {
            return Some(Self::BlackRed);
        }
        Self::ALL
            .into_iter()
            .find(|colour| colour.name().eq_ignore_ascii_case(text))
    }

    pub fn classic(self) -> bool {
        matches!(self, Self::Black | Self::Green)
    }
}

impl Default for Variant {
    fn default() -> Self {
        Self {
            calibration: None,
            fields: Default::default(),
            counter: Default::default(),
            id: 0,
            name: "New variant".into(),
            detail: String::new(),
            quantity: 1,
            stock: Stock::White,
            stock_product: None,
            ribbon: Ribbon::Black,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalOrigin {
    Person,
    Automation,
}

/// Frozen output and material settings retained independently of later master edits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_density: Option<u8>,
    #[serde(default, skip_serializing_if = "RendererRevision::original")]
    pub renderer: RendererRevision,
    /// Additional copies requested from this original frozen proof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_of: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<ApprovalOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<crate::numbering::FrozenDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numbered: Option<crate::numbering::NumberedTemplate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reprint: Option<crate::numbering::Reprint>,
    #[serde(default)]
    pub variant_id: u64,
    pub id: u64,
    pub name: String,
    pub mask: Mask,
    pub stock: Stock,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_product: Option<crate::stock::Selection>,
    pub ribbon: Ribbon,
    pub width_mm: f32,
    pub height_mm: f32,
    pub dpi: u16,
    pub quantity: u32,
    /// The variant's quantity when this proof continues a run in another print mode, and so
    /// covers only the labels still to print. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_quantity: Option<u32>,
    pub sent: u32,
    pub confirmed: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<crate::roll::RunSegment>,
    /// Quantity changes made after approval without approving the dots again: a new order
    /// quantity, or extra copies added to this row. The last one ends at `quantity`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<QuantityChange>,
    /// Labels of this run that printed but can't be used: test labels after a roll change and
    /// labels found crooked. They stay in `confirmed`; replacements raise `quantity`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub misprints: Vec<Misprint>,
    /// The print mode frozen with the dots. Absent means Quality, as for every earlier proof.
    #[serde(default, skip_serializing_if = "PrintMode::is_quality")]
    pub print_mode: PrintMode,
    /// The printer model the proof was approved for; the M3 for approvals made before
    /// Peelwell supported other models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer: Option<String>,
    /// The label media the proof was approved for; gap labels when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<Media>,
    /// The printer's maker, recorded since Peelwell printed to more than one. Absent on
    /// earlier approvals, which were all NIIMBOT or Brother and are told apart by model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<crate::printers::Vendor>,
    /// The catalogue's printhead width for the model when the proof was approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_dots: Option<u32>,
}

impl Approval {
    pub fn reserves_numbers(&self) -> bool {
        self.numbered.is_some() || self.reprint.is_some()
    }

    fn same_frozen_proof(&self, other: &Self) -> bool {
        let Self {
            calibration_density,
            renderer,
            variant_id,
            name,
            mask,
            stock,
            ribbon,
            stock_product,
            date,
            numbered,
            printer,
            media,
            print_mode,
            vendor,
            head_dots,
            width_mm,
            height_mm,
            dpi,
            id: _,
            approved_by: _,
            approved_at: _,
            quantity: _,
            sent: _,
            confirmed: _,
            segments: _,
            changes: _,
            misprints: _,
            reprint: _,
            extra_of: _,
            variant_quantity: _,
        } = self;
        calibration_density == &other.calibration_density
            && renderer == &other.renderer
            && variant_id == &other.variant_id
            && name == &other.name
            && mask == &other.mask
            && stock == &other.stock
            && ribbon == &other.ribbon
            && stock_product == &other.stock_product
            && date == &other.date
            && numbered == &other.numbered
            && printer == &other.printer
            && media == &other.media
            && print_mode == &other.print_mode
            && vendor == &other.vendor
            && head_dots == &other.head_dots
            && width_mm == &other.width_mm
            && height_mm == &other.height_mm
            && dpi == &other.dpi
    }

    pub fn remaining(&self) -> u32 {
        self.quantity.saturating_sub(self.sent)
    }
    pub fn unconfirmed(&self) -> u32 {
        self.sent.saturating_sub(self.confirmed)
    }
    pub fn original_id(&self) -> u64 {
        self.extra_of
            .or(self.reprint.map(|r| r.proof))
            .unwrap_or(self.id)
    }

    /// The model this proof prints on. It must still be the maker and printhead it was approved
    /// for; if the catalogue has changed either, the proof needs approving again.
    pub fn target_model(&self) -> Result<crate::printers::Model, String> {
        let model = crate::printers::named(self.printer_name()).ok_or_else(|| {
            crate::diag!(
                "workflow.print.blocker.unknown_approved_printer",
                printer = self.printer_name()
            )
        })?;
        if self.vendor.is_some_and(|v| v != model.vendor)
            || self.head_dots.is_some_and(|h| h != model.head_dots)
        {
            return Err(crate::diag!("validation.head").into());
        }
        Ok(model)
    }

    pub fn segment_job(
        &self,
        count: u32,
        settings: &crate::profiles::AppliedProfile,
        experimental: bool,
    ) -> Result<crate::device::Job<'_>, String> {
        self.job(
            count,
            (settings.density != 0).then_some(settings.density),
            settings.offset,
            experimental,
        )
    }

    pub fn job(
        &self,
        count: u32,
        density: Option<u8>,
        offset: crate::profiles::Offset,
        experimental: bool,
    ) -> Result<crate::device::Job<'_>, String> {
        let model = self.target_model()?;
        Ok(crate::device::Job {
            model,
            print_mode: self.print_mode,
            mask: &self.mask,
            media: self.media(),
            copies: count,
            density: self
                .calibration_density
                .or(density)
                .unwrap_or(model.density_default),
            offset,
            experimental,
        })
    }

    /// The latest artwork may still match a historic approval at its frozen time.
    /// Reusing it for a preview also requires the displayed values and dots to match.
    pub fn matches_preview(
        &self,
        master: &Master,
        variant: &Variant,
        context: &crate::fields::Context,
        mask: &Mask,
    ) -> bool {
        self.numbered
            .as_ref()
            .is_none_or(|template| template.layout.is_some())
            && self.mask == *mask
            && self.date.as_ref().is_none_or(|date| {
                crate::fields::usage(master, variant, context)
                    .is_ok_and(|usage| usage.dates == date.values)
            })
    }

    pub fn printer_name(&self) -> &str {
        crate::printers::legacy_name(self.printer.as_deref(), self.dpi)
    }

    pub fn media(&self) -> Media {
        self.media.unwrap_or_default()
    }
}

impl Project {
    /// The variant an approval belongs to. Early files didn't record variant identities; an
    /// approval from one is matched by name only when exactly one variant has that name, and
    /// otherwise stays unattached, available for reconciliation and audit.
    pub fn variant_of(&self, approval: &Approval) -> Option<usize> {
        if approval.variant_id != 0 {
            return self
                .variants
                .iter()
                .position(|v| v.id == approval.variant_id);
        }
        let mut candidates = self
            .variants
            .iter()
            .enumerate()
            .filter(|(_, v)| v.name == approval.name);
        let (index, _) = candidates.next()?;
        candidates.next().is_none().then_some(index)
    }

    /// The approval Press prints for variant `index`: its latest one, provided it still
    /// describes the variant exactly. Earlier approvals, and one the design has moved on
    /// from, are superseded.
    pub fn current_approval(&self, index: usize) -> Option<&Approval> {
        let latest = self.latest_approval(index)?;
        let mask = self.render(index).ok()?;
        self.approval_matches(latest, index, &mask)
            .then_some(latest)
    }

    /// The latest original proof that still matches the exact shown artwork.
    pub fn matching_preview(
        &self,
        index: usize,
        shown: &crate::fields::Context,
        mask: &Mask,
    ) -> Option<&Approval> {
        let proof = self.latest_approval(index)?;
        (proof.date_blocker().is_none()
            && self.approval_matches(proof, index, mask)
            && proof.matches_preview(&self.master, &self.variants[index], shown, mask))
        .then_some(proof)
    }

    pub fn preview_date_matches(
        &self,
        index: usize,
        shown: &crate::fields::Context,
        now: &crate::fields::Context,
    ) -> Result<bool, String> {
        let variant = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        crate::fields::same_calendar_values(&self.master, variant, shown, now)
    }

    pub fn order_dates_match<'a>(
        &self,
        contexts: impl IntoIterator<Item = &'a crate::fields::Context>,
    ) -> Result<bool, String> {
        let mut contexts = contexts.into_iter();
        for (index, variant) in self.variants.iter().enumerate() {
            let Some(shown) = contexts.next() else {
                return Ok(false);
            };
            if !self.preview_date_matches(index, shown, &crate::fields::Context::now(variant))? {
                return Ok(false);
            }
        }
        Ok(contexts.next().is_none())
    }

    /// The newest approval of variant `index`, current or not; reprints aside.
    fn latest_approval(&self, index: usize) -> Option<&Approval> {
        self.approvals
            .iter()
            .filter(|a| a.original_id() == a.id && self.variant_of(a) == Some(index))
            .max_by_key(|a| a.id)
    }

    /// [`Project::current_approval`] for every variant at once, by index: one pass over the
    /// approvals, and one render per variant that has any.
    pub fn current_approvals(&self) -> Vec<Option<u64>> {
        let mut latest: Vec<Option<&Approval>> = vec![None; self.variants.len()];
        for a in &self.approvals {
            if a.original_id() == a.id
                && let Some(i) = self.variant_of(a)
                && latest[i].is_none_or(|l| a.id > l.id)
            {
                latest[i] = Some(a);
            }
        }
        if latest.iter().any(Option::is_some) && self.validate().is_err() {
            return vec![None; self.variants.len()];
        }
        latest
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let a = (*a)?;
                let mask = self
                    .render_variant(
                        &self.variants[i],
                        &crate::fields::Context::now(&self.variants[i]),
                    )
                    .ok()?;
                self.approval_matches(a, i, &mask).then_some(a.id)
            })
            .collect()
    }

    /// Whether approval `id` is the one Press prints for its variant.
    pub fn is_current(&self, approval: &Approval) -> bool {
        self.variant_of(approval)
            .and_then(|i| self.current_approval(i))
            .is_some_and(|a| a.id == approval.original_id())
    }

    /// Whether `approval` still describes variant `index` exactly as it is now: its text,
    /// quantity, size, resolution, printer, media, finish and the dots `mask` renders.
    pub fn approval_matches(&self, approval: &Approval, index: usize, mask: &Mask) -> bool {
        let (m, Some(v)) = (&self.master, self.variants.get(index)) else {
            return false;
        };
        approval.target_model().is_ok_and(|model| {
            v.calibration
                .as_ref()
                .is_none_or(|sample| sample.check(&model, mask, approval.print_mode).is_ok())
        }) && approval.calibration_density == v.calibration.as_ref().map(|sample| sample.density)
            && approval.renderer == m.renderer
            && approval.name == v.name
            && approval.order_quantity() == v.quantity
            && approval.width_mm == m.width_mm
            && approval.height_mm == m.height_mm
            && approval.dpi == m.dpi
            && approval.printer_name() == m.printer_name()
            && approval.media() == m.media()
            && approval.stock == v.stock
            && approval.stock_product == v.stock_product
            && approval.ribbon == v.ribbon
            && approval.numbered.as_ref().is_none_or(|t| {
                t.variant == *v
                    && t.stamp.parse().is_ok_and(|stamp| {
                        self.fitted_master(&crate::fields::Context {
                            stamp,
                            number: v.counter.start,
                        })
                        .is_ok_and(|master| t.master == *master)
                    })
            })
            && if let Some(date) = &approval.date {
                let Ok(stamp) = date.stamp.parse() else {
                    return false;
                };
                let context = crate::fields::Context {
                    stamp,
                    number: v.counter.start,
                };
                crate::fields::usage(m, v, &context).is_ok_and(|u| u.dates == date.values)
                    && self
                        .render_variant(v, &context)
                        .is_ok_and(|frozen| frozen == approval.mask)
            } else {
                &approval.mask == mask
            }
    }

    pub fn artwork_version(&self) -> DesignVersion {
        DesignVersion {
            title: self.title.clone(),
            master: self.master.clone(),
            variants: self.variants.clone(),
        }
    }

    pub fn capture_version(&mut self) -> Result<(), String> {
        if self.versions.len() >= crate::units::MAX_VERSIONS {
            return Err("The project already has 256 saved versions.".into());
        }
        let snapshot = self.artwork_version();
        if self.versions.last() == Some(&snapshot) {
            return Err(DUPLICATE_VERSION.into());
        }
        self.versions.push(snapshot);
        Ok(())
    }

    /// A fresh run of a finished proof, with the same dots and print mode. A proof that
    /// continued a run in another mode repeats the whole run.
    pub fn repeat_approval(&mut self, original: u64, experimental: bool) -> Result<u64, String> {
        let mut repeat = self
            .approvals
            .iter()
            .find(|a| a.id == original)
            .cloned()
            .ok_or(crate::diag!("validation.unknown_proof"))?;
        repeat
            .print_mode
            .check(&repeat.target_model()?, experimental)?;
        if repeat.original_id() != repeat.id {
            return Err("Choose a serial on the original proof to prepare another reprint.".into());
        }
        if repeat.confirmed != repeat.quantity {
            return Err(RUN_INCOMPLETE.into());
        }
        let id = self.next_approval_id()?;
        repeat.id = id;
        repeat.approved_at = Some(chrono::Utc::now());
        repeat.approved_by = Some(ApprovalOrigin::Person);
        repeat.segments.clear();
        repeat.sent = 0;
        repeat.confirmed = 0;
        // A repeat runs the order again; extras and earlier changes belong to the old run.
        repeat.quantity = repeat.order_quantity();
        repeat.variant_quantity = None;
        repeat.changes.clear();
        repeat.misprints.clear();
        self.approvals.push(repeat);
        Ok(id)
    }

    /// Adds `copies` extra labels to the current original proof's own row, with the same
    /// frozen dots, and returns that proof's number. The addition is recorded, so extras stay
    /// apart from the order quantity.
    pub fn extra_run(
        &mut self,
        original: u64,
        copies: u32,
        experimental: bool,
    ) -> Result<u64, String> {
        self.extra_run_as(original, copies, experimental, ApprovalOrigin::Person)
    }

    pub(crate) fn extra_run_as(
        &mut self,
        original: u64,
        copies: u32,
        experimental: bool,
        by: ApprovalOrigin,
    ) -> Result<u64, String> {
        if !crate::units::COPIES.contains(&copies) {
            return Err("Choose a valid extra copy count.".into());
        }
        let proof = self
            .approvals
            .iter()
            .find(|a| a.id == original)
            .ok_or(crate::diag!("validation.unknown_proof"))?;
        if proof.original_id() != original
            || !self.is_current(proof)
            || proof.date_blocker().is_some()
        {
            return Err("Select the current original proof.".into());
        }
        if self
            .approvals
            .iter()
            .any(|a| a.original_id() == original && a.sent != a.confirmed)
        {
            return Err(EXTRA_RUN_UNCOUNTED.into());
        }
        proof
            .print_mode
            .check(&proof.target_model()?, experimental)?;
        self.next_range(proof, copies)?;
        self.add_extras(original, copies, by)
    }

    pub(crate) fn next_approval_id(&self) -> Result<u64, String> {
        self.approvals
            .iter()
            .map(|a| a.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| "Approval limit reached.".into())
    }

    fn next_variant_id(&self) -> Result<u64, String> {
        self.approvals
            .iter()
            .map(|a| a.variant_id)
            .chain(self.variants.iter().map(|v| v.id))
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| "Variant identity limit reached.".into())
    }

    /// Gives every variant row a stable identity. Rows that already have one keep it, so
    /// approvals recorded against them stay attached.
    pub fn assign_variant_ids(&mut self) -> Result<(), String> {
        for i in 0..self.variants.len() {
            if self.variants[i].id == 0 {
                self.variants[i].id = self.next_variant_id()?;
            }
        }
        Ok(())
    }

    /// Inserts an editable copy of variant `index` straight after it. The copy is a new row
    /// with its own identity, so none of the original's approvals apply to it.
    pub fn duplicate_variant(&mut self, index: usize) -> Result<usize, String> {
        let source = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        if self.variants.len() >= crate::units::MAX_VARIANTS {
            return Err(crate::diag!("validation.variant_limit").into());
        }
        let name = (1..)
            .map(|n| {
                let suffix = if n == 1 {
                    " copy".to_owned()
                } else {
                    format!(" copy {n}")
                };
                let mut name: String = source
                    .name
                    .trim()
                    .chars()
                    .take(crate::units::LINE_CHARS - suffix.len())
                    .collect();
                name.push_str(&suffix);
                name
            })
            .find(|name| self.variants.iter().all(|v| &v.name != name))
            .expect("finite variant list");
        validate_text(
            crate::diag!("settings.files.export_name.variant"),
            &name,
            Some(crate::k!("validation.variant_empty")),
        )?;
        let copy = Variant {
            id: 0,
            name,
            ..source.clone()
        };
        self.variants.insert(index + 1, copy);
        Ok(index + 1)
    }

    pub fn version_copy(&self, index: usize) -> Result<Project, String> {
        self.recovered_copy(
            self.versions
                .get(index)
                .ok_or("Choose an existing saved version.")?
                .clone(),
        )
    }

    /// Open editable artwork as an independent copy, carrying forward serial protections.
    pub fn recovered_copy(&self, artwork: DesignVersion) -> Result<Project, String> {
        Self::validate_artwork(&artwork.title, &artwork.master, &artwork.variants, false)?;
        let mut copy = artwork.editable_copy();
        copy.printed_ledger = self.fork_ledger();
        copy.include_fork_artwork();
        copy.serial_marks = self.serial_marks.clone();
        Ok(copy)
    }

    /// An independent copy of the artwork and variants, for another project or brand. It has
    /// a new identity that points back to `source`, and starts with no approvals, print counts
    /// or saved versions.
    pub fn duplicate(&self, source: Option<String>) -> Project {
        let mut title = format!("{} copy", self.title.trim());
        title = title.chars().take(crate::units::LINE_CHARS).collect();
        Project {
            job_card: None,
            file_state: FileState::default(),
            approvals: Vec::new(),
            serial_marks: self.serial_marks.clone(),
            printed_ledger: self.fork_ledger(),
            versions: Vec::new(),
            version: LEGACY_VERSION,
            identity: Some(Identity::new(source)),
            title,
            master: self.master.clone(),
            variants: self
                .variants
                .iter()
                .map(|v| Variant { id: 0, ..v.clone() })
                .collect(),
        }
    }

    pub fn add_variant(&mut self, name: String) -> Result<usize, String> {
        validate_text(
            crate::diag!("settings.files.export_name.variant"),
            &name,
            Some(crate::k!("validation.variant_empty")),
        )?;
        if self.variants.len() >= crate::units::MAX_VARIANTS {
            return Err(crate::diag!("validation.variant_limit").into());
        }
        self.variants.push(Variant {
            name,
            ..Variant::default()
        });
        if let Err(e) = crate::calibration::check_rows(&self.master, &self.variants) {
            self.variants.pop();
            return Err(e);
        }
        Ok(self.variants.len() - 1)
    }
    pub fn remove_variant(&mut self, index: usize) -> Result<(), String> {
        if self.variants.len() <= 1 || index >= self.variants.len() {
            return Err(crate::diag!("validation.variant_last").into());
        }
        self.variants.remove(index);
        Ok(())
    }
    pub fn approve(&mut self, index: usize) -> Result<u64, String> {
        let variant = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        self.approve_at(index, crate::fields::Context::now(variant))
    }

    /// Approves variant `index` in `mode`, at the current time.
    pub fn approve_with_mode(
        &mut self,
        index: usize,
        mode: PrintMode,
        experimental: bool,
    ) -> Result<u64, String> {
        let variant = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        self.approve_at_mode(
            index,
            crate::fields::Context::now(variant),
            mode,
            experimental,
        )
    }

    pub fn approve_at(
        &mut self,
        index: usize,
        context: crate::fields::Context,
    ) -> Result<u64, String> {
        self.approve_at_mode(index, context, PrintMode::Quality, false)
    }

    /// Freezes variant `index` as shown at `context`, for printing in `mode`.
    ///
    /// Changing the mode of a proof that still describes the variant continues its run: the
    /// new approval covers only the labels the earlier one hasn't printed, and its count must
    /// be settled first.
    pub fn approve_at_mode(
        &mut self,
        index: usize,
        context: crate::fields::Context,
        mode: PrintMode,
        experimental: bool,
    ) -> Result<u64, String> {
        self.approve_as(index, context, mode, experimental, ApprovalOrigin::Person)
    }

    /// [`Project::approve_at_mode`] on behalf of `origin`. When only the quantity differs
    /// from the variant's latest approval, that approval's quantity changes in place and it
    /// keeps its number, its dots and its counts.
    pub(crate) fn approve_as(
        &mut self,
        index: usize,
        context: crate::fields::Context,
        mode: PrintMode,
        experimental: bool,
        origin: ApprovalOrigin,
    ) -> Result<u64, String> {
        if !self.master.unconverted().is_empty() {
            return Err(crate::diag!("validation.unsupported").into());
        }
        // A proof drawn in a stand-in family isn't the artwork that was designed.
        if let Some(warning) = self.master.missing_fonts_warning() {
            return Err(format!(
                "{warning} Install the font or choose another before approving."
            ));
        }
        self.validate()?;
        let model = crate::printers::named(self.master.printer_name())
            .ok_or("Choose a printer this version of Peelwell knows before approving.")?;
        mode.check(&model, experimental)?;
        if self.approvals.iter().any(|a| {
            self.variant_of(a) == Some(index) && a.sent > a.confirmed && a.print_mode != mode
        }) {
            return Err(
                "Count the outstanding labels before approving a different print mode.".into(),
            );
        }
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        let usage = crate::fields::usage(&self.master, v, &context)?;
        let mask = self.render_variant(v, &context)?;
        if let Some(sample) = &v.calibration {
            sample.check(&model, &mask, mode)?;
        }
        if !mask.bits.iter().any(|v| *v != 0) {
            return Err(crate::diag!("validation.empty_proof").into());
        }
        // A proof that can never print isn't approved: the same size rule every print uses.
        if model.has_geometry() {
            crate::device::check_fit(&model, mask.width, mask.height)
                .map_err(|r| format!("{r} Make the label fit the {} to approve it.", model.name))?;
        }
        let id = self.next_approval_id()?;
        let whole = self.variants[index].quantity;
        let mut quantity = whole;
        if let Some(previous) = self.latest_approval(index)
            && previous.print_mode != mode
            && self.approval_matches(previous, index, &mask)
        {
            quantity = previous.quantity - previous.confirmed;
            if quantity == 0 {
                return Err("This run is complete. Repeat the proof to start a new run.".into());
            }
        }
        let mut variant_id = self.variants[index].id;
        if variant_id == 0 {
            variant_id = self.next_variant_id()?;
            self.variants[index].id = variant_id;
        }
        if usage.serial && self.variants[index].counter.id.is_empty() {
            self.variants[index].counter.id = crate::fields::DEFAULT_COUNTER.into();
        }
        let v = &self.variants[index];
        let candidate = Approval {
            calibration_density: v.calibration.as_ref().map(|s| s.density),
            renderer: self.master.renderer,
            approved_at: Some(chrono::Utc::now()),
            approved_by: Some(origin),
            extra_of: None,
            date: (!usage.dates.is_empty()).then(|| crate::numbering::FrozenDate {
                stamp: context.stamp.to_rfc3339(),
                values: usage.dates,
            }),
            numbered: usage
                .serial
                .then(|| {
                    crate::numbering::NumberedTemplate::freeze(
                        self.fitted_master(&context)?.as_ref(),
                        v,
                        &context,
                        &mask,
                    )
                })
                .transpose()?,
            reprint: None,
            variant_id,
            id,
            name: v.name.clone(),
            mask,
            stock: v.stock,
            stock_product: v.stock_product.clone(),
            ribbon: v.ribbon,
            width_mm: self.master.width_mm,
            height_mm: self.master.height_mm,
            dpi: self.master.dpi,
            quantity,
            variant_quantity: (quantity != whole).then_some(whole),
            sent: 0,
            confirmed: 0,
            segments: Vec::new(),
            changes: Vec::new(),
            misprints: Vec::new(),
            print_mode: mode,
            printer: Some(self.master.printer_name().to_string()),
            media: Some(self.master.media()),
            vendor: Some(model.vendor),
            head_dots: Some(model.head_dots),
        };
        if let Some(same) = self.requantify(index, &candidate, origin)? {
            return Ok(same);
        }
        self.approvals.push(candidate);
        Ok(id)
    }
    pub(crate) fn attribute_approval(
        &mut self,
        id: u64,
        origin: ApprovalOrigin,
    ) -> Result<(), String> {
        self.approval_mut(id)?.approved_by = Some(origin);
        Ok(())
    }

    fn approval_mut(&mut self, id: u64) -> Result<&mut Approval, String> {
        self.approvals
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| "Approval does not exist.".into())
    }
    pub fn record_sent(&mut self, id: u64, count: u32) -> Result<(), String> {
        self.reserve_segment(id, count, None, Default::default())
    }

    pub fn reserve_segment(
        &mut self,
        id: u64,
        count: u32,
        roll: Option<crate::roll::RollStatus>,
        settings: crate::profiles::AppliedProfile,
    ) -> Result<(), String> {
        let pages = self.prepare_numbered_segment(id, count, &settings, true)?;
        self.reserve_prepared_segment(id, count, roll, settings, pages.as_ref())
    }

    pub fn check_numbered_balance(&self, proof: &Approval) -> Result<(), String> {
        if proof.reserves_numbers()
            && self
                .approvals
                .iter()
                .any(|a| a.variant_id == proof.variant_id && a.sent != a.confirmed)
        {
            return Err(crate::diag!("workflow.print.blocker.serial_balance").into());
        }
        Ok(())
    }

    pub fn prepare_numbered_segment(
        &self,
        id: u64,
        count: u32,
        settings: &crate::profiles::AppliedProfile,
        experimental: bool,
    ) -> Result<Option<crate::device::PreparedNumbered>, String> {
        let proof = self
            .approvals
            .iter()
            .find(|a| a.id == id)
            .ok_or(crate::diag!("validation.unknown_proof"))?;
        self.check_numbered_balance(proof)?;
        let Some(range) = self.next_range(proof, count)? else {
            return Ok(None);
        };
        let template = proof
            .numbered
            .as_ref()
            .ok_or("Missing numbered template.")?;
        let job = proof.segment_job(count, settings, experimental)?;
        Ok(Some(crate::device::PreparedNumbered::new(
            &job, template, range,
        )?))
    }

    pub fn reserve_prepared_segment(
        &mut self,
        id: u64,
        count: u32,
        roll: Option<crate::roll::RollStatus>,
        mut settings: crate::profiles::AppliedProfile,
        pages: Option<&crate::device::PreparedNumbered>,
    ) -> Result<(), String> {
        let proof = self
            .approvals
            .iter()
            .find(|a| a.id == id)
            .ok_or(crate::diag!("validation.unknown_proof"))?;
        if let Some(density) = proof.calibration_density {
            settings.density = density;
        }
        let serials = crate::device::ready(self, proof, self.is_current(proof), count)
            .map_err(|reason| reason.to_string())?;
        match (&proof.numbered, pages) {
            (Some(template), Some(p))
                if Some(p.range) == serials
                    && p.matches_template(template)?
                    && p.matches_job(&proof.segment_job(count, &settings, true)?) => {}
            (None, None) => {}
            _ => {
                return Err(
                    "The numbered reservation differs from its preflight. Review the run again."
                        .into(),
                );
            }
        }
        let printed = proof
            .numbered
            .as_ref()
            .zip(serials)
            .map(|(t, r)| self.ledger_after_run(t, r, count))
            .transpose()?;
        let a = self.approval_mut(id)?;
        if roll.is_some_and(|r| count > r.left()) {
            return Err(crate::diag!("validation.roll_balance").into());
        }
        a.segments.push(crate::roll::RunSegment {
            stock_usage: None,
            started_at: Some(chrono::Utc::now()),
            printer: None,
            settled_at: None,
            serials,
            roll,
            reserved: count,
            confirmed: 0,
            released: 0,
            settings,
            ran_out: false,
        });
        a.sent += count;
        if let Some(printed) = printed {
            self.printed_ledger = printed;
        }
        Ok(())
    }
    pub fn record_confirmed(&mut self, id: u64, count: u32) -> Result<(), String> {
        let a = self.approval_mut(id)?;
        if count == 0 || count > a.sent - a.confirmed {
            return Err("Confirmed quantity exceeds the submitted balance.".into());
        }
        if let Some(last) = a.segments.last_mut() {
            let applied = count.min(last.pending());
            last.confirmed += applied;
            if applied > 0 && last.pending() == 0 {
                last.settled_at = Some(chrono::Utc::now());
            }
        }
        a.confirmed += count;
        Ok(())
    }
    /// The most recently settled run segment that counted labels, with its approval.
    pub fn last_counted_run(&self) -> Option<(chrono::DateTime<chrono::Utc>, &Approval)> {
        self.approvals
            .iter()
            .flat_map(|a| {
                a.segments
                    .iter()
                    .filter(|s| s.confirmed > 0)
                    .filter_map(move |s| s.settled_at.map(|at| (at, a)))
            })
            .max_by_key(|(at, _)| *at)
    }

    /// Operator verified that these previously submitted copies did not print.
    pub fn release_unsuccessful(&mut self, id: u64, count: u32) -> Result<(), String> {
        let a = self.approval_mut(id)?;
        if count == 0 || count > a.sent - a.confirmed {
            return Err("Only unconfirmed submissions can be released.".into());
        }
        if let Some(last) = a.segments.last_mut() {
            let applied = count.min(last.pending());
            last.released += applied;
            if applied > 0 && last.pending() == 0 {
                last.settled_at = Some(chrono::Utc::now());
            }
        }
        a.sent -= count;
        Ok(())
    }
}

impl Variant {
    pub fn choose_product(&mut self, p: &crate::stock::Product) {
        self.stock = Stock::from_name(&p.colour).unwrap_or(Stock::White);
        self.stock_product = Some(p.into());
    }

    pub fn paper_rgb(&self) -> [u8; 3] {
        self.stock_product
            .as_ref()
            .and_then(|p| crate::stock::preview_rgb(&p.colour))
            .unwrap_or_else(|| self.stock.rgb())
    }
}

impl Approval {
    pub fn paper_rgb(&self) -> [u8; 3] {
        self.stock_product
            .as_ref()
            .and_then(|p| crate::stock::preview_rgb(&p.colour))
            .unwrap_or_else(|| self.stock.rgb())
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn shared_size_follows_the_tightest_variant_and_preserves_frozen_dots() {
        let mut p = Project::original_demo();
        p.master.set_built_in_layout(false).unwrap();
        p.variants.truncate(2);
        p.variants[0].name = "A".into();
        p.variants[1].name = "Lemon balm and rosemary".into();
        p.master.layers = vec![crate::Layer {
            name: "Name".into(),
            x: 6.,
            y: 6.,
            width: 140.,
            height: 48.,
            rotation: 0.,
            locked: false,
            hidden: false,
            group: None,
            kind: crate::LayerKind::text("{name}", 36., false, "center"),
        }];
        // Fitting to printed dots has its own file version.
        if let crate::LayerKind::Text { exact_fit, .. } = &mut p.master.layers[0].kind {
            *exact_fit = false;
        }
        let legacy = serde_json::to_value(&p).unwrap();
        assert!(!legacy.to_string().contains("uniform_size"));
        let loaded: Project = serde_json::from_value(legacy).unwrap();
        let first = p.render(0).unwrap();
        assert_eq!(first, loaded.render(0).unwrap());
        p.approve(0).unwrap();
        let approved = p.approvals.clone();
        let context = crate::fields::Context::now(&p.variants[0]);
        let metrics = |m: &Master, v: &Variant| {
            crate::raster::text_metrics(&m.layers[0], v, m, &context)
                .unwrap()
                .unwrap()
        };
        let longest = metrics(&p.master, &p.variants[1]).size_dots;
        assert!(longest < metrics(&p.master, &p.variants[0]).size_dots);
        if let crate::LayerKind::Text { uniform_size, .. } = &mut p.master.layers[0].kind {
            *uniform_size = true;
        }
        assert_eq!(p.wire_version(), SHARED_TYPE_VERSION);
        let fitted = p.fitted_master(&context).unwrap();
        for variant in &p.variants {
            assert!((metrics(&fitted, variant).size_dots - longest).abs() < 0.001);
        }
        assert_ne!(first, p.render(0).unwrap());
        let preview = p.artwork_at(0, &context, 1).unwrap();
        let output = tempfile::tempdir().unwrap();
        let saved = crate::artwork::save_png(&p, 0, 1, &output.path().join("shared.png")).unwrap();
        assert_eq!(saved.coverage, preview.coverage);
        assert_eq!(approved, p.approvals);
        assert!(p.current_approval(0).is_none());
        p.variants[1].name = "B".into();
        assert_eq!(first, p.render(0).unwrap());
        p.capture_version().unwrap();
        p.master.layers.clear();
        assert_eq!(p.wire_version(), SHARED_TYPE_VERSION);
    }

    #[test]
    fn numbered_proof_keeps_the_shared_size_as_variants_change() {
        let mut p = Project::original_demo();
        p.master.set_built_in_layout(false).unwrap();
        p.master.dynamic_fields = true;
        let mut kind = crate::LayerKind::text("{name} {serial:001}", 36., false, "left");
        if let crate::LayerKind::Text {
            uniform_size,
            kerning,
            exact_fit,
            ..
        } = &mut kind
        {
            *uniform_size = true;
            *kerning = false;
            *exact_fit = false;
        }
        p.master.layers = vec![Layer {
            name: "Number".into(),
            x: 10.,
            y: 8.,
            width: 280.,
            height: 64.,
            rotation: 0.,
            locked: false,
            hidden: false,
            group: None,
            kind,
        }];
        p.variants[0].name = "Parcel".into();
        p.variants[1].name = "Large shipping carton".into();
        p.approve(0).unwrap();
        let a = &p.approvals[0];
        assert!(p.is_current(a));
        let frozen = a.numbered.as_ref().unwrap();
        assert_eq!(frozen.mask(frozen.variant.counter.start).unwrap(), a.mask);
        let old = frozen.clone();
        p.master.layers.clear();
        assert_eq!(p.wire_version(), SHARED_TYPE_VERSION);
        assert_eq!(&old, p.approvals[0].numbered.as_ref().unwrap());
    }

    #[test]
    fn exact_product_freezes_preview_and_keeps_legacy_dots() {
        let mut project = Project::original_demo();
        let old = serde_json::to_value(&project).unwrap();
        let original = project.render(0).unwrap();
        assert!(old["variants"][0].get("stock_product").is_none());
        let legacy: Project = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&legacy).unwrap(), old);
        assert_eq!(legacy.render(0).unwrap(), original);
        let mut product = crate::labels::stock_products().remove(0);
        product.colour = "#914aa0".into();
        project.variants[0].choose_product(&product);
        let id = project.approve(0).unwrap();
        assert_eq!(project.approvals[0].id, id);
        assert_eq!(project.approvals[0].paper_rgb(), [145, 74, 160]);
        assert_eq!(project.approvals[0].mask, original);
        let wire = serde_json::to_value(&project).unwrap();
        assert_eq!(wire["version"], PRODUCT_VERSION);
        let mut reopened: Project = serde_json::from_value(wire).unwrap();
        reopened.validate().unwrap();
        reopened.variants[0].stock_product = None;
        assert!(!reopened.is_current(&reopened.approvals[0]));
        assert_eq!(reopened.approvals[0].paper_rgb(), [145, 74, 160]);
    }

    #[test]
    fn editing_ten_approved_variants_costs_one_preview_per_edit() {
        let mut p = Project::demo();
        p.variants.truncate(1);
        for _ in 1..10 {
            p.duplicate_variant(0).unwrap();
        }
        for i in 0..10 {
            p.approve(i).unwrap();
        }
        FULL_CHECKS.set(0);
        crate::raster::COMPOSITIONS.set(0);
        let started = std::time::Instant::now();
        for i in 0..20 {
            p.variants[0].name = format!("Edited {i}");
            let ctx = crate::fields::Context::now(&p.variants[0]);
            let preview = p.editing_proof_at(0, &ctx).unwrap();
            assert!(preview.reason.is_none());
        }
        eprintln!("20 editing previews: {:?}", started.elapsed());
        assert_eq!(FULL_CHECKS.get(), 0);
        assert_eq!(crate::raster::COMPOSITIONS.get(), 20);
    }

    #[test]
    fn file_version_covers_live_artwork_and_every_editable_snapshot() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("artwork.peelwell");
        let mut project = Project::original_demo();
        let id = project.approve(0).unwrap();
        project.record_sent(id, 2).unwrap();
        project.record_confirmed(id, 1).unwrap();
        let approvals = project.approvals.clone();
        let layer: Layer = serde_json::from_value(serde_json::json!({
            "name":"Rule","x":0,"y":0,"width":40,"height":24,"rotation":0,
            "kind":{"type":"shape","shape":"line","filled":false,"stroke":1}
        }))
        .unwrap();
        project.master.layers.push(layer.clone());
        assert_eq!(serde_json::to_value(&project).unwrap()["version"], 1);
        for (key, value) in [("hidden", true), ("locked", true)] {
            let mut encoded = serde_json::to_value(&layer).unwrap();
            encoded[key] = value.into();
            project.master.layers[0] = serde_json::from_value(encoded).unwrap();
            assert_eq!(serde_json::to_value(&project).unwrap()["version"], 2);
        }
        project.master.layers[0] = layer.clone();
        project.master.layers[0].group = Some(1);
        assert_eq!(serde_json::to_value(&project).unwrap()["version"], 2);
        project.master.layers[0] = layer.clone();
        project.master.layers[0].kind = crate::LayerKind::shape("triangle", 1.);
        assert_eq!(serde_json::to_value(&project).unwrap()["version"], 2);
        project.master.layers[0] = layer;
        if let crate::LayerKind::Shape { options, .. } = &mut project.master.layers[0].kind {
            options.endpoints = Some([0., 0., 1., 1.]);
        }
        project.capture_version().unwrap();
        project.master.layers.clear();
        project.save(&path).unwrap();
        let loaded = Project::load(&path).unwrap();
        assert_eq!(loaded.version, 2);
        assert_eq!(loaded.versions, project.versions);
        assert_eq!(loaded.approvals, approvals);
        let mut loaded = loaded;
        assert_eq!(
            loaded.record_sent(id, 1),
            Err(crate::device::Readiness::Unconfirmed.to_string())
        );
        loaded.release_unsuccessful(id, 1).unwrap();
        loaded.record_sent(id, 1).unwrap();
        loaded.validate().unwrap();
        let mut bytes = serde_json::to_value(loaded).unwrap();
        bytes["version"] = (BOX_RULES_VERSION + 1).into();
        std::fs::write(&path, serde_json::to_vec(&bytes).unwrap()).unwrap();
        assert!(
            Project::load(&path)
                .unwrap_err()
                .contains("Unsupported project version")
        );
    }

    #[test]
    fn version_reopens_as_independent_editable_document() {
        let files = tempfile::tempdir().unwrap();
        let original = files.path().join("order.peelwell");
        let mut p = Project::demo();
        let before = p.variants[0].name.clone();
        p.approve(0).unwrap();
        p.capture_version().unwrap();
        assert_eq!(p.capture_version(), Err(DUPLICATE_VERSION.into()));
        p.variants[0].name = "Changed artwork".into();
        p.save(&original).unwrap();
        let saved = Project::load(&original).unwrap();
        let copy = saved.versions[0].editable_copy();
        assert_eq!(copy.variants[0].name, before);
        assert!(copy.approvals.is_empty() && copy.versions.is_empty());
        assert_eq!(copy.save(&original), Err(DESTINATION_CHANGED.into()));
        copy.save(files.path().join("copy.peelwell")).unwrap();
        assert_eq!(Project::load(original).unwrap(), saved);
    }

    #[test]
    fn duplicate_is_independent_and_remembers_its_source() {
        let mut p = Project::demo();
        p.identity = Some(Identity::new(None));
        p.approve(0).unwrap();
        p.capture_version().unwrap();
        let source = p.identity.as_ref().unwrap().id.clone();
        let copy = p.duplicate(Some(source.clone()));
        assert!(copy.approvals.is_empty() && copy.versions.is_empty());
        assert!(copy.variants.iter().all(|v| v.id == 0));
        assert_eq!(copy.master, p.master);
        let identity = copy.identity.as_ref().unwrap();
        assert_ne!(identity.id, source);
        assert_eq!(identity.source.as_deref(), Some(source.as_str()));
        assert_eq!(p.approvals.len(), 1, "the original keeps its history");
        copy.validate().unwrap();
    }

    #[test]
    fn duplicating_a_full_length_name_preserves_each_copy_suffix() {
        let mut p = Project::demo();
        p.variants[0].name = "é".repeat(crate::units::LINE_CHARS);
        p.duplicate_variant(0).unwrap();
        p.duplicate_variant(0).unwrap();
        assert!(p.variants[1].name.ends_with(" copy 2"));
        assert!(p.variants[2].name.ends_with(" copy"));
        assert_eq!(p.variants[1].name.chars().count(), crate::units::LINE_CHARS);
    }

    #[test]
    fn duplicated_variant_is_a_new_row_after_its_source() {
        let mut p = Project::demo();
        p.approve(0).unwrap();
        let index = p.duplicate_variant(0).unwrap();
        assert_eq!(index, 1);
        assert_eq!(p.variants[1].name, "Sandstone copy");
        assert_eq!(p.variants[1].id, 0);
        assert_eq!(p.variants[1].detail, p.variants[0].detail);
        assert_eq!(p.duplicate_variant(0).unwrap(), 1);
        assert_eq!(p.variants[1].name, "Sandstone copy 2");
        let first = p.variants[0].id;
        p.assign_variant_ids().unwrap();
        assert_eq!(p.variants[0].id, first, "approved rows keep their identity");
        let ids: std::collections::HashSet<_> = p.variants.iter().map(|v| v.id).collect();
        assert_eq!(ids.len(), p.variants.len());
        assert!(!ids.contains(&0));
        p.validate().unwrap();
    }

    #[test]
    fn files_without_an_identity_still_open_and_gain_one_on_save() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("older.peelwell");
        let mut legacy = serde_json::to_value(Project::demo()).unwrap();
        legacy.as_object_mut().unwrap().remove("identity");
        std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let mut p = Project::load(&path).unwrap();
        assert!(p.identity.is_none());
        p.identity = Some(Identity::new(None));
        p.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap().identity, p.identity);

        let mut bad = p.clone();
        bad.identity = Some(Identity {
            id: "not hex".into(),
            source: None,
        });
        assert!(bad.validate().is_err());
    }

    #[test]
    fn legacy_design_renders_the_original_dots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("storage.peelwell");
        std::fs::write(
            &path,
            include_bytes!("../tests/fixtures/legacy-design.json"),
        )
        .unwrap();
        let project = Project::load(path).unwrap();
        let mask = project.render(0).unwrap();
        assert_eq!((mask.width, mask.height), (472, 236));
        assert_eq!(
            blake3::hash(&mask.bits).to_hex().as_str(),
            "bb266887bc87da1671e375109fda2b3ff00e1560b13c6fa808677b849ad6ce7e"
        );
    }

    #[test]
    fn files_from_before_other_printers_open_as_m3_gap_designs_unchanged() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("m3-era.peelwell");
        let mut p = Project::demo();
        p.approve(0).unwrap();
        let mask = p.approvals[0].mask.clone();
        // A file written before the printer and media fields existed.
        let mut legacy = serde_json::to_value(&p).unwrap();
        for approval in legacy["approvals"].as_array_mut().unwrap() {
            let a = approval.as_object_mut().unwrap();
            a.remove("printer");
            a.remove("media");
            a.remove("vendor");
            a.remove("head_dots");
        }
        assert!(legacy["master"].get("printer").is_none());
        std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let old = Project::load(&path).unwrap();
        assert_eq!(old.master.printer_name(), "M3");
        assert_eq!(old.master.media(), Media::Gap);
        assert_eq!(old.master.dpi, 300);
        let a = &old.approvals[0];
        assert_eq!((a.printer_name(), a.media()), ("M3", Media::Gap));
        assert_eq!(a.target_model().unwrap().name, "M3");
        assert_eq!(a.mask, mask, "the approved dots are untouched");
        assert_eq!(old.render(0).unwrap(), mask);
        // Saving it again adds nothing, so the file stays readable by older builds.
        old.save(&path).unwrap();
        let again: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(again["master"].get("printer").is_none());
        for added_later in [
            "printer",
            "media",
            "vendor",
            "head_dots",
            "print_mode",
            "variant_quantity",
        ] {
            assert!(again["approvals"][0].get(added_later).is_none());
        }
    }

    #[test]
    fn a_mode_change_keeps_the_earlier_proof_its_dots_and_its_counts() {
        let mut project = Project::demo();
        let quality = project.approve(0).unwrap();
        project.record_sent(quality, 1).unwrap();
        // An uncounted label must be settled before another mode is approved.
        assert!(
            project
                .approve_with_mode(0, PrintMode::Speed, true)
                .unwrap_err()
                .contains("outstanding")
        );
        project.record_confirmed(quality, 1).unwrap();
        let prior = project.approvals[0].clone();
        let fast = project
            .approve_with_mode(0, PrintMode::Speed, true)
            .unwrap();
        assert_eq!(
            project.approvals[0], prior,
            "the earlier proof is untouched"
        );
        let speed = project.current_approval(0).unwrap();
        assert_eq!(speed.id, fast);
        assert_eq!(speed.mask, prior.mask);
        assert_eq!((speed.quantity, speed.variant_quantity), (99, Some(100)));
        assert_eq!(serde_json::to_value(speed).unwrap()["print_mode"], "speed");
        assert!(!project.is_current(&prior));
    }

    #[test]
    fn changing_modes_continues_only_the_counted_balance() {
        let mut project = Project::demo();
        project.variants[0].quantity = 500;
        let first = project.approve(0).unwrap();
        project.record_sent(first, 400).unwrap();
        project.record_confirmed(first, 400).unwrap();
        assert!(
            project
                .approve_with_mode(0, PrintMode::Speed, false)
                .unwrap_err()
                .contains("experimental")
        );
        let fast = project
            .approve_with_mode(0, PrintMode::Speed, true)
            .unwrap();
        assert_eq!(project.current_approval(0).unwrap().quantity, 100);
        project.record_sent(fast, 20).unwrap();
        project.record_confirmed(fast, 18).unwrap();
        project.release_unsuccessful(fast, 2).unwrap();
        let quality = project.approve(0).unwrap();
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("remaining.peelwell");
        project.save(&path).unwrap();
        let mut project = Project::load(&path).unwrap();
        assert_eq!(project.variants[0].quantity, 500);
        let current = project.current_approval(0).unwrap();
        assert_eq!((current.id, current.quantity), (quality, 82));
        assert_eq!(
            project.record_sent(quality, 83),
            Err(crate::device::Readiness::Copies.to_string())
        );
        project.record_sent(quality, 82).unwrap();
        project.record_confirmed(quality, 82).unwrap();
        assert!(
            project
                .approve_with_mode(0, PrintMode::Speed, true)
                .unwrap_err()
                .contains("complete")
        );
        // A repeat of the continuation prints the whole run again.
        let again = project.repeat_approval(quality, false).unwrap();
        assert_eq!(project.current_approval(0).unwrap().id, again);
        assert_eq!(project.current_approval(0).unwrap().quantity, 500);
        project.variants[0].quantity += 1;
        assert!(project.current_approval(0).is_none());
    }

    #[test]
    fn edited_artwork_starts_a_full_run_in_either_mode() {
        let mut project = Project::demo();
        let first = project.approve(0).unwrap();
        project.record_sent(first, 10).unwrap();
        project.record_confirmed(first, 10).unwrap();
        project.variants[0].detail = "SPECIMEN 01B".into();
        project
            .approve_with_mode(0, PrintMode::Speed, true)
            .unwrap();
        let speed = project.current_approval(0).unwrap();
        assert_eq!((speed.quantity, speed.variant_quantity), (100, None));
    }

    #[test]
    fn repeating_a_speed_run_requires_the_current_opt_in() {
        let mut project = Project::demo();
        let fast = project
            .approve_with_mode(0, PrintMode::Speed, true)
            .unwrap();
        let count = project.approvals[0].quantity;
        project.record_sent(fast, count).unwrap();
        project.record_confirmed(fast, count).unwrap();
        assert!(
            project
                .repeat_approval(fast, false)
                .unwrap_err()
                .contains("experimental")
        );
        assert_eq!(project.approvals.len(), 1);
        let repeat = project.repeat_approval(fast, true).unwrap();
        let current = project.current_approval(0).unwrap();
        assert_eq!((current.id, current.print_mode), (repeat, PrintMode::Speed));
    }

    #[test]
    fn speed_needs_a_maker_with_a_per_job_mode() {
        let mut project = Project::demo();
        project.master.printer = Some("QL-800".into());
        assert!(
            project
                .approve_with_mode(0, PrintMode::Speed, true)
                .unwrap_err()
                .contains("no per-job speed mode")
        );
    }

    #[test]
    fn version_seven_is_written_for_a_table_or_a_speed_proof_and_not_otherwise() {
        let written = |project: &Project| -> u64 {
            serde_json::to_value(project).unwrap()["version"]
                .as_u64()
                .unwrap()
        };
        let neither = Project::original_demo();
        assert_eq!(written(&neither), u64::from(LEGACY_VERSION));
        let mut quality = Project::original_demo();
        quality.approve(0).unwrap();
        assert_eq!(written(&quality), u64::from(LEGACY_VERSION));
        let mut speed = Project::original_demo();
        speed.approve_with_mode(0, PrintMode::Speed, true).unwrap();
        assert_eq!(written(&speed), u64::from(TABLE_SPEED_VERSION));
        let mut table = Project::original_demo();
        table.master.layers.push(crate::Layer {
            locked: false,
            hidden: false,
            group: None,
            name: "Table".into(),
            x: 10.0,
            y: 10.0,
            width: 120.0,
            height: 60.0,
            rotation: 0.0,
            kind: crate::LayerKind::Table {
                table: crate::tables::Table::new(2, 2).unwrap(),
            },
        });
        assert_eq!(written(&table), u64::from(TABLE_SPEED_VERSION));
        table.approve_with_mode(0, PrintMode::Speed, true).unwrap();
        assert_eq!(written(&table), u64::from(TABLE_SPEED_VERSION));
    }

    #[test]
    fn speed_files_need_a_newer_reader_even_after_changing_back_to_quality() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speed.peelwell");
        let mut project = Project::original_demo();
        project.approve(0).unwrap();
        project.save(&path).unwrap();
        let saved = |path: &Path| -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };
        assert_eq!(saved(&path)["version"], LEGACY_VERSION);
        assert!(saved(&path)["approvals"][0].get("print_mode").is_none());
        let fast = project
            .approve_with_mode(0, PrintMode::Speed, true)
            .unwrap();
        project.save(&path).unwrap();
        assert_eq!(saved(&path)["version"], TABLE_SPEED_VERSION);
        let mut project = Project::load(&path).unwrap();
        assert_eq!(project.current_approval(0).unwrap().id, fast);
        assert_eq!(project.approvals[0].print_mode, PrintMode::Quality);
        project.approve(0).unwrap();
        project.save(&path).unwrap();
        assert_eq!(saved(&path)["version"], TABLE_SPEED_VERSION);
    }

    #[test]
    fn a_continuation_can_never_claim_more_than_its_run() {
        let mut project = Project::demo();
        project.approve(0).unwrap();
        project.approvals[0].variant_quantity = Some(10);
        assert_eq!(project.validate(), Err(INVALID_TOTALS.into()));
        project.approvals[0].variant_quantity = Some(2_000_000);
        assert_eq!(project.validate(), Err(INVALID_TOTALS.into()));
        project.approvals[0].variant_quantity = Some(200);
        project.validate().unwrap();
    }

    #[test]
    fn save_checks_the_destination_again_under_the_document_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jars.peelwell");
        let checks = std::cell::Cell::new(0u8);
        let result = Project::demo().save_checked(&path, |_| {
            checks.set(checks.get() + 1);
            if checks.get() == 1 {
                Ok(())
            } else {
                Err("Destination is no longer available.".into())
            }
        });
        assert_eq!(result, Err("Destination is no longer available.".into()));
        assert_eq!(checks.get(), 2);
        assert!(!path.exists());
    }

    #[test]
    fn extra_copies_keep_the_original_current_and_old_extra_rows_still_load() {
        let mut p = Project::original_demo();
        let original = p.approve(0).unwrap();
        let original_mask = p.approvals[0].mask.clone();
        let ordered = p.approvals[0].quantity;
        assert!(!serde_json::to_string(&p).unwrap().contains("changes"));
        assert_eq!(p.extra_run(original, 5, false).unwrap(), original);
        assert_eq!(
            serde_json::to_value(&p).unwrap()["version"],
            WORKFLOW_VERSION
        );
        assert_eq!(p.current_approval(0).unwrap().id, original);
        assert_eq!(p.approvals.len(), 1);
        assert_eq!(p.approvals[0].mask, original_mask);
        assert_eq!(
            (p.approvals[0].ordered(), p.approvals[0].extras()),
            (ordered, 5)
        );
        p.record_sent(original, 5).unwrap();
        assert_eq!(
            p.extra_run(original, 1, false),
            Err(EXTRA_RUN_UNCOUNTED.into())
        );
        p.record_confirmed(original, 5).unwrap();
        p.validate().unwrap();

        // Earlier releases kept extras as their own approval. Such files still load, and
        // their frozen dots must still be the original's.
        let id = p.next_approval_id().unwrap();
        p.approvals.push(Approval {
            id,
            extra_of: Some(original),
            quantity: 2,
            variant_quantity: None,
            sent: 0,
            confirmed: 0,
            segments: Vec::new(),
            changes: Vec::new(),
            misprints: Vec::new(),
            ..p.approvals[0].clone()
        });
        p.validate().unwrap();
        assert!(p.is_current(&p.approvals[1]));
        p.approvals[1].mask.bits[0] ^= 128;
        assert_eq!(p.validate(), Err(EXTRA_RUN_MISMATCH.into()));
    }

    #[test]
    fn a_proof_prints_only_on_the_maker_and_printhead_it_was_approved_for() {
        let mut p = Project::demo();
        p.approve(0).unwrap();
        let approved = p.approvals[0].clone();
        assert_eq!(approved.vendor, Some(crate::printers::Vendor::Niimbot));
        assert_eq!(approved.head_dots, Some(851));
        assert_eq!(p.current_approval(0).unwrap().id, approved.id);
        for changed in [
            Approval {
                head_dots: Some(384),
                ..approved.clone()
            },
            Approval {
                vendor: Some(crate::printers::Vendor::Brother),
                ..approved.clone()
            },
        ] {
            assert_eq!(
                changed.target_model().unwrap_err(),
                crate::diag!("validation.head")
            );
            p.approvals[0] = changed;
            assert!(
                p.current_approval(0).is_none(),
                "a changed head supersedes it"
            );
            assert_eq!(
                p.approvals[0]
                    .segment_job(1, &Default::default(), true)
                    .err()
                    .unwrap(),
                crate::diag!("validation.head")
            );
        }
    }

    #[test]
    fn retargeting_keeps_the_artwork_size_and_new_approvals_record_the_printer() {
        let mut p = Project::demo();
        // A 12 mm roll, so the label fits under the D11's printhead after retargeting.
        p.master.height_mm = 12.0;
        p.master.layers.push(crate::Layer {
            locked: false,
            hidden: false,
            group: None,
            name: "Box".into(),
            x: 30.0,
            y: 12.0,
            width: 120.0,
            height: 60.0,
            rotation: 0.0,
            kind: crate::LayerKind::Shape {
                shape: "rect".into(),
                filled: true,
                stroke: 2.0,
                options: Default::default(),
            },
        });
        let mut text = p.master.layers[0].clone();
        text.kind = crate::LayerKind::text("Outlined", 12., false, "left");
        if let crate::LayerKind::Text { outline_dots, .. } = &mut text.kind {
            *outline_dots = 3;
        }
        p.master.layers.push(text);
        let before = p.render(0).unwrap();
        let d11 = crate::printers::named("D11").unwrap();
        p.master.retarget(&d11).unwrap();
        assert_eq!((p.master.dpi, p.master.printer_name()), (203, "D11"));
        let layer = &p.master.layers[0];
        assert!(matches!(
            &p.master.layers[1].kind,
            crate::LayerKind::Text {
                outline_dots: 2,
                ..
            }
        ));
        let k = 203.0 / 300.0;
        assert!((layer.x - 30.0 * k).abs() < 1e-3 && (layer.width - 120.0 * k).abs() < 1e-3);
        let after = p.render(0).unwrap();
        assert_eq!(after.dpi, 203);
        let mm = crate::units::dots_to_mm;
        assert!((mm(after.width, 203) - mm(before.width, 300)).abs() < 0.2);
        let id = p.approve(0).unwrap();
        let a = p.approvals.iter().find(|a| a.id == id).unwrap();
        assert_eq!((a.printer_name(), a.dpi), ("D11", 203));
        // A repeat run keeps what the proof was approved for.
        let total = a.quantity;
        p.record_sent(id, total).unwrap();
        p.record_confirmed(id, total).unwrap();
        let again = p.repeat_approval(id, false).unwrap();
        assert_eq!(
            p.approvals
                .iter()
                .find(|a| a.id == again)
                .unwrap()
                .printer_name(),
            "D11"
        );
        p.validate().unwrap();
    }

    #[test]
    fn a_label_wider_than_the_printhead_is_never_approved() {
        let mut p = Project::demo();
        // 100 mm across the M3's 72 mm printable width.
        p.master.width_mm = 100.0;
        let error = p.approve(0).unwrap_err();
        assert!(
            error.contains("dots across the printhead") && error.contains("M3"),
            "{error}"
        );
        assert!(p.approvals.is_empty());
        let mask = p.render(0).unwrap();
        let model = p.master.printer_model().unwrap();
        // The rule printing uses refuses the same label.
        assert!(matches!(
            crate::device::check_fit(&model, mask.width, mask.height),
            Err(crate::device::Refusal::TooWide { .. })
        ));
        p.master.width_mm = 70.0;
        p.approve(0).unwrap();
    }

    #[test]
    fn repeat_requires_completion_and_preserves_the_original_ledger() {
        let mut p = Project::demo();
        let id = p.approve(0).unwrap();
        let count = p.approvals[0].quantity;
        assert_eq!(p.repeat_approval(id, false), Err(RUN_INCOMPLETE.into()));
        p.record_sent(id, count).unwrap();
        assert_eq!(p.repeat_approval(id, false), Err(RUN_INCOMPLETE.into()));
        p.record_confirmed(id, count).unwrap();
        let original = p.approvals[0].clone();
        let new_id = p.repeat_approval(id, false).unwrap();
        assert_ne!(new_id, id);
        assert_eq!(p.approvals[0], original);
        assert_eq!(p.approvals[1].mask, original.mask);
        assert_eq!((p.approvals[1].sent, p.approvals[1].confirmed), (0, 0));
        p.validate().unwrap();
    }
}

#[cfg(all(test, unix))]
#[test]
fn saves_refuse_symlinked_and_busy_lock_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("design.peelwell");
    let project = Project::demo();
    let lock = Project::lock_path(&path).unwrap();
    let outside = dir.path().join("untouched");
    std::fs::write(&outside, b"unchanged").unwrap();
    std::os::unix::fs::symlink(&outside, &lock).unwrap();
    assert!(project.save(&path).is_err());
    std::fs::remove_file(&lock).unwrap();
    let busy = std::fs::File::create_new(&lock).unwrap();
    busy.lock().unwrap();
    assert!(project.save(&path).unwrap_err().contains("lock"));
    assert!(!path.exists());
    assert_eq!(std::fs::read(outside).unwrap(), b"unchanged");
    drop(busy);
    project.save(path).unwrap();
}
