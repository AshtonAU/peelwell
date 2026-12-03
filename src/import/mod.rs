//! Converts label artwork to editable layers. Unrepresented objects retain their source XML.
use crate::{CodeKind, ImageSource, Layer, LayerKind, Logo, Project, Variant, Wrap};
use base64::{Engine, engine::general_purpose::STANDARD};
use roxmltree::{Document, Node};
use serde_json::json;
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::Path,
};

type N<'a> = Node<'a, 'a>;
type Result<T> = std::result::Result<T, ImportError>;

#[derive(Clone, Debug)]
enum ImportError {
    Detail(String),
    Message(rune_i18n::Key, Option<(&'static str, String)>),
}

impl From<String> for ImportError {
    fn from(detail: String) -> Self {
        Self::Detail(detail)
    }
}
impl From<&str> for ImportError {
    fn from(detail: &str) -> Self {
        Self::Detail(detail.to_owned())
    }
}
impl ImportError {
    fn render(&self, english: bool) -> String {
        match self {
            Self::Detail(detail) => detail.clone(),
            Self::Message(key, arg) => {
                let template = if english {
                    crate::i18n::english(*key)
                } else {
                    crate::i18n::diagnostic(*key)
                };
                match arg {
                    Some((name, value)) => rune_i18n::render(template, &[(*name, value)]),
                    None => template.to_owned(),
                }
            }
        }
    }
    fn record(&self, kind: &str, xml: &str) -> serde_json::Value {
        let mut object = json!({"type":kind, "reason":self.render(true), "xml":xml});
        if let Self::Message(key, arg) = self {
            object["reason_key"] = crate::i18n::key_name(*key).into();
            if let Some((name, value)) = arg {
                object["reason_args"] = json!({*name: value});
            }
        }
        object
    }
}

macro_rules! issue {
    ($name:literal) => {
        ImportError::Message(crate::k!($name), None)
    };
    ($name:literal, $arg:ident = $value:expr) => {
        ImportError::Message(
            crate::k!($name),
            Some((stringify!($arg), $value.to_string())),
        )
    };
}

mod dymo;
mod geometry;
mod glabels;
mod ptouch;

const LIMIT: usize = 16 << 20;
const PT: f32 = crate::units::MM_PER_INCH / 72.;
const DOTS: f32 = crate::units::DEFAULT_DPI as f32 / crate::units::MM_PER_INCH;

fn bounded(reader: impl Read, limit: usize) -> Result<Vec<u8>> {
    crate::dirs::read_bounded(
        reader,
        limit,
        "Label contents exceed the import size limit.",
    )
    .map_err(|e| ImportError::Detail(e.to_string()))
}

fn length(s: &str, unit: f32) -> Result<f32> {
    let s = s.trim();
    let (n, factor) = [
        ("mm", 1.),
        ("cm", 10.),
        ("pt", PT),
        ("in", crate::units::MM_PER_INCH),
    ]
    .into_iter()
    .find_map(|(suffix, f)| s.strip_suffix(suffix).map(|n| (n, f)))
    .unwrap_or((s, unit));
    n.parse::<f32>()
        .ok()
        .map(|v| v * factor)
        .filter(|v| v.is_finite())
        .ok_or_else(|| {
            issue!(
                "layers.unsupported.reason.measurement",
                value = format!("{s:?}")
            )
        })
}
fn attr(n: N, key: &str, unit: f32) -> Result<f32> {
    length(
        n.attribute(key)
            .ok_or_else(|| issue!("layers.unsupported.reason.missing", field = key))?,
        unit,
    )
}
fn tag(n: N<'_>) -> &str {
    n.tag_name().name()
}
fn nested<'a>(n: N<'a>, key: &str) -> Option<N<'a>> {
    n.descendants().find(|n| n.has_tag_name(key))
}
fn val<'a>(n: N<'a>, key: &str) -> Option<&'a str> {
    nested(n, key)?.text()
}
fn yes(v: Option<&str>) -> bool {
    v.is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}
fn rect(n: N, keys: [&str; 4], unit: f32) -> Result<[f32; 4]> {
    Ok([
        attr(n, keys[0], unit)?,
        attr(n, keys[1], unit)?,
        attr(n, keys[2], unit)?,
        attr(n, keys[3], unit)?,
    ])
}
fn code(style: &str, value: &str) -> Result<LayerKind> {
    let kind = match style.trim() {
        "128" => CodeKind::Code128,
        other => CodeKind::parse(other)
            .ok_or_else(|| issue!("layers.unsupported.reason.barcode", kind = style))?,
    };
    Ok(LayerKind::code(value, kind))
}
#[derive(Clone, Copy, PartialEq)]
struct TextStyle<'a> {
    family: Option<&'a str>,
    pt: f32,
    weight: Option<u16>,
    italic: bool,
    underline: bool,
    strikethrough: bool,
}

fn font_weight(value: Option<&str>) -> Result<Option<u16>> {
    let Some(value) = value else { return Ok(None) };
    let weight = match value
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '-'], "")
        .as_str()
    {
        "thin" => 100,
        "extralight" | "ultralight" => 200,
        "light" => 300,
        "regular" | "normal" => 400,
        "medium" => 500,
        "semibold" | "demibold" => 600,
        "bold" => 700,
        "extrabold" | "ultrabold" => 800,
        "black" | "heavy" => 900,
        other => other
            .parse()
            .map_err(|_| issue!("layers.unsupported.reason.weight", value = value))?,
    };
    Ok(Some(weight))
}

const TEXT_BYTES: usize = crate::layer_limits::MAX_TEXT_CHARS * 4;

#[derive(Default)]
struct TextRuns<'a> {
    value: String,
    chars: usize,
    runs: Vec<(TextStyle<'a>, std::ops::Range<usize>)>,
}

impl<'a> TextRuns<'a> {
    fn push(&mut self, part: &str, style: Option<TextStyle<'a>>) -> Result<()> {
        if part.len() > TEXT_BYTES - self.value.len() {
            return Err(issue!("layers.unsupported.reason.text_length"));
        }
        let start = self.chars;
        let part = part.replace("\r\n", "\n").replace('\r', "\n");
        self.value.push_str(&part);
        self.chars += part.chars().count();
        if let Some(style) = style.filter(|_| start != self.chars) {
            if let Some((last, range)) = self.runs.last_mut()
                && *last == style
                && range.end == start
            {
                range.end = self.chars;
            } else {
                self.runs.push((style, start..self.chars));
            }
        }
        Ok(())
    }

    fn text(self, align: Option<&str>, valign: Option<&str>, wrap: Wrap) -> Result<LayerKind> {
        let base = self
            .runs
            .first()
            .ok_or(issue!("layers.unsupported.reason.missing_text_span"))?
            .0;
        let mut spans = Vec::new();
        for (style, range) in self.runs {
            if !base.compatible(style) {
                return Err(issue!("layers.unsupported.reason.text_styles"));
            }
            let weight = style.weight.unwrap_or(crate::fonts::REGULAR);
            let span = crate::TextSpan {
                weight: (weight != base.weight.unwrap_or(crate::fonts::REGULAR)).then_some(weight),
                italic: (style.italic != base.italic).then_some(style.italic),
                font_size: (style.pt != base.pt).then_some(style.pt * PT * DOTS),
                underline: (style.underline != base.underline).then_some(style.underline),
                ..Default::default()
            };
            if span != crate::TextSpan::default() {
                spans.push(crate::TextSpan {
                    start: range.start,
                    end: range.end,
                    ..span
                });
            }
        }
        base.text(self.value, align, valign, wrap, spans)
    }
}

impl TextStyle<'_> {
    fn family(&self) -> &str {
        let family = self.family.unwrap_or("").trim();
        crate::fonts::Bundled::find(family).map_or(family, |bundled| bundled.name)
    }
    fn compatible(self, other: Self) -> bool {
        self.family() == other.family() && self.strikethrough == other.strikethrough
    }

    fn text(
        self,
        value: String,
        align: Option<&str>,
        valign: Option<&str>,
        wrap: Wrap,
        spans: Vec<crate::TextSpan>,
    ) -> Result<LayerKind> {
        if value.trim().is_empty() {
            return Err(issue!("layers.unsupported.reason.empty_text"));
        }
        let family = self.family();
        let align = align.unwrap_or("left").to_ascii_lowercase();
        let align = match align.as_str() {
            "centre" | "middle" => "center",
            "justified" | "fill" => "justify",
            other if crate::layer_limits::ALIGNS.contains(&other) => other,
            other => return Err(issue!("layers.unsupported.reason.align", value = other)),
        };
        let valign = match valign.unwrap_or("top").to_ascii_lowercase().as_str() {
            "center" | "centre" | "middle" => "middle",
            "bottom" => "bottom",
            "top" => "top",
            other => {
                return Err(issue!(
                    "layers.unsupported.reason.align_vertical",
                    value = other
                ));
            }
        };
        Ok(LayerKind::Text {
            value,
            font_size: self.pt * PT * DOTS,
            bold: self.weight.is_some_and(|w| w >= crate::fonts::BOLD),
            italic: self.italic,
            font: family.into(),
            weight: self.weight,
            align: align.into(),
            valign: valign.into(),
            wrap,
            uniform_size: false,
            kerning: true,
            invert: false,
            uppercase: false,
            stacked: false,
            arc: None,
            underline: self.underline,
            strikethrough: self.strikethrough,
            outline_dots: 0,
            knockout_spread: crate::KnockoutSpread::None,
            hollow: false,
            multilingual: true,
            spans,
            letter_spacing: 0.,
            line_height: None,
            exact_fit: true,
            clip_to_backing: true,
        })
    }
}
fn shape(name: &str, stroke_mm: f32, filled: bool) -> LayerKind {
    let endpoints = (name == "line").then_some([0., 0.5, 1., 0.5]);
    styled_shape(
        name,
        stroke_mm,
        filled,
        crate::shapes::ShapeOptions {
            endpoints,
            ..Default::default()
        },
    )
}
fn styled_shape(
    name: &str,
    stroke_mm: f32,
    filled: bool,
    options: crate::shapes::ShapeOptions,
) -> LayerKind {
    LayerKind::Shape {
        shape: name.into(),
        filled,
        stroke: stroke_mm * DOTS,
        options,
    }
}
fn encoded_logo(s: &str) -> Result<ImageSource> {
    let data = STANDARD
        .decode(s.split_ascii_whitespace().collect::<String>())
        .map_err(|e| e.to_string())?;
    image(&data)
}

fn image(data: &[u8]) -> Result<ImageSource> {
    let reader = ::image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
    if !Logo::size_ok(w, h) || u64::from(w) * u64::from(h) * 4 > LIMIT as u64 {
        return Err(issue!("layers.unsupported.reason.image_size"));
    }
    ImageSource::decode(data).map_err(Into::into)
}
/// The name the Add menu gives a new layer of this kind, for objects the source didn't name.
/// Numbers the layers named after their kind ("Text 1", "Text 2"), as the Add menu does.
fn number_kind_names(layers: &mut [Layer]) {
    let mut next: HashMap<&'static str, usize> = HashMap::new();
    for layer in layers.iter_mut() {
        let kind = layer.kind.default_name();
        if layer.name == kind {
            let n = next.entry(kind).or_insert(0);
            *n += 1;
            layer.name = format!("{kind} {n}");
        }
    }
}

/// A layer from an imported object; one the source didn't name is named after its kind.
fn layer(name: Option<&str>, bounds: [f32; 4], rotation: f32, kind: LayerKind) -> Result<Layer> {
    let [x, y, width, height] = bounds.map(|v| v * DOTS);
    let name = match name.map(crate::layers::clean_name) {
        Some(name) if !name.trim().is_empty() => name,
        _ => kind.default_name().into(),
    };
    let mut layer = Layer::placed(name, [x, y, width, height], kind);
    layer.rotation = rotation;
    layer.validate()?;
    Ok(layer)
}
fn check_image_budget(bytes: usize) -> Result<()> {
    if bytes > LIMIT {
        return Err("Embedded images exceed the import size limit.".into());
    }
    Ok(())
}

#[derive(Default)]
struct Images<'a> {
    sources: HashMap<&'a str, Result<(Logo, ImageSource)>>,
    object_bytes: usize,
}

impl<'a> Images<'a> {
    fn resolve(
        &mut self,
        key: &'a str,
        decode: impl FnOnce() -> Result<ImageSource>,
    ) -> Result<LayerKind> {
        let (logo, source) = self
            .sources
            .entry(key)
            .or_insert_with(|| {
                let source = decode()?;
                Ok((source.dots(source.width, source.height)?, source))
            })
            .as_ref()
            .map_err(Clone::clone)?;
        self.object_bytes += logo.bits.len() + source.png.len();
        check_image_budget(self.object_bytes)?;
        Ok(LayerKind::Image {
            logo: logo.clone(),
            source: Some(source.clone()),
            binding: None,
        })
    }
}

struct Artwork<'a> {
    xml: &'a str,
    project: Project,
    skipped: Vec<serde_json::Value>,
    area: f64,
    images: Images<'a>,
}
impl Artwork<'_> {
    fn object(&mut self, n: N, result: Result<Layer>) -> Result<()> {
        if self.project.master.layers.len() + self.skipped.len() >= crate::layer_limits::MAX_LAYERS
        {
            return Err("The label has more than 1000 objects.".into());
        }
        check_image_budget(self.images.object_bytes)?;
        match result {
            Ok(mut l) => {
                self.area += f64::from(l.width.ceil()) * f64::from(l.height.ceil());
                if self.area > crate::units::MAX_LAYER_AREA as f64 {
                    return Err("The imported artwork exceeds the rendering limit.".into());
                }
                crate::image_prep::refresh_layer(&mut l)?;
                self.project.master.layers.push(l);
            }
            Err(reason) => self
                .skipped
                .push(reason.record(tag(n), &self.xml[n.range()])),
        }
        Ok(())
    }
    fn size(&mut self, w: f32, h: f32) {
        self.project.master.width_mm = w;
        self.project.master.height_mm = h;
    }
}

pub fn warning(p: &Project) -> Option<String> {
    let n = p.master.imported.as_ref()?.len();
    (n > 0).then(|| {
        format!(
            "{n} {} couldn’t be converted. Revise the source and import again, or remove the unconverted objects (update_design remove_unconverted) before approval.",
            if n == 1 { "object" } else { "objects" }
        )
    })
}

// The document parser descends recursively. Tokenize first so malformed or deeply
// nested artwork never gets to allocate an unbounded stack of parser frames.
pub(crate) fn check_depth(xml: &str) -> std::result::Result<usize, String> {
    use quick_xml::{Reader, events::Event};

    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut deepest = 0usize;
    loop {
        match reader
            .read_event()
            .map_err(|e| format!("Invalid label XML: {e}"))?
        {
            Event::Start(_) | Event::Empty(_) if depth >= 256 => {
                return Err("Label XML exceeds the maximum depth of 256 elements.".into());
            }
            Event::Start(_) => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or("Unexpected XML closing tag.")?,
            Event::DocType(_) => {
                return Err(crate::diag!("validation.xml_dtd").into());
            }
            Event::Eof => return Ok(deepest),
            _ => {}
        }
    }
}

pub(crate) fn with_xml_stack<T: Send>(
    xml: &str,
    parse: impl FnOnce() -> std::result::Result<T, String> + Send,
) -> std::result::Result<T, String> {
    if check_depth(xml)? <= 32 {
        return parse();
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("peelwell-xml".into())
            .stack_size(16 << 20)
            .spawn_scoped(scope, parse)
            .map_err(|e| format!("Could not start XML reader: {e}"))?
            .join()
            .map_err(|_| "The XML reader stopped unexpectedly.".to_string())?
    })
}

pub(crate) fn parse_xml(xml: &str, nodes_limit: u32) -> std::result::Result<Document<'_>, String> {
    with_xml_stack(xml, || {
        Document::parse_with_options(
            xml,
            roxmltree::ParsingOptions {
                nodes_limit,
                ..Default::default()
            },
        )
        .map_err(|e| format!("Invalid XML: {e}"))
    })
}

pub fn read(path: &Path) -> std::result::Result<Project, String> {
    read_design(path).map_err(|error| error.render(false))
}

fn read_design(path: &Path) -> Result<Project> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let data = bounded(file, LIMIT)?;
    let mut resources = HashMap::new();
    let xml = match ext.as_str() {
        "lbx" => {
            let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
            if zip.len() > 1024 {
                return Err("Too many files in the label archive.".into());
            }
            let mut remaining = LIMIT;
            for i in 0..zip.len() {
                let entry = zip.by_index(i).map_err(|e| e.to_string())?;
                if entry.is_dir() {
                    continue;
                }
                let key = entry.name().map_err(|e| e.to_string())?.into_owned();
                let bytes = bounded(entry, remaining)?;
                remaining -= bytes.len();
                if resources.insert(key, bytes).is_some() {
                    return Err("Duplicate file in label archive.".into());
                }
            }
            resources
                .remove("label.xml")
                .ok_or("Missing label.xml in label archive.")?
        }
        "glabels" if data.starts_with(&[0x1f, 0x8b]) => {
            bounded(flate2::read::MultiGzDecoder::new(&data[..]), LIMIT)?
        }
        "glabels" | "label" | "dymo" => data,
        _ => return Err("Choose a .glabels, .label, .dymo or .lbx file.".into()),
    };
    let xml = std::str::from_utf8(&xml)
        .map_err(|e| format!("Invalid UTF-8 label XML: {e}"))?
        .trim_start_matches('\u{feff}');
    let doc = parse_xml(xml, 100_000)?;
    let root = doc.root_element();
    let mut project = Project::demo();
    project.title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported label")
        .chars()
        .filter(|c| !c.is_control())
        .take(crate::units::LINE_CHARS)
        .collect();
    project.master.brand = "Label".into();
    project.master.footer.clear();
    project.variants = vec![Variant {
        name: "Label".into(),
        quantity: 1,
        ..Default::default()
    }];
    let mut art = Artwork {
        xml,
        project,
        skipped: vec![],
        area: 0.,
        images: Images::default(),
    };
    match (ext.as_str(), tag(root)) {
        ("glabels", "Glabels-document") => glabels::read(root, &mut art)?,
        ("label", "DieCutLabel" | "ContinuousLabel") => dymo::legacy(root, &mut art)?,
        ("dymo", "DesktopLabel") => dymo::connect(root, &mut art)?,
        ("lbx", "document") => ptouch::read(root, &mut art, &resources)?,
        _ => return Err("Unrecognised label document for this file extension.".into()),
    };
    number_kind_names(&mut art.project.master.layers);
    art.project.master.imported = Some(art.skipped);
    art.project.validate()?;
    Ok(art.project)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod text_limits;

#[cfg(test)]
mod image_tests;
