//! Settings: global preferences grouped by the task they serve. Every control changes real
//! behaviour, saves at once, and works with the printer switched off. Preferences are
//! defaults; designs, approved proofs and run counts keep their own values.
use peelwell::{Layout, Ribbon, Stock};
use rune::{
    Color, Cursor, Cx, El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row, spacer, text,
};

use crate::settings::{
    Appearance, ExportName, Launch, ProjectOrder, ProofView, RunCopies, SIZE_STEPS, Scope,
    Settings, Units, fmt_len, fmt_size, parse_len, unit,
};
use crate::ui::{Prompt, Studio, Tone, ribbon_name, stock_name};
use crate::ui_theme::{
    Elevation, FLOAT_GAP, Pal, R_CONTROL, R_PANEL, icons, pal, ribbon_chip, stock_chip, ty,
};
use crate::ui_widgets::{
    FieldSpec, Kind, Segment, button, field, overline, segmented, swatch, swatch_row,
};
use peelwell::labels;
use peelwell::printers::{self, Model, Tier};

mod about;
mod backups;
pub(crate) use backups::restore_dialog;
pub(crate) mod controls;
mod features;
mod files;
mod models;
mod new_labels;
mod printing;
mod startup;
mod updates;
pub(crate) use updates::{
    Updates, check_updates_on_launch, restart_after_quit, start_installed_update,
};
mod welcome;
mod workspace;
pub(crate) use welcome::{Step as WelcomeStep, welcome};

pub(crate) use about::*;
use controls::*;
use features::*;
use files::*;
use models::*;
use new_labels::*;
use printing::*;
use startup::*;
use workspace::*;

const NAV_W: f32 = 256.0;
/// The space between the navigation sheet and the page, and the page's left margin.
const NAV_GAP: f32 = 32.0;
const PAGE_PAD_L: f32 = 40.0;

/// Where the page's content starts, for the toast.
pub fn page_left(_width: f32) -> f32 {
    FLOAT_GAP + NAV_W + NAV_GAP + PAGE_PAD_L
}

pub use peelwell::control::SettingsPage as Page;

const PAGES: [(Page, rune_i18n::Key, &str); 9] = [
    (
        Page::Appearance,
        k!("settings.pages.appearance.title"),
        "settings-appearance",
    ),
    (
        Page::Library,
        k!("settings.pages.library.title"),
        "settings-library",
    ),
    (
        Page::Labels,
        k!("settings.pages.labels.title"),
        "settings-labels",
    ),
    (
        Page::Workspace,
        k!("settings.pages.workspace.title"),
        "settings-workspace",
    ),
    (
        Page::Features,
        k!("settings.pages.features.title"),
        "settings-features",
    ),
    (
        Page::Files,
        k!("settings.pages.files.title"),
        "settings-files",
    ),
    (
        Page::Printing,
        k!("settings.pages.printing.title"),
        "settings-printing",
    ),
    (
        Page::Models,
        k!("settings.pages.models.title"),
        "settings-models",
    ),
    (
        Page::About,
        k!("settings.pages.about.title"),
        "settings-about",
    ),
];

/// A page's title in the current language.
fn page_title(page: Page) -> &'static str {
    PAGES
        .iter()
        .find(|(p, _, _)| *p == page)
        .map_or("", |(_, title, _)| crate::i18n::tr(*title))
}

/// Text entries for the defaults that are typed rather than chosen.
pub struct Fields {
    pub width: TextEdit,
    pub height: TextEdit,
    pub brand: TextEdit,
    pub quantity: TextEdit,
    pub width_error: Option<String>,
    pub height_error: Option<String>,
    pub brand_error: Option<String>,
    pub quantity_error: Option<String>,
}

impl Fields {
    pub fn from(settings: &Settings) -> Self {
        Fields {
            width: TextEdit::new(fmt_len(settings.label.width_mm)),
            height: TextEdit::new(fmt_len(settings.label.height_mm)),
            brand: TextEdit::new(&settings.label.brand),
            quantity: TextEdit::new(settings.label.quantity.to_string()),
            width_error: None,
            height_error: None,
            brand_error: None,
            quantity_error: None,
        }
    }
}

impl Studio {
    pub fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        if let Err(reason) = self.prefs.change(change) {
            self.say(Tone::Warn, reason);
        }
    }

    pub fn show_settings(&mut self) {
        self.sf = Fields::from(&self.prefs.settings);
        self.check_adapter();
        self.settings_open = true;
    }

    pub fn close_settings(&mut self) {
        self.settings_open = false;
    }
}

fn nav(s: &Studio, p: Pal) -> El {
    let mut list = col()
        .key("settings-pages")
        .role("listbox")
        .label(t!("settings.nav.sections_label"))
        .w_full()
        .gap(2.0)
        .focus_group()
        .focus_follows();
    for (page, title, key) in PAGES {
        let title = crate::i18n::tr(title);
        let active = s.settings_page == page;
        list = list.child(
            row()
                .key(key)
                .w_full()
                .h(34.0)
                .px(10.0)
                .center_y()
                .radius(R_CONTROL)
                .fill(if active { p.select } else { Color::TRANSPARENT })
                .role("option")
                .label(title)
                .checked(active)
                .focus_selected(active)
                .focusable(true)
                .focus_ring(2.0, 0.0, p.accent)
                .cursor(Cursor::Pointer)
                .hover(p.hover)
                .press(p.press)
                .on_press(move |s: &mut Studio| s.settings_page = page)
                .child(
                    text(title)
                        .key("name")
                        .font(if active { ty::BODY_BOLD } else { ty::BODY })
                        .color(p.ink),
                ),
        );
    }
    col()
        .key("settings-nav")
        .w(NAV_W)
        .h_full()
        .px(10.0)
        .pt(14.0)
        .pb(12.0)
        .gap(6.0)
        .radius(R_PANEL)
        .fill(p.panel)
        .float()
        .child(
            row().key("back-row").pb(6.0).child(
                crate::ui_widgets::icon_text_button(
                    p,
                    "settings-back",
                    Some(&icons::BACK),
                    t!("common.back"),
                    Kind::Quiet,
                    true,
                    |s, _| s.close_settings(),
                )
                .help(t!("settings.nav.back_help")),
            ),
        )
        .child(
            text(t!("common.settings"))
                .key("heading")
                .role("heading")
                .px(10.0)
                .pb(10.0)
                .font(ty::SIDEBAR_WORDMARK)
                .color(p.ink),
        )
        .child(list)
        .child(spacer().key("fill"))
        .child(
            text(if s.prefs.problem.is_some() {
                t!("settings.nav.not_saving")
            } else {
                t!("settings.nav.autosave")
            })
            .key("autosave")
            .role("status")
            .w_full()
            .px(10.0)
            .pt(12.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], p.rule)
            .font(ty::SMALL)
            .color(if s.prefs.problem.is_some() {
                p.warn
            } else {
                p.ink3
            })
            .wrap(),
        )
}

pub fn view(s: &Studio, _cx: &mut Cx<Studio>) -> El {
    let p = pal();
    let (intro, parts) = match s.settings_page {
        Page::Appearance => (t!("settings.pages.appearance.intro"), appearance_page(s, p)),
        Page::Library => (t!("settings.pages.library.intro"), library_page(s, p)),
        Page::Labels => (t!("settings.pages.labels.intro"), labels_page(s, p)),
        Page::Workspace => (t!("settings.pages.workspace.intro"), workspace_page(s, p)),
        Page::Features => (t!("settings.pages.features.intro"), features_page(s, p)),
        Page::Files => (t!("settings.pages.files.intro"), files_page(s, p)),
        Page::Printing => (t!("settings.pages.printing.intro"), printing_page(s, p)),
        Page::Models => (t!("settings.pages.models.intro"), models_page(s, p)),
        Page::About => (t!("settings.pages.about.intro"), about_page(s, p)),
    };
    let mut body = col()
        .key("settings-content")
        .w_full()
        .max_w(800.0)
        .pl(PAGE_PAD_L)
        .pr(40.0)
        .pt(40.0)
        .pb(80.0)
        .gap(32.0)
        .child(
            col()
                .key("page-head")
                .gap(10.0)
                .pb(6.0)
                .child(
                    text(page_title(s.settings_page))
                        .key("title")
                        .role("heading")
                        .font(ty::HERO)
                        .color(p.ink),
                )
                .child(
                    text(intro)
                        .key("intro")
                        .font(ty::LEDE)
                        .color(p.ink2)
                        .max_w(640.0)
                        .wrap(),
                ),
        );
    if let Some(problem) = &s.prefs.problem {
        let mut warning = col()
            .key("prefs-warning")
            .gap(8.0)
            .items_start()
            .child(note(p, "settings-problem", problem, Some(Tone::Warn)));
        if s.prefs.needs_replacement() {
            warning = warning.child(button(
                p,
                "replace-settings",
                t!("prefs.replace"),
                Kind::Secondary,
                true,
                |s: &mut Studio, _| s.prefs.replace_unreadable(),
            ));
        }
        body = body.child(warning);
    }
    // Settings sit apart in space, not between rules.
    let mut list = col().key("settings-list").w_full().gap(32.0);
    for part in parts {
        list = list.child(part);
    }
    body = body.child(list);
    col()
        .key("settings-root")
        .w_full()
        .h_full()
        .fill(p.chrome)
        .on_key(|s: &mut Studio, ev: &KeyEvent, _: &mut Tx| {
            if ev.key == Key::Escape && s.prompt.is_none() {
                s.close_settings();
                true
            } else {
                false
            }
        })
        .child(
            row()
                .key("settings-shell")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(
                    col()
                        .key("nav-slot")
                        .h_full()
                        .pl(FLOAT_GAP)
                        .py(FLOAT_GAP)
                        .child(nav(s, p)),
                )
                .child(el().key("nav-gap").w(NAV_GAP).a11y_hidden())
                .child(
                    col()
                        .key("settings-scroll")
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .scroll(ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(body),
                ),
        )
}
