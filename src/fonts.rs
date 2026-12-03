//! Typefaces for label text: the bundled families, the families installed on this computer,
//! and how a text layer's family, weight and slant resolve to one face.
//!
//! Bundled families come first, so a design that names one draws the same dots everywhere.
//! A family that is neither bundled nor installed draws in [`DEFAULT_FAMILY`] instead, and
//! [`missing`] names it so the app and the agent tools can say so. Approvals freeze dots, so
//! an approved proof never depends on which fonts are installed.

use fontdue::{Font, FontSettings};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

/// The family text and the built-in layout use unless a design names another.
pub const DEFAULT_FAMILY: &str = "Barlow Semi Condensed";
/// The weight a text layer draws at when it isn't bold and names no weight.
pub const REGULAR: u16 = 400;
/// The weight `bold` stands for.
pub const BOLD: u16 = 700;
/// The longest family name a file may hold.
pub const MAX_FAMILY_CHARS: usize = 128;

/// What a bundled family is for, so the picker can group and describe it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Condensed,
    Sans,
    Rounded,
    Serif,
    Mono,
    Handwritten,
}

enum Data {
    /// The font file as it is, shared with the window's own interface faces.
    Raw(&'static [u8]),
    /// The font file deflated by `build.rs`; inflating it restores the original bytes.
    Packed(&'static [u8]),
}

struct BundledFace {
    file: &'static str,
    weight: u16,
    italic: bool,
    data: Data,
}

/// One bundled family and its static faces.
pub struct Bundled {
    pub name: &'static str,
    pub category: Category,
    faces: &'static [BundledFace],
}

macro_rules! raw {
    ($file:literal, $weight:expr, $italic:expr) => {
        BundledFace {
            file: $file,
            weight: $weight,
            italic: $italic,
            data: Data::Raw(include_bytes!(concat!("../assets/fonts/", $file))),
        }
    };
}
macro_rules! packed {
    ($file:literal, $weight:expr, $italic:expr) => {
        BundledFace {
            file: $file,
            weight: $weight,
            italic: $italic,
            data: Data::Packed(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/fonts/",
                $file,
                ".deflate"
            ))),
        }
    };
}

/// Every bundled family, in the order the picker lists them. All are under the SIL Open Font
/// License; `assets/fonts/OFL.txt` and `THIRD_PARTY.md` say where each came from.
pub static BUNDLED: &[Bundled] = &[
    Bundled {
        name: DEFAULT_FAMILY,
        category: Category::Condensed,
        faces: &[
            raw!("BarlowSemiCondensed-Medium.ttf", 500, false),
            raw!("BarlowSemiCondensed-SemiBold.ttf", 600, false),
            raw!("BarlowSemiCondensed-Bold.ttf", 700, false),
            raw!("BarlowSemiCondensed-MediumItalic.ttf", 500, true),
            raw!("BarlowSemiCondensed-BoldItalic.ttf", 700, true),
        ],
    },
    Bundled {
        name: "Oswald",
        category: Category::Condensed,
        faces: &[
            packed!("Oswald-Regular.ttf", 400, false),
            packed!("Oswald-Bold.ttf", 700, false),
        ],
    },
    Bundled {
        name: "Bebas Neue",
        category: Category::Condensed,
        faces: &[packed!("BebasNeue-Regular.ttf", 400, false)],
    },
    Bundled {
        name: "Archivo Narrow",
        category: Category::Condensed,
        faces: &[
            packed!("ArchivoNarrow-Regular.ttf", 400, false),
            packed!("ArchivoNarrow-Bold.ttf", 700, false),
            packed!("ArchivoNarrow-Italic.ttf", 400, true),
            packed!("ArchivoNarrow-BoldItalic.ttf", 700, true),
        ],
    },
    Bundled {
        name: "Inter",
        category: Category::Sans,
        faces: &[
            packed!("Inter-Regular.ttf", 400, false),
            packed!("Inter-Bold.ttf", 700, false),
            packed!("Inter-Italic.ttf", 400, true),
            packed!("Inter-BoldItalic.ttf", 700, true),
        ],
    },
    Bundled {
        name: "Barlow",
        category: Category::Sans,
        faces: &[
            packed!("Barlow-Regular.ttf", 400, false),
            packed!("Barlow-Bold.ttf", 700, false),
            packed!("Barlow-Italic.ttf", 400, true),
            packed!("Barlow-BoldItalic.ttf", 700, true),
        ],
    },
    Bundled {
        name: "IBM Plex Sans",
        category: Category::Sans,
        faces: &[
            packed!("IBMPlexSans-Regular.ttf", 400, false),
            packed!("IBMPlexSans-Bold.ttf", 700, false),
            packed!("IBMPlexSans-Italic.ttf", 400, true),
            packed!("IBMPlexSans-BoldItalic.ttf", 700, true),
        ],
    },
    Bundled {
        name: "Quicksand",
        category: Category::Rounded,
        faces: &[
            packed!("Quicksand-Regular.ttf", 400, false),
            packed!("Quicksand-Bold.ttf", 700, false),
        ],
    },
    Bundled {
        name: "Playfair Display",
        category: Category::Serif,
        faces: &[
            packed!("PlayfairDisplay-Regular.ttf", 400, false),
            packed!("PlayfairDisplay-Bold.ttf", 700, false),
            packed!("PlayfairDisplay-Italic.ttf", 400, true),
            packed!("PlayfairDisplay-BoldItalic.ttf", 700, true),
        ],
    },
    Bundled {
        name: "Source Serif 4",
        category: Category::Serif,
        faces: &[
            packed!("SourceSerif4-Regular.ttf", 400, false),
            packed!("SourceSerif4-Bold.ttf", 700, false),
            packed!("SourceSerif4-It.ttf", 400, true),
            packed!("SourceSerif4-BoldIt.ttf", 700, true),
        ],
    },
    Bundled {
        name: "JetBrains Mono",
        category: Category::Mono,
        faces: &[
            raw!("JetBrainsMono-Regular.ttf", 400, false),
            packed!("JetBrainsMono-Bold.ttf", 700, false),
            packed!("JetBrainsMono-Italic.ttf", 400, true),
            packed!("JetBrainsMono-BoldItalic.ttf", 700, true),
        ],
    },
    Bundled {
        name: "Patrick Hand",
        category: Category::Handwritten,
        faces: &[packed!("PatrickHand-Regular.ttf", 400, false)],
    },
];

impl BundledFace {
    fn bytes(&self) -> Cow<'static, [u8]> {
        match self.data {
            Data::Raw(bytes) => Cow::Borrowed(bytes),
            Data::Packed(packed) => Cow::Owned(
                miniz_oxide::inflate::decompress_to_vec(packed)
                    .expect("bundled fonts are deflated by build.rs"),
            ),
        }
    }
}

impl Bundled {
    /// The bundled family called `name`, ignoring case.
    pub fn find(name: &str) -> Option<&'static Bundled> {
        BUNDLED
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(name.trim()))
    }

    /// The upright face nearest regular weight, the one the picker previews the family in.
    fn preview_face(&self) -> &BundledFace {
        let weights: Vec<u16> = self
            .faces
            .iter()
            .filter(|f| !f.italic)
            .map(|f| f.weight)
            .collect();
        let weight = nearest(&weights, REGULAR).unwrap_or(REGULAR);
        self.faces
            .iter()
            .find(|f| !f.italic && f.weight == weight)
            .unwrap_or(&self.faces[0])
    }
}

/// The upright regular face of every bundled family, for the window's text system, so the
/// font picker can show each family in its own face. Inflated once and kept for the life of
/// the program, as the text system needs them.
pub fn preview_fonts() -> &'static [&'static [u8]] {
    static FONTS: OnceLock<Vec<&'static [u8]>> = OnceLock::new();
    FONTS.get_or_init(|| {
        BUNDLED
            .iter()
            .map(|family| match family.preview_face().bytes() {
                Cow::Borrowed(bytes) => bytes,
                Cow::Owned(bytes) => &*Box::leak(bytes.into_boxed_slice()),
            })
            .collect()
    })
}

/// Where a family comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Bundled,
    Installed,
}

/// A family as the picker and the agent tools list it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FamilyInfo {
    pub name: String,
    pub source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    /// The weights it has real faces for, lightest first.
    pub weights: Vec<u16>,
    /// Whether it has slanted faces.
    pub italic: bool,
}

/// The bundled families, in picker order.
pub fn bundled() -> Vec<FamilyInfo> {
    BUNDLED
        .iter()
        .map(|f| {
            let mut weights: Vec<u16> = f.faces.iter().map(|face| face.weight).collect();
            weights.sort_unstable();
            weights.dedup();
            FamilyInfo {
                name: f.name.to_string(),
                source: Source::Bundled,
                category: Some(f.category),
                weights,
                italic: f.faces.iter().any(|face| face.italic),
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
struct InstalledFace {
    path: PathBuf,
    index: u32,
    weight: u16,
    italic: bool,
}

#[derive(Clone, Debug)]
struct InstalledFamily {
    name: String,
    faces: Vec<InstalledFace>,
}

/// Font files fontdue can draw: outline fonts, not bitmap ones.
fn outline_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["ttf", "otf", "ttc", "otc"].contains(&e.to_ascii_lowercase().as_str()))
}

/// The installed families, found once through the platform's own font list (fontconfig on
/// Linux) and sorted by name. Families that share a name with a bundled one are left out:
/// the bundled faces always win, so a design draws the same on every computer.
fn installed_families() -> &'static [InstalledFamily] {
    static INSTALLED: OnceLock<Vec<InstalledFamily>> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let mut collection = fontique::Collection::new(fontique::CollectionOptions {
            shared: false,
            system_fonts: true,
        });
        let names: Vec<String> = collection.family_names().map(str::to_string).collect();
        let mut families: Vec<InstalledFamily> = Vec::new();
        for name in names {
            if name.starts_with('.')
                || name.chars().count() > MAX_FAMILY_CHARS
                || name.chars().any(char::is_control)
                || Bundled::find(&name).is_some()
                || families.iter().any(|f| f.name.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            let Some(info) = collection.family_by_name(&name) else {
                continue;
            };
            let mut faces: Vec<InstalledFace> = Vec::new();
            for font in info.fonts() {
                // Named instances of a variable font share its file; fontdue draws only the
                // default instance, so only that one is offered.
                if font.index() >> 16 != 0 {
                    continue;
                }
                let fontique::SourceKind::Path(path) = font.source().kind() else {
                    continue;
                };
                if !outline_file(path) {
                    continue;
                }
                let face = InstalledFace {
                    path: path.to_path_buf(),
                    index: font.index(),
                    weight: font.weight().value().round().clamp(1., 1000.) as u16,
                    italic: !matches!(font.style(), fontique::FontStyle::Normal),
                };
                if !faces
                    .iter()
                    .any(|f| f.weight == face.weight && f.italic == face.italic)
                {
                    faces.push(face);
                }
            }
            if !faces.is_empty() {
                families.push(InstalledFamily { name, faces });
            }
        }
        families.sort_by_key(|a| a.name.to_lowercase());
        families
    })
}

fn find_installed(name: &str) -> Option<&'static InstalledFamily> {
    let name = name.trim();
    installed_families()
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case(name))
}

/// The families installed on this computer, other than the bundled ones, sorted by name.
pub fn installed() -> Vec<FamilyInfo> {
    installed_families()
        .iter()
        .map(|f| {
            let mut weights: Vec<u16> = f.faces.iter().map(|face| face.weight).collect();
            weights.sort_unstable();
            weights.dedup();
            FamilyInfo {
                name: f.name.clone(),
                source: Source::Installed,
                category: None,
                weights,
                italic: f.faces.iter().any(|face| face.italic),
            }
        })
        .collect()
}

/// The family `name` as listed, bundled or installed, or `None` when it's neither.
pub fn info(name: &str) -> Option<FamilyInfo> {
    let name = if name.trim().is_empty() {
        DEFAULT_FAMILY
    } else {
        name
    };
    if let Some(b) = Bundled::find(name) {
        return bundled().into_iter().find(|f| f.name == b.name);
    }
    let found = find_installed(name)?;
    installed().into_iter().find(|f| f.name == found.name)
}

/// Whether text set in `family` draws in that family here. An empty name is the default.
pub fn available(family: &str) -> bool {
    family.trim().is_empty() || Bundled::find(family).is_some() || find_installed(family).is_some()
}

/// A weight as type designers name it.
/// The closest weight to `want` among `weights`, as CSS chooses: from 400 to 500 it tries
/// heavier ones up to 500 first, then lighter, then heavier; below 400 lighter first; above
/// 500 heavier first.
pub fn nearest(weights: &[u16], want: u16) -> Option<u16> {
    if weights.contains(&want) {
        return Some(want);
    }
    let lighter = || weights.iter().copied().filter(|w| *w < want).max();
    let heavier = || weights.iter().copied().filter(|w| *w > want).min();
    if (400..=500).contains(&want) {
        weights
            .iter()
            .copied()
            .filter(|w| *w > want && *w <= 500)
            .min()
            .or_else(lighter)
            .or_else(heavier)
    } else if want < 400 {
        lighter().or_else(heavier)
    } else {
        heavier().or_else(lighter)
    }
}

/// The bytes a face was parsed from, kept for shaping.
enum Bytes {
    Static(&'static [u8]),
    Shared(Arc<[u8]>),
    Layout(fontique::Blob<u8>),
}

impl Bytes {
    fn get(&self) -> &[u8] {
        match self {
            Bytes::Layout(data) => data.data(),
            Bytes::Static(b) => b,
            Bytes::Shared(b) => b,
        }
    }
}

/// A parsed face: fontdue's outlines and metrics for drawing, and the font file for shaping.
/// It derefs to the fontdue font.
pub struct Loaded {
    digest: std::sync::OnceLock<[u8; 32]>,
    font: Font,
    bytes: Bytes,
    index: u32,
    shaper: harfrust::ShaperData,
    rules: [Option<ttf_parser::LineMetrics>; 2],
}

impl std::ops::Deref for Loaded {
    type Target = Font;
    fn deref(&self) -> &Font {
        &self.font
    }
}

/// One glyph shaping produced, in font units. `cluster` is the byte offset of the text it
/// came from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shaped {
    pub id: u16,
    pub cluster: u32,
    pub x_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
}

impl Loaded {
    pub(crate) fn fingerprint(&self) -> [u8; 32] {
        *self.digest.get_or_init(|| {
            let mut hash = blake3::Hasher::new();
            hash.update(&self.index.to_le_bytes());
            hash.update(self.bytes.get());
            *hash.finalize().as_bytes()
        })
    }

    pub(crate) fn outline_font(&self) -> Result<skrifa::FontRef<'_>, String> {
        skrifa::FontRef::from_index(self.bytes.get(), self.index)
            .map_err(|e| crate::diag!("glyph.open_failed", detail = e))
    }

    fn new(bytes: Bytes, index: u32) -> Option<Loaded> {
        // The settings text has always been drawn with, so older designs keep their dots. A
        // face inside a collection file (`.ttc`) is chosen by its index.
        let settings = FontSettings {
            collection_index: index,
            ..FontSettings::default()
        };
        let font = Font::from_bytes(bytes.get(), settings).ok()?;
        let shaper =
            harfrust::ShaperData::new(&harfrust::FontRef::from_index(bytes.get(), index).ok()?);
        let metrics = ttf_parser::Face::parse(bytes.get(), index).ok()?;
        let rules = [metrics.underline_metrics(), metrics.strikeout_metrics()];
        Some(Loaded {
            rules,
            digest: Default::default(),
            font,
            bytes,
            index,
            shaper,
        })
    }

    /// Baseline-relative top edge (down positive) and rule thickness in printer dots.
    pub(crate) fn rule(&self, size: f32, strike: bool) -> (i32, i32) {
        let scale = size / self.units_per_em();
        let (position, thickness) = self.rules[usize::from(strike)]
            .map(|m| {
                (
                    -f32::from(m.position) * scale,
                    f32::from(m.thickness) * scale,
                )
            })
            .unwrap_or((if strike { -0.3 * size } else { 0.1 * size }, size / 16.));
        (position.round() as i32, (thickness.round() as i32).max(1))
    }

    /// `text` shaped by the font's own rules: kerning, ligatures (unless `ligatures` is
    /// false) and mark placement. Empty if the font can't be shaped.
    pub(crate) fn shape(&self, text: &str, ligatures: bool) -> Vec<Shaped> {
        let Ok(font) = harfrust::FontRef::from_index(self.bytes.get(), self.index) else {
            return Vec::new();
        };
        let shaper = self.shaper.shaper(&font).build();
        let mut buffer = harfrust::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let off = |tag: &[u8; 4]| harfrust::Feature::new(harfrust::Tag::new(tag), 0, ..);
        let plain = [off(b"liga"), off(b"clig"), off(b"dlig")];
        let features: &[harfrust::Feature] = if ligatures { &[] } else { &plain };
        let out = shaper.shape(buffer, harfrust::ShapeOptions::new().features(features));
        out.glyph_infos()
            .iter()
            .zip(out.glyph_positions())
            .map(|(info, pos)| Shaped {
                id: u16::try_from(info.glyph_id).unwrap_or(0),
                cluster: info.cluster,
                x_advance: pos.x_advance,
                x_offset: pos.x_offset,
                y_offset: pos.y_offset,
            })
            .collect()
    }
}

/// The face a family, weight and slant resolve to.
#[derive(Clone)]
pub struct Face {
    pub font: Arc<Loaded>,
    /// The family drawn: the one asked for, or [`DEFAULT_FAMILY`] in place of a missing one.
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    /// True when the family asked for isn't available and the default family stands in.
    pub fallback: bool,
}

/// High-contrast families whose hairlines are thinner than a dot at label sizes even in their
/// bold faces.
const HAIRLINE_FAMILIES: &[&str] = &["Playfair Display"];

pub(crate) fn needs_dropout(family: &str, weight: u16) -> bool {
    family != DEFAULT_FAMILY && (weight < 600 || HAIRLINE_FAMILIES.contains(&family))
}

impl Face {
    /// Whether a thin stroke whose coverage falls short of a whole dot still keeps one, so
    /// hairlines and the joins of light faces don't break apart at 6–8 pt. Bold faces skip it:
    /// their counters are what close up at small sizes. The default family keeps the dots it
    /// has always drawn, so designs made before this existed don't change.
    pub fn dropout_control(&self) -> bool {
        needs_dropout(&self.family, self.weight)
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Bundled(&'static str),
    Layout(u64, u32),
    Installed(PathBuf, u32),
}

static LOADED: LazyLock<Mutex<HashMap<Key, Option<Arc<Loaded>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The parsed face for `key`, parsed by `make` the first time. A face that fails to parse is
/// remembered as failed, so a broken file is read once.
fn load(key: Key, make: impl FnOnce() -> Option<Loaded>) -> Option<Arc<Loaded>> {
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    loaded
        .entry(key)
        .or_insert_with(|| make().map(Arc::new))
        .clone()
}

fn load_bundled(face: &BundledFace) -> Option<Arc<Loaded>> {
    load(Key::Bundled(face.file), || {
        let bytes = match face.bytes() {
            Cow::Borrowed(b) => Bytes::Static(b),
            Cow::Owned(b) => Bytes::Shared(b.into()),
        };
        Loaded::new(bytes, 0)
    })
}

fn pick<T>(faces: &[T], weight: u16, italic: bool, of: impl Fn(&T) -> (u16, bool)) -> Option<&T> {
    // Upright faces stand in for slanted ones a family lacks, as on the web without synthesis.
    let slant = if faces.iter().any(|f| of(f).1 == italic) {
        italic
    } else {
        !italic
    };
    let weights: Vec<u16> = faces
        .iter()
        .filter(|f| of(f).1 == slant)
        .map(|f| of(f).0)
        .collect();
    let w = nearest(&weights, weight)?;
    faces.iter().find(|f| of(f) == (w, slant))
}

fn bundled_face(family: &'static Bundled, weight: u16, italic: bool) -> Face {
    let face = pick(family.faces, weight, italic, |f| (f.weight, f.italic))
        .expect("every bundled family has a face");
    Face {
        font: load_bundled(face).expect("bundled fonts are valid"),
        family: family.name.to_string(),
        weight: face.weight,
        italic: face.italic,
        fallback: false,
    }
}

/// The face for `family` at `weight`, upright or `italic`. An empty family is the default.
/// A family that isn't bundled or installed, or whose file can't be read, draws in the
/// default family with `fallback` set.
pub fn face(family: &str, weight: u16, italic: bool) -> Face {
    let default = || Bundled::find(DEFAULT_FAMILY).expect("the default family is bundled");
    if family.trim().is_empty() {
        return bundled_face(default(), weight, italic);
    }
    if let Some(b) = Bundled::find(family) {
        return bundled_face(b, weight, italic);
    }
    if let Some(installed) = find_installed(family)
        && let Some(f) = pick(&installed.faces, weight, italic, |f| (f.weight, f.italic))
    {
        let font = load(Key::Installed(f.path.clone(), f.index), || {
            let bytes = crate::dirs::read_limited(&f.path).ok()?;
            Loaded::new(Bytes::Shared(bytes.into()), f.index)
        });
        if let Some(font) = font {
            return Face {
                font,
                family: installed.name.clone(),
                weight: f.weight,
                italic: f.italic,
                fallback: false,
            };
        }
    }
    Face {
        fallback: true,
        ..bundled_face(default(), weight, italic)
    }
}

/// Register each static face under its picker name, including styles that share the same
/// internal name with a locally installed variable font.
pub(crate) fn register_label_fonts(collection: &mut fontique::Collection) {
    for family in BUNDLED {
        for face in family.faces {
            let info = fontique::FontInfoOverride {
                family_name: Some(family.name),
                weight: Some(fontique::FontWeight::new(f32::from(face.weight))),
                ..Default::default()
            };
            collection.register_fonts(fontique::Blob::new(Arc::new(face.bytes())), Some(info));
        }
    }
}

/// The exact face used by the shaped run, including the collection index for CJK fonts.
pub(crate) fn layout_font(data: &rune::text::parley::FontData) -> Option<Arc<Loaded>> {
    load(Key::Layout(data.data.id(), data.index), || {
        Loaded::new(Bytes::Layout(data.data.clone()), data.index)
    })
}

/// Characters in the text which could not be drawn after searching installed faces.
pub fn missing_characters(family: &str, weight: u16, italic: bool, text: &str) -> Vec<char> {
    crate::typeset::rich::missing_characters(family, weight, italic, text)
}

/// The families `families` names that draw in the default family instead, each once, in the
/// order given.
pub fn missing<'a>(families: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for family in families {
        let family = family.trim();
        if !available(family) && !out.iter().any(|f| f.eq_ignore_ascii_case(family)) {
            out.push(family.to_string());
        }
    }
    out
}

/// Checks a family name a file or a tool gives.
pub fn validate_family(name: &str) -> Result<(), String> {
    if name.chars().count() > MAX_FAMILY_CHARS || name.chars().any(char::is_control) {
        Err(format!(
            "A font family name is up to {MAX_FAMILY_CHARS} characters on one line."
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_resolve_as_css_does() {
        let barlow_sc = [500, 600, 700];
        assert_eq!(nearest(&barlow_sc, 400), Some(500));
        assert_eq!(nearest(&barlow_sc, 700), Some(700));
        assert_eq!(nearest(&barlow_sc, 300), Some(500));
        assert_eq!(nearest(&barlow_sc, 900), Some(700));
        assert_eq!(nearest(&[400, 700], 500), Some(400));
        assert_eq!(nearest(&[400, 700], 600), Some(700));
        assert_eq!(nearest(&[300, 700], 450), Some(300));
        assert_eq!(nearest(&[], 400), None);
    }

    #[test]
    fn every_bundled_face_inflates_and_parses() {
        for family in BUNDLED {
            for f in family.faces {
                let font = load_bundled(f).unwrap_or_else(|| panic!("{} doesn't parse", f.file));
                assert!(font.lookup_glyph_index('A') != 0, "{} lacks A", f.file);
                assert_eq!(font.shape("AV", true).len(), 2, "{} doesn't shape", f.file);
            }
        }
        assert_eq!(preview_fonts().len(), BUNDLED.len());
    }

    #[test]
    fn the_default_family_keeps_its_faces() {
        let regular = face("", REGULAR, false);
        assert_eq!(
            (regular.family.as_str(), regular.weight),
            (DEFAULT_FAMILY, 500)
        );
        let bold_italic = face(DEFAULT_FAMILY, BOLD, true);
        assert_eq!((bold_italic.weight, bold_italic.italic), (700, true));
        // A family without slanted faces draws upright.
        let bebas = face("bebas neue", BOLD, true);
        assert_eq!(
            (bebas.family.as_str(), bebas.weight, bebas.italic),
            ("Bebas Neue", 400, false)
        );
    }

    #[test]
    fn a_missing_family_falls_back_and_is_named() {
        let f = face("No Such Family 3000", BOLD, false);
        assert!(f.fallback);
        assert_eq!(f.family, DEFAULT_FAMILY);
        assert_eq!(f.weight, 700);
        assert_eq!(
            missing(["Inter", "No Such Family 3000", "", "no such family 3000"]),
            vec!["No Such Family 3000".to_string()]
        );
        assert!(available("inter") && !available("No Such Family 3000"));
    }
}
