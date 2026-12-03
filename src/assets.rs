//! The asset library: logos, text blocks, codes and design templates kept for reuse across
//! designs. Each asset is one JSON file in the user's data directory (templates keep their
//! design beside it), so a damaged file costs one asset, never the library.
use std::fs;
use std::path::{Path, PathBuf};

use crate::layers::MAX_NAME;
use crate::{CodeKind, ImageSource, Layer, LayerKind, Logo, Master, Project};
use serde::{Deserialize, Serialize};

const ASSET_VERSION: u8 = 1;
/// Logos are at most 2 megapixels, so an asset file stays well under this.
const FILE_LIMIT: u64 = 4 * 1024 * 1024;
pub const MAX_ASSETS: usize = 500;
const MAX_VALUE: usize = 2048;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Content {
    /// A 1-bit logo placed as an image layer, with the greyscale picture it came from when
    /// it was saved with one.
    Logo {
        logo: Logo,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<ImageSource>,
    },
    /// A block of text placed as a text layer.
    Text { value: String, bold: bool },
    /// A QR code, barcode or other machine-readable code.
    Code { value: String, code: CodeKind },
    /// A whole design kept to start new ones from. The design is in `<id>.peelwell`.
    Template {
        printer: String,
        width_mm: f32,
        height_mm: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Logo,
    Text,
    Code,
    Template,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Logo, Kind::Text, Kind::Code, Kind::Template];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub version: u8,
    pub id: String,
    pub name: String,
    pub created: u64,
    pub content: Content,
}

impl Asset {
    pub fn kind(&self) -> Kind {
        match self.content {
            Content::Logo { .. } => Kind::Logo,
            Content::Text { .. } => Kind::Text,
            Content::Code { .. } => Kind::Code,
            Content::Template { .. } => Kind::Template,
        }
    }

    /// One line describing the asset, for lists.
    pub fn summary(&self) -> String {
        match &self.content {
            Content::Logo { logo, .. } => {
                format!("Logo · {} × {} dots", logo.width, logo.height)
            }
            Content::Text { value, .. } => {
                let line: String = value
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(60)
                    .collect();
                format!("Text · {line}")
            }
            Content::Code { value, code } => format!(
                "{} · {}",
                code.title(),
                value.chars().take(60).collect::<String>()
            ),
            Content::Template {
                printer,
                width_mm,
                height_mm,
            } => format!(
                "Template · {} · {width_mm} × {height_mm} mm",
                crate::printers::display_name(printer)
            ),
        }
    }

    fn validate(&self) -> Result<(), String> {
        valid_name(&self.name)?;
        if self.version > ASSET_VERSION {
            return Err("it was saved by a newer Peelwell".into());
        }
        if self.id.len() != 32 || !self.id.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("its identity is invalid".into());
        }
        match &self.content {
            Content::Logo { logo, source } => probe(LayerKind::Image {
                logo: logo.clone(),
                source: source.clone(),
                binding: None,
            }),
            Content::Text { value, .. } => valid_value(value, false),
            Content::Code { value, code } => {
                valid_value(value, *code == CodeKind::Code128)?;
                crate::check_value(*code, value, false)
            }
            Content::Template { .. } => Ok(()),
        }
    }

    /// Whether the asset matches a search, by name or content.
    pub fn matches(&self, q: &str) -> bool {
        q.is_empty()
            || self.name.to_lowercase().contains(q)
            || match &self.content {
                Content::Text { value, .. } | Content::Code { value, .. } => {
                    value.to_lowercase().contains(q)
                }
                Content::Template { printer, .. } => printer.to_lowercase().contains(q),
                Content::Logo { .. } => false,
            }
    }
}

fn valid_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("Give it a name of 1–{MAX_NAME} characters."));
    }
    Ok(())
}

fn valid_value(value: &str, ascii: bool) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().count() > MAX_VALUE {
        return Err(format!("Enter 1–{MAX_VALUE} characters."));
    }
    if value.chars().any(|c| c.is_control() && c != '\n') {
        return Err("Remove control characters.".into());
    }
    if ascii && !value.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
        return Err("Code 128 takes plain letters, digits, spaces and punctuation.".into());
    }
    Ok(())
}

/// Checks that a layer of this kind renders on a small label, so a bad asset is caught when
/// it's added rather than when it's placed.
fn probe(kind: LayerKind) -> Result<(), String> {
    let mut project = Project::demo();
    project.master.layers = vec![Layer {
        locked: false,
        hidden: false,
        group: None,
        name: "probe".into(),
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
        rotation: 0.0,
        kind,
    }];
    project.validate()?;
    project.render(0).map(|_| ())
}

pub fn data_dir() -> Option<PathBuf> {
    crate::dirs::data_dir().map(|d| d.join("assets"))
}

/// The assets on disk and what couldn't be read.
pub struct Library {
    dir: Option<PathBuf>,
    pub items: Vec<Asset>,
    /// Files that couldn't be read, with why. They're left where they are.
    pub skipped: Vec<String>,
}

impl Library {
    pub fn load() -> Self {
        Self::from_dir(data_dir())
    }

    pub fn from_dir(dir: Option<PathBuf>) -> Self {
        let mut lib = Library {
            dir,
            items: Vec::new(),
            skipped: Vec::new(),
        };
        lib.reload();
        lib
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    pub fn reload(&mut self) {
        self.items.clear();
        self.skipped.clear();
        let Some(dir) = &self.dir else {
            return;
        };
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                self.skipped.push(format!("{}: {e}", dir.display()));
                return;
            }
        };
        let mut excess = 0usize;
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    self.skipped.push(e.to_string());
                    continue;
                }
            };
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if self.items.len() >= MAX_ASSETS {
                excess += 1;
                continue;
            }
            match read_asset(&path) {
                Ok(asset) => self.items.push(asset),
                Err(e) => self.skipped.push(format!(
                    "{}: {e}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
            }
        }
        if excess > 0 {
            self.skipped.push(format!(
                "{excess} more files exceed the {MAX_ASSETS} asset limit."
            ));
        }
        self.sort_items();
    }

    fn sort_items(&mut self) {
        self.items.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
    }

    pub fn get(&self, id: &str) -> Option<&Asset> {
        self.items.iter().find(|a| a.id == id)
    }

    fn writable_dir(&self) -> Result<&Path, String> {
        let dir = self
            .dir
            .as_deref()
            .ok_or("No data directory is available for the asset library.")?;
        fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
        Ok(dir)
    }

    fn lock(&self) -> Result<fs::File, String> {
        Self::lock_folder(self.writable_dir()?)
    }

    pub(crate) fn lock_folder(dir: &Path) -> Result<fs::File, String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join("library.lock");
        let lock = crate::dirs::open_lock(path)
            .map_err(|e| format!("Cannot open the asset library lock: {e}"))?;
        lock.lock()
            .map_err(|e| format!("Cannot lock the asset library: {e}"))?;
        Ok(lock)
    }

    fn add(
        &mut self,
        name: &str,
        content: Content,
        template: Option<&Project>,
    ) -> Result<String, String> {
        let _lock = self.lock()?;
        self.reload();
        if self.items.len() >= MAX_ASSETS {
            return Err(format!(
                "The asset library holds up to {MAX_ASSETS} assets."
            ));
        }
        let asset = Asset {
            version: ASSET_VERSION,
            id: crate::new_id(),
            name: name.trim().to_string(),
            created: crate::library::now(),
            content,
        };
        asset.validate()?;
        let dir = self.writable_dir()?.to_path_buf();
        if let Some(project) = template {
            project.save(dir.join(format!("{}.peelwell", asset.id)))?;
        }
        if let Err(e) = write_asset(&dir, &asset) {
            let _ = fs::remove_file(dir.join(format!("{}.peelwell", asset.id)));
            return Err(e);
        }
        let id = asset.id.clone();
        self.items.push(asset);
        self.sort_items();
        Ok(id)
    }

    /// Saves a picture (PNG, JPEG, WebP, BMP, GIF or SVG) as a logo, keeping its greyscale
    /// source so it can be dithered again once placed.
    pub fn add_logo(&mut self, name: &str, image: &Path) -> Result<String, String> {
        let source = ImageSource::open(image)?;
        let (w, h) = source.oriented_size();
        let logo = source.dots(w, h)?;
        self.add(
            name,
            Content::Logo {
                logo,
                source: Some(source),
            },
            None,
        )
    }

    pub fn add_text(&mut self, name: &str, value: &str) -> Result<String, String> {
        self.add(
            name,
            Content::Text {
                value: value.trim_end().to_string(),
                bold: false,
            },
            None,
        )
    }

    pub fn add_code(&mut self, name: &str, value: &str, code: CodeKind) -> Result<String, String> {
        self.add(
            name,
            Content::Code {
                value: value.trim().to_string(),
                code,
            },
            None,
        )
    }

    /// Keeps a copy of a design to start new ones from: its artwork and variants, without
    /// proofs, print counts, versions or identity.
    pub fn add_template(&mut self, name: &str, project: &Project) -> Result<String, String> {
        let mut copy = project.duplicate(None);
        copy.identity = None;
        copy.validate()?;
        let content = Content::Template {
            printer: copy.master.printer_name().to_string(),
            width_mm: copy.master.width_mm,
            height_mm: copy.master.height_mm,
        };
        self.add(name, content, Some(&copy))
    }

    /// A new, unsaved design from a template: a fresh identity, no proofs or history.
    pub fn instantiate(&self, id: &str) -> Result<Project, String> {
        let asset = self
            .get(id)
            .ok_or("That template is no longer in the library.")?;
        if asset.kind() != Kind::Template {
            return Err("That asset isn't a template.".into());
        }
        let dir = self.dir.as_deref().ok_or("No data directory.")?;
        let path = dir.join(format!("{id}.peelwell"));
        if path.is_symlink() {
            return Err("A template must be a regular file in the asset folder.".into());
        }
        let project = Project::load_managed(path)
            .map_err(|e| format!("The template's design couldn't be read: {e}"))?;
        let mut fresh = project.duplicate(None);
        fresh.master.renderer = crate::RendererRevision::Crisp;
        fresh.title = asset.name.clone();
        Ok(fresh)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        valid_name(name)?;
        let _lock = self.lock()?;
        let dir = self.writable_dir()?.to_path_buf();
        let asset = self
            .items
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or("That asset is no longer in the library.")?;
        if read_asset(&dir.join(format!("{id}.json")))? != *asset {
            return Err("This asset changed. Refresh the library before renaming it.".into());
        }
        let mut next = asset.clone();
        next.name = name.trim().to_string();
        write_asset(&dir, &next)?;
        *asset = next;
        self.sort_items();
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> Result<String, String> {
        let _lock = self.lock()?;
        let dir = self.writable_dir()?.to_path_buf();
        let ix = self
            .items
            .iter()
            .position(|a| a.id == id)
            .ok_or("That asset is no longer in the library.")?;
        if read_asset(&dir.join(format!("{id}.json")))? != self.items[ix] {
            return Err("This asset changed. Refresh the library before deleting it.".into());
        }
        fs::remove_file(dir.join(format!("{id}.json")))
            .map_err(|e| format!("Couldn't delete the asset: {e}"))?;
        // A template's design goes with it; a missing one is already gone.
        match fs::remove_file(dir.join(format!("{id}.peelwell"))) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let name = self.items.remove(ix).name;
                return Err(format!(
                    "Deleted “{name}”, but its design file couldn't be removed: {e}"
                ));
            }
        }
        Ok(self.items.remove(ix).name)
    }
}

fn read_asset(path: &Path) -> Result<Asset, String> {
    if path.is_symlink() {
        return Err("An asset must be a regular file in the asset folder.".into());
    }
    let bytes = crate::dirs::open_regular(path)
        .and_then(|file| crate::dirs::read_bounded(file, FILE_LIMIT as usize, "larger than 4 MiB"))
        .map_err(|e| e.to_string())?;
    let asset: Asset = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if path.file_stem().and_then(|s| s.to_str()) != Some(asset.id.as_str()) {
        return Err("its file name doesn't match its identity".into());
    }
    asset.validate()?;
    Ok(asset)
}

fn write_asset(dir: &Path, asset: &Asset) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(asset).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    crate::dirs::atomic_write(&dir.join(format!("{}.json", asset.id)), &bytes)
        .map_err(|e| format!("Couldn't save the asset: {e}"))
}

/// Places an asset in a design's shared artwork, centred and sized to the label like the
/// layer editor's own inserts. Returns the new layer's index.
pub fn place(master: &mut Master, asset: &Asset) -> Result<usize, String> {
    if master.layers.len() >= crate::layer_limits::MAX_LAYERS {
        return Err("This design has reached its 1,000-layer limit.".into());
    }
    let (w, h) = master.size_dots()?;
    let (w, h) = (w as f32, h as f32);
    let (max_w, max_h) = crate::image_prep::picture_bounds(w, h);
    let (kind, width, height) = match &asset.content {
        Content::Logo {
            source: Some(source),
            ..
        } => crate::image_prep::new_image(source.clone(), max_w, max_h)?,
        Content::Logo { logo, source: None } => {
            let scale = (max_w / logo.width as f32)
                .min(max_h / logo.height as f32)
                .min(1.0);
            (
                LayerKind::image(logo.clone()),
                (logo.width as f32 * scale).round().max(1.0),
                (logo.height as f32 * scale).round().max(1.0),
            )
        }
        Content::Text { value, bold } => {
            // Size the type so the longest line fits 80% of the width (glyphs average about
            // 0.55 em), capped at the layer editor's default for short text.
            let lines = value.lines().count().max(1) as f32;
            let longest = value
                .lines()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            let font_size = (h * 0.14)
                .min(w * 0.8 / (longest * 0.55))
                .min(h * 0.8 / (lines * 1.3))
                .max(1.0)
                .round();
            (
                LayerKind::text(value.clone(), font_size, *bold, "center"),
                (w * 0.9).round(),
                (font_size * 1.3 * lines).min(h).round(),
            )
        }
        Content::Code { value, code } if !code.is_linear() => {
            let side = (w.min(h) * 0.7).round().max(8.0);
            let height = if *code == CodeKind::Pdf417 {
                (side * 0.5).round().max(8.0)
            } else {
                side
            };
            let width = if *code == CodeKind::Pdf417 {
                (w * 0.85).round()
            } else {
                side
            };
            (LayerKind::code(value.clone(), *code), width, height)
        }
        Content::Code { value, code } => (
            LayerKind::code(value.clone(), *code),
            (w * 0.85).round(),
            (h * 0.35).round().max(8.0),
        ),
        Content::Template { .. } => {
            return Err("Start a new design from a template instead of placing it.".into());
        }
    };
    let [x, y] = crate::arrange::free_position(master, [w, h], [width, height]);
    let layer = Layer {
        locked: false,
        hidden: false,
        group: None,
        name: asset.name.clone(),
        x,
        y,
        width,
        height,
        rotation: 0.0,
        kind,
    };
    let mut next = master.clone();
    next.layers.push(layer);
    let mut check = Project::demo();
    check.master = next.clone();
    check.validate()?;
    check.render(0)?;
    *master = next;
    Ok(master.layers.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(dir: &Path) -> PathBuf {
        let path = dir.join("mark.png");
        let file = fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 4, 2);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[0, 255, 0, 255, 255, 0, 255, 0])
            .unwrap();
        path
    }

    #[test]
    fn stale_asset_edits_cannot_resurrect_or_overwrite_another_windows_change() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Library::from_dir(Some(dir.path().into()));
        let id = first.add_text("Original", "Label").unwrap();
        let mut second = Library::from_dir(Some(dir.path().into()));
        second.rename(&id, "New name").unwrap();
        assert!(first.rename(&id, "Older edit").is_err());
        assert!(first.delete(&id).is_err());
        first.reload();
        assert_eq!(first.get(&id).unwrap().name, "New name");
        second.delete(&id).unwrap();
        assert!(first.rename(&id, "Resurrected").is_err());
        first.reload();
        assert!(first.get(&id).is_none());
    }

    #[test]
    fn assets_survive_a_restart_and_place_into_a_design() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("assets");
        let mut lib = Library::from_dir(Some(store.clone()));
        assert!(lib.items.is_empty());
        let logo = lib.add_logo("Shop mark", &png(dir.path())).unwrap();
        let text = lib
            .add_text("Allergens", "Contains nuts\nKeep cool")
            .unwrap();
        let qr = lib
            .add_code("Website", "https://example.com", CodeKind::Qr)
            .unwrap();
        assert!(lib.add_code("Bad", "naïve", CodeKind::Code128).is_err());
        assert!(lib.add_text(" ", "x").is_err());
        let again = Library::from_dir(Some(store.clone()));
        assert_eq!(again.items.len(), 3);
        assert!(again.skipped.is_empty());
        assert_eq!(again.items[0].name, "Allergens", "sorted by name");

        let mut design = Project::demo();
        for id in [&logo, &text, &qr] {
            let i = place(&mut design.master, again.get(id).unwrap()).unwrap();
            assert_eq!(design.master.layers[i].name, again.get(id).unwrap().name);
        }
        design.validate().unwrap();
        design.render(0).unwrap();
        assert!(again.items.iter().any(|a| a.matches("nuts")));
        assert!(!again.items.iter().any(|a| a.matches("zebra")));
    }

    #[test]
    fn barcode_assets_validate_payload_before_a_label_is_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::from_dir(Some(dir.path().into()));
        let value = "WIDE-".repeat(15);
        let id = library
            .add_code("Inventory", &value, CodeKind::Code128)
            .unwrap();
        let library = Library::from_dir(Some(dir.path().into()));
        let mut design = Project::demo();
        design.master.width_mm = 150.;
        let asset = library.get(&id).unwrap();
        let i = place(&mut design.master, asset).unwrap();
        crate::check_code_layer(&design.master.layers[i], &design.variants[0]).unwrap();
        design.master.layers.clear();
        design.master.width_mm = 20.;
        assert!(place(&mut design.master, asset).is_err());
        assert!(design.master.layers.is_empty());
        let text = "界".repeat(MAX_VALUE);
        assert!(crate::check_value(CodeKind::Qr, &text, false).is_err());
    }

    #[test]
    fn templates_start_fresh_designs_without_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::from_dir(Some(dir.path().to_path_buf()));
        let mut source = Project::demo();
        source.identity = Some(crate::Identity::new(None));
        source.approve(0).unwrap();
        let id = lib.add_template("Jar label", &source).unwrap();
        let fresh = lib.instantiate(&id).unwrap();
        assert!(fresh.approvals.is_empty() && fresh.versions.is_empty());
        assert_eq!(fresh.master, source.master);
        assert_eq!(fresh.title, "Jar label");
        assert_ne!(fresh.identity, source.identity);
        assert_eq!(
            fresh.identity.as_ref().unwrap().source,
            None,
            "no link to the template's source"
        );
        let other = lib.instantiate(&id).unwrap();
        assert_ne!(fresh.identity, other.identity, "each new design is its own");
        assert!(place(&mut source.master.clone(), lib.get(&id).unwrap()).is_err());

        lib.rename(&id, "Jar label v2").unwrap();
        assert_eq!(
            Library::from_dir(Some(dir.path().to_path_buf())).items[0].name,
            "Jar label v2"
        );
        assert_eq!(lib.delete(&id).unwrap(), "Jar label v2");
        assert!(!dir.path().join(format!("{id}.peelwell")).exists());
        assert!(
            Library::from_dir(Some(dir.path().to_path_buf()))
                .items
                .is_empty()
        );
    }

    #[test]
    fn a_damaged_asset_file_is_skipped_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::from_dir(Some(dir.path().to_path_buf()));
        lib.add_text("Good", "Fine").unwrap();
        let bad = dir.path().join("0123456789abcdef0123456789abcdef.json");
        fs::write(&bad, b"{ broken").unwrap();
        let again = Library::from_dir(Some(dir.path().to_path_buf()));
        assert_eq!(again.items.len(), 1);
        assert_eq!(again.skipped.len(), 1);
        assert_eq!(fs::read(&bad).unwrap(), b"{ broken");
    }
}
