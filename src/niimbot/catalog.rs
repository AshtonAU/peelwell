//! The NIIMBOT models Peelwell knows, reduced to the facts its driver and checks read: the
//! model IDs a printer reports, resolution, print width, printhead, longest label, media,
//! density range, feed direction, whether it reads roll tags, and whose protocol it speaks.
//!
//! The values are plain technical facts about each printer, checked against what printers
//! report where Peelwell has seen one. Which models Peelwell prints to, and how, is decided in
//! `crate::printers` and at connection time from the printer's own answers.

use crate::printers::Direction::{self, Left, Right, Top};

/// The command set a model speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// NIIMBOT's own protocol, which this driver implements.
    Niimbot,
    /// A rebadged printer that speaks another maker's protocol, named here.
    Oem(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Peelwell's identifier for the model: its name in capitals, with spaces and hyphens
    /// written as underscores. Designs store this name.
    pub name: &'static str,
    /// The model IDs the printer reports for information key 8. A few IDs are shared.
    pub ids: &'static [u16],
    pub dpi: u16,
    /// The widest printable area, in millimetres.
    pub width_mm: u16,
    /// The physical printhead in dots, where it is known for the model's resolution.
    /// Otherwise only the printer can say (capability 10).
    pub head_dots: Option<u16>,
    /// The longest label the printer feeds, in millimetres.
    pub longest_mm: u16,
    /// The label-type codes the printer accepts, as sent in a job: 1 gap, 2 black mark,
    /// 3 continuous, 4 perforated, 5 transparent, 6 tag, 10 black mark with gap, 11 tube.
    pub media: &'static [u8],
    /// Density minimum, maximum and default.
    pub density: (u8, u8, u8),
    /// Which edge of a design reaches the printhead first.
    pub feed: Direction,
    /// The printer has a reader for roll and ribbon tags.
    pub tags: bool,
    pub protocol: Protocol,
}

impl Entry {
    /// The family a model ID belongs to, which decides its print routine: the ID's high byte.
    pub fn family(id: u16) -> u8 {
        id.to_be_bytes()[0]
    }

    /// The printable width in dots: 8 dots per millimetre below 300 dpi and 11.81 at 300 dpi,
    /// rounded up.
    pub fn printable_dots(&self) -> u16 {
        let dots = if self.dpi >= 300 {
            (u32::from(self.width_mm) * 1181).div_ceil(100)
        } else {
            u32::from(self.width_mm) * 8
        };
        u16::try_from(dots).unwrap_or(u16::MAX)
    }

    const fn speaks(self, maker: &'static str) -> Entry {
        Entry {
            protocol: Protocol::Oem(maker),
            ..self
        }
    }
}

/// The model listing `id` first in name order. Models sharing an ID are told apart in
/// `crate::printers`.
pub fn by_id(id: u16) -> Option<&'static Entry> {
    MODELS.iter().find(|m| m.ids.contains(&id))
}

pub fn by_name(name: &str) -> Option<&'static Entry> {
    MODELS.iter().find(|m| m.name.eq_ignore_ascii_case(name))
}

#[allow(clippy::too_many_arguments)]
const fn m(
    name: &'static str,
    ids: &'static [u16],
    dpi: u16,
    width_mm: u16,
    head_dots: Option<u16>,
    longest_mm: u16,
    media: &'static [u8],
    density: (u8, u8, u8),
    feed: Direction,
    tags: bool,
) -> Entry {
    Entry {
        name,
        ids,
        dpi,
        width_mm,
        head_dots,
        longest_mm,
        media,
        density,
        feed,
        tags,
        protocol: Protocol::Niimbot,
    }
}

/// Every model, in name order (byte order). Where models share an ID, the first one listed is
/// the one a printer reporting it is taken to be, so the order matters.
#[rustfmt::skip]
pub static MODELS: &[Entry] = &[
    //  name        model IDs              dpi  mm   head       long media               density      feed   tags
    m("A1_PRO",    &[7424],               300, 25,  None,      120, &[3, 4],            (1, 5, 3),   Right, false),
    m("A20",       &[2817],               203, 50,  Some(384), 200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("A203",      &[2818],               203, 50,  Some(384), 200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("A63",       &[2054],               300, 72,  Some(864), 240, &[1, 2, 5],         (1, 15, 10), Top,   true),
    m("A8",        &[256],                203, 72,  Some(576), 200, &[1, 2, 3],         (1, 5, 3),   Top,   false),
    m("A8_P",      &[273],                203, 72,  Some(576), 200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B1",        &[4096],               203, 48,  Some(384), 200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B11",       &[51457],              203, 48,  None,      200, &[1, 2, 3, 4, 5],   (6, 15, 10), Top,   false).speaks("DeTong"),
    m("B16",       &[1792],               203, 12,  Some(96),  100, &[1, 5],            (1, 3, 2),   Right, true),
    m("B18",       &[3584],               203, 12,  Some(96),  120, &[1, 3, 5, 10, 11], (1, 3, 2),   Left,  true),
    m("B18S",      &[3585],               203, 12,  Some(96),  120, &[1, 3, 5, 10, 11], (1, 3, 2),   Left,  true),
    m("B1_PRO",    &[4097],               300, 48,  None,      200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B1_SE",     &[4098],               203, 48,  Some(384), 350, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B2",        &[6913],               203, 48,  None,      200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B203",      &[2816],               203, 50,  Some(384), 200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B21",       &[768],                203, 48,  Some(384), 200, &[1, 2, 3, 5],      (1, 5, 3),   Top,   true),
    m("B21S",      &[777],                203, 48,  Some(384), 200, &[1, 2, 3, 5],      (1, 5, 3),   Top,   true),
    m("B21S_C2B",  &[776],                203, 48,  Some(384), 200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B21_C2B",   &[771, 775],           203, 48,  Some(384), 200, &[1, 2, 3, 5],      (1, 5, 3),   Top,   true),
    m("B21_L2B",   &[769],                203, 48,  Some(384), 200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B21_PRO",   &[785],                300, 50,  None,      200, &[1, 2, 3, 5],      (1, 5, 3),   Top,   true),
    m("B2_PRO",    &[6912],               300, 48,  None,      200, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B3",        &[52993],              203, 75,  None,      200, &[1, 2, 3, 5],      (1, 5, 3),   Top,   false).speaks("Zicox"),
    m("B31",       &[5632],               203, 75,  None,      350, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B32",       &[2049],               300, 72,  Some(864), 240, &[1, 5],            (1, 15, 10), Top,   true),
    m("B32R",      &[2050],               300, 72,  Some(864), 240, &[1],               (1, 15, 10), Top,   true),
    m("B3S",       &[256, 260, 262],      203, 72,  Some(576), 200, &[1, 2, 3, 5],      (1, 5, 3),   Top,   false),
    m("B3S_A",     &[275],                203, 72,  Some(576), 200, &[1, 2, 3, 5],      (1, 5, 3),   Top,   true),
    m("B3S_P",     &[272],                203, 72,  Some(576), 350, &[1, 2, 3, 5],      (1, 5, 3),   Top,   true),
    m("B4",        &[6656],               203, 104, None,      350, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B4_PRO",    &[6657],               300, 104, None,      350, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("B50",       &[51713],              203, 50,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("B50W",      &[51714],              203, 48,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("BETTY",     &[2561],               203, 24,  Some(192), 200, &[1, 5],            (1, 3, 2),   Left,  true),
    m("C1",        &[5120],               300, 15,  None,      50,  &[3],               (1, 5, 3),   Left,  true),
    m("D101",      &[2560],               203, 24,  Some(192), 100, &[1, 5],            (1, 3, 2),   Left,  true),
    m("D11",       &[512],                203, 12,  Some(96),  100, &[1, 5],            (1, 3, 2),   Left,  true),
    m("D110",      &[2304, 2305],         203, 12,  Some(96),  100, &[1, 5],            (1, 3, 2),   Left,  true),
    m("D110_M",    &[2320],               203, 12,  Some(96),  100, &[1, 5],            (1, 5, 3),   Left,  true),
    m("D11S",      &[514],                203, 12,  Some(96),  75,  &[1, 5],            (1, 3, 2),   Left,  true),
    m("D11_H",     &[528],                300, 12,  None,      200, &[1, 5],            (1, 5, 3),   Left,  true),
    m("D11_PRO",   &[531],                300, 12,  None,      200, &[1, 5],            (1, 5, 3),   Left,  true),
    m("EP1C",      &[5121],               300, 15,  None,      50,  &[3],               (1, 5, 3),   Left,  true),
    m("EP2M_H",    &[4610],               300, 48,  None,      200, &[1, 2, 5, 10],     (1, 5, 3),   Top,   true),
    m("EP3M",      &[6402],               300, 72,  None,      350, &[1, 2, 5, 10],     (1, 5, 3),   Top,   true),
    m("ET10",      &[5376],               203, 200, None,      200, &[3],               (3, 3, 3),   Top,   false),
    m("FUST",      &[513],                203, 12,  Some(96),  200, &[1, 5],            (1, 5, 3),   Left,  true),
    m("H1",        &[3840],               203, 12,  Some(96),  200, &[1, 5],            (1, 3, 2),   Left,  true),
    m("H1S",       &[4352],               203, 12,  Some(96),  200, &[1, 3, 5],         (1, 3, 2),   Left,  true),
    m("HI_D110",   &[2305],               203, 15,  Some(96),  100, &[1, 5],            (1, 3, 3),   Left,  true),
    m("HI_NB_D11", &[512],                203, 15,  Some(96),  100, &[1, 5],            (1, 3, 2),   Left,  true),
    m("JCB3S",     &[256],                203, 72,  Some(576), 200, &[1, 2, 3, 5],      (1, 5, 2),   Top,   false),
    m("JC_M90",    &[51461],              203, 48,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("K2",        &[6144],               203, 56,  None,      300, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("K3",        &[4864],               203, 80,  Some(640), 300, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("K3_ITD",    &[4868],               203, 80,  Some(640), 300, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("K3_W",      &[4865],               203, 80,  Some(640), 300, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("K4",        &[7168],               203, 104, None,      300, &[1, 2, 5],         (1, 15, 7),  Top,   true),
    m("M2_H",      &[4608],               300, 48,  None,      240, &[1, 2, 5, 10],     (1, 5, 3),   Top,   true),
    m("M3",        &[6400],               300, 72,  None,      350, &[1, 2, 5, 10],     (1, 5, 3),   Top,   true),
    m("MP3K",      &[4866],               203, 80,  Some(640), 300, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("MP3K_W",    &[4867],               203, 80,  Some(640), 300, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("N1",        &[3586],               203, 12,  Some(96),  120, &[1, 3, 5, 10, 11], (1, 3, 2),   Left,  true),
    m("P1",        &[1024],               300, 59,  Some(672), 150, &[6],               (1, 5, 3),   Left,  true),
    m("P18",       &[1026],               300, 56,  Some(672), 150, &[6],               (1, 5, 3),   Left,  true),
    m("P1S",       &[1025],               300, 56,  Some(672), 150, &[6],               (1, 5, 3),   Left,  true),
    m("S1",        &[51458],              203, 48,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("S3",        &[51460],              203, 48,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("S6",        &[261, 259, 258, 257], 203, 72,  Some(576), 200, &[1, 2, 5],         (1, 5, 3),   Top,   false),
    m("S6_P",      &[274],                203, 75,  Some(576), 200, &[1, 5],            (1, 5, 3),   Top,   true),
    m("T2S",       &[53250],              203, 104, None,      280, &[1, 2],            (1, 20, 15), Top,   false).speaks("SNBC"),
    m("T6",        &[51715],              203, 48,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("T7",        &[51717],              203, 48,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("T8",        &[51718],              300, 48,  None,      200, &[1, 2, 3, 4],      (6, 15, 10), Top,   false).speaks("DeTong"),
    m("T8S",       &[2053],               300, 72,  Some(864), 120, &[1],               (1, 15, 10), Top,   false),
    m("TP2M_H",    &[4609],               300, 50,  None,      240, &[1, 2, 5],         (1, 5, 3),   Top,   true),
    m("Z401",      &[2051],               300, 72,  Some(864), 240, &[1, 5],            (1, 15, 10), Top,   true),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_consistent() {
        let names: Vec<&[u8]> = MODELS.iter().map(|m| m.name.as_bytes()).collect();
        assert!(names.is_sorted(), "kept in byte order");
        assert!(names.windows(2).all(|w| w[0] != w[1]), "names are unique");
        assert!(MODELS.iter().all(|m| !m.ids.is_empty()));
        for m in MODELS {
            let (low, high, default) = m.density;
            assert!(low >= 1 && low <= default && default <= high, "{}", m.name);
            assert!(!m.media.is_empty(), "{}", m.name);
            if let Some(head) = m.head_dots {
                assert_eq!(head % 8, 0, "{} printhead is whole bytes", m.name);
            }
        }
    }

    #[test]
    fn printable_width_follows_the_dot_pitch() {
        let at = |name| by_name(name).unwrap().printable_dots();
        assert_eq!((at("M3"), at("B32"), at("A1_PRO")), (851, 851, 296));
        assert_eq!((at("D11"), at("B21"), at("A20")), (96, 384, 400));
    }

    #[test]
    fn shared_ids_resolve_to_the_first_model_listed() {
        assert_eq!(by_id(256).unwrap().name, "A8");
        assert_eq!(by_id(512).unwrap().name, "D11");
        assert_eq!(by_id(2305).unwrap().name, "D110");
        assert_eq!(by_id(2304).unwrap().name, "D110");
        assert!(by_id(0).is_none());
    }

    #[test]
    fn lookups_read_the_table() {
        let b32 = by_name("b32").unwrap();
        assert_eq!((b32.printable_dots(), b32.head_dots), (851, Some(864)));
        assert_eq!(by_name("B3S_A").unwrap().media, &[1, 2, 3, 5]);
        assert_eq!(by_name("M3").unwrap().head_dots, None);
        assert_eq!(by_name("B16").unwrap().feed, Right);
        assert_eq!(by_name("D11").unwrap().feed, Left);
        assert_eq!(Entry::family(0x0B00), 11);
        assert_eq!(by_name("T2S").unwrap().protocol, Protocol::Oem("SNBC"));
        assert_eq!(
            MODELS
                .iter()
                .filter(|m| m.protocol != Protocol::Niimbot)
                .count(),
            11
        );
    }
}
