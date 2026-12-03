//! Printer models as the app sees them: Peelwell's catalogue entries with a support tier.
//!
//! Every model here is described, but only some can be printed to. The tier says how far the
//! evidence goes; nothing here claims a model has been tested on real hardware.
use crate::Media;
use crate::niimbot::catalog::{self, Entry, MODELS, Protocol};

/// Which way a label travels through the printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// The label's top edge feeds first; its width crosses the printhead.
    Top,
    /// Turned a quarter clockwise: the left edge feeds first and the height crosses the head.
    Left,
    /// Turned a quarter anticlockwise: the right edge feeds first and the height crosses the
    /// head.
    Right,
}

impl Direction {
    /// Proof coordinates of one dot at the printhead, before any printer-specific margins.
    pub(crate) fn source_dot(self, mask: &crate::Mask, across: u32, along: u32) -> (u32, u32) {
        match self {
            Self::Top => (across, along),
            Self::Left => (along, mask.height - 1 - across),
            Self::Right => (mask.width - 1 - along, across),
        }
    }

    /// The label's height, not its width, crosses the printhead.
    pub fn sideways(self) -> bool {
        self != Direction::Top
    }

    /// A word for tables: which edge of the label feeds first.
    pub fn feeds(self) -> &'static str {
        match self {
            Direction::Top => "top",
            Direction::Left => "left",
            Direction::Right => "right",
        }
    }
}

/// How far support for a model goes. None of these mean "tested on hardware".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Peelwell has a print routine for the model.
    Supported,
    /// The routine is chosen at connection from what the printer reports, and nobody has
    /// checked it for this model. Off unless the user opts in.
    Experimental,
    /// The model speaks another maker's protocol, or has no model ID to confirm it by.
    Unsupported,
    /// Another model shares all its model IDs, so a printer can't be told apart from it.
    Ambiguous,
}

/// Whose protocol a printer speaks, which decides the driver and the connections it uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vendor {
    Niimbot,
    Brother,
    Phomemo,
}

impl Vendor {
    pub fn name(self) -> &'static str {
        match self {
            Vendor::Niimbot => "NIIMBOT",
            Vendor::Brother => "Brother",
            Vendor::Phomemo => "Phomemo",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub vendor: Vendor,
    pub name: &'static str,
    pub ids: &'static [u16],
    pub dpi: u16,
    pub direction: Direction,
    /// The widest image Peelwell sends: the printable width, capped at the printhead.
    pub head_dots: u32,
    /// The physical printhead, where the catalogue knows it. Otherwise the printer reports it.
    pub printhead_dots: Option<u32>,
    pub density_min: u8,
    pub density_max: u8,
    pub density_default: u8,
    /// The longest label the printer feeds, where it's known.
    pub max_feed_dots: Option<u32>,
    /// Label types the printer accepts (see [`catalog::Entry::media`]); empty when
    /// unknown.
    pub label_types: &'static [u8],
    pub tier: Tier,
    /// Peelwell's simulated-printer tests print a test chart with this model's routines.
    pub simulated_tests: bool,
    /// The maker whose protocol a rebadged model speaks instead of NIIMBOT's.
    pub oem: Option<&'static str>,
}

/// A model's name with its maker, for display only, such as "NIIMBOT B21 Pro". Names the
/// catalogue doesn't know are read as NIIMBOT model names.
pub fn display_name(name: &str) -> String {
    let vendor = named(name).map_or(Vendor::Niimbot, |m| m.vendor);
    if vendor != Vendor::Niimbot {
        return format!("{} {name}", vendor.name());
    }
    // Model identifiers join words with underscores ("B21_PRO"); people read "B21 Pro".
    let words: Vec<String> = name
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| match w {
            "PRO" => "Pro".to_string(),
            "LITE" => "Lite".to_string(),
            "PLUS" => "Plus".to_string(),
            other => other.to_string(),
        })
        .collect();
    format!("NIIMBOT {}", words.join(" "))
}

impl Model {
    pub(crate) fn check_density(&self, density: u8) -> Result<(), String> {
        if (self.density_min..=self.density_max).contains(&density) {
            Ok(())
        } else {
            Err(crate::diag!(
                "quality.density_error",
                min = self.density_min,
                max = self.density_max
            ))
        }
    }

    /// Whether a job for this model can ask for speed instead of quality. Any NIIMBOT printer
    /// on protocol 3.00 or later may list the mode in its capability table; the printer has to
    /// say so before every Speed job.
    pub fn offers_speed(&self) -> bool {
        self.vendor == Vendor::Niimbot
    }

    /// Whether the model can be reached through a Linux printer-class USB port.
    pub fn supports_printer_usb(&self) -> bool {
        self.vendor == Vendor::Brother || crate::phomemo::catalog::supports_usb(self)
    }

    /// The calibration offset as this model's driver applies it.
    pub fn effective_offset(
        &self,
        offset: crate::profiles::Offset,
    ) -> Result<crate::profiles::Offset, String> {
        if self.vendor == Vendor::Phomemo {
            crate::phomemo::effective_offset(self, offset)
        } else {
            Ok(offset)
        }
    }

    /// The printer can't say which stock is loaded, so a person confirms it before each job.
    pub fn requires_stock_confirmation(&self) -> bool {
        self.shipping()
    }

    pub(crate) fn shipping(&self) -> bool {
        self.vendor == Vendor::Phomemo && self.name == "PM-241-BT"
    }

    /// NIIMBOT's thermal-transfer and wire-marking printers require a ribbon. The
    /// dual-mode T2S can use direct-thermal stock, so a proof alone cannot require one.
    pub fn uses_ribbon(&self) -> bool {
        self.vendor == Vendor::Niimbot
            && matches!(
                self.name,
                "A1_PRO"
                    | "A63"
                    | "B18"
                    | "B18S"
                    | "B32"
                    | "B32R"
                    | "B50"
                    | "B50W"
                    | "C1"
                    | "EP1C"
                    | "EP2M_H"
                    | "EP3M"
                    | "M2_H"
                    | "M3"
                    | "N1"
                    | "P1"
                    | "P18"
                    | "P1S"
                    | "T6"
                    | "T7"
                    | "T8"
                    | "T8S"
                    | "TP2M_H"
                    | "Z401"
            )
    }

    /// Whether the catalogue knows the model's resolution and printhead. Models without them
    /// are listed for reference and can never be printed to.
    pub fn has_geometry(&self) -> bool {
        self.dpi > 0 && self.head_dots > 0
    }

    /// Whether a design may target this model. Experimental models need the user's opt-in.
    pub fn printable(&self, experimental: bool) -> bool {
        match self.tier {
            Tier::Supported => true,
            Tier::Experimental => experimental,
            Tier::Unsupported | Tier::Ambiguous => false,
        }
    }

    /// The printhead's width in millimetres.
    pub fn head_mm(&self) -> f32 {
        crate::units::dots_to_mm(self.head_dots, self.dpi)
    }

    /// The design dimension (in dots) that crosses the printhead for a mask of this size.
    pub fn across(&self, width: u32, height: u32) -> u32 {
        if self.direction.sideways() {
            height
        } else {
            width
        }
    }

    pub fn along(&self, width: u32, height: u32) -> u32 {
        if self.direction.sideways() {
            width
        } else {
            height
        }
    }

    /// Whether a printhead width the printer reports fits this model. A known printhead must
    /// match within a byte of padding. Otherwise the head must cover the printable width, and
    /// the catalogue's millimetre figure may round it down by no more than an eighth.
    pub fn head_matches(&self, reported: u32) -> bool {
        match self.printhead_dots {
            Some(head) => reported.abs_diff(head) <= 8,
            None => reported + 8 >= self.head_dots && reported <= self.head_dots * 9 / 8,
        }
    }

    /// Whether the printer takes this media. With no known list only gap labels, which every
    /// NIIMBOT label printer takes, are allowed.
    pub fn accepts(&self, media: Media) -> bool {
        if self.label_types.is_empty() {
            media == Media::Gap
        } else {
            self.label_types.contains(&media.label_type())
        }
    }

    /// The media this printer takes, in the order they're offered.
    pub fn media(&self) -> Vec<Media> {
        Media::ALL
            .into_iter()
            .filter(|&m| self.accepts(m))
            .collect()
    }

    pub fn tier_words(&self) -> &'static str {
        match self.tier {
            Tier::Supported => "Supported, untested on hardware",
            Tier::Experimental if self.vendor == Vendor::Brother => {
                "Experimental (USB raster, simulated only)"
            }
            Tier::Experimental if self.vendor == Vendor::Phomemo => {
                "Experimental (untested on hardware)"
            }
            Tier::Unsupported if self.vendor == Vendor::Phomemo => {
                crate::phomemo::catalog::unsupported_reason(self.name).unwrap_or("Not supported")
            }
            Tier::Experimental => "Experimental (routine chosen from the printer's answers)",
            Tier::Unsupported => match self.oem {
                Some("DeTong") => "Not supported (speaks DeTong's protocol, not NIIMBOT's)",
                Some("Zicox") => "Not supported (speaks Zicox's protocol, not NIIMBOT's)",
                Some("SNBC") => "Not supported (speaks SNBC's protocol, not NIIMBOT's)",
                Some(_) => "Not supported (speaks another maker's protocol)",
                None => "Not supported (no model ID to identify it by)",
            },
            Tier::Ambiguous => "Not supported (model ID shared with another model)",
        }
    }
}

/// Every one of this model's IDs belongs to a model listed earlier, so a printer reporting
/// any of them is taken to be that earlier model.
fn shadowed(m: &Entry) -> bool {
    let earlier = MODELS
        .iter()
        .position(|other| other.name == m.name)
        .map_or(&[][..], |pos| &MODELS[..pos]);
    m.ids
        .iter()
        .all(|id| earlier.iter().any(|other| other.ids.contains(id)))
}

/// How far a model ID pins down the printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdMatch {
    /// Only one model uses the ID, or every model using it is the same in every respect.
    Exact,
    /// Models sharing the ID differ only in printhead width, so the width the printer reports
    /// decides.
    NeedsHead,
    /// Models sharing the ID differ in resolution, feed, density range, media or label length.
    Ambiguous,
}

/// How well a printer reporting `model_id` is identified as `first`, the model its ID
/// resolves to.
pub fn id_match(model_id: u16, first: &Model) -> IdMatch {
    let others: Vec<&Entry> = MODELS
        .iter()
        .filter(|m| m.ids.contains(&model_id) && m.name != first.name)
        .collect();
    let profile = |m: &Model| {
        (
            m.dpi,
            m.direction,
            (m.density_min, m.density_max),
            m.label_types,
            m.max_feed_dots,
        )
    };
    if others
        .iter()
        .any(|o| profile(&describe(o)) != profile(first))
    {
        IdMatch::Ambiguous
    } else if others
        .iter()
        .any(|o| describe(o).head_dots != first.head_dots)
    {
        IdMatch::NeedsHead
    } else {
        IdMatch::Exact
    }
}

/// The model a design or approval is for. Files from before Peelwell recorded the printer are
/// M3 designs, except 203 dpi imports, which were laid out for the D11.
pub fn legacy_name(recorded: Option<&str>, dpi: u16) -> &str {
    match (recorded, dpi) {
        (Some(name), _) => name,
        (None, 203) => "D11",
        (None, _) => DEFAULT_MODEL,
    }
}

/// The models Peelwell offers without the experimental opt-in. Each one prints a test chart
/// through every routine its printer could choose, to the simulated printer, in the driver's
/// tests. Each also has a printhead width Peelwell never has to guess: the catalogue gives it,
/// or (the C1, EP1C and M3) the model's only routine is the self-described one, whose
/// capability table reports it. The B1 Pro, B21 Pro and D11_H have neither, so they're
/// experimental.
const IMPLEMENTED: &[&str] = &[
    "B21S", "B21S_C2B", "C1", "D11", "D110", "D11S", "EP1C", "M3",
];

pub fn describe(m: &'static Entry) -> Model {
    let oem = match m.protocol {
        Protocol::Oem(maker) => Some(maker),
        Protocol::Niimbot => None,
    };
    let tier = if oem.is_some() || m.ids.is_empty() {
        Tier::Unsupported
    } else if shadowed(m) {
        Tier::Ambiguous
    } else if IMPLEMENTED.contains(&m.name) {
        Tier::Supported
    } else {
        Tier::Experimental
    };
    let printhead = m.head_dots.map(u32::from);
    Model {
        vendor: Vendor::Niimbot,
        name: m.name,
        ids: m.ids,
        dpi: m.dpi,
        direction: m.feed,
        head_dots: printhead.map_or(u32::from(m.printable_dots()), |head| {
            head.min(u32::from(m.printable_dots()))
        }),
        printhead_dots: printhead,
        density_min: m.density.0,
        density_max: m.density.1,
        density_default: m.density.2,
        max_feed_dots: Some(crate::units::mm_to_dots(f32::from(m.longest_mm), m.dpi)),
        label_types: m.media,
        tier,
        simulated_tests: tier == Tier::Supported,
        oem,
    }
}

/// Every known model, alphabetically.
pub fn all() -> Vec<Model> {
    let mut out: Vec<Model> = MODELS.iter().map(describe).collect();
    out.extend(crate::brother::MODELS);
    out.extend_from_slice(crate::phomemo::catalog::MODELS);
    out.sort_by(|a, b| a.name.cmp(b.name));
    out
}

/// The models a design can target and a print can go to.
pub fn printable(experimental: bool) -> Vec<Model> {
    all()
        .into_iter()
        .filter(|m| m.printable(experimental))
        .collect()
}

pub fn named(name: &str) -> Option<Model> {
    catalog::by_name(name).map(describe).or_else(|| {
        crate::brother::MODELS
            .into_iter()
            .chain(crate::phomemo::catalog::MODELS.iter().copied())
            .find(|m| m.name.eq_ignore_ascii_case(name))
    })
}

/// Designs saved before Peelwell knew other printers were made for the M3.
pub const DEFAULT_MODEL: &str = "M3";

pub fn default_model() -> Model {
    named(DEFAULT_MODEL).expect("the M3 is in the catalogue")
}

/// The NIIMBOT model an advertised name begins with, such as `M3_1A2B` or `D110-0042`.
///
/// A catalogue name matches when it is a prefix of the advertised name, ignoring case and
/// treating space, hyphen and underscore alike, and the next character isn't a letter or
/// digit. The longest match wins, so `D110-…` is a D110 and not a D11. The exact separator
/// each model advertises is unconfirmed, and the model ID read after connecting decides.
pub fn from_advertised(name: &str) -> Option<Model> {
    if looks_like_address(name) {
        return None;
    }
    if let Some(model) = crate::phomemo::catalog::from_advertised(name) {
        return Some(model);
    }
    let fold = |c: char| match c {
        ' ' | '-' => '_',
        c => c.to_ascii_uppercase(),
    };
    let heard: Vec<char> = name.chars().map(fold).collect();
    MODELS
        .iter()
        .filter(|m| {
            let model: Vec<char> = m.name.chars().map(fold).collect();
            heard.starts_with(&model)
                && heard
                    .get(model.len())
                    .is_none_or(|c| !c.is_ascii_alphanumeric())
        })
        .max_by_key(|m| m.name.len())
        .map(describe)
}

/// Devices without a name often advertise their Bluetooth address instead, such as
/// `C1-0A-1B-2C-3D-4E`; it can begin like a model name but never names a printer.
fn looks_like_address(name: &str) -> bool {
    let parts: Vec<&str> = name.split(['-', ':']).collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// `docs/compatibility.md`, regenerated with `peelwell-device models --markdown`.
pub fn compatibility_document() -> String {
    let mut out = String::from(
        "# Printer compatibility\n\nGenerated by `peelwell-device models --markdown`; a test keeps it in step with the code.\n\n",
    );
    out.push_str(
        "- **Supported, untested**: Peelwell prints to the model through its own tested routine, but no one has confirmed a print on a real printer yet. It still checks the model, resolution and printhead the printer reports before every job.\n- **Experimental**: requires enabling experimental printers in Settings. Brother USB raster routines have simulator coverage only, and Phomemo printers are untested on hardware. For experimental NIIMBOT printers, Peelwell chooses the routine from the printer's own answers when it connects, and refuses the job when none fits.\n- **Not supported**: the model speaks another maker's protocol, has no model ID to identify it by, or shares its model ID with another model so the printer can't be told apart.\n\nThe printhead column is the widest image Peelwell sends: the printable width, capped at the physical printhead where they differ.\n\nOnly labels with gaps are used by default. Black-mark, continuous and transparent media are experimental.\n\n",
    );
    out.push_str(
        "## Reporting a printer\n\nVerify the connection in Settings ▸ Printers and connections, then use **Copy compatibility report**. It fills in what the printer reported (model, model ID, protocol, firmware, printhead, roll); add what physically happened: whether it printed, orientation, measured margins, and whether the job finished without a resend. Reports with a photo next to a ruler are what move a model to verified. Without a printer, the virtual printer in the same settings page saves exactly the image a printer would receive.\n\n",
    );
    out.push_str(&compatibility_markdown());
    out
}

/// A name for a label type number, for tables.
pub fn label_type_name(t: u8) -> &'static str {
    match t {
        1 => "gap",
        2 => "black mark",
        3 => "continuous",
        4 => "perforated",
        5 => "transparent",
        6 => "PVC tag",
        10 => "black mark with gap",
        11 => "heat-shrink tube",
        _ => "other",
    }
}

/// A known problem with a firmware version.
pub fn firmware_note(model: &str, firmware: &str) -> Option<&'static str> {
    let version = firmware.split_whitespace().next().unwrap_or_default();
    match (model, version) {
        ("M3", "1.26" | "1.29") => Some(
            "M3 owners have reported streaked prints on firmware 1.26 and 1.29 that cleared on 1.21. Print one sample first.",
        ),
        _ => None,
    }
}

/// A Markdown compatibility table, for the release notes and `peelwell-device models`.
pub fn compatibility_markdown() -> String {
    let mut out = String::from(
        "**Verified on hardware by Peelwell: none yet.** *Simulated tests* means Peelwell's own tests print a test chart through that model's routine to a simulated printer and check every dot.\n\n",
    );
    out.push_str(
        "| Model | Resolution | Printhead | Feeds | Longest label | Media | Density | Support | Simulated tests |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
    );
    for m in all() {
        if !m.has_geometry() {
            out.push_str(&format!(
                "| {} | unknown | unknown | unknown | unknown | unknown | unknown | {} | no |\n",
                display_name(m.name),
                m.tier_words()
            ));
            continue;
        }
        let media: Vec<&str> = m.label_types.iter().map(|&t| label_type_name(t)).collect();
        out.push_str(&format!(
            "| {} | {} dpi | {} dots ({:.1} mm) | {} | {} | {} | {}–{} (default {}) | {} | {} |\n",
            if m.vendor == Vendor::Phomemo {
                display_name(m.name)
            } else {
                m.name.to_owned()
            },
            m.dpi,
            m.head_dots,
            m.head_mm(),
            m.direction.feeds(),
            m.max_feed_dots.map_or("unknown".into(), |d| format!(
                "{:.0} mm",
                crate::units::dots_to_mm(d, m.dpi)
            )),
            if media.is_empty() {
                "gap (others unknown)".to_string()
            } else {
                media.join(", ")
            },
            m.density_min,
            m.density_max,
            m.density_default,
            m.tier_words(),
            if m.simulated_tests { "yes" } else { "no" },
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separately_loaded_ribbons_follow_the_printer() {
        for name in ["M3", "M2_H", "B18", "B18S", "N1", "C1", "EP1C", "B32"] {
            assert!(named(name).unwrap().uses_ribbon(), "{name}");
        }
        for name in ["D11", "B21S", "M110", "QL-800"] {
            assert!(!named(name).unwrap().uses_ribbon(), "{name}");
        }
    }

    #[test]
    fn model_names_read_as_words() {
        assert_eq!(display_name("M3"), "NIIMBOT M3");
        assert_eq!(display_name("B21_PRO"), "NIIMBOT B21 Pro");
        assert_eq!(display_name("B21S_C2B"), "NIIMBOT B21S C2B");
    }

    #[test]
    fn the_catalogue_reaches_the_app_with_its_values() {
        let m3 = named("M3").unwrap();
        assert_eq!(
            (m3.dpi, m3.head_dots, m3.direction),
            (300, 851, Direction::Top)
        );
        assert_eq!(m3.printhead_dots, None, "the M3 reports its own printhead");
        assert_eq!(
            (m3.density_min, m3.density_max, m3.density_default),
            (1, 5, 3)
        );
        assert_eq!(m3.max_feed_dots, Some(4134));
        assert!(m3.accepts(Media::BlackMark) && !m3.accepts(Media::Continuous));
        let d11 = named("d11").unwrap();
        assert_eq!(
            (d11.dpi, d11.direction, d11.head_dots),
            (203, Direction::Left, 96)
        );
        assert_eq!(d11.max_feed_dots, Some(799));
        assert_eq!(d11.media(), [Media::Gap, Media::Transparent]);
        // The B32 prints 851 dots on an 864-dot head; the B203 has a narrower head than its
        // millimetre width suggests.
        let b32 = named("B32").unwrap();
        assert_eq!((b32.head_dots, b32.printhead_dots), (851, Some(864)));
        let b203 = named("B203").unwrap();
        assert_eq!((b203.head_dots, b203.printhead_dots), (384, Some(384)));
        assert_eq!(named("B3S_A").unwrap().label_types, &[1, 2, 3, 5]);
        assert_eq!(named("B16").unwrap().direction, Direction::Right);
        assert_eq!(named("A1_PRO").unwrap().direction, Direction::Right);
        assert!(
            all()
                .iter()
                .all(|m| !m.label_types.is_empty() || !m.has_geometry())
        );
        // Models without known geometry are listed for reference and never printable.
        for m in all().iter().filter(|m| !m.has_geometry()) {
            assert!(
                !m.printable(true) && m.vendor == Vendor::Phomemo,
                "{}",
                m.name
            );
        }
        assert_eq!(display_name("PM-241-BT"), "Phomemo PM-241-BT");
        assert!(named("PM-241-BT").unwrap().requires_stock_confirmation());
        assert!(!named("M3").unwrap().supports_printer_usb());
        assert!(
            named("M110").unwrap().supports_printer_usb()
                && !named("D30").unwrap().supports_printer_usb()
        );
    }

    #[test]
    fn tiers_follow_the_evidence() {
        let tiers = |t: Tier| {
            let mut names: Vec<&str> = all()
                .into_iter()
                .filter(|m| m.tier == t && m.vendor == Vendor::Niimbot)
                .map(|m| m.name)
                .collect();
            names.sort_unstable();
            names
        };
        assert_eq!(
            tiers(Tier::Supported),
            [
                "B21S", "B21S_C2B", "C1", "D11", "D110", "D11S", "EP1C", "M3"
            ]
        );
        for name in ["B1_PRO", "B21_PRO", "D11_H"] {
            assert_eq!(named(name).unwrap().tier, Tier::Experimental, "{name}");
        }
        let oem = [
            "B11", "B3", "B50", "B50W", "JC_M90", "S1", "S3", "T2S", "T6", "T7", "T8",
        ];
        for name in oem {
            let m = named(name).unwrap();
            assert_eq!(m.tier, Tier::Unsupported, "{name}");
            assert!(
                m.tier_words().contains("protocol"),
                "{name}: {}",
                m.tier_words()
            );
        }
        assert_eq!(tiers(Tier::Unsupported).len(), 11);
        assert_eq!(tiers(Tier::Ambiguous), ["HI_D110", "HI_NB_D11", "JCB3S"]);
        assert_eq!(tiers(Tier::Experimental).len(), 77 - 8 - 11 - 3);
        assert!(printable(false).iter().all(|m| m.tier == Tier::Supported));
        assert!(printable(true).len() > printable(false).len());
        assert!(all().iter().all(
            |m| m.simulated_tests == (m.tier == Tier::Supported) || m.vendor != Vendor::Niimbot
        ));
    }

    #[test]
    fn implemented_models_never_need_a_guessed_printhead() {
        let before_self_description = crate::niimbot::reply::Transfer::default();
        for m in all() {
            if m.tier != Tier::Supported
                || m.vendor != Vendor::Niimbot
                || m.printhead_dots.is_some()
            {
                continue;
            }
            // Without a catalogue width, no routine may run without the capability table.
            for agreement in [2, 3] {
                let routine = crate::niimbot::session::choose_routine(
                    agreement,
                    &before_self_description,
                    None,
                    m.ids[0],
                );
                assert_eq!(routine, None, "{} at {agreement}", m.name);
            }
        }
    }

    #[test]
    fn shared_ids_are_told_apart_only_when_it_is_safe() {
        // 2305 is both a D110 and a Hi-D110, which take the same labels on the same head.
        assert_eq!(id_match(2305, &named("D110").unwrap()), IdMatch::Exact);
        assert_eq!(id_match(6400, &named("M3").unwrap()), IdMatch::Exact);
        // 256 is shared by models taking different media.
        assert_eq!(id_match(256, &named("A8").unwrap()), IdMatch::Ambiguous);
        // A unique ID keeps the B3S identifiable although it shares 256 too.
        assert_ne!(named("B3S").unwrap().tier, Tier::Ambiguous);
    }

    #[test]
    fn reported_printheads_must_fit_the_profile() {
        let b32 = named("B32").unwrap();
        assert!(b32.head_matches(864) && b32.head_matches(856));
        assert!(!b32.head_matches(576));
        let m3 = named("M3").unwrap();
        assert!(m3.head_matches(851) && m3.head_matches(856) && m3.head_matches(864));
        assert!(!m3.head_matches(576) && !m3.head_matches(1200));
    }

    #[test]
    fn designs_without_a_model_keep_their_old_meaning() {
        assert_eq!(legacy_name(None, 300), "M3");
        assert_eq!(legacy_name(None, 203), "D11");
        assert_eq!(legacy_name(Some("B21S"), 203), "B21S");
        assert!(firmware_note("M3", "1.29").is_some());
        assert!(firmware_note("M3", "1.21 (simulated)").is_none());
    }

    #[test]
    fn the_axis_across_the_head_follows_the_print_direction() {
        let d11 = named("D11").unwrap();
        assert_eq!((d11.across(320, 96), d11.along(320, 96)), (96, 320));
        let b16 = named("B16").unwrap();
        assert_eq!(b16.across(320, 96), 96);
        let m3 = named("M3").unwrap();
        assert_eq!(m3.across(531, 295), 531);
    }

    #[test]
    fn the_published_compatibility_table_matches_the_code() {
        assert_eq!(
            include_str!("../docs/compatibility.md"),
            compatibility_document(),
            "regenerate with: cargo run --bin peelwell-device -- models --markdown > docs/compatibility.md"
        );
    }

    #[test]
    fn advertised_names_pick_the_longest_whole_model_name() {
        let model = |name| from_advertised(name).map(|m| m.name);
        assert_eq!(model("D110-AB12"), Some("D110"));
        assert_eq!(model("d11_0042"), Some("D11"));
        assert_eq!(model("M3"), Some("M3"));
        assert_eq!(model("B1 Pro 7781"), Some("B1_PRO"));
        assert_eq!(model("B21-C2B-0001"), Some("B21_C2B"));
        assert_eq!(model("Hi-D110-9"), Some("HI_D110"));
        // A model name running into more letters or digits is another device.
        assert_eq!(model("M30_1234"), None);
        assert_eq!(model("B21Z"), None);
        assert_eq!(model("Keyboard K3"), None);
        // Unnamed devices often advertise their address, which can start like a model.
        assert_eq!(model("C1-0A-1B-2C-3D-4E"), None);
        assert_eq!(model("c1:0a:1b:2c:3d:4e"), None);
        assert_eq!(model("C1-H123456789"), Some("C1"));
    }
}
