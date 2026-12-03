//! Peelwell's look: a neutral desk with floating sheets, in a near-black dark mode and a white
//! light mode, so the physical label carries the only colour on screen. Full-strength ink marks
//! selection and focus, a monochrome button marks the one committing action on a surface, and
//! green, amber and red are kept for status: approved, needs a look, and wrong. Interface text
//! is Instrument Sans, headings, small-caps labels and big numerals are Barlow Semi Condensed,
//! and millimetres and dot counts are JetBrains Mono. All three are bundled under the SIL Open
//! Font License.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::{Color, El, Family, Shadow, TextStyle};

/// The interface face (the sans slot) and the measurement face (the mono slot).
pub const UI_FAMILY: &str = "Instrument Sans";
pub const MONO_FAMILY: &str = "JetBrains Mono";
/// Headings, small-caps section labels and big numerals.
pub const HEAD: Family = Family::Named("Barlow Semi Condensed");

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/InstrumentSans-Regular.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-Medium.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/BarlowSemiCondensed-Medium.ttf"),
    include_bytes!("../assets/fonts/BarlowSemiCondensed-SemiBold.ttf"),
    include_bytes!("../assets/fonts/BarlowSemiCondensed-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
];

/// The interface faces and, after them, the upright face of every bundled label family, so
/// a font picker can show each family in its own face.
pub fn fonts() -> &'static [&'static [u8]] {
    static ALL: LazyLock<Vec<&'static [u8]>> = LazyLock::new(|| {
        let mut all: Vec<&'static [u8]> = FONTS.to_vec();
        for face in peelwell::fonts::preview_fonts() {
            if !all.contains(face) {
                all.push(face);
            }
        }
        all
    });
    &ALL
}

/// The gap between the window edge, floating panels and the desk.
pub const FLOAT_GAP: f32 = 16.0;
/// Buttons, segments and other single-line controls.
pub const CONTROL_H: f32 = 32.0;
/// Text fields and the larger segmented controls.
pub const FIELD_H: f32 = 36.0;
/// Corner radii: controls, list rows and cards, floating panels.
pub const R_CONTROL: f32 = 8.0;
pub const R_ROW: f32 = 10.0;
pub const R_PANEL: f32 = 14.0;

#[derive(Clone, Copy)]
pub struct Pal {
    /// The desk: the window ground and the canvas the label sits on.
    pub chrome: Color,
    /// Sheets: floating panels, rails, the inspector and dialogs.
    pub panel: Color,
    /// Raised rows and cards on a sheet.
    pub card: Color,
    /// Menus and toasts, floating over sheets and the desk alike.
    pub popover: Color,
    /// Text fields and other inset wells.
    pub field: Color,
    /// A field's hairline edge.
    pub field_line: Color,
    /// Hairlines, used sparingly: spacing and small-caps labels separate most groups.
    pub rule: Color,
    pub ink: Color,
    /// Secondary text: field labels, details, small-caps section labels.
    pub ink2: Color,
    /// Quietest legible text: captions, units, hints. Still ≥ 4.5:1 on `card` and `select`.
    pub ink3: Color,
    /// Text and outlines for controls that can't be used right now.
    pub ink_off: Color,
    /// The top bar's ink and states; it sits straight on the desk.
    pub mast_ink: Color,
    pub mast_ink2: Color,
    pub mast_hover: Color,
    pub mast_press: Color,
    /// Full-strength ink for selection, focus rings, the caret and current-state marks.
    pub accent: Color,
    /// The selected row's fill; pair with `ink` text and an `accent` mark.
    pub select: Color,
    /// The chosen segment of a segmented control, lifted above its tinted track.
    pub segment: Color,
    /// The one committing action on a surface: a solid ink button.
    pub action: Color,
    pub action_ink: Color,
    pub action_hover: Color,
    pub action_press: Color,
    /// Approved, saved and done: also the approved check and progress bars.
    pub ok: Color,
    pub ok_wash: Color,
    pub warn: Color,
    pub warn_wash: Color,
    pub bad: Color,
    pub bad_wash: Color,
    /// Marks on the desk around the label.
    pub mat_line: Color,
    pub mat_ink: Color,
    pub mat_ink2: Color,
    pub scrim: Color,
    pub hover: Color,
    pub press: Color,
    /// A translucent ink tint that reads as a well on any ground: segmented tracks, secondary
    /// buttons, search.
    pub tint: Color,
    /// The ring around stock and ribbon swatches, so white stock reads on a white sheet and
    /// black ribbon on a black one.
    pub chip_line: Color,
    /// The faint dot grid on the desk.
    pub desk_dot: Color,
    pub shadows: Shadows,
}

/// The drop shadows behind each kind of surface. Dark mode needs deep shadows to lift a sheet
/// off a near-black desk; light mode uses soft ones. Both edge a sheet with a faint ring.
#[derive(Clone, Copy)]
pub struct Shadows {
    pub float: [Shadow; 3],
    pub label: [Shadow; 2],
    pub raised: Shadow,
    /// The small preview of a variant in the variants list.
    pub thumb: Shadow,
}

/// Which palette the window is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Dark,
    Light,
}

impl Mode {
    pub fn from_dark(dark: bool) -> Mode {
        if dark { Mode::Dark } else { Mode::Light }
    }
}

fn hex(s: &str) -> Color {
    rune::color::hex(s).unwrap_or(Color::BLACK)
}

fn drop_shadow(y: f32, blur: f32, spread: f32, alpha: f32) -> Shadow {
    Shadow {
        x: 0.0,
        y,
        blur,
        spread,
        color: Color::BLACK.alpha(alpha),
        inset: false,
    }
}

/// A one-point hairline around a surface, drawn as a shadow so it adds no layout.
fn ring(color: Color) -> Shadow {
    Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread: 1.0,
        color,
        inset: false,
    }
}

fn dark() -> Pal {
    let ink = hex("#EDEDED");
    let ink2 = hex("#A1A1A1");
    Pal {
        chrome: hex("#0A0A0A"),
        panel: hex("#141414"),
        card: hex("#1C1C1C"),
        popover: hex("#1C1C1C"),
        field: hex("#1C1C1C"),
        field_line: hex("#262626"),
        rule: hex("#262626"),
        ink,
        ink2,
        ink3: hex("#989898"),
        ink_off: hex("#5C5C5C"),
        mast_ink: ink,
        mast_ink2: ink2,
        mast_hover: ink.alpha(0.06),
        mast_press: ink.alpha(0.10),
        accent: ink,
        select: hex("#232323"),
        segment: hex("#2E2E2E"),
        action: ink,
        action_ink: hex("#0A0A0A"),
        action_hover: Color::BLACK.alpha(0.10),
        action_press: Color::BLACK.alpha(0.18),
        ok: hex("#5DC27A"),
        ok_wash: hex("#0F2618"),
        warn: hex("#F2A93B"),
        warn_wash: hex("#2B200C"),
        bad: hex("#FF6B6B"),
        bad_wash: hex("#2E1415"),
        mat_line: hex("#333333"),
        mat_ink: ink,
        mat_ink2: ink2,
        scrim: Color::BLACK.alpha(0.66),
        hover: ink.alpha(0.05),
        press: ink.alpha(0.09),
        tint: ink.alpha(0.06),
        chip_line: Color::WHITE.alpha(0.38),
        desk_dot: Color::WHITE.alpha(0.08),
        shadows: Shadows {
            float: [
                ring(Color::WHITE.alpha(0.05)),
                drop_shadow(1.0, 0.0, 0.0, 0.3),
                drop_shadow(10.0, 30.0, -8.0, 0.6),
            ],
            label: [
                drop_shadow(1.0, 1.0, 0.0, 0.4),
                drop_shadow(22.0, 48.0, -12.0, 0.75),
            ],
            raised: drop_shadow(1.0, 2.0, 0.0, 0.35),
            thumb: drop_shadow(1.0, 2.0, 0.0, 0.35),
        },
    }
}

fn light() -> Pal {
    let ink = hex("#0A0A0A");
    let ink2 = hex("#525252");
    Pal {
        chrome: hex("#F5F5F5"),
        panel: hex("#FFFFFF"),
        card: hex("#F4F4F4"),
        popover: hex("#FFFFFF"),
        field: hex("#FAFAFA"),
        field_line: hex("#E5E5E5"),
        rule: hex("#E5E5E5"),
        ink,
        ink2,
        ink3: hex("#666666"),
        ink_off: hex("#A3A3A3"),
        mast_ink: ink,
        mast_ink2: ink2,
        mast_hover: ink.alpha(0.05),
        mast_press: ink.alpha(0.09),
        accent: ink,
        select: hex("#EFEFEF"),
        segment: hex("#FFFFFF"),
        action: ink,
        action_ink: hex("#FFFFFF"),
        action_hover: Color::WHITE.alpha(0.14),
        action_press: Color::WHITE.alpha(0.24),
        ok: hex("#16793A"),
        ok_wash: hex("#EAF5EE"),
        warn: hex("#A35200"),
        warn_wash: hex("#FDF3E1"),
        bad: hex("#C9252D"),
        bad_wash: hex("#FCEBEC"),
        mat_line: hex("#D4D4D4"),
        mat_ink: ink,
        mat_ink2: ink2,
        scrim: Color::BLACK.alpha(0.32),
        hover: ink.alpha(0.04),
        press: ink.alpha(0.08),
        tint: ink.alpha(0.045),
        chip_line: Color::BLACK.alpha(0.48),
        desk_dot: Color::BLACK.alpha(0.10),
        shadows: Shadows {
            float: [
                ring(Color::BLACK.alpha(0.06)),
                drop_shadow(1.0, 2.0, 0.0, 0.04),
                drop_shadow(8.0, 24.0, -6.0, 0.10),
            ],
            label: [
                drop_shadow(1.0, 1.0, 0.0, 0.10),
                drop_shadow(18.0, 40.0, -12.0, 0.30),
            ],
            raised: drop_shadow(1.0, 2.0, 0.0, 0.10),
            thumb: drop_shadow(1.0, 2.0, 0.0, 0.16),
        },
    }
}

static DARK: LazyLock<Pal> = LazyLock::new(dark);
static LIGHT: LazyLock<Pal> = LazyLock::new(light);
/// The mode the window is drawn in, set at the top of each frame by `set_mode`.
static LIGHT_MODE: AtomicBool = AtomicBool::new(false);

/// Chooses the palette `pal` returns. Views call it once at the top of each frame, from the
/// Appearance setting and the desktop's preference.
pub fn set_mode(mode: Mode) {
    LIGHT_MODE.store(mode == Mode::Light, Ordering::Relaxed);
}

pub fn mode() -> Mode {
    if LIGHT_MODE.load(Ordering::Relaxed) {
        Mode::Light
    } else {
        Mode::Dark
    }
}

/// One mode's palette, whatever the window is drawn in.
pub fn palette(mode: Mode) -> Pal {
    match mode {
        Mode::Dark => *DARK,
        Mode::Light => *LIGHT,
    }
}

/// The palette for the mode the window is drawn in this frame.
pub fn pal() -> Pal {
    palette(mode())
}

/// How far a surface stands off the desk.
pub trait Elevation {
    /// A floating sheet: panels, toolbars, dialogs and menus.
    fn float(self) -> Self;
    /// The label itself: deeper than a sheet, so it reads as a physical thing.
    fn label_lift(self) -> Self;
    /// The small lift of a chosen segment.
    fn raised(self) -> Self;
}

impl Elevation for El {
    fn float(self) -> El {
        let [ring, edge, drop] = pal().shadows.float;
        self.box_shadow(ring).box_shadow(edge).box_shadow(drop)
    }
    fn label_lift(self) -> El {
        let [edge, drop] = pal().shadows.label;
        self.box_shadow(edge).box_shadow(drop)
    }
    fn raised(self) -> El {
        self.box_shadow(pal().shadows.raised)
    }
}

/// Swatch colours for the material pickers. The proof itself always comes from `Mask::rgba`.
pub fn stock_chip(stock: peelwell::Stock) -> Color {
    paper_chip(stock.rgb())
}

pub fn paper_chip(rgb: [u8; 3]) -> Color {
    let [r, g, b] = rgb.map(|c| rune::color::srgb_decode(f32::from(c) / 255.));
    Color { r, g, b, a: 1. }
}

pub fn ribbon_chip(ribbon: peelwell::Ribbon) -> Color {
    paper_chip(ribbon.rgb())
}

/// One type scale for the whole app: 12, 13, 14, 15, 16, 18, 20, 22, 30, 48 and 52 points.
/// Nothing is smaller than 12.
pub mod ty {
    use super::{Family, HEAD, TextStyle};

    const TNUM: &str = "'tnum' 1";

    /// Page titles and the inspector's variant name.
    pub const PAGE_TITLE: TextStyle = TextStyle::new(30.0, 600.0)
        .family(HEAD)
        .lh(32.0)
        .tracking(-0.3);
    /// Big numerals: totals and counters.
    pub const NUMERAL: TextStyle = TextStyle::new(30.0, 600.0)
        .family(HEAD)
        .lh(30.0)
        .features(TNUM);
    /// A page's title: All designs, a project's name, Settings, a proof's variant in Press.
    pub const HERO: TextStyle = TextStyle::new(52.0, 700.0)
        .family(HEAD)
        .lh(52.0)
        .tracking(-0.52);
    /// The quiet count or lede beside or under a page title.
    pub const LEDE: TextStyle = TextStyle::new(15.0, 500.0).lh(20.0);
    /// Press's three ledger figures.
    pub const LEDGER: TextStyle = TextStyle::new(48.0, 600.0)
        .family(HEAD)
        .lh(50.0)
        .features(TNUM);
    /// The wordmark heading the library sidebar.
    pub const SIDEBAR_WORDMARK: TextStyle = TextStyle::new(22.0, 700.0).family(HEAD).lh(24.0);
    /// A design tile's title.
    pub const TILE_TITLE: TextStyle = TextStyle::new(16.0, 600.0).lh(20.0);
    /// A card's heading: Press's steps, a settings group.
    pub const CARD_TITLE: TextStyle = TextStyle::new(18.0, 600.0).lh(24.0);
    /// Tile and row details, filter tabs' companions and footnotes.
    pub const META: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0).features(TNUM);
    pub const META_STRONG: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0).features(TNUM);
    /// Underlined filter tabs.
    pub const TAB: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
    pub const TAB_ON: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
    /// The open document's name in the top bar.
    pub const DOC: TextStyle = TextStyle::new(15.0, 600.0);
    /// The project crumb before it.
    pub const CRUMB: TextStyle = TextStyle::new(14.0, 500.0);
    /// Small-caps group labels: Barlow, tracked, drawn in capitals (see `ui_widgets::overline`).
    pub const OVERLINE: TextStyle = TextStyle::new(12.0, 600.0)
        .family(HEAD)
        .lh(16.0)
        .tracking(1.44);
    pub const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
    pub const BODY_BOLD: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
    pub const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0).features(TNUM);
    pub const LABEL: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0);
    pub const FIELD: TextStyle = TextStyle::new(14.0, 400.0).features(TNUM);
    pub const BUTTON: TextStyle = TextStyle::new(13.0, 500.0);
    pub const BUTTON_STRONG: TextStyle = TextStyle::new(13.0, 600.0);
    /// An unchosen option's name.
    pub const CHOICE: TextStyle = TextStyle::new(13.0, 400.0);
    pub const ROW_TITLE: TextStyle = TextStyle::new(14.0, 600.0).lh(18.0);
    pub const HEADLINE: TextStyle = TextStyle::new(20.0, 600.0).family(HEAD).lh(24.0);
    /// Counts in rows and badges.
    pub const COUNT: TextStyle = TextStyle::new(12.0, 500.0).family(Family::Mono);
    /// Measurements and dot counts.
    pub const MONO: TextStyle = TextStyle::new(12.0, 500.0).family(Family::Mono);
    pub const MONO_SMALL: TextStyle = TextStyle::new(12.0, 400.0).family(Family::Mono);
}

/// Stroke icons on a 16-point grid, drawn in their element's colour.
pub mod icons {
    use rune::Icon;

    const fn stroke(name: &'static str, body: &'static str) -> Icon {
        Icon {
            name,
            view: 16.0,
            body,
        }
    }

    pub static ART_TEXT: Icon = stroke(
        "ds-art-text",
        r#"<path d="M2 5V3h12v2M8 3v10m-3 0h6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_QR: Icon = stroke(
        "ds-art-qr",
        r#"<path d="M2 2h5v5H2zM10 2h4v4h-4zM2 10h4v4H2zM10 9v3h4m-5 2h1m4-6v1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_BARCODE: Icon = stroke(
        "ds-art-barcode",
        r#"<path d="M2 3v10M4 3v10M7 3v10m3-10v10m2-10v10m2-10v10" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_RECT: Icon = stroke(
        "ds-art-rect",
        r#"<path d="M2 3h12v10H2z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_ROUNDED: Icon = stroke(
        "ds-art-rounded",
        r#"<path d="M5 3h6q3 0 3 3v4q0 3-3 3H5q-3 0-3-3V6q0-3 3-3Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_ELLIPSE: Icon = stroke(
        "ds-art-ellipse",
        r#"<path d="M14 8a6 5 0 1 1-12 0 6 5 0 1 1 12 0Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_TRIANGLE: Icon = stroke(
        "ds-art-triangle",
        r#"<path d="M8 2 15 14H1Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_POLYGON: Icon = stroke(
        "ds-art-polygon",
        r#"<path d="m8 1 6.5 5-2.5 8H4L1.5 6Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_LINE: Icon = stroke(
        "ds-art-line",
        r#"<path d="m2 13 12-10" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_ARROW: Icon = stroke(
        "ds-art-arrow",
        r#"<path d="m2 13 11-10m-6 0h6v6" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_TABLE: Icon = stroke(
        "ds-art-table",
        r#"<path d="M2 3h12v10H2ZM2 6.5h12M2 10h12M6.5 6.5V13" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static ART_IMAGE: Icon = stroke(
        "ds-art-image",
        r#"<path d="M2 2h12v12H2ZM3 12l4-5 3 3 2-2 2 2M10.5 5h.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    /// Paste from the clipboard.
    pub static PASTE: Icon = stroke(
        "ds-paste",
        r#"<path d="M6 2.5h4v2H6zM10 3.5h2v10H4v-10h2M6.5 8h3M6.5 10.5h3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static RULER: Icon = stroke(
        "ds-ruler",
        r#"<path d="M2 3h12v10H2zM5 3v5m3-5v3m3-3v5" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static CANVAS_GRID: Icon = stroke(
        "ds-canvas-grid",
        r#"<path d="M2 5h12M2 11h12M5 2v12M11 2v12" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static LAYER_GROUP: Icon = stroke(
        "ds-layer_group",
        r#"<path d="M1.5 4.5h5l1.5 2h6.5v6h-13z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round"/>"#,
    );
    pub static EYE: Icon = stroke(
        "ds-eye",
        r#"<path d="M1 8Q8 -2.5 15 8Q8 18.5 1 8z M10 8a2 2 0 1 1-4 0a2 2 0 1 1 4 0" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round"/>"#,
    );
    pub static EYE_OFF: Icon = stroke(
        "ds-eye_off",
        r#"<path d="M2 2l12 12M1 8q1-2 2-3m3-1q5-1 9 4l-2 2m-3 2q-5 1-9-4" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round"/>"#,
    );
    pub static LOCK: Icon = stroke(
        "ds-lock",
        r#"<path d="M3.5 7h9v7h-9z M5.5 7V5a2.5 2.5 0 0 1 5 0v2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round"/>"#,
    );
    pub static UNLOCK: Icon = stroke(
        "ds-unlock",
        r#"<path d="M3.5 7h9v7h-9z M5.5 7V5a2.5 2.5 0 0 1 5 0" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round"/>"#,
    );
    pub static SEARCH: Icon = stroke(
        "ds-search",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><circle cx="7" cy="7" r="4.5"/><path d="M10.5 10.5 14 14"/></g>"#,
    );
    pub static MORE: Icon = stroke(
        "ds-more",
        r#"<g fill="currentColor"><circle cx="3.5" cy="8" r="1.25"/><circle cx="8" cy="8" r="1.25"/><circle cx="12.5" cy="8" r="1.25"/></g>"#,
    );
    pub static CHECK: Icon = stroke(
        "ds-check",
        r#"<path d="M3 8.5 6.5 12 13 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static PENCIL: Icon = stroke(
        "ds-pencil",
        r#"<path d="M3 13h3l7-7-3-3-7 7v3z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static GRID: Icon = stroke(
        "ds-grid",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.6"><rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1"/><rect x="9" y="2.5" width="4.5" height="4.5" rx="1"/><rect x="2.5" y="9" width="4.5" height="4.5" rx="1"/><rect x="9" y="9" width="4.5" height="4.5" rx="1"/></g>"#,
    );
    pub static EDGE: Icon = stroke(
        "ds-edge",
        r#"<path d="M2.5 6.5V4h2.5M7 4h2M11 4h2.5v2.5M13.5 9.5V12H11M9 12H7M5 12H2.5V9.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static PENDING: Icon = stroke(
        "ds-pending",
        r#"<path d="M13.87 6.75A6 6 0 0 1 13.87 9.25M13.03 11.27A6 6 0 0 1 11.27 13.03M9.25 13.87A6 6 0 0 1 6.75 13.87M4.73 13.03A6 6 0 0 1 2.97 11.27M2.13 9.25A6 6 0 0 1 2.13 6.75M2.97 4.73A6 6 0 0 1 4.73 2.97M6.75 2.13A6 6 0 0 1 9.25 2.13M11.27 2.97A6 6 0 0 1 13.03 4.73" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
    );
    pub static APPROVED: Icon = stroke(
        "ds-approved",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="6"/><path d="M5.2 8.3 7.2 10.2 10.8 6"/></g>"#,
    );
    pub static CHEVRON: Icon = stroke(
        "ds-chevron",
        r#"<path d="M6 3.5 10.5 8 6 12.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static CLOSE: Icon = stroke(
        "ds-close",
        r#"<path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    );
    pub static PLUS: Icon = stroke(
        "ds-plus",
        r#"<path d="M8 3v10M3 8h10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    );
    pub static MINUS: Icon = stroke(
        "ds-minus",
        r#"<path d="M4 8h8" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    );
    pub static PIN: Icon = stroke(
        "ds-pin",
        r#"<path d="M6 2.5h4l-.6 4 2.1 2.2H4.5l2.1-2.2zM8 8.7V13.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static GEAR: Icon = stroke(
        "ds-gear",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round"><circle cx="8" cy="8" r="2.1"/><path d="M6.9 1.7h2.2l.4 1.7 1.3.6 1.5-.9 1.6 1.6-.9 1.5.6 1.3 1.7.4v2.2l-1.7.4-.6 1.3.9 1.5-1.6 1.6-1.5-.9-1.3.6-.4 1.7H6.9l-.4-1.7-1.3-.6-1.5.9-1.6-1.6.9-1.5-.6-1.3-1.7-.4V6.9l1.7-.4.6-1.3-.9-1.5 1.6-1.6 1.5.9 1.3-.6z"/></g>"#,
    );
    /// Quick labels: made in a moment, outside any project.
    pub static QUICK: Icon = stroke(
        "ds-quick",
        r#"<path d="M9.2 1.8 3.6 9h4.1l-1 5.2L12.4 7H8.3z" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    /// A list of rows: the print queue.
    pub static LIST: Icon = stroke(
        "ds-list",
        r#"<path d="M3 4.5h10M3 8h10M3 11.5h6" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    );
    /// Assets: reusable pieces stacked up.
    pub static STACK: Icon = stroke(
        "ds-stack",
        r#"<path d="M8 2.2 14 5.2 8 8.2 2 5.2Z M2 8.3l6 3 6-3 M2 11.3l6 3 6-3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    /// A wound roll seen from its open end.
    pub static ROLL: Icon = stroke(
        "pw-roll",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"><ellipse cx="5.5" cy="7.5" rx="3.5" ry="4.5"/><ellipse cx="5.5" cy="7.5" rx="1" ry="1.5"/><path d="M5.5 3H10a4 4.5 0 0 1 4 4.5v5l-5-1M5.5 12h3.8"/></g>"#,
    );
    pub static BACK: Icon = stroke(
        "ds-back",
        r#"<path d="M10 3.5 5.5 8 10 12.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    pub static CHEVRON_DOWN: Icon = stroke(
        "ds-chevron-down",
        r#"<path d="m4.5 6.5 3.5 3.5 3.5-3.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
    );
    /// The app mark, in its own colours: a label shaped like a P with its top corner peeling.
    /// A faint light edge keeps the dark tile visible on the dark theme's panels.
    pub static LOGO: Icon = Icon {
        name: "pw-logo",
        view: 128.0,
        body: r##"<rect x="4" y="4" width="120" height="120" rx="28" fill="#0a0a0a"/><rect x="5" y="5" width="118" height="118" rx="27" fill="none" stroke="#ffffff" stroke-opacity="0.16" stroke-width="2"/><path fill="#f5f5f5" d="M43 31h44a9 9 0 0 1 9 9v21a24 24 0 0 1-24 24H61v11a7 7 0 0 1-7 7H43a7 7 0 0 1-7-7V38a7 7 0 0 1 7-7z"/><path fill="#9ca3a8" d="M68 31h19a9 9 0 0 1 9 9v17C82 53 72 44 68 31z"/>"##,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color, b: Color) -> f32 {
        let (la, lb) = (a.luminance(), b.luminance());
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// `top` composited over an opaque `ground`, blended in sRGB as the window draws it.
    fn over(top: Color, ground: Color) -> Color {
        use rune::color::{srgb_decode, srgb_encode};
        let m =
            |t: f32, g: f32| srgb_decode(srgb_encode(g) * (1.0 - top.a) + srgb_encode(t) * top.a);
        Color {
            r: m(top.r, ground.r),
            g: m(top.g, ground.g),
            b: m(top.b, ground.b),
            a: 1.0,
        }
    }

    #[test]
    fn every_text_colour_reads_on_every_ground_in_both_modes() {
        for mode in [Mode::Dark, Mode::Light] {
            let p = palette(mode);
            let grounds = [
                ("desk", p.chrome),
                ("sheet", p.panel),
                ("card", p.card),
                ("menu", p.popover),
                ("field", p.field),
                ("selected row", p.select),
            ];
            let inks = [
                ("ink", p.ink),
                ("ink2", p.ink2),
                ("ink3", p.ink3),
                ("accent", p.accent),
                ("ok", p.ok),
                ("warn", p.warn),
                ("bad", p.bad),
            ];
            for (ground, g) in grounds {
                for (ink, i) in inks {
                    let c = contrast(i, g);
                    assert!(c >= 4.5, "{mode:?}: {ink} on {ground} is only {c:.2}:1");
                }
            }
            for (name, ink, wash) in [
                ("ok", p.ok, p.ok_wash),
                ("warn", p.warn, p.warn_wash),
                ("bad", p.bad, p.bad_wash),
            ] {
                let c = contrast(ink, wash);
                assert!(c >= 4.5, "{mode:?}: the {name} tag is only {c:.2}:1");
            }
            let c = contrast(p.action_ink, p.action);
            assert!(c >= 4.5, "{mode:?}: primary buttons are only {c:.2}:1");
            // A chosen segment always carries full-strength ink.
            let c = contrast(p.ink, p.segment);
            assert!(c >= 4.5, "{mode:?}: a chosen segment is only {c:.2}:1");
            // Notes, secondary buttons and segmented tracks are a translucent tint over the desk
            // or a sheet.
            for (ground, g) in [("desk", p.chrome), ("sheet", p.panel)] {
                let well = over(p.tint, g);
                for (ink, i) in [("ink", p.ink), ("ink2", p.ink2), ("ink3", p.ink3)] {
                    let c = contrast(i, well);
                    assert!(
                        c >= 4.5,
                        "{mode:?}: {ink} on a tint over the {ground} is {c:.2}:1"
                    );
                }
            }
            // A focus ring and the selection mark must stand out from what they sit on.
            for (ground, g) in [("desk", p.chrome), ("sheet", p.panel), ("row", p.select)] {
                let c = contrast(p.accent, g);
                assert!(c >= 3.0, "{mode:?}: focus on {ground} is only {c:.2}:1");
            }
        }
    }

    /// The pairs the first test doesn't reach: the top bar and the canvas notes, which sit
    /// straight on the desk; secondary buttons inside cards; and the graphics that carry
    /// meaning (swatch rings, progress, status dots), which need 3:1. Field edges aren't in
    /// it: every field has a visible label and its own value or placeholder, so the edge
    /// alone never identifies it. Disabled ink is exempt, as WCAG allows.
    #[test]
    fn the_desk_cards_and_meaningful_graphics_read_in_both_modes() {
        for mode in [Mode::Dark, Mode::Light] {
            let p = palette(mode);
            for (name, ink) in [
                ("top bar ink", p.mast_ink),
                ("top bar quiet ink", p.mast_ink2),
                ("canvas note", p.mat_ink),
                ("canvas quiet note", p.mat_ink2),
            ] {
                let c = contrast(ink, p.chrome);
                assert!(c >= 4.5, "{mode:?}: {name} on the desk is only {c:.2}:1");
            }
            // A secondary button or segmented track inside a card or on a selected row.
            for (ground, g) in [("card", p.card), ("selected row", p.select)] {
                let well = over(p.tint, g);
                for (ink, i) in [("ink", p.ink), ("ink2", p.ink2), ("ink3", p.ink3)] {
                    let c = contrast(i, well);
                    assert!(
                        c >= 4.5,
                        "{mode:?}: {ink} on a tint over a {ground} is {c:.2}:1"
                    );
                }
            }
            for (ground, g) in [("sheet", p.panel), ("card", p.card), ("menu", p.popover)] {
                // The ring that shows a white swatch on a white sheet, and a black one on black.
                let ring = over(p.chip_line, g);
                let c = contrast(ring, g);
                assert!(
                    c >= 3.0,
                    "{mode:?}: a swatch ring on a {ground} is only {c:.2}:1"
                );
                for (name, mark) in [("ok", p.ok), ("warn", p.warn), ("bad", p.bad)] {
                    let c = contrast(mark, g);
                    assert!(
                        c >= 3.0,
                        "{mode:?}: the {name} mark on a {ground} is {c:.2}:1"
                    );
                }
            }
            // Printing progress: the done share against its track.
            let c = contrast(p.ok, p.rule);
            assert!(c >= 3.0, "{mode:?}: progress is only {c:.2}:1 on its track");
            // An outline-only radio or checkbox, unchosen, on a sheet.
            let c = contrast(p.ink3, p.panel);
            assert!(c >= 3.0, "{mode:?}: an empty radio is only {c:.2}:1");
        }
    }

    #[test]
    fn chrome_is_neutral_grey() {
        // Every ground and text colour is a true grey: no green, warm or blue cast. Status
        // colours are the only hues.
        for mode in [Mode::Dark, Mode::Light] {
            let p = palette(mode);
            for (name, c) in [
                ("chrome", p.chrome),
                ("panel", p.panel),
                ("card", p.card),
                ("popover", p.popover),
                ("field", p.field),
                ("field_line", p.field_line),
                ("rule", p.rule),
                ("ink", p.ink),
                ("ink2", p.ink2),
                ("ink3", p.ink3),
                ("ink_off", p.ink_off),
                ("accent", p.accent),
                ("select", p.select),
                ("segment", p.segment),
                ("action", p.action),
                ("action_ink", p.action_ink),
                ("mat_line", p.mat_line),
            ] {
                assert!(
                    c.r == c.g && c.g == c.b,
                    "{mode:?}: {name} {} is tinted",
                    c.hex()
                );
            }
        }
    }

    #[test]
    fn the_mode_switches_the_palette() {
        let (dark, light) = (palette(Mode::Dark), palette(Mode::Light));
        assert!(dark.chrome.luminance() < 0.01, "a near-black desk");
        assert!(light.panel.luminance() > 0.99, "white sheets");
        assert!(
            light.panel.luminance() > light.chrome.luminance(),
            "sheets stand off the desk"
        );
        assert!(dark.panel.luminance() > dark.chrome.luminance());
    }
}
