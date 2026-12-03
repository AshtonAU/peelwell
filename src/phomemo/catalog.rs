//! Phomemo models: their printhead geometry, media and the serial-number prefixes that identify
//! them. Every printable one is experimental and untested on hardware.
use crate::printers::{Direction, Model, Tier, Vendor};

const M110: Model = Model {
    vendor: Vendor::Phomemo,
    name: "M110",
    ids: &[],
    dpi: 203,
    direction: Direction::Top,
    head_dots: 384,
    printhead_dots: Some(384),
    density_min: 1,
    density_max: 15,
    density_default: 6,
    max_feed_dots: Some(3996), // 500 mm at 203 dpi
    label_types: &[1, 2, 3],
    tier: Tier::Experimental,
    simulated_tests: true,
    oem: None,
};

const D30: Model = Model {
    name: "D30",
    direction: Direction::Left,
    head_dots: 96,
    printhead_dots: Some(96),
    density_min: 2,
    density_max: 2,
    density_default: 2,
    label_types: &[1, 3],
    max_feed_dots: None,
    ..M110
};

// Unknown geometry must never become a selectable design target.
const UNKNOWN: Model = Model {
    name: "M02S",
    dpi: 0,
    head_dots: 0,
    printhead_dots: None,
    density_min: 0,
    density_max: 0,
    density_default: 0,
    label_types: &[],
    tier: Tier::Unsupported,
    simulated_tests: false,
    max_feed_dots: None,
    ..M110
};

pub const MODELS: &[Model] = &[
    M110,
    Model {
        name: "M120",
        ..M110
    },
    Model {
        name: "M220",
        head_dots: 576,
        printhead_dots: Some(576),
        max_feed_dots: None,
        ..M110
    },
    D30,
    Model { name: "D35", ..D30 },
    Model {
        name: "PM-241-BT",
        head_dots: 864,
        printhead_dots: Some(864),
        max_feed_dots: Some(2937), // 367.5 mm at 203 dpi
        density_default: 8,
        ..M110
    },
    Model {
        name: "M02",
        ..UNKNOWN
    },
    UNKNOWN,
    Model {
        name: "M02 Pro",
        ..UNKNOWN
    },
    Model {
        name: "M110C",
        ..UNKNOWN
    },
    Model {
        name: "M110SA",
        ..UNKNOWN
    },
];

pub fn unsupported_reason(name: &str) -> Option<&'static str> {
    match name {
        "M02" | "M02S" | "M02 Pro" => Some("Not supported (printhead geometry unconfirmed)"),
        "M110C" | "M110SA" => Some("Not supported (compressed raster and transport unconfirmed)"),
        _ => None,
    }
}

fn serial_prefixes(name: &str) -> &'static [&'static str] {
    match name {
        "M110" => &[
            "M002", "Q002", "Q011", "Q026", "Q034", "Q119", "Q192", "Q468",
        ],
        "M120" => &["Q009", "Q244", "Q274", "Q451", "Q592"],
        "M220" => &["Q054", "Q155"],
        "D30" => &[
            "MIHP", "Q018", "Q040", "Q046", "Q050", "Q069", "Q092", "Q093", "Q107", "Q109", "Q110",
            "Q138", "Q159", "Q162", "Q172", "Q189", "Q223", "Q455", "Q457", "Q805",
        ],
        "D35" => &["Q126", "Q139", "Q587"],
        "M110C" => &["Q199", "Q450", "Q467"],
        "M110SA" => &["Q522", "Q759", "Q811", "Q999"],
        "PM-241-BT" => &["Q103", "Q233", "Q332", "Q482", "Q605"],
        _ => &[],
    }
}

pub(super) fn from_serial(serial: &str) -> Option<Model> {
    if !(5..=128).contains(&serial.len())
        || !serial
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return None;
    }
    // A full serial: 15 characters, or longer on the PM-241-BT. A short name that merely
    // starts like one, such as "Q1030", proves nothing.
    MODELS.iter().copied().find(|m| {
        (serial.len() == 15 || (m.shipping() && serial.len() > 15))
            && serial_prefixes(m.name).contains(&&serial[..4])
    })
}

pub fn from_advertised(name: &str) -> Option<Model> {
    let known = match name {
        "PM-241-BT" | "QR380A-241" | "PM-241Z-BT" | "PM-241Z" | "QR380A-241Z" => "PM-241-BT",
        "Mr.in_M02" | "M02" => "M02",
        "M02S" => "M02S",
        "M02 Pro" => "M02 Pro",
        _ => return from_serial(name),
    };
    MODELS.iter().copied().find(|m| m.name == known)
}

pub(super) fn centred(model: &Model) -> bool {
    model.vendor == Vendor::Phomemo && matches!(model.name, "M110" | "M120" | "M220")
}

pub fn supports_usb(model: &Model) -> bool {
    centred(model) || model.shipping()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_serial_prefixes_keep_variants_and_vendors_distinct() {
        for m in MODELS {
            assert!(!m.printable(false));
            for prefix in serial_prefixes(m.name) {
                assert_eq!(from_advertised(&format!("{prefix}SIM00000001")), Some(*m));
            }
        }
        assert!(!from_advertised("Q199SIM00000001").unwrap().printable(true));
        assert!(from_advertised("M110").is_none());
        assert!(from_advertised("Q002garbage").is_none());
        assert!(from_advertised("M3_0042").is_none());
        assert!(from_advertised("D110-AB12").is_none());
        assert_eq!(from_advertised("QR380A-241Z").unwrap().name, "PM-241-BT");
        // Short names that only start like a serial never identify a printer.
        for short in ["Q1030", "Q103SIM", "Q103SIM0000001", "Q002SIM0000001"] {
            assert!(from_advertised(short).is_none(), "{short}");
        }
        assert_eq!(
            from_advertised("Q103SIM000000012").unwrap().name,
            "PM-241-BT",
            "a longer shipping-printer serial"
        );
        assert!(from_advertised("Q002SIM000000012").is_none());
    }
}
