//! Data bindings shared by previews, exports and production proofs.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::ops::Range;

use chrono::{
    DateTime, Days, FixedOffset, Local, Months,
    format::{Item, StrftimeItems},
};
use serde::{Deserialize, Serialize};

use crate::{LayerKind, Master, Variant};

pub const DEFAULT_COUNTER: &str = "default";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counter {
    /// Empty in legacy artwork; all original counters share the default allocation.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "is_one")]
    pub start: u64,
    #[serde(skip_serializing_if = "is_one")]
    pub step: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub padding: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

fn is_one(n: &u64) -> bool {
    *n == 1
}
fn is_zero(n: &u8) -> bool {
    *n == 0
}
impl Default for Counter {
    fn default() -> Self {
        Self {
            id: String::new(),
            start: 1,
            step: 1,
            padding: 0,
            prefix: String::new(),
            suffix: String::new(),
        }
    }
}
impl Counter {
    pub(crate) fn key(&self) -> &str {
        if self.id.is_empty() {
            DEFAULT_COUNTER
        } else {
            &self.id
        }
    }
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.key() != DEFAULT_COUNTER
            && !(self.id.len() == 32 && self.id.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("Invalid serial counter identity.".into());
        }
        if self.step == 0 || self.padding > crate::units::SERIAL_DIGITS {
            return Err("A counter needs a positive step and padding from 0 to 20.".into());
        }
        for text in [&self.prefix, &self.suffix] {
            crate::model::validate_text(crate::diag!("validation.field.affix"), text, None)?;
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub stamp: DateTime<FixedOffset>,
    pub number: u64,
}
impl Context {
    pub fn now(v: &Variant) -> Self {
        Self::at(v, Local::now().fixed_offset())
    }

    pub fn at(v: &Variant, stamp: DateTime<FixedOffset>) -> Self {
        Self {
            stamp,
            number: v.counter.start,
        }
    }
}
/// Compare the values shown on artwork, including custom formats and offsets.
pub fn same_calendar_values(
    master: &Master,
    v: &Variant,
    shown: &Context,
    now: &Context,
) -> Result<bool, String> {
    Ok(usage(master, v, shown)?.dates == usage(master, v, now)?.dates)
}

pub fn named_value<'a>(v: &'a Variant, name: &str) -> Option<&'a str> {
    match name {
        "name" => Some(&v.name),
        "detail" => Some(&v.detail),
        key => v.fields.get(key).map(String::as_str),
    }
}
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().any(|c| c.is_control() || "{}".contains(c))
        || matches!(key(name), "date" | "time" | "serial")
        || [
            "name", "detail", "date", "time", "serial", "quantity", "stock", "ribbon",
        ]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
    {
        return Err(crate::diag!(
            "order.import.problem.field",
            field = format_args!("{name:?}")
        ));
    }
    Ok(())
}
pub fn validate_fields(fields: &BTreeMap<String, String>) -> Result<(), String> {
    for (key, val) in fields {
        validate_name(key)?;
        crate::model::validate_text(key, val, None)?;
    }
    Ok(())
}
pub fn list_fields(variants: &[Variant]) -> Vec<String> {
    ["name".into(), "detail".into()]
        .into_iter()
        .chain(
            variants
                .iter()
                .flat_map(|v| v.fields.keys().cloned())
                .collect::<BTreeSet<_>>(),
        )
        .collect()
}
pub fn tokens(input: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    let mut start = None;
    input.char_indices().filter_map(move |(pos, c)| match c {
        '{' => {
            start = Some(pos);
            None
        }
        '}' => start.take().map(|i| (i..pos + 1, &input[i + 1..pos])),
        _ => None,
    })
}
fn key(expr: &str) -> &str {
    expr.split([':', '+', '-'])
        .next()
        .unwrap_or(expr)
        .trim_end()
}
pub(crate) fn serial_padding(expr: &str, counter: &Counter) -> Option<Result<u8, String>> {
    if key(expr) != "serial" {
        return None;
    }
    Some(if expr == "serial" {
        Ok(counter.padding)
    } else if let Some(pattern) = expr.strip_prefix("serial:")
        && pattern.len() <= usize::from(crate::units::SERIAL_DIGITS)
        && pattern
            .strip_suffix('1')
            .is_some_and(|s| s.bytes().all(|b| b == b'0'))
    {
        Ok(pattern.len() as u8)
    } else {
        Err("Use {serial} or a padding pattern such as {serial:0001} (up to 20 digits).".into())
    })
}
pub fn uses_serial(input: &str) -> bool {
    tokens(input).any(|(_, expr)| key(expr) == "serial")
}
pub fn uses_dynamic(input: &str) -> bool {
    tokens(input).any(|(_, expr)| matches!(key(expr), "serial" | "date" | "time"))
}
fn calendar(expr: &str, c: &Context) -> Result<String, String> {
    let (head, pattern) = expr.split_once(':').unwrap_or((
        expr,
        if key(expr) == "date" {
            "%Y-%m-%d"
        } else {
            "%H:%M"
        },
    ));
    let offset = head[key(head).len()..].trim();
    let mut stamp = c.stamp;
    if !offset.is_empty() {
        let (add, amount) = if let Some(s) = offset.strip_prefix('+') {
            (true, s)
        } else if let Some(s) = offset.strip_prefix('-') {
            (false, s)
        } else {
            return Err(format!("Invalid offset in {{{expr}}}."));
        };
        let months = amount.ends_with("mo");
        let n = amount
            .strip_suffix(if months { "mo" } else { "d" })
            .and_then(|n| n.trim().parse::<u32>().ok())
            .ok_or_else(|| format!("Use a calendar offset such as +7d or +3mo in {{{expr}}}."))?;
        stamp = match (months, add) {
            (true, true) => stamp.checked_add_months(Months::new(n)),
            (true, false) => stamp.checked_sub_months(Months::new(n)),
            (false, true) => stamp.checked_add_days(Days::new(n.into())),
            (false, false) => stamp.checked_sub_days(Days::new(n.into())),
        }
        .ok_or_else(|| format!("Calendar offset outside the supported dates in {{{expr}}}."))?;
    }
    if pattern.is_empty() || StrftimeItems::new(pattern).any(|it| it == Item::Error) {
        return Err(format!("Invalid date or time pattern in {{{expr}}}."));
    }
    let mut out = String::new();
    write!(out, "{}", stamp.format(pattern))
        .map_err(|_| format!("Unsupported pattern in {{{expr}}}."))?;
    Ok(out)
}
#[derive(Default)]
pub struct Usage {
    pub dates: BTreeMap<String, String>,
    pub serial: bool,
    pub(crate) digits: Vec<Range<usize>>,
}
fn evaluate(
    input: &str,
    v: &Variant,
    c: &Context,
    dynamic: bool,
    usage: &mut Usage,
) -> Result<String, String> {
    if !dynamic && v.fields.is_empty() {
        return Ok(input
            .replace("{name}", &v.name)
            .replace("{detail}", &v.detail));
    }
    let mut out = String::new();
    let mut end = 0;
    for (range, expr) in tokens(input) {
        out.push_str(&input[end..range.start]);
        end = range.end;
        match expr {
            _ if dynamic && matches!(key(expr), "date" | "time") => {
                let value = calendar(expr, c)?;
                out.push_str(&value);
                usage.dates.insert(expr.into(), value);
            }
            _ if dynamic && key(expr) == "serial" => {
                let width = usize::from(serial_padding(expr, &v.counter).expect("serial token")?);
                usage.serial = true;
                let first = out.len() + v.counter.prefix.len();
                write!(
                    out,
                    "{}{:0width$}{}",
                    v.counter.prefix, c.number, v.counter.suffix
                )
                .unwrap();
                usage.digits.push(first..out.len() - v.counter.suffix.len());
            }
            _ => out.push_str(named_value(v, expr).unwrap_or(&input[range])),
        }
    }
    out.push_str(&input[end..]);
    Ok(out)
}
pub fn resolve(input: &str, v: &Variant, c: &Context) -> Result<String, String> {
    evaluate(input, v, c, true, &mut Usage::default())
}
pub(crate) fn numbered_text(
    input: &str,
    v: &Variant,
    ctx: &Context,
) -> Result<(String, Vec<Range<usize>>), String> {
    let mut usage = Usage::default();
    let value = evaluate(input, v, ctx, true, &mut usage)?;
    Ok((value, usage.digits))
}

pub fn resolve_layer(
    input: &str,
    v: &Variant,
    c: &Context,
    master: &Master,
) -> Result<String, String> {
    resolve_with(input, v, c, master.dynamic_fields)
}
pub(crate) fn resolve_with(
    input: &str,
    v: &Variant,
    c: &Context,
    dynamic: bool,
) -> Result<String, String> {
    evaluate(input, v, c, dynamic, &mut Usage::default())
}

/// Templates that contribute to this layer's dots. A QR helper supersedes the raw value.
pub fn templates(kind: &LayerKind) -> Vec<&str> {
    match kind {
        LayerKind::Code {
            qr: Some(helper), ..
        } => helper
            .active_fields()
            .into_iter()
            .map(|(_, _, text)| text)
            .collect(),
        LayerKind::Text { value, .. } | LayerKind::Code { value, .. } => vec![value],
        LayerKind::Image {
            binding: Some(binding),
            ..
        } => vec![&binding.pattern],
        LayerKind::Table { table } => table.texts(),
        _ => vec![],
    }
}

pub fn usage(master: &Master, v: &Variant, c: &Context) -> Result<Usage, String> {
    let mut usage = Usage::default();
    for layer in master.layers.iter().filter(|l| !l.hidden) {
        for value in templates(&layer.kind) {
            evaluate(value, v, c, master.dynamic_fields, &mut usage)?;
        }
    }
    Ok(usage)
}

/// Source filenames are resolved when importing. Rendering only reads embedded dots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageBinding {
    pub pattern: String,
    pub images: BTreeMap<String, crate::Logo>,
    /// A density chart's legend. Each variant draws the image named by its own chart density,
    /// never one chosen by its name or fields.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub calibration: bool,
}
impl ImageBinding {
    /// The embedded image `v` draws.
    pub(crate) fn image_name(
        &self,
        v: &Variant,
        c: &Context,
        master: &Master,
    ) -> Result<String, String> {
        if self.calibration {
            crate::calibration::legend_name(v)
        } else {
            resolve_layer(&self.pattern, v, c, master)
        }
    }

    pub fn load(
        directory: &std::path::Path,
        pattern: &str,
        variants: &[Variant],
    ) -> Result<Self, String> {
        Self::load_using(directory, pattern, variants, |path| {
            crate::Logo::from_bytes(&crate::dirs::read_limited(path)?, 128, false)
        })
    }
    pub(crate) fn load_using(
        directory: &std::path::Path,
        pattern: &str,
        variants: &[Variant],
        load: impl Fn(&std::path::Path) -> Result<crate::Logo, String>,
    ) -> Result<Self, String> {
        Self::validate_pattern(pattern)?;
        let mut images = BTreeMap::new();
        let mut bytes = 0;
        for v in variants {
            let filename = resolve(pattern, v, &Context::now(v))?;
            if images.contains_key(&filename) {
                continue;
            }
            validate_filename(&filename)?;
            let logo = load(&directory.join(&filename))?;
            bytes += logo.bits.len();
            if bytes > 32 * 1024 * 1024 {
                return Err("Matched images exceed 32 MiB.".into());
            }
            images.insert(filename, logo);
        }
        let binding = Self {
            pattern: pattern.into(),
            images,
            calibration: false,
        };
        binding.validate()?;
        Ok(binding)
    }
    pub(crate) fn validate_pattern(pattern: &str) -> Result<(), String> {
        if pattern.trim().is_empty() {
            return Err("Choose a filename pattern and matching PNGs.".into());
        }
        if uses_dynamic(pattern) {
            return Err("Use a variant field in image filenames. Dates and serials change after images are embedded.".into());
        }
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        Self::validate_pattern(&self.pattern)?;
        if self.images.is_empty() {
            return Err("Choose a filename pattern and matching PNGs.".into());
        }
        for (name, logo) in &self.images {
            validate_filename(name)?;
            logo.validate()?;
        }
        Ok(())
    }
}
fn validate_filename(s: &str) -> Result<(), String> {
    if s.is_empty() || s.contains(['/', '\\', ':']) || !s.to_ascii_lowercase().ends_with(".png") {
        Err(format!(
            "A matched image must be a PNG filename in the chosen folder: {s:?}."
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Layer, Project};
    fn context() -> Context {
        Context {
            stamp: "2024-01-31T23:59:10+11:00".parse().unwrap(),
            number: 32,
        }
    }
    #[test]
    fn approval_detects_midnight_and_time_changes_at_the_displayed_precision() {
        let mut project = Project::demo();
        project.master.dynamic_fields = true;
        let shown = context();
        let same_minute = Context {
            stamp: "2024-01-31T23:59:59+11:00".parse().unwrap(),
            ..shown
        };
        let midnight = Context {
            stamp: "2024-02-01T00:00:00+11:00".parse().unwrap(),
            ..shown
        };
        let next_minute = Context {
            stamp: "2024-01-31T23:58:59+11:00".parse().unwrap(),
            ..shown
        };
        for (token, later, expected) in [
            ("{date}", midnight, false),
            ("{time}", next_minute, false),
            ("{time}", same_minute, true),
            ("{time:%S}", same_minute, false),
        ] {
            project.master.layers = vec![crate::Layer {
                name: "Stamp".into(),
                x: 0.,
                y: 0.,
                width: 200.,
                height: 45.,
                rotation: 0.,
                locked: false,
                group: None,
                hidden: false,
                kind: LayerKind::text(token, 20., false, "left"),
            }];
            assert_eq!(
                same_calendar_values(&project.master, &project.variants[0], &shown, &later)
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn offsets_follow_calendar_months_and_keep_english_names() {
        let v = Variant::default();
        let c = context();
        assert_eq!(
            resolve(
                "{date+1mo:%d %B %Y} · {time:%H:%M:%S} · {date - 2 d}",
                &v,
                &c
            )
            .unwrap(),
            "29 February 2024 · 23:59:10 · 2024-01-29"
        );
        for bad in ["{date+2x}", "{time:%}", "{date:}", "{date-4294967295mo}"] {
            assert!(resolve(bad, &v, &c).is_err(), "{bad}");
        }
    }
    #[test]
    fn data_values_are_literal_and_numbers_use_the_requested_width() {
        let mut v = Variant::default();
        v.counter.prefix = "JAR-".into();
        v.counter.suffix = "-X".into();
        v.counter.padding = 5;
        v.fields.insert("lot".into(), "{date}".into());
        assert_eq!(
            resolve("{lot} {serial} {serial:0001}", &v, &context()).unwrap(),
            "{date} JAR-00032-X JAR-0032-X"
        );
        assert!(resolve("{serial:100}", &v, &context()).is_err());
    }
    #[test]
    fn legacy_braces_and_cascading_name_detail_are_preserved() {
        let mut p = Project::demo();
        p.variants[0].name = "{detail}".into();
        p.variants[0].detail = "salt".into();
        let wire = serde_json::to_value(&p).unwrap();
        assert!(wire["variants"][0].get("fields").is_none());
        assert!(wire["variants"][0].get("counter").is_none());
        assert!(wire["master"].get("dynamic_fields").is_none());
        let partial = Counter {
            step: 3,
            ..Default::default()
        };
        let encoded = serde_json::to_value(&partial).unwrap();
        assert_eq!(encoded, serde_json::json!({"step":3}));
        assert_eq!(serde_json::from_value::<Counter>(encoded).unwrap(), partial);
        let old: Project = serde_json::from_value(wire).unwrap();
        assert_eq!(
            resolve_layer("{name} {date}", &old.variants[0], &context(), &old.master).unwrap(),
            "salt {date}"
        );
    }
    #[test]
    fn persisted_image_bindings_cannot_change_with_the_serial_or_clock() {
        let mut project = Project::demo();
        project.master.dynamic_fields = true;
        project.master.set_built_in_layout(false).unwrap();
        let mark = |bits| crate::Logo {
            width: 2,
            height: 1,
            bits: vec![bits].into(),
        };
        let image = Layer {
            name: "Mark".into(),
            x: 0.,
            y: 0.,
            width: 2.,
            height: 1.,
            rotation: 0.,
            hidden: false,
            locked: false,
            group: None,
            kind: LayerKind::Image {
                logo: mark(0x80),
                source: None,
                binding: Some(ImageBinding {
                    pattern: "1.png".into(),
                    images: BTreeMap::from([
                        ("1.png".into(), mark(0x80)),
                        ("2.png".into(), mark(0x40)),
                    ]),
                    calibration: false,
                }),
            },
        };
        project.master.layers = vec![
            image.clone(),
            Layer {
                name: "Number".into(),
                y: 8.,
                width: 100.,
                height: 40.,
                kind: LayerKind::text("{serial}", 20., false, "left"),
                ..image
            },
        ];
        project.approve(0).unwrap();
        let approved = project.approvals[0].mask.clone();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("image.peelwell");
        project.save(&path).unwrap();
        let change_pattern = |master: &mut Master, pattern: &str| {
            let LayerKind::Image {
                binding: Some(binding),
                ..
            } = &mut master.layers[0].kind
            else {
                panic!("missing image")
            };
            binding.pattern = pattern.into();
        };
        for pattern in ["{serial}.png", "{date+1d}.png", "{time:%S}.png"] {
            for frozen in [false, true] {
                let mut altered = Project::load(&path).unwrap();
                if frozen {
                    let template = altered.approvals[0].numbered.as_mut().unwrap();
                    change_pattern(&mut template.master, pattern);
                    assert!(template.mask(2).unwrap_err().contains("image filenames"));
                } else {
                    change_pattern(&mut altered.master, pattern);
                }
                let altered_path = temp.path().join("altered.peelwell");
                std::fs::write(&altered_path, serde_json::to_vec(&altered).unwrap()).unwrap();
                assert!(
                    Project::load(&altered_path)
                        .unwrap_err()
                        .contains("image filenames")
                );
                assert_eq!(altered.approvals[0].mask, approved);
            }
        }
    }

    #[test]
    fn matched_images_render_after_the_source_files_are_removed() {
        let temp = tempfile::tempdir().unwrap();
        let mut p = Project::original_demo();
        p.variants.truncate(2);
        p.master.set_built_in_layout(false).unwrap();
        for (i, v) in p.variants.iter_mut().enumerate() {
            let id = i.to_string();
            v.fields.insert("icon".into(), id.clone());
            crate::Mask {
                width: 2,
                height: 1,
                dpi: 300,
                bits: vec![0x80 >> i],
            }
            .save_png(temp.path().join(format!("{id}.png")))
            .unwrap();
        }
        let binding = ImageBinding::load(temp.path(), "{icon}.png", &p.variants).unwrap();
        temp.close().unwrap();
        p.master.layers.push(Layer {
            locked: false,
            hidden: false,
            group: None,
            name: "Mark".into(),
            x: 0.,
            y: 0.,
            width: 2.,
            height: 1.,
            rotation: 0.,
            kind: LayerKind::Image {
                source: None,
                logo: binding.images["0.png"].clone(),
                binding: Some(binding),
            },
        });
        let bytes = serde_json::to_vec(&p).unwrap();
        let p: Project = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(p.version, 3);
        assert!(p.render(0).unwrap().ink(0, 0));
        assert!(p.render(1).unwrap().ink(1, 0));
        assert!(!p.render(1).unwrap().ink(0, 0));
    }
}
