//! The label library: common roll sizes, plus sizes the user saves. Sizes are kept as the
//! roll's width across the printhead and the label's length along the feed, so one preset
//! suits any printer; the design's width and height follow from its feed direction.
use serde::{Deserialize, Serialize};

use crate::printers::Model;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    /// The roll's width, across the printhead.
    pub across_mm: f32,
    /// One label's length, along the feed.
    pub along_mm: f32,
}

const fn preset(across_mm: f32, along_mm: f32) -> Preset {
    Preset {
        across_mm,
        along_mm,
    }
}

/// Built-in sizes of common rolls, narrow tape first.
pub const BUILT_IN: &[Preset] = &[
    preset(12.0, 22.0),
    preset(12.0, 30.0),
    preset(12.0, 40.0),
    preset(14.0, 50.0),
    preset(15.0, 30.0),
    preset(30.0, 20.0),
    preset(40.0, 30.0),
    preset(48.0, 30.0),
    preset(50.0, 30.0),
    preset(50.0, 50.0),
    preset(60.0, 40.0),
    preset(70.0, 50.0),
];

mod products;
mod stock;
pub use products::{stock_products, tagged_product_id};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// The seller specifies individual labels but does not identify the sensor marking.
    DieCut,
    Transparent,
}

#[derive(Clone, Copy, Debug)]
pub struct RollStock {
    pub family: &'static str,
    pub size: Preset,
    pub tail_mm: f32,
    pub surface: Surface,
    codes: &'static str,
}

impl RollStock {
    const fn new(
        family: &'static str,
        across: f32,
        along: f32,
        tail_mm: f32,
        surface: Surface,
        codes: &'static str,
    ) -> Self {
        Self {
            family,
            size: preset(across, along),
            tail_mm,
            surface,
            codes,
        }
    }

    pub fn description(self) -> String {
        let surface = match self.surface {
            Surface::DieCut => "Die-cut",
            Surface::Transparent => "Transparent",
        };
        if self.tail_mm > 0.0 {
            format!(
                "{surface} cable flag · {} mm tail · {} series",
                self.tail_mm, self.family
            )
        } else {
            format!("{surface} · {} series", self.family)
        }
    }
}

fn supports_family(family: &str, name: &str) -> bool {
    match family {
        "B" => name.starts_with('B') && !name.starts_with("B18"),
        "B18/N1" => matches!(name, "B18" | "N1"),
        "B Pro" => name.starts_with('B') && name.contains("PRO"),
        "D" => name.starts_with('D') || name == "H1S",
        "M" => name.starts_with("M2") || name == "M3",
        "K" => name.starts_with("K2") || name.starts_with("K3"),
        other => name == other || name.strip_prefix(other).is_some_and(|s| s.starts_with('_')),
    }
}

/// NIIMBOT's roll families are named after its models; other makers' models never match.
fn niimbot_family(family: &str, model: &Model) -> bool {
    model.vendor == crate::printers::Vendor::Niimbot && supports_family(family, model.name)
}

enum StockNote {
    Layout(&'static str),
    Tail(&'static str),
    Cut,
}

struct SpecialStock {
    family: &'static str,
    size: &'static str,
    material: rune_i18n::Key,
    notes: &'static [StockNote],
}

impl SpecialStock {
    const fn new(
        family: &'static str,
        size: &'static str,
        material: rune_i18n::Key,
        notes: &'static [StockNote],
    ) -> Self {
        Self {
            family,
            size,
            material,
            notes,
        }
    }

    fn describe(&self, text: fn(rune_i18n::Key) -> &'static str) -> String {
        let mut result = format!("{} · {}", self.size, text(self.material));
        for note in self.notes {
            result.push_str(" · ");
            match note {
                StockNote::Layout(code) => result.push_str(&rune_i18n::render(
                    text(k!("label_size.stock.layout")),
                    &[("code", code)],
                )),
                StockNote::Tail(length) => result.push_str(&rune_i18n::render(
                    text(k!("label_size.stock.tail")),
                    &[("length", length)],
                )),
                StockNote::Cut => result.push_str(text(k!("label_size.stock.cut"))),
            }
        }
        result
    }
}

pub fn localized_special_stock(model: &Model) -> impl Iterator<Item = String> {
    stock::SPECIAL
        .iter()
        .filter(move |s| niimbot_family(s.family, model))
        .map(|s| s.describe(crate::i18n::tr))
}

pub fn special_stock(model: &Model) -> impl Iterator<Item = &'static str> {
    static ENGLISH: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        stock::SPECIAL
            .iter()
            .map(|s| s.describe(crate::i18n::english))
            .collect()
    });
    stock::SPECIAL
        .iter()
        .zip(ENGLISH.iter())
        .filter(move |(s, _)| niimbot_family(s.family, model))
        .map(|(_, text)| text.as_str())
}

pub fn catalogue(model: &Model) -> impl Iterator<Item = &'static RollStock> {
    stock::STOCK
        .iter()
        .filter(move |r| niimbot_family(r.family, model))
}

/// The product code in the tag may be an opaque identifier. Only offer a size
/// for an exact catalogue number, or a literal set of dimensions in the catalogue.
pub fn tagged_stock(model: &Model, code: &str) -> Option<&'static RollStock> {
    let text = code.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(stock) =
        catalogue(model).find(|r| r.codes.split_ascii_whitespace().any(|c| c == text))
    {
        return Some(stock);
    }
    let literal = text.to_ascii_lowercase();
    let literal = literal.strip_suffix("mm").unwrap_or(&literal);
    let (w, len) = literal.split_once(['x', '×', '*'])?;
    let (h, tail) = len.split_once('+').unwrap_or((len, "0"));
    let dimensions = (
        w.trim().parse::<f32>().ok()?,
        h.trim().parse::<f32>().ok()?,
        tail.trim().parse::<f32>().ok()?,
    );
    catalogue(model).find(|r| dimensions == (r.size.across_mm, r.size.along_mm, r.tail_mm))
}

/// How the size a loaded roll's tag names compares with a label's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RollMatch {
    /// The tag names a catalogue size, and the label is that size.
    Matches(Preset),
    /// The tag names a catalogue size other than the label's.
    Differs { roll: Preset, label: Preset },
    /// There's no tag, or its code isn't a size Peelwell knows, so the size can't be checked.
    Unknown,
}

/// A label's roll width across the printhead and length along the feed, from its dots.
pub fn mask_size(model: &Model, mask: &crate::Mask) -> Preset {
    let mm = |dots| crate::units::dots_to_mm(dots, mask.dpi);
    preset(
        mm(model.across(mask.width, mask.height)),
        mm(model.along(mask.width, mask.height)),
    )
}

pub fn same_size(a: Preset, b: Preset) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() <= crate::units::ROLL_SIZE_TOLERANCE_MM;
    near(a.across_mm, b.across_mm) && near(a.along_mm, b.along_mm)
}

/// Compares the size the roll tag's `stock_code` names with `label`, within
/// [`crate::units::ROLL_SIZE_TOLERANCE_MM`] on each side. A cable flag's label may be
/// designed with or without its tail. Print checks and Press both use this one rule.
pub fn roll_match(model: &Model, stock_code: Option<&str>, label: Preset) -> RollMatch {
    let Some(stock) = stock_code.and_then(|code| tagged_stock(model, code)) else {
        return RollMatch::Unknown;
    };
    if same_size(label, stock.size)
        || (stock.tail_mm > 0.0
            && same_size(
                label,
                Preset {
                    along_mm: stock.size.along_mm + stock.tail_mm,
                    ..stock.size
                },
            ))
    {
        RollMatch::Matches(stock.size)
    } else {
        RollMatch::Differs {
            roll: stock.size,
            label,
        }
    }
}

/// Common sizes for any roll on `model`: the built-in sizes, and 4 × 6 inch shipping labels
/// on the Phomemo PM-241-BT.
pub fn standard_sizes(model: &Model) -> Vec<Preset> {
    let mut sizes = Vec::new();
    if model.shipping() {
        sizes.push(preset(101.6, 152.4));
    }
    sizes.extend_from_slice(BUILT_IN);
    sizes
}

/// Presets for the selected printer and material.
pub fn presets(model: &Model, media: crate::Media) -> Vec<Preset> {
    if let Some(sizes) = crate::brother::sizes(model, media) {
        sizes
            .into_iter()
            .map(|(width, length)| preset(f32::from(width), f32::from(length)))
            .collect()
    } else {
        let mut sizes = Vec::new();
        for r in catalogue(model).filter(|r| match r.surface {
            Surface::Transparent => media == crate::Media::Transparent,
            Surface::DieCut => matches!(media, crate::Media::Gap | crate::Media::BlackMark),
        }) {
            if !sizes.contains(&r.size) {
                sizes.push(r.size);
            }
        }
        if media == crate::Media::Gap {
            for size in standard_sizes(model) {
                if !sizes.contains(&size) {
                    sizes.push(size);
                }
            }
        }
        sizes.sort_by(|a, b| {
            a.across_mm
                .total_cmp(&b.across_mm)
                .then(a.along_mm.total_cmp(&b.along_mm))
        });
        sizes
    }
}

/// A size the user saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Custom {
    pub name: String,
    pub across_mm: f32,
    pub along_mm: f32,
}

impl Custom {
    pub fn valid(&self) -> bool {
        let size = crate::units::label_side_ok;
        let name = self.name.trim();
        !name.is_empty()
            && name.chars().count() <= 60
            && !name.chars().any(char::is_control)
            && size(self.across_mm)
            && size(self.along_mm)
    }
}

/// The design's width and height for a roll of this size on this printer.
pub fn design_size(model: &Model, across_mm: f32, along_mm: f32) -> (f32, f32) {
    if model.direction.sideways() {
        (along_mm, across_mm)
    } else {
        (across_mm, along_mm)
    }
}

/// The roll width and label length of a design on this printer.
pub fn roll_size(model: &Model, width_mm: f32, height_mm: f32) -> (f32, f32) {
    if model.direction.sideways() {
        (height_mm, width_mm)
    } else {
        (width_mm, height_mm)
    }
}

/// Dots for a length, rounded the way the rasteriser rounds them.
pub fn dots(model: &Model, mm: f32) -> u32 {
    crate::units::mm_to_dots(mm, model.dpi)
}

/// Whether a roll this wide fits under the printhead.
pub fn fits(model: &Model, across_mm: f32) -> bool {
    dots(model, across_mm) <= model.head_dots
}

/// Whether a label this long feeds, where the printer's longest label is documented.
pub fn feeds(model: &Model, along_mm: f32) -> bool {
    model
        .max_feed_dots
        .is_none_or(|max| dots(model, along_mm) <= max)
}

/// How a size reads to a person: roll width first, as rolls are sold.
pub fn describe(across_mm: f32, along_mm: f32) -> String {
    crate::units::describe_size(across_mm, along_mm, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printers::named;

    #[test]
    fn size_family_and_product_compatibility_are_independent() {
        // The tag family identifies a label format. A stock product lists the
        // specific models for which that finish and size are catalogued.
        let h1s = named("H1S").unwrap();
        let d11 = named("D11").unwrap();
        let products = stock_products();
        let product = products.iter().find(|p| p.fits(&d11)).unwrap();
        assert!(niimbot_family("D", &h1s));
        assert!(!product.fits(&h1s));
    }

    #[test]
    fn presets_follow_the_feed_direction() {
        let d11 = named("D11").unwrap();
        let m3 = named("M3").unwrap();
        // A 12 mm D11 roll: 12 mm crosses the head, so it is the design's height.
        assert_eq!(design_size(&d11, 12.0, 40.0), (40.0, 12.0));
        assert_eq!(design_size(&m3, 50.0, 30.0), (50.0, 30.0));
        assert_eq!(roll_size(&d11, 40.0, 12.0), (12.0, 40.0));
        assert!(fits(&d11, 12.0));
        assert!(
            !fits(&d11, 15.0),
            "a 15 mm roll is wider than the D11's 96 dots"
        );
        assert!(fits(&m3, 70.0));
        assert!(!fits(&m3, 75.0));
    }

    #[test]
    fn every_built_in_size_fits_some_supported_printer() {
        let models = crate::printers::printable(false);
        for p in BUILT_IN {
            assert!(
                models.iter().any(|m| fits(m, p.across_mm)),
                "{} fits nothing",
                describe(p.across_mm, p.along_mm)
            );
        }
    }

    #[test]
    fn tagged_stock_needs_an_exact_code_for_the_right_family() {
        let k = named("K3").unwrap();
        let flag = tagged_stock(&k, "NB575").unwrap();
        assert_eq!(
            (flag.size.across_mm, flag.size.along_mm, flag.tail_mm),
            (30., 45., 50.)
        );
        assert_eq!(tagged_stock(&k, "30×45+50mm").unwrap().tail_mm, 50.);
        let spaced = tagged_stock(&k, "30 X 45 + 50 MM").unwrap();
        assert_eq!((spaced.size, spaced.tail_mm), (flag.size, flag.tail_mm));
        assert!(tagged_stock(&named("D11").unwrap(), "NB575").is_none());
        for unknown in ["", "NB57500", "45", "SKU30-45", "30x45+51", "NaNx45"] {
            assert!(tagged_stock(&k, unknown).is_none(), "{unknown}");
        }
    }

    #[test]
    fn thermal_transfer_stock_follows_the_published_family_names() {
        for name in ["B18", "N1"] {
            let model = named(name).unwrap();
            let cable = tagged_stock(&model, "NB402").unwrap();
            assert_eq!(cable.size, preset(12.5, 74.0));
            assert_eq!(cable.tail_mm, 35.0);
            assert_eq!(
                tagged_stock(&model, "NB392").unwrap().surface,
                Surface::Transparent
            );
            assert!(special_stock(&model).any(|s| s.contains("14 mm × 5.1 m")));
            assert!(tagged_stock(&model, "NB185").is_none());
        }
        assert!(tagged_stock(&named("B1").unwrap(), "NB402").is_none());
        assert!(tagged_stock(&named("B18S").unwrap(), "NB402").is_none());
        let m2 = named("M2_H").unwrap();
        let m3 = named("M3").unwrap();
        assert!(tagged_stock(&m2, "NB769").is_some());
        assert!(tagged_stock(&m3, "NB769").is_some());
        assert!(tagged_stock(&m2, "NB625").is_none());
        assert!(tagged_stock(&m3, "NB625").is_some());
    }

    #[test]
    fn saved_sizes_are_checked() {
        let ok = Custom {
            name: "Jar lids".into(),
            across_mm: 50.0,
            along_mm: 50.0,
        };
        assert!(ok.valid());
        assert!(
            !Custom {
                name: " ".into(),
                ..ok.clone()
            }
            .valid()
        );
        assert!(
            !Custom {
                across_mm: f32::NAN,
                ..ok.clone()
            }
            .valid()
        );
        assert!(
            !Custom {
                along_mm: 900.0,
                ..ok
            }
            .valid()
        );
        assert_eq!(describe(12.0, 40.0), "12 × 40 mm");
        assert_eq!(describe(12.5, 40.0), "12.5 × 40 mm");
    }
}
