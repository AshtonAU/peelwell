//! Code and image layer options as agents see them: symbologies by name, readable text, check
//! digits, QR error correction and content helpers, and how pictures become dots.

use serde_json::{Map, Value, json};

use super::args::Args;
use crate::image_prep::{BRIGHTNESS, CONTRAST, THRESHOLD};
use crate::{CodeKind, Dither, ImageSource, LayerKind, Logo, QrContent, QrEcc, WifiSecurity};

/// Layer arguments for codes and images, beside the ones every layer takes.
pub const ELEMENT_FIELDS: &[&str] = &[
    "readable",
    "check_digit",
    "ecc",
    "qr",
    "image_path",
    "dither",
    "brightness",
    "contrast",
    "gamma_percent",
    "mask_threshold",
    "crop",
    "image_rotation",
    "flip_horizontal",
    "flip_vertical",
];
const CODE_KEYS: &[&str] = &["readable", "check_digit", "ecc", "qr"];
const IMAGE_KEYS: &[&str] = &[
    "image_path",
    "dither",
    "brightness",
    "contrast",
    "gamma_percent",
    "mask_threshold",
    "crop",
    "image_rotation",
    "flip_horizontal",
    "flip_vertical",
];

/// Every layer argument: the shared ones and the code and image options.
pub fn layer_fields() -> Vec<&'static str> {
    let mut keys = super::convert::LAYER_FIELDS.to_vec();
    keys.extend(ELEMENT_FIELDS);
    keys.extend(super::tables::TABLE_KEYS);
    keys
}

/// Every symbology's `type` name.
pub fn code_types() -> Vec<&'static str> {
    CodeKind::ALL.iter().map(|k| k.key()).collect()
}

/// Refuses code options on layers that aren't codes and image options on layers that aren't
/// images.
pub fn reject_foreign(a: &Args, kind: &LayerKind, type_name: &str) -> Result<(), String> {
    let foreign: &[&str] = match kind {
        LayerKind::Code { .. } => IMAGE_KEYS,
        LayerKind::Image { .. } => CODE_KEYS,
        _ => ELEMENT_FIELDS,
    };
    let article = if type_name.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    match foreign.iter().find(|k| {
        a.has(k)
            && !(matches!(kind, LayerKind::Svg { .. })
                && matches!(**k, "flip_horizontal" | "flip_vertical"))
    }) {
        Some(k) => Err(format!(
            "\"{k}\" doesn't apply to {article} {type_name} layer."
        )),
        None => Ok(()),
    }
}

/// A QR content helper from `{"kind": ..., fields}`.
fn qr_content(value: &Value) -> Result<QrContent, String> {
    let map = value
        .as_object()
        .ok_or("\"qr\" must be an object such as {\"kind\": \"wifi\", \"ssid\": \"Shop\", \"password\": \"…\"}.")?;
    let kind = map.get("kind").and_then(Value::as_str).ok_or_else(|| {
        format!(
            "\"qr\" needs \"kind\": one of {}.",
            crate::QR_HELPERS.join(", ")
        )
    })?;
    let mut content = QrContent::blank(kind).ok_or_else(|| {
        format!(
            "Unknown QR helper \"{kind}\". Use one of {}.",
            crate::QR_HELPERS.join(", ")
        )
    })?;
    for (key, v) in map {
        match (key.as_str(), &mut content) {
            ("kind", _) => {}
            ("security", QrContent::Wifi { security, .. }) => {
                let text = v.as_str().ok_or("\"security\" must be a string.")?;
                *security =
                    WifiSecurity::parse(text).ok_or("\"security\" must be wpa, wep or none.")?;
            }
            ("hidden", QrContent::Wifi { hidden, .. }) => {
                *hidden = v.as_bool().ok_or("\"hidden\" must be true or false.")?;
            }
            (key, content) => {
                let text = v
                    .as_str()
                    .ok_or_else(|| format!("\"qr.{key}\" must be a string."))?;
                if !content.set(key, text) {
                    let mut known: Vec<&str> =
                        content.fields().iter().map(|(k, _, _)| *k).collect();
                    if kind == "wifi" {
                        known.extend(["security", "hidden"]);
                    }
                    return Err(format!(
                        "A {kind} QR helper has no \"{key}\". It takes: {}.",
                        known.join(", ")
                    ));
                }
            }
        }
    }
    Ok(content)
}

/// Applies `readable`, `check_digit`, `ecc` and `qr` to a code layer. `value_given` is true
/// when the call also set the value directly, which replaces any QR helper.
pub fn update_code(kind: &mut LayerKind, a: &Args, value_given: bool) -> Result<(), String> {
    let LayerKind::Code {
        value,
        code,
        readable,
        check,
        ecc,
        qr,
    } = kind
    else {
        return Ok(());
    };
    let title = code.title();
    if let Some(r) = a.opt_bool("readable")? {
        if !code.supports_caption() {
            return Err("\"readable\" requires a linear barcode or GS1 DataMatrix.".into());
        }
        *readable = r;
    }
    if let Some(c) = a.opt_bool("check_digit")? {
        if !code.optional_check() {
            return Err(format!(
                "\"check_digit\" applies to code39 and itf. A {title} {}.",
                if code.is_linear() {
                    "always carries its check digit"
                } else {
                    "has its own error correction"
                }
            ));
        }
        *check = c;
    }
    if let Some(level) = a.opt_str("ecc")? {
        if *code != CodeKind::Qr {
            return Err("\"ecc\" applies to qr layers.".into());
        }
        *ecc = QrEcc::parse(level).ok_or("\"ecc\" must be L, M, Q or H.")?;
    }
    if let Some(spec) = a.get("qr") {
        if *code != CodeKind::Qr {
            return Err("\"qr\" content helpers apply to qr layers.".into());
        }
        if value_given {
            return Err("Give either \"value\" or \"qr\", not both.".into());
        }
        let content = qr_content(spec)?;
        *value = content.payload()?;
        *qr = Some(content);
    } else if value_given {
        *qr = None;
    }
    Ok(())
}

pub fn code_json(extra: &mut Map<String, Value>, kind: &LayerKind) {
    let LayerKind::Code {
        code,
        readable,
        check,
        ecc,
        qr,
        ..
    } = kind
    else {
        return;
    };
    if code.supports_caption() {
        extra.insert("readable".into(), json!(readable));
    }
    if code.optional_check() {
        extra.insert("check_digit".into(), json!(check));
    }
    if *code == CodeKind::Qr {
        extra.insert("ecc".into(), json!(ecc.letter()));
    }
    if let Some(content) = qr {
        let mut helper = Map::new();
        helper.insert("kind".into(), json!(content.kind()));
        for (key, _, value) in content.fields() {
            if !value.is_empty() {
                helper.insert(key.into(), json!(value));
            }
        }
        if let QrContent::Wifi {
            security, hidden, ..
        } = content
        {
            helper.insert(
                "security".into(),
                json!(match security {
                    WifiSecurity::Wpa => "wpa",
                    WifiSecurity::Wep => "wep",
                    WifiSecurity::None => "none",
                }),
            );
            helper.insert("hidden".into(), json!(hidden));
        }
        extra.insert("qr".into(), Value::Object(helper));
    }
}

/// The picture named by `image_path` (or the older `png_path`), when one is given.
fn image_path(a: &Args) -> Result<Option<std::path::PathBuf>, String> {
    let key = match (a.has("image_path"), a.has("png_path")) {
        (true, true) => return Err("Give \"image_path\" or \"png_path\", not both.".into()),
        (true, false) => "image_path",
        (false, true) => "png_path",
        (false, false) => return Ok(None),
    };
    a.opt_typed_path(key, super::paths::PICTURES)
}

/// Applies the conversion arguments to a source's adjustments.
fn adjust(source: &mut ImageSource, a: &Args) -> Result<(), String> {
    let s = &mut source.adjust;
    if let Some(d) = a.opt_str("dither")? {
        s.dither = Dither::parse(d).ok_or_else(|| {
            format!(
                "\"dither\" must be one of: {}.",
                Dither::ALL.map(Dither::key).join(", ")
            )
        })?;
    }
    if let Some(gamma) = a.opt_u32("gamma_percent")? {
        s.gamma_percent = u16::try_from(gamma)
            .ok()
            .filter(|n| crate::image_prep::GAMMA_PERCENT.contains(n))
            .ok_or("Gamma must be 20–500%.")?;
    }
    if let Some(level) = a.opt_u32("mask_threshold")? {
        if source.mask_png.is_empty() {
            return Err(
                "Remove the picture background before adjusting the foreground threshold.".into(),
            );
        }
        s.mask_threshold = u8::try_from(level)
            .ok()
            .filter(|n| THRESHOLD.contains(n))
            .ok_or("Foreground threshold must be 1–254.")?;
    }
    if let Some(t) = a.opt_u32("threshold")? {
        s.threshold = u8::try_from(t)
            .ok()
            .filter(|t| THRESHOLD.contains(t))
            .ok_or("\"threshold\" must be 1–254.")?;
    }
    for (key, slot, range) in [
        ("brightness", &mut s.brightness, BRIGHTNESS),
        ("contrast", &mut s.contrast, CONTRAST),
    ] {
        if let Some(v) = a.opt_f32(key)? {
            if !(f32::from(*range.start())..=f32::from(*range.end())).contains(&v) {
                return Err(format!("\"{key}\" must be −100 to 100."));
            }
            *slot = v.round() as i8;
        }
    }
    if let Some(i) = a.opt_bool("invert")? {
        s.invert = i;
    }
    if let Some(crop) = a.get("crop") {
        let sides: Vec<u32> = crop
            .as_array()
            .filter(|v| v.len() == 4)
            .and_then(|v| {
                v.iter()
                    .map(|n| n.as_u64().map(|n| n.min(u64::from(u32::MAX)) as u32))
                    .collect()
            })
            .ok_or("\"crop\" must be [left, top, right, bottom] in source pixels.")?;
        s.crop = [sides[0], sides[1], sides[2], sides[3]];
    }
    if let Some(r) = a.opt_u32("image_rotation")? {
        if ![0, 90, 180, 270].contains(&r) {
            return Err("\"image_rotation\" must be 0, 90, 180 or 270.".into());
        }
        s.turns = (r / 90 % 4) as u8;
    }
    if let Some(f) = a.opt_bool("flip_horizontal")? {
        s.flip_x = f;
    }
    if let Some(f) = a.opt_bool("flip_vertical")? {
        s.flip_y = f;
    }
    source.validate()
}

/// A new image layer's kind from `image_path` and the conversion arguments. Its dots are made
/// at the picture's own size here and again at the layer's size once that is known.
pub fn new_image(a: &Args, variants: &[crate::Variant]) -> Result<LayerKind, String> {
    let path = image_path(a)?.ok_or("An image layer needs \"image_path\".")?;
    if let Some(pattern) = path.file_name().and_then(|p| p.to_str())
        && crate::fields::tokens(pattern).next().is_some()
    {
        let binding = crate::fields::ImageBinding::load_using(
            path.parent().unwrap_or(std::path::Path::new(".")),
            pattern,
            variants,
            |file| {
                let mut source = ImageSource::open(&super::paths::typed(
                    super::paths::confined(file)?,
                    super::paths::PICTURES,
                )?)?;
                adjust(&mut source, a)?;
                let (w, h) = source.oriented_size();
                source.dots(w, h)
            },
        )?;
        let logo = binding
            .images
            .values()
            .next()
            .ok_or("No matching images.")?
            .clone();
        return Ok(LayerKind::Image {
            logo,
            source: None,
            binding: Some(binding),
        });
    }
    let mut source = ImageSource::open(&path)?;
    adjust(&mut source, a)?;
    let (w, h) = source.oriented_size();
    let logo = source.dots(w, h)?;
    Ok(LayerKind::Image {
        logo,
        source: Some(source),
        binding: None,
    })
}

/// Retain the source while moving or sizing a layer. A replacement path can
/// switch between one editable picture and an embedded set of matched dots.
pub fn update_image(
    kind: &mut LayerKind,
    a: &Args,
    variants: &[crate::Variant],
    fresh: bool,
) -> Result<(), String> {
    let foreground = a.opt_str("foreground")?;
    let replaced = !fresh && (a.has("image_path") || a.has("png_path"));
    if replaced {
        *kind = new_image(a, variants)?;
    }
    let changes = ["threshold", "invert"]
        .iter()
        .chain(IMAGE_KEYS)
        .any(|k| a.has(k));
    // A new or replaced picture already has its conversion; only a foreground action remains.
    if foreground.is_none() && (fresh || replaced || !changes) {
        return Ok(());
    }
    let LayerKind::Image {
        logo,
        source,
        binding,
    } = kind
    else {
        return Err("Choose an image layer.".into());
    };
    if binding.is_some() {
        return Err(
            "Provide the filename pattern again to change the conversion of matched pictures."
                .into(),
        );
    }
    if let Some(action) = foreground {
        let picture = source
            .as_mut()
            .ok_or("A foreground mask needs a retained picture source.")?;
        match action {
            "extract" => {
                #[cfg(feature = "background-removal")]
                {
                    picture.mask_png = crate::background::foreground(
                        picture,
                        &std::sync::atomic::AtomicBool::new(false),
                        |_| {},
                    )?
                    .into();
                }
                #[cfg(not(feature = "background-removal"))]
                return Err(
                    "Foreground extraction needs a build with the background-removal feature."
                        .into(),
                );
            }
            "restore" => picture.restore_background(),
            _ => return Err("Choose extract or restore for the foreground action.".into()),
        }
    }
    let mut next = match source.take() {
        Some(s) => s,
        None => ImageSource::from_logo(logo)?,
    };
    let result = adjust(&mut next, a);
    *source = Some(next);
    result
}

pub fn image_json(extra: &mut Map<String, Value>, logo: &Logo, source: &Option<ImageSource>) {
    extra.insert("image_dots".into(), json!([logo.width, logo.height]));
    let Some(s) = source else {
        return;
    };
    let a = &s.adjust;
    extra.insert("source_pixels".into(), json!([s.width, s.height]));
    extra.insert("dither".into(), json!(a.dither.key()));
    extra.insert("threshold".into(), json!(a.threshold));
    extra.insert("brightness".into(), json!(a.brightness));
    extra.insert("gamma_percent".into(), json!(a.gamma_percent));
    if !s.mask_png.is_empty() {
        extra.insert("mask_threshold".into(), json!(a.mask_threshold));
    }
    extra.insert("contrast".into(), json!(a.contrast));
    extra.insert("invert".into(), json!(a.invert));
    if a.crop != [0; 4] {
        extra.insert("crop".into(), json!(a.crop));
    }
    if a.turns != 0 {
        extra.insert("image_rotation".into(), json!(u32::from(a.turns) * 90));
    }
    if a.flip_x {
        extra.insert("flip_horizontal".into(), json!(true));
    }
    if a.flip_y {
        extra.insert("flip_vertical".into(), json!(true));
    }
}

/// Schema entries for the code and image arguments, merged into the layer properties.
pub fn schema() -> Value {
    let helpers = crate::QR_HELPERS.map(|kind| {
        let helper = QrContent::blank(kind).expect("known QR helper");
        let mut fields = Map::from_iter(helper.fields().into_iter().map(|(key, title, _)| {
            (key.into(), json!({"type":"string", "title":title}))
        }));
        fields.insert("kind".into(), json!({"const":kind}));
        if kind == "wifi" {
            fields.insert("hidden".into(), json!({"type":"boolean"}));
            fields.insert("security".into(), json!({"enum":["wpa","wep","none"]}));
        }
        json!({"type":"object","properties":fields,"required":["kind"],"additionalProperties":false})
    });
    json!({
        "readable": {"type": "boolean", "description": "Linear barcodes and GS1 DataMatrix: print a human-readable caption in the label font."},
        "check_digit": {"type": "boolean", "description": "code39 and itf: add the optional check character. EAN, UPC and ITF-14 check digits are always calculated: give the number without it, or with it to have it verified."},
        "ecc": {"type": "string", "enum": ["L", "M", "Q", "H"], "description": "qr: the least error correction (default M). Higher survives damage and logos over the code, at a larger size."},
        "qr": {
            "type": "object",
            "description": "qr: build the payload from fields, kept so they can be edited later. kind is url {url}, text {text}, wifi {ssid, password, security: wpa|wep|none, hidden}, contact {name, phone, email, organisation} (a vCard), phone {number}, sms {number, message}, email {address, subject, body}, geo {latitude, longitude} or mecard {name, phone, email}. Fields accept named, date, time and serial fields. Replaces \"value\".",
            "oneOf": helpers,
        },
        "image_path": {"type": "string", "description": "image: a PNG, JPEG, WebP, BMP, GIF or SVG file. Kept in the design as greyscale (up to 1200 px a side) so the conversion can change later. For a matched PNG pattern such as {sku}.png, each match is embedded as dots. Give the path again to change conversion settings."},
        "dither": {"type": "string", "enum": Dither::ALL.map(Dither::key), "description": "image: how grey becomes dots. threshold for logos and line art; atkinson or floyd_steinberg for photos; bayer4/bayer8 for a regular pattern."},
        "brightness": {"type": "number", "minimum": -100, "maximum": 100, "description": "image: lighter (positive) or darker (negative)."},
        "gamma_percent": {"type":"integer","minimum":20,"maximum":500,"description":"Midtone correction in percent, with 100 neutral."},
        "mask_threshold": {"type":"integer","minimum":1,"maximum":254,"description":"Foreground confidence cutoff for pictures with a saved mask."},
        "contrast": {"type": "number", "minimum": -100, "maximum": 100},
        "crop": {"type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": 4, "maxItems": 4, "description": "image: source pixels trimmed from the left, top, right and bottom."},
        "image_rotation": {"type": "integer", "enum": [0, 90, 180, 270], "description": "image: turns the picture clockwise inside its layer."},
        "flip_horizontal": {"type": "boolean", "description": "image: mirror left to right."},
        "flip_vertical": {"type": "boolean", "description": "image: mirror top to bottom."},
    })
}

#[cfg(test)]
mod tests {
    use super::super::call;
    use serde_json::{Value, json};

    fn run(name: &str, args: Value) -> Value {
        let out = call(name, &args).unwrap_or_else(|e| panic!("{name} failed: {e}"));
        serde_json::from_str(&out.text).unwrap()
    }

    fn fails(name: &str, args: Value) -> String {
        match call(name, &args) {
            Ok(out) => panic!("{name} should have failed: {}", out.text),
            Err(e) => e,
        }
    }

    fn design(dir: &tempfile::TempDir) -> String {
        let path = dir.path().join("codes").display().to_string();
        let out = run(
            "create_design",
            json!({
                "path": path, "title": "Codes", "printer": "M3",
                "width_mm": 60, "height_mm": 40, "built_in_layout": false,
                "variants": [{"name": "Workshop", "detail": "0400 000 000"}],
            }),
        );
        out["saved"].as_str().unwrap().to_string()
    }

    #[test]
    fn every_symbology_is_a_layer_type() {
        let dir = crate::agent::paths::fixture_folder();
        let path = design(&dir);
        for kind in crate::CodeKind::ALL {
            let mut layer = json!({
                "type": kind.key(), "value": kind.sample(),
                "x_mm": 2, "y_mm": 2, "width_mm": 50, "height_mm": 20,
            });
            if kind.is_linear() {
                layer["readable"] = json!(true);
            }
            let out = run("add_layers", json!({"path": path, "layers": [layer]}));
            assert_eq!(out["proof"]["ok"], true, "{kind:?}: {out:#}");
            let read = run("read_design", json!({"path": path}));
            let last = read["layers"].as_array().unwrap().last().unwrap().clone();
            assert_eq!(last["type"], kind.key());
            let expected = if kind == crate::CodeKind::Qr {
                "QR"
            } else {
                kind.title()
            };
            assert_eq!(last["name"], format!("{expected} 1"));
            run(
                "remove_layer",
                json!({"path": path, "layer": last["index"],"confirm":true}),
            );
        }
        let e = fails(
            "add_layers",
            json!({"path": path, "layers": [{"type": "ean13", "value": "12345", "x_mm": 2, "y_mm": 2, "width_mm": 50, "height_mm": 20}]}),
        );
        assert!(e.contains("EAN-13 needs 12 or 13 digits"), "{e}");
    }

    #[test]
    fn qr_helpers_and_error_correction_are_kept() {
        let dir = crate::agent::paths::fixture_folder();
        let path = design(&dir);
        run(
            "add_layers",
            json!({"path": path, "layers": [{
                "type": "qr", "x_mm": 2, "y_mm": 2, "width_mm": 30, "ecc": "H",
                "qr": {"kind": "wifi", "ssid": "{name}", "password": "pa;ss", "security": "wpa"},
            }]}),
        );
        let read = run("read_design", json!({"path": path}));
        let qr = &read["layers"][0];
        assert_eq!(qr["ecc"], "H");
        assert_eq!(qr["qr"]["kind"], "wifi");
        assert_eq!(qr["qr"]["ssid"], "{name}");
        assert_eq!(qr["value"], r"WIFI:T:WPA;S:{name};P:pa\;ss;;");
        run("update_layer", json!({"path":path,"layer":0,"locked":true}));
        assert!(fails("update_layer", json!({"path":path,"layer":0,"ecc":"L"})).contains("Unlock"));
        run(
            "update_layer",
            json!({"path":path,"layer":0,"locked":false}),
        );
        // A new value replaces the helper; a helper and a value together are refused.
        let e = fails(
            "update_layer",
            json!({"path": path, "layer": 0, "value": "x", "qr": {"kind": "text", "text": "y"}}),
        );
        assert!(e.contains("not both"), "{e}");
        let e = fails(
            "update_layer",
            json!({"path": path, "layer": 0, "qr": {"kind": "wifi", "network": "x"}}),
        );
        assert!(e.contains("has no \"network\""), "{e}");
        run(
            "update_layer",
            json!({"path": path, "layer": 0, "value": "plain"}),
        );
        let read = run("read_design", json!({"path": path}));
        assert_eq!(read["layers"][0]["qr"], Value::Null);
        let e = fails(
            "update_layer",
            json!({"path": path, "layer": 0, "readable": true}),
        );
        assert!(e.contains("\"readable\""), "{e}");
    }

    #[test]
    fn matched_pictures_embed_adjusted_dots_and_can_return_to_one_source() {
        let dir = crate::agent::paths::fixture_folder();
        let path = design(&dir);
        let picture = dir.path().join("Workshop.png");
        let pattern = dir.path().join("{name}.png");
        image::GrayImage::from_fn(24, 12, |x, _| image::Luma([(8 * x) as u8]))
            .save(&picture)
            .unwrap();
        run(
            "add_layers",
            json!({"path":path,"layers":[{"type":"image","png_path":pattern,"x_mm":1,"y_mm":1,"width_mm":24,"dither":"burkes","image_rotation":90}]}),
        );
        let read = run("read_design", json!({"path":path}));
        let layer = &read["layers"][0];
        assert_eq!(layer["filename_pattern"], "{name}.png");
        assert_eq!(layer["matched_files"], json!(["Workshop.png"]));
        assert_eq!(layer["image_dots"], json!([12, 24]));
        assert!(
            fails(
                "update_layer",
                json!({"path":path,"layer":0,"brightness":25})
            )
            .contains("filename pattern again")
        );
        run(
            "update_layer",
            json!({"path":path,"layer":0,"image_path":picture,"dither":"bayer4"}),
        );
        let read = run("read_design", json!({"path":path}));
        assert!(read["layers"][0].get("filename_pattern").is_none());
        assert_eq!(read["layers"][0]["source_pixels"], json!([24, 12]));
        assert_eq!(read["layers"][0]["dither"], "bayer4");
    }

    #[test]
    fn images_keep_their_source_and_redither() {
        let dir = crate::agent::paths::fixture_folder();
        let path = design(&dir);
        let picture = dir.path().join("ramp.jpg");
        image::GrayImage::from_fn(240, 120, |x, _| image::Luma([x as u8]))
            .save(&picture)
            .unwrap();
        run(
            "update_design",
            json!({"path":path, "logo_png": picture, "logo_dither":"burkes"}),
        );
        let read = run("read_design", json!({"path": path}));
        assert_eq!(read["logo_dither"], "burkes");
        let out = run(
            "add_layers",
            json!({"path": path, "layers": [{
                "type": "image", "image_path": picture.display().to_string(),
                "x_mm": 2, "y_mm": 2, "width_mm": 40, "dither": "atkinson", "brightness": 10,
            }]}),
        );
        assert_eq!(out["proof"]["ok"], true, "{out:#}");
        let read = run("read_design", json!({"path": path}));
        let layer = &read["layers"][0];
        assert_eq!(layer["dither"], "atkinson");
        assert_eq!(layer["source_pixels"], json!([240, 120]));
        // The dots are made at the layer's size: 40 × 20 mm at 300 dpi.
        assert_eq!(layer["image_dots"], json!([472, 236]));
        run(
            "update_layer",
            json!({"path": path, "layer": 0, "dither": "bayer8", "image_rotation": 90, "crop": [10, 0, 10, 0]}),
        );
        let read = run("read_design", json!({"path": path}));
        let layer = &read["layers"][0];
        assert_eq!(layer["dither"], "bayer8");
        assert_eq!(layer["image_rotation"], 90);
        assert_eq!(layer["crop"], json!([10, 0, 10, 0]));
        let e = fails(
            "update_layer",
            json!({"path": path, "layer": 0, "dither": "sparkle"}),
        );
        assert!(e.contains("\"dither\" must be one of"), "{e}");
        let e = fails(
            "update_layer",
            json!({"path": path, "layer": 0, "ecc": "H"}),
        );
        assert!(e.contains("\"ecc\" doesn't apply"), "{e}");
    }
}
