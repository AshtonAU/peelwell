//! Designs as agents see them: millimetres from the label's top-left corner, lower-case names,
//! and layers described by what they draw.

use serde_json::{Map, Value, json};

use super::args::Args;
use super::elements;
use crate::units::{dots_to_mm, mm_to_dots};
use crate::{CodeKind, Layer, LayerKind, Layout, Master, Media, Ribbon, Stock, Variant};

/// A length in dots as millimetres, to a hundredth.
pub fn mm(dots: f32, dpi: u16) -> f64 {
    crate::units::mm_hundredths(f64::from(dots), dpi)
}

/// Millimetres as dots, unrounded so placements keep their precision.
pub fn dots(mm: f32, dpi: u16) -> f32 {
    crate::units::fractional_dots(mm, f32::from(dpi))
}

/// A value to a hundredth, as a number that prints without float noise.
pub fn round2(v: f32) -> f64 {
    (f64::from(v) * 100.0).round() / 100.0
}

/// The family a stored name draws in, as agents see it: the default family's name for empty.
pub fn family_name(stored: &str) -> String {
    if stored.trim().is_empty() {
        crate::fonts::DEFAULT_FAMILY.to_string()
    } else {
        crate::fonts::info(stored).map_or_else(|| stored.to_string(), |f| f.name)
    }
}

/// A family an agent asks for, as it's stored: empty for the default family, otherwise the
/// family's own spelling. Agents can't install fonts, so a family that isn't here is refused.
pub fn font_family(key: &str, asked: &str) -> Result<String, String> {
    let asked = asked.trim();
    if asked.is_empty() || asked.eq_ignore_ascii_case("default") {
        return Ok(String::new());
    }
    crate::fonts::validate_family(asked)?;
    match crate::fonts::info(asked) {
        Some(f) if f.name == crate::fonts::DEFAULT_FAMILY => Ok(String::new()),
        Some(f) => Ok(f.name),
        None => Err(format!(
            "\"{key}\": the font \"{asked}\" isn't bundled or installed here. list_fonts lists the families you can use."
        )),
    }
}

pub fn stock_name(s: Stock) -> String {
    s.name().to_ascii_lowercase()
}

fn choose<T: serde::de::DeserializeOwned + serde::Serialize>(
    key: &str,
    text: &str,
    options: &[T],
) -> Result<T, String> {
    let folded = text.trim().to_lowercase().replace([' ', '-'], "_");
    serde_json::from_value(Value::String(folded)).map_err(|_| {
        let names: Vec<String> = options
            .iter()
            .map(|option| json!(option).as_str().expect("string enum").to_owned())
            .collect();
        format!("\"{key}\" must be one of: {}.", names.join(", "))
    })
}

pub fn stock(text: &str) -> Result<Stock, String> {
    Stock::from_name(text)
        .ok_or_else(|| format!("Unknown stock {text:?}. Choose Gold, White or Silver."))
}

pub fn ribbon(text: &str) -> Result<Ribbon, String> {
    Ribbon::from_name(text).ok_or_else(|| format!("Unknown ribbon {text:?}."))
}

pub fn media(text: &str) -> Result<Media, String> {
    choose("media", text, &Media::ALL)
}

pub fn layout(text: &str) -> Result<Layout, String> {
    choose("layout", text, &Layout::ALL)
}

pub fn variant_json(index: usize, v: &Variant) -> Value {
    json!({
        "index": index,
        "name": v.name,
        "detail": v.detail,
        "fields": v.fields,
        "counter": v.counter,
        "quantity": v.quantity,
        "stock": stock_name(v.stock),
        "stock_product": v.stock_product.as_ref().map(|p| &p.id),
        "ribbon": v.ribbon.name().to_ascii_lowercase(),
    })
}

pub const VARIANT_FIELDS: &[&str] = &[
    "name",
    "detail",
    "quantity",
    "stock",
    "stock_product",
    "ribbon",
    "fields",
    "counter",
];

/// Applies the variant fields present in `a` to `v`.
pub fn apply_variant(
    v: &mut Variant,
    a: &Args,
    master: &Master,
    inventory: &std::cell::OnceCell<Result<crate::stock::Stock, String>>,
) -> Result<(), String> {
    if let Some(name) = a.opt_str("name")? {
        v.name = name.to_string();
    }
    if let Some(detail) = a.opt_str("detail")? {
        v.detail = detail.to_string();
    }
    if let Some(fields) = a.get("fields") {
        v.fields = serde_json::from_value(fields.clone())
            .map_err(|_| "fields must be an object of string values.")?;
    }
    if let Some(counter) = a.get("counter") {
        let counter = Args::of(object(counter)?);
        counter.only(&["start", "step", "padding", "prefix", "suffix"])?;
        if let Some(start) = counter.opt_u64("start")? {
            v.counter.start = start;
        }
        if let Some(step) = counter.opt_u64("step")? {
            v.counter.step = step;
        }
        if let Some(padding) = counter.opt_u32("padding")? {
            v.counter.padding = padding.try_into().map_err(|_| "Padding is too large.")?;
        }
        if let Some(prefix) = counter.opt_str("prefix")? {
            v.counter.prefix = prefix.to_owned();
        }
        if let Some(suffix) = counter.opt_str("suffix")? {
            v.counter.suffix = suffix.to_owned();
        }
    }
    if let Some(q) = a.opt_u32("quantity")? {
        v.quantity = q;
    }
    if let Some(s) = a.opt_str("stock")? {
        v.stock = stock(s)?;
        v.stock_product = None;
    }
    if a.raw("stock_product").is_some() {
        if let Some(id) = a.opt_str("stock_product")? {
            if a.has("stock") {
                return Err("Choose either a stock colour or a stock product.".into());
            }
            let stock = inventory
                .get_or_init(crate::stock::Stock::load)
                .as_ref()
                .map_err(Clone::clone)?;
            let product = stock
                .products
                .iter()
                .find(|p| p.id == id)
                .ok_or("Unknown stock product. list_stock gives the product IDs.")?;
            if !product.fits_design(master) {
                return Err(
                    "This roll product does not fit the design's printer, size and media.".into(),
                );
            }
            v.choose_product(product);
        } else {
            v.stock_product = None;
        }
    }
    if let Some(r) = a.opt_str("ribbon")? {
        v.ribbon = ribbon(r)?;
    }
    Ok(())
}

pub fn layer_type(layer: &Layer) -> &'static str {
    match &layer.kind {
        LayerKind::Text { .. } => "text",
        LayerKind::Code { code, .. } => code.key(),
        LayerKind::Shape { shape, .. } => match shape.as_str() {
            "rounded_rect" => "rounded_rect",
            "polygon" => "polygon",
            "triangle" => "triangle",
            "arrow" => "arrow",
            "ellipse" => "ellipse",
            "line" => "line",
            _ => "rect",
        },
        LayerKind::Svg { .. } => "svg",
        LayerKind::Table { .. } => "table",
        LayerKind::Image { .. } => "image",
    }
}

pub fn layer_json(index: usize, layer: &Layer, dpi: u16) -> Value {
    let mut out = json!({
        "index": index,
        "name": layer.name,
        "hidden": layer.hidden,
        "locked": layer.locked,
        "group": layer.group,
        "type": layer_type(layer),
        "x_mm": mm(layer.x, dpi),
        "y_mm": mm(layer.y, dpi),
        "width_mm": mm(layer.width, dpi),
        "height_mm": mm(layer.height, dpi),
        "rotation": round2(layer.rotation),
    });
    let extra = out.as_object_mut().expect("object");
    match &layer.kind {
        LayerKind::Text {
            value,
            font_size,
            bold,
            italic,
            align,
            valign,
            invert,
            font,
            weight,
            arc,
            letter_spacing,
            line_height,
            wrap,
            uniform_size,
            uppercase,
            stacked,
            spans,
            underline,
            strikethrough,
            outline_dots,
            knockout_spread,
            hollow,
            multilingual,
            kerning,
            exact_fit,
            clip_to_backing,
        } => {
            extra.insert("text".into(), json!(value));
            extra.insert("arc".into(), json!(arc));
            extra.insert("font".into(), json!(family_name(font)));
            if !crate::fonts::available(font) {
                extra.insert(
                    "font_missing".into(),
                    json!(format!(
                        "Not installed here; drawn in {}.",
                        crate::fonts::DEFAULT_FAMILY
                    )),
                );
            }
            extra.insert("font_size_mm".into(), json!(mm(*font_size, dpi)));
            extra.insert("weight".into(), json!(crate::text_weight(*bold, *weight)));
            extra.insert("bold".into(), json!(bold));
            extra.insert("italic".into(), json!(italic));
            extra.insert("letter_spacing_mm".into(), json!(mm(*letter_spacing, dpi)));
            extra.insert(
                "line_height".into(),
                line_height.map_or(json!("auto"), |l| json!(round2(l))),
            );
            extra.insert("uniform_size".into(), json!(uniform_size));
            extra.insert("wrap".into(), json!(wrap.name()));
            extra.insert("uppercase".into(), json!(uppercase));
            extra.insert("stacked".into(), json!(stacked));
            extra.insert("spans".into(), json!(spans));
            extra.insert("underline".into(), json!(underline));
            extra.insert("strikethrough".into(), json!(strikethrough));
            extra.insert("knockout_spread".into(), json!(knockout_spread));
            extra.insert("outline_dots".into(), json!(outline_dots));
            extra.insert("hollow".into(), json!(hollow));
            extra.insert("multilingual".into(), json!(multilingual));
            extra.insert("kerning".into(), json!(kerning));
            extra.insert("exact_fit".into(), json!(exact_fit));
            extra.insert("clip_to_backing".into(), json!(clip_to_backing));
            extra.insert("align".into(), json!(align));
            extra.insert("valign".into(), json!(valign));
            extra.insert("invert".into(), json!(invert));
        }
        LayerKind::Code { value, .. } => {
            extra.insert("value".into(), json!(value));
            elements::code_json(extra, &layer.kind);
        }
        LayerKind::Shape {
            filled,
            stroke,
            options,
            shape,
        } => {
            extra.insert("pattern".into(), json!(options.pattern.name()));
            if shape == "polygon" {
                extra.insert("sides".into(), json!(options.sides.unwrap_or(6)));
            }
            if shape == "rounded_rect" {
                extra.insert(
                    "radius_mm".into(),
                    json!(mm(
                        options.radius.unwrap_or(layer.width.min(layer.height) / 6.),
                        dpi
                    )),
                );
            }
            if let Some(endpoints) = options.endpoints {
                extra.insert("endpoints".into(), json!(endpoints));
            }
            extra.insert("filled".into(), json!(filled));
            extra.insert("stroke_mm".into(), json!(mm(*stroke, dpi)));
        }
        LayerKind::Svg { artwork } => {
            extra.insert("flip_horizontal".into(), json!(artwork.flip_horizontal));
            extra.insert("flip_vertical".into(), json!(artwork.flip_vertical));
        }
        LayerKind::Table { table } => {
            super::tables::table_json(extra, table, [layer.width, layer.height], dpi);
        }
        LayerKind::Image {
            logo,
            source,
            binding,
        } => {
            if let Some(b) = binding {
                extra.insert("filename_pattern".into(), json!(b.pattern));
                extra.insert(
                    "matched_files".into(),
                    json!(b.images.keys().collect::<Vec<_>>()),
                );
            }
            elements::image_json(extra, logo, source);
        }
    }
    out
}

pub const LAYER_FIELDS: &[&str] = &[
    "hidden",
    "locked",
    "type",
    "name",
    "x_mm",
    "y_mm",
    "width_mm",
    "height_mm",
    "rotation",
    "text",
    "value",
    "font_size_mm",
    "font",
    "weight",
    "bold",
    "italic",
    "arc",
    "letter_spacing_mm",
    "line_height",
    "wrap",
    "uniform_size",
    "uppercase",
    "stacked",
    "spans",
    "underline",
    "strikethrough",
    "outline_dots",
    "knockout_spread",
    "hollow",
    "multilingual",
    "kerning",
    "exact_fit",
    "clip_to_backing",
    "align",
    "valign",
    "invert",
    "filled",
    "stroke_mm",
    "endpoints",
    "radius_mm",
    "sides",
    "pattern",
    "png_path",
    "threshold",
];

/// The settings only text layers take.
const TEXT_ONLY: &[&str] = &[
    "font_size_mm",
    "font",
    "weight",
    "bold",
    "italic",
    "arc",
    "letter_spacing_mm",
    "line_height",
    "wrap",
    "uniform_size",
    "uppercase",
    "stacked",
    "spans",
    "underline",
    "strikethrough",
    "outline_dots",
    "knockout_spread",
    "hollow",
    "multilingual",
    "kerning",
    "exact_fit",
    "clip_to_backing",
    "align",
    "valign",
];

pub(super) fn font_weight(value: u32) -> Result<u16, String> {
    u16::try_from(value)
        .ok()
        .filter(|w| crate::layer_limits::WEIGHT.contains(w))
        .ok_or_else(|| "\"weight\" must be 1–1000, such as 400 for regular or 700 for bold.".into())
}

pub(super) fn text_choice(key: &str, value: &str, options: &[&str]) -> Result<String, String> {
    let v = value.trim().to_lowercase();
    let v = if v == "centre" { "center".into() } else { v };
    if options.contains(&v.as_str()) {
        Ok(v)
    } else {
        Err(format!("\"{key}\" must be one of: {}.", options.join(", ")))
    }
}

/// The text or code payload, accepting either key for either kind.
fn payload<'a>(a: &Args<'a>) -> Result<Option<&'a str>, String> {
    Ok(a.opt_str("text")?.or(a.opt_str("value")?))
}

/// A new layer from an agent's description. Position and width are required; a missing
/// height follows the content where it can (square codes, the image's proportions).
pub fn new_layer(
    a: &Args,
    master: &Master,
    variants: &[Variant],
    number: usize,
) -> Result<Layer, String> {
    a.only(&elements::layer_fields())?;
    let dpi = master.dpi;
    let kind_name = a.str("type")?;
    let kind = match kind_name {
        "text" => LayerKind::text("", 0.0, false, "left"),
        name if name == "rectangle" || crate::shapes::SHAPES.contains(&name) => LayerKind::shape(
            if name == "rectangle" { "rect" } else { name },
            dots(a.opt_f32("stroke_mm")?.unwrap_or(0.3), dpi).max(1.0),
        ),
        "image" => elements::new_image(a, variants)?,
        "table" => LayerKind::Table {
            table: super::tables::new_table(a)?,
        },
        other => match CodeKind::parse(other) {
            Some(code) => LayerKind::code(String::new(), code),
            None => {
                return Err(format!(
                    "Unknown layer type \"{other}\". Use text, table, rect, ellipse, line, image or a code: {}.",
                    elements::code_types().join(", ")
                ));
            }
        },
    };
    let x = a.f32("x_mm")?;
    let y = a.f32("y_mm")?;
    let width = a.f32("width_mm")?;
    let height = match (a.opt_f32("height_mm")?, &kind) {
        (Some(h), _) => h,
        (
            None,
            LayerKind::Code {
                code:
                    CodeKind::Qr | CodeKind::DataMatrix | CodeKind::Aztec | CodeKind::Gs1DataMatrix,
                ..
            },
        ) => width,
        (None, LayerKind::Image { logo, .. }) => width * logo.height as f32 / logo.width as f32,
        (None, LayerKind::Shape { shape, stroke, .. }) if shape == "line" => {
            crate::units::fractional_mm(stroke.round().max(1.0), f32::from(dpi))
        }
        (None, _) => return Err("\"height_mm\" is required for this layer type.".into()),
    };
    let name = format!("{} {number}", kind.default_name());
    let mut layer = Layer::placed(name, [x, y, width, height].map(|v| dots(v, dpi)), kind);
    if let LayerKind::Text { font_size, .. } = &mut layer.kind {
        *font_size = (layer.height * 0.75).clamp(1., crate::layers::MAX_TYPE_DOTS);
    }
    match &layer.kind {
        LayerKind::Text { .. } | LayerKind::Code { .. }
            if payload(a)?.is_none() && !a.has("qr") =>
        {
            return Err(format!(
                "A {kind_name} layer needs \"{}\".",
                if kind_name == "text" { "text" } else { "value" }
            ));
        }
        _ => {}
    }
    update_layer(&mut layer, a, variants, dpi, master.dynamic_fields, true)?;
    Ok(layer)
}

/// Applies the fields present in `a` to `layer`. Changing `type` isn't allowed here; remove
/// the layer and add a new one instead.
pub fn update_layer(
    layer: &mut Layer,
    a: &Args,
    variants: &[Variant],
    dpi: u16,
    dynamic: bool,
    fresh: bool,
) -> Result<(), String> {
    if layer.locked
        && a.opt_bool("locked")? != Some(false)
        && elements::layer_fields()
            .into_iter()
            .chain(["foreground"])
            .any(|key| !matches!(key, "locked" | "hidden") && a.has(key))
    {
        return Err("Unlock this layer before editing it.".into());
    }
    if let Some(value) = a.opt_bool("hidden")? {
        layer.hidden = value;
    }
    if let Some(value) = a.opt_bool("locked")? {
        layer.locked = value;
    }
    if !fresh
        && let Some(t) = a.opt_str("type")?
        && t != layer_type(layer)
    {
        return Err(format!(
            "This layer is {}; a layer can't change type. Remove it and add a {t} layer instead.",
            layer_type(layer)
        ));
    }
    if let Some(name) = a.opt_str("name")? {
        let name = name.trim();
        if name.is_empty() {
            return Err("A layer name must be 1–80 characters on one line.".into());
        }
        crate::Layer::validate_name(name)?;
        layer.name = name.to_string();
    }
    for (key, field) in [
        ("x_mm", &mut layer.x),
        ("y_mm", &mut layer.y),
        ("width_mm", &mut layer.width),
        ("height_mm", &mut layer.height),
    ] {
        if let Some(v) = a.opt_f32(key)? {
            *field = dots(v, dpi);
        }
    }
    if let Some(r) = a.opt_f32("rotation")? {
        layer.rotation = r;
    }
    let rejects = |keys: &[&str], kind: &str| -> Result<(), String> {
        match keys.iter().find(|k| a.has(k)) {
            Some(k) => Err(format!("\"{k}\" doesn't apply to a {kind} layer.")),
            None => Ok(()),
        }
    };
    let type_name = layer_type(layer);
    if !matches!(&layer.kind, LayerKind::Shape { .. }) {
        rejects(&["endpoints", "radius_mm", "sides", "pattern"], type_name)?;
    }
    fn not_text(extra: &[&'static str]) -> Vec<&'static str> {
        TEXT_ONLY.iter().chain(extra).copied().collect()
    }
    if !matches!(layer.kind, LayerKind::Image { .. }) {
        rejects(&["foreground"], type_name)?;
    }
    if !matches!(layer.kind, LayerKind::Table { .. }) {
        rejects(super::tables::TABLE_KEYS, type_name)?;
    }
    elements::reject_foreign(a, &layer.kind, type_name)?;
    match &mut layer.kind {
        LayerKind::Text {
            value,
            font_size,
            bold,
            italic,
            align,
            valign,
            invert,
            font,
            weight,
            arc,
            letter_spacing,
            line_height,
            wrap,
            uniform_size,
            uppercase,
            stacked,
            spans,
            underline,
            strikethrough,
            outline_dots,
            knockout_spread,
            hollow,
            multilingual,
            kerning,
            exact_fit,
            clip_to_backing,
        } => {
            rejects(&["filled", "stroke_mm", "png_path", "threshold"], type_name)?;
            if let Some(text) = payload(a)? {
                if !spans.is_empty() && !a.has("spans") {
                    *spans = crate::rich_text::compact(&crate::rich_text::rebase(
                        value, text, spans, None,
                    ));
                }
                *value = text.to_string();
            }
            if let Some(raw) = a.get("spans") {
                let next: Vec<crate::rich_text::TextSpan> = serde_json::from_value(raw.clone())
                    .map_err(|e| format!("Invalid text spans: {e}"))?;
                for span in &next {
                    if let Some(size) = span.font_size
                        && let Err(problem) = crate::layers::checked_font_size(size)
                        && !spans
                            .binary_search_by_key(&span.start, |s| s.start)
                            .is_ok_and(|i| {
                                spans[i].end == span.end && spans[i].font_size == Some(size)
                            })
                    {
                        return Err(problem);
                    }
                }
                *spans = next;
            }
            if let Some(v) = a.raw("arc") {
                *arc = serde_json::from_value(v.clone())
                    .map_err(|e| format!("Invalid text arc: {e}"))?;
                if let Some(path) = arc {
                    path.validate()?;
                }
            }
            if let Some(size) = a.opt_f32("font_size_mm")? {
                *font_size = crate::layers::checked_font_size(dots(size, dpi))?;
            }
            if let Some(family) = a.opt_str("font")? {
                *font = font_family("font", family)?;
            }
            // `bold` is the two-weight switch; `weight` names any weight. Setting one sets
            // the other, so earlier releases still see bold text as bold.
            if let Some(b) = a.opt_bool("bold")? {
                *bold = b;
                *weight = None;
            }
            if let Some(w) = a.opt_u32("weight")? {
                let w = font_weight(w)?;
                *bold = crate::is_bold(w);
                *weight = (w != crate::text_weight(*bold, None)).then_some(w);
            }
            if let Some(i) = a.opt_bool("italic")? {
                *italic = i;
            }
            if let Some(mm) = a.opt_f32("letter_spacing_mm")? {
                let d = dots(mm, dpi);
                if !crate::layer_limits::LETTER_SPACING.contains(&d) {
                    return Err("\"letter_spacing_mm\" is too large.".into());
                }
                *letter_spacing = d;
            }
            if let Some(v) = a.get("line_height") {
                *line_height = match v {
                    Value::String(s) if s == "auto" => None,
                    Value::Number(n) => {
                        let k = n.as_f64().unwrap_or(0.0) as f32;
                        let range = crate::layer_limits::LINE_HEIGHT;
                        if !range.contains(&k) {
                            return Err(format!(
                                "\"line_height\" is {}–{} times the type size, or \"auto\".",
                                range.start(),
                                range.end()
                            ));
                        }
                        Some(k)
                    }
                    _ => {
                        return Err(
                            "\"line_height\" is a multiple of the type size, such as 1.2, or \"auto\"."
                                .into(),
                        );
                    }
                };
            }
            if let Some(uniform) = a.opt_bool("uniform_size")? {
                *uniform_size = uniform;
            }
            if let Some(w) = a.opt_str("wrap")? {
                *wrap = crate::Wrap::from_name(w.trim()).ok_or(
                    "\"wrap\" must be one of: shrink (one line per line break, shrinking to fit), wrap (wrap at the chosen size), fit (wrap and shrink to fit the box).",
                )?;
            }
            if let Some(u) = a.opt_bool("uppercase")? {
                *uppercase = u;
            }
            if let Some(v) = a.opt_bool("underline")? {
                *underline = v;
            }
            if let Some(v) = a.opt_bool("strikethrough")? {
                *strikethrough = v;
            }
            if let Some(v) = a.opt_bool("hollow")? {
                *hollow = v;
            }
            if let Some(v) = a.opt_bool("multilingual")? {
                *multilingual = v;
            }
            if let Some(v) = a.get("knockout_spread") {
                *knockout_spread = serde_json::from_value(v.clone())
                    .map_err(|e| format!("Invalid knockout spread: {e}"))?;
            }
            if let Some(v) = a.opt_u32("outline_dots")? {
                *outline_dots =
                    u8::try_from(v).map_err(|_| "Outline width exceeds the supported range.")?;
            }
            if let Some(k) = a.opt_bool("kerning")? {
                *kerning = k;
            }
            if let Some(v) = a.opt_bool("exact_fit")? {
                *exact_fit = v;
            }
            if let Some(v) = a.opt_bool("clip_to_backing")? {
                *clip_to_backing = v;
            }
            if let Some(s) = a.opt_bool("stacked")? {
                *stacked = s;
            }
            if let Some(v) = a.opt_str("align")? {
                *align = text_choice("align", v, &crate::layer_limits::ALIGNS)?;
            }
            if let Some(v) = a.opt_str("valign")? {
                *valign = text_choice("valign", v, &crate::layer_limits::VALIGNS)?;
            }
            if let Some(i) = a.opt_bool("invert")? {
                *invert = i;
            }
        }
        LayerKind::Code { value, .. } => {
            rejects(
                &not_text(&["invert", "filled", "stroke_mm", "png_path", "threshold"]),
                type_name,
            )?;
            let given = payload(a)?;
            if let Some(text) = given {
                *value = text.to_string();
            }
            elements::update_code(&mut layer.kind, a, given.is_some())?;
            if (given.is_some() || a.has("qr") || a.has("check_digit") || a.has("ecc"))
                && let LayerKind::Code {
                    code, check, ecc, ..
                } = &layer.kind
            {
                let dynamic = dynamic
                    || ((given.is_some() || a.has("qr"))
                        && crate::fields::templates(&layer.kind)
                            .into_iter()
                            .any(crate::fields::uses_dynamic));
                for variant in variants {
                    let ctx = crate::fields::Context::now(variant);
                    let resolved = crate::layer_payload_at(&layer.kind, variant, dynamic, &ctx)?;
                    if !resolved.is_empty() {
                        crate::codes::check_value_with_ecc(*code, &resolved, *check, *ecc)?;
                    }
                }
            }
        }
        LayerKind::Shape {
            filled,
            stroke,
            options,
            ..
        } => {
            if let Some(pattern) = a.opt_str("pattern")? {
                use crate::shapes::StrokePattern::*;
                options.pattern = choose("pattern", pattern, &[Solid, Dashed, Dotted])?;
            }
            if let Some(radius) = a.opt_f32("radius_mm")? {
                options.radius = Some(dots(radius, dpi));
            }
            if let Some(sides) = a.opt_u32("sides")? {
                options.sides = Some(u8::try_from(sides).map_err(|_| "A polygon has 3–32 sides.")?);
            }
            if let Some(value) = a.get("endpoints") {
                options.endpoints = Some(serde_json::from_value(value.clone()).map_err(
                    |_| "endpoints needs four fractions: start x, start y, end x, end y.",
                )?);
            }
            rejects(
                &not_text(&["text", "value", "invert", "png_path", "threshold"]),
                type_name,
            )?;
            if let Some(f) = a.opt_bool("filled")? {
                *filled = f;
            }
            if let Some(s) = a.opt_f32("stroke_mm")? {
                *stroke = dots(s, dpi);
            }
        }
        LayerKind::Svg { artwork } => {
            rejects(
                &not_text(&[
                    "text",
                    "value",
                    "filled",
                    "stroke_mm",
                    "invert",
                    "png_path",
                    "threshold",
                ]),
                type_name,
            )?;
            if let Some(flip) = a.opt_bool("flip_horizontal")? {
                artwork.flip_horizontal = flip;
            }
            if let Some(flip) = a.opt_bool("flip_vertical")? {
                artwork.flip_vertical = flip;
            }
        }
        LayerKind::Table { table } => {
            if let Some(k) = TEXT_ONLY.iter().find(|k| a.has(k)) {
                return Err(format!(
                    "\"{k}\" doesn't apply to a table layer. Set typography in \"cell_style\" for every cell, or in a cell's own object in \"cells\"."
                ));
            }
            rejects(
                &[
                    "text",
                    "value",
                    "filled",
                    "stroke_mm",
                    "invert",
                    "png_path",
                    "threshold",
                ],
                type_name,
            )?;
            super::tables::update_table(table, a, dpi)?;
        }
        LayerKind::Image { .. } => {
            rejects(
                &not_text(&["text", "value", "filled", "stroke_mm"]),
                type_name,
            )?;
            elements::update_image(&mut layer.kind, a, variants, fresh)?;
        }
    }
    crate::image_prep::refresh_layer(layer)?;
    layer.validate().map_err(|e| {
        format!(
            "{e} Positions must be within ±{:.0} mm, sizes {:.2}–{:.0} mm and a code needs a right-angle rotation.",
            dots_to_mm(*crate::layer_limits::POSITION.end() as u32, dpi),
            dots_to_mm(1, dpi) / 2.0,
            dots_to_mm(*crate::layer_limits::SIZE.end() as u32, dpi),
        )
    })
}

/// The label size as `[width, height]` in millimetres and dots.
pub fn size_json(master: &Master) -> Value {
    json!({
        "width_mm": round2(master.width_mm),
        "height_mm": round2(master.height_mm),
        "width_dots": mm_to_dots(master.width_mm, master.dpi),
        "height_dots": mm_to_dots(master.height_mm, master.dpi),
        "dpi": master.dpi,
    })
}

pub fn object(value: &Value) -> Result<&Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| "Each item must be a JSON object.".to_string())
}
