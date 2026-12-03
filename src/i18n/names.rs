//! The interface's names for things the library names in English for files, agents and the
//! command-line tools: print modes, media, template fields, codes, dithers, font groups, asset
//! kinds and support tiers. Proper names (symbologies such as Code 128, printer models, makers)
//! read the same in every language and come from the library.

use peelwell::assets::{Asset, Content, Kind};
use peelwell::fonts::Category;
use peelwell::numbering::FrozenDate;
use peelwell::printers::{Model, Tier, Vendor};
use peelwell::{CodeKind, Dither, Media, PrintMode, TemplateField, WifiSecurity};

pub fn print_mode(mode: PrintMode) -> &'static str {
    match mode {
        PrintMode::Quality => t!("names.print_mode.quality"),
        PrintMode::Speed => t!("names.print_mode.speed"),
    }
}

/// The kind of roll, as a heading or a choice: "Labels with gaps".
pub fn media(media: Media) -> &'static str {
    match media {
        Media::Gap => t!("names.media.gap"),
        Media::BlackMark => t!("names.media.black_mark"),
        Media::Continuous => t!("names.media.continuous"),
        Media::Transparent => t!("names.media.transparent"),
    }
}

/// The kind of roll as a short choice or in a list: "gap", "black mark".
pub fn media_short(media: Media) -> &'static str {
    match media {
        Media::Gap => t!("names.media_short.gap"),
        Media::BlackMark => t!("names.media_short.black_mark"),
        Media::Continuous => t!("names.media_short.continuous"),
        Media::Transparent => t!("names.media_short.transparent"),
    }
}

/// The kind of roll inside a sentence: "labels with gaps".
pub fn media_in_sentence(media: Media) -> &'static str {
    match media {
        Media::Gap => t!("names.media_in_sentence.gap"),
        Media::BlackMark => t!("names.media_in_sentence.black_mark"),
        Media::Continuous => t!("names.media_in_sentence.continuous"),
        Media::Transparent => t!("names.media_in_sentence.transparent"),
    }
}

/// The instruction to load a roll of this kind: "Load labels with gaps".
pub fn load_media(media: Media) -> &'static str {
    match media {
        Media::Gap => t!("names.load_media.gap"),
        Media::BlackMark => t!("names.load_media.black_mark"),
        Media::Continuous => t!("names.load_media.continuous"),
        Media::Transparent => t!("names.load_media.transparent"),
    }
}

pub fn template_field(field: TemplateField) -> &'static str {
    match field {
        TemplateField::Brand => t!("names.template_field.brand"),
        TemplateField::Name => t!("names.template_field.name"),
        TemplateField::Detail => t!("names.template_field.detail"),
        TemplateField::Footer => t!("names.template_field.footer"),
    }
}

/// A symbology's name. Only the QR code's is a description; the rest are proper names.
pub fn code_kind(kind: CodeKind) -> &'static str {
    match kind {
        CodeKind::Qr => t!("names.code.qr"),
        other => other.title(),
    }
}

pub fn wifi_security(security: WifiSecurity) -> &'static str {
    match security {
        WifiSecurity::None => t!("names.wifi.open"),
        other => other.title(),
    }
}

/// A QR content helper's name, by its kind (`url`, `wifi`, …).
pub fn qr_kind(kind: &str) -> &'static str {
    match kind {
        "url" => t!("names.qr.url"),
        "text" => t!("names.qr.text"),
        "wifi" => t!("names.qr.wifi"),
        "contact" => t!("names.qr.contact"),
        "geo" => t!("names.qr.geo"),
        "mecard" => t!("names.qr.mecard"),
        "phone" => t!("names.qr.phone"),
        "sms" => t!("names.qr.sms"),
        "email" => t!("names.qr.email"),
        _ => t!("names.qr.custom"),
    }
}

/// A QR content helper's field, by the helper's kind and the field's key (see
/// `QrContent::fields`).
pub fn qr_field(kind: &str, field: &str) -> &'static str {
    match (kind, field) {
        ("url", "url") => t!("names.qr_field.web_address"),
        (_, "text") => t!("names.qr_field.text"),
        ("wifi", "ssid") => t!("names.qr_field.network_name"),
        ("wifi", "password") => t!("names.qr_field.password"),
        (_, "name") => t!("names.qr_field.name"),
        ("contact", "phone") => t!("names.qr_field.phone"),
        ("contact", "email") => t!("names.qr_field.email"),
        (_, "organisation") => t!("names.qr_field.organisation"),
        (_, "latitude") => t!("names.qr_field.latitude"),
        (_, "longitude") => t!("names.qr_field.longitude"),
        (_, "phone" | "number") => t!("names.qr_field.phone_number"),
        (_, "email" | "address") => t!("names.qr_field.email_address"),
        (_, "subject") => t!("names.qr_field.subject"),
        (_, "message" | "body") => t!("names.qr_field.message"),
        _ => t!("names.qr_field.text"),
    }
}

pub fn dither(dither: Dither) -> &'static str {
    match dither {
        Dither::Threshold => t!("names.dither.threshold"),
        Dither::BlueNoise => t!("names.dither.blue_noise"),
        // Floyd–Steinberg, Atkinson, Stucki, Burkes and Bayer are the methods' own names.
        other => other.title(),
    }
}

pub fn font_category(category: Category) -> &'static str {
    match category {
        Category::Condensed => t!("names.font_category.condensed"),
        Category::Sans => t!("names.font_category.sans"),
        Category::Rounded => t!("names.font_category.rounded"),
        Category::Serif => t!("names.font_category.serif"),
        Category::Mono => t!("names.font_category.mono"),
        Category::Handwritten => t!("names.font_category.handwritten"),
    }
}

/// An asset kind as a heading over its assets: "Logos".
pub fn asset_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Logo => t!("names.asset_kind.logos"),
        Kind::Text => t!("names.asset_kind.text_blocks"),
        Kind::Code => t!("names.asset_kind.codes"),
        Kind::Template => t!("names.asset_kind.templates"),
    }
}

/// One line describing an asset, for lists. The asset's own text stays as it is.
pub fn asset_summary(asset: &Asset) -> String {
    match &asset.content {
        Content::Logo { logo, .. } => t!(
            "names.asset_summary.logo",
            width = logo.width,
            height = logo.height
        ),
        Content::Text { value, .. } => {
            let line: String = value
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(60)
                .collect();
            t!("names.asset_summary.text", text = line)
        }
        Content::Code { value, code } => format!(
            "{} · {}",
            code_kind(*code),
            value.chars().take(60).collect::<String>()
        ),
        Content::Template {
            printer,
            width_mm,
            height_mm,
        } => t!(
            "names.asset_summary.template",
            printer = peelwell::printers::display_name(printer),
            width = width_mm,
            height = height_mm
        ),
    }
}

/// How far Peelwell's support for a model goes, and why when it stops short.
pub fn tier(model: &Model) -> &'static str {
    match model.tier {
        Tier::Supported => t!("names.tier.supported"),
        Tier::Experimental if model.vendor == Vendor::Brother => t!("names.tier.brother"),
        Tier::Experimental if model.vendor == Vendor::Phomemo => t!("names.tier.phomemo"),
        Tier::Experimental => t!("names.tier.experimental"),
        Tier::Unsupported if model.vendor == Vendor::Phomemo => {
            // The catalogue gives a few models their own reason; the parity test below keeps
            // this list in step with it.
            match model.tier_words() {
                "Not supported (printhead geometry unconfirmed)" => {
                    t!("names.tier.phomemo_printhead")
                }
                "Not supported (compressed raster and transport unconfirmed)" => {
                    t!("names.tier.phomemo_raster")
                }
                _ => t!("names.tier.unsupported"),
            }
        }
        Tier::Unsupported => match model.oem {
            Some("DeTong") => t!("names.tier.detong"),
            Some("Zicox") => t!("names.tier.zicox"),
            Some("SNBC") => t!("names.tier.snbc"),
            Some(_) => t!("names.tier.other_maker"),
            None => t!("names.tier.no_model_id"),
        },
        Tier::Ambiguous => t!("names.tier.ambiguous"),
    }
}

/// Fill a translated diagnostic with the literal values reported by the shared library.
/// Only a complete match against its English catalogue entry qualifies.
fn diagnostic(reason: &str, key: rune_i18n::Key) -> Option<String> {
    use rune_i18n::Part;
    let mut rest = reason;
    let mut args = Vec::new();
    let mut parts = rune_i18n::parts(super::english(key)).peekable();
    while let Some(part) = parts.next() {
        match part {
            Part::Text(words) => rest = rest.strip_prefix(words)?,
            Part::Arg(name) => {
                let (value, tail) = match parts.next() {
                    Some(Part::Text(next)) if parts.peek().is_none() => {
                        (rest.strip_suffix(next)?, "")
                    }
                    Some(Part::Text(next)) => rest.split_once(next)?,
                    Some(Part::Arg(_)) => return None,
                    None => (rest, ""),
                };
                args.push((name, value));
                rest = tail;
            }
        }
    }
    if !rest.is_empty() {
        return None;
    }
    let args: Vec<_> = args
        .iter()
        .map(|(name, val)| (*name, val as &dyn std::fmt::Display))
        .collect();
    Some(rune_i18n::render(super::tr(key), &args))
}

/// The import report keeps its source diagnostic with the original object.
pub fn import_reason(object: &serde_json::Value) -> String {
    let reason = object["reason"].as_str().unwrap_or_default();
    let stored_key = object["reason_key"].as_str();
    for key in [
        k!("layers.unsupported.reason.artwork"),
        k!("layers.unsupported.reason.object"),
        k!("layers.unsupported.reason.shape"),
        k!("layers.unsupported.reason.polygon"),
        k!("layers.unsupported.reason.field"),
        k!("layers.unsupported.reason.barcode"),
        k!("layers.unsupported.reason.rotation"),
        k!("layers.unsupported.reason.vertical"),
        k!("layers.unsupported.reason.extra_sheet"),
        k!("layers.unsupported.reason.extra_layout"),
        k!("layers.unsupported.reason.segments"),
        k!("layers.unsupported.reason.text_styles"),
        k!("layers.unsupported.reason.empty_text"),
        k!("layers.unsupported.reason.align"),
        k!("layers.unsupported.reason.align_vertical"),
        k!("layers.unsupported.reason.dynamic"),
        k!("layers.unsupported.reason.dynamic_colour"),
        k!("layers.unsupported.reason.image_colours"),
        k!("layers.unsupported.reason.image_encoding"),
        k!("layers.unsupported.reason.not_embedded"),
        k!("layers.unsupported.reason.missing_image"),
        k!("layers.unsupported.reason.image_bounds"),
        k!("layers.unsupported.reason.image_size"),
        k!("layers.unsupported.reason.incomplete_image"),
        k!("layers.unsupported.reason.polygon_count"),
        k!("layers.unsupported.reason.polygon_irregular"),
        k!("layers.unsupported.reason.multiline"),
        k!("layers.unsupported.reason.rotated_styles"),
        k!("layers.unsupported.reason.empty_image"),
        k!("layers.unsupported.reason.inline_header"),
        k!("layers.unsupported.reason.inline_run"),
        k!("layers.unsupported.reason.invalid_run"),
        k!("layers.unsupported.reason.oversized"),
        k!("layers.unsupported.reason.invalid_endpoint"),
        k!("layers.unsupported.reason.text_length"),
        k!("layers.unsupported.reason.string_length"),
        k!("layers.unsupported.reason.style_split"),
        k!("layers.unsupported.reason.style_coverage"),
        k!("layers.unsupported.reason.style_size"),
        k!("layers.unsupported.reason.inset"),
        k!("layers.unsupported.reason.weight"),
        k!("layers.unsupported.reason.missing_barcode_data"),
        k!("layers.unsupported.reason.missing_barcode_payload"),
        k!("layers.unsupported.reason.missing_first_endpoint"),
        k!("layers.unsupported.reason.missing_image_name"),
        k!("layers.unsupported.reason.missing_line_endpoints"),
        k!("layers.unsupported.reason.missing_object_bounds"),
        k!("layers.unsupported.reason.missing_object_layout"),
        k!("layers.unsupported.reason.missing_object"),
        k!("layers.unsupported.reason.missing_original_line_bounds"),
        k!("layers.unsupported.reason.missing_polygon_geometry"),
        k!("layers.unsupported.reason.missing_second_endpoint"),
        k!("layers.unsupported.reason.missing_text_span"),
        k!("layers.unsupported.reason.missing_text"),
        k!("layers.unsupported.reason.missing"),
        k!("layers.unsupported.reason.measurement"),
    ] {
        if let Some(name) = stored_key {
            if super::key_name(key) == name {
                let template = super::tr(key);
                let args = &object["reason_args"];
                let mut values: Vec<(&str, &dyn std::fmt::Display)> = Vec::new();
                for part in rune_i18n::parts(template) {
                    if let rune_i18n::Part::Arg(name) = part {
                        let Some(serde_json::Value::String(value)) = args.get(name) else {
                            return reason.into();
                        };
                        values.push((name, value));
                    }
                }
                return rune_i18n::render(template, &values);
            }
        } else if let Some(translated) = diagnostic(reason, key) {
            return translated;
        }
    }
    reason.to_owned()
}

/// What a proof's frozen date says, for Press and the approval dialog.
pub fn approval_stamp(proof: &peelwell::Approval) -> Option<String> {
    proof.approved_at.map(|stamp| {
        let stamp = super::local_time(stamp);
        if proof.approved_by == Some(peelwell::ApprovalOrigin::Automation) {
            format!("{stamp} · {}", t!("history.automated"))
        } else {
            stamp
        }
    })
}

pub fn frozen_date(date: &FrozenDate) -> String {
    t!(
        "names.frozen_date",
        day = date.day(),
        values = date
            .values
            .values()
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In English the interface says exactly what the library says, so the files, agents and
    /// command-line tools that keep the library's words agree with the window.
    #[test]
    fn english_names_are_the_library_s() {
        for model in peelwell::printers::all() {
            assert_eq!(tier(&model), model.tier_words(), "{}", model.name);
        }
        for m in [
            Media::Gap,
            Media::BlackMark,
            Media::Continuous,
            Media::Transparent,
        ] {
            assert_eq!(media(m), m.name());
            assert_eq!(media_short(m), m.short_name());
            assert_eq!(media_in_sentence(m), m.name().to_lowercase());
            assert_eq!(load_media(m), format!("Load {}", m.name().to_lowercase()));
        }
        for mode in [PrintMode::Quality, PrintMode::Speed] {
            assert_eq!(print_mode(mode), mode.name());
        }
        for field in TemplateField::ALL {
            assert_eq!(template_field(field), field.label());
        }
        for security in WifiSecurity::ALL {
            assert_eq!(wifi_security(security), security.title());
        }
        for kind in peelwell::QR_HELPERS {
            assert_eq!(qr_kind(kind), peelwell::QrContent::title(kind));
            let helper = peelwell::QrContent::blank(kind).expect("a helper kind");
            for (field, title, _) in helper.fields() {
                assert_eq!(qr_field(kind, field), title, "{kind} {field}");
            }
        }
        for d in Dither::ALL {
            assert_eq!(dither(d), d.title());
        }
        for (k, expected) in
            Kind::ALL
                .into_iter()
                .zip(["Logos", "Text blocks", "Codes", "Templates"])
        {
            assert_eq!(asset_kind(k), expected);
        }
        assert_eq!(code_kind(CodeKind::Qr), CodeKind::Qr.title());
    }
}
