//! The font picker: a field showing the chosen family in its own face, and under it a
//! searchable list with the bundled families first and the installed ones after, each name
//! drawn in its own face. The Design inspector uses it for the built-in layout and for text layers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use peelwell::fonts::{self, FamilyInfo};
use rune::{
    Align, Color, Cursor, El, Family, Key, KeyEvent, ScrollSpec, Side, TextEdit, TextStyle, Tx,
    col, el, icon, row, text, text_input,
};

use crate::ui_theme::{self as theme, Elevation, pal, ty};

/// How many installed families the list draws at once; searching reaches the rest.
const INSTALLED_SHOWN: usize = 60;

/// The picker's state: whether its list is open, the search, and the installed families,
/// read once when the list first opens.
pub struct Picker {
    pub open: bool,
    pub query: TextEdit,
    installed: Option<Vec<FamilyInfo>>,
}

impl Default for Picker {
    fn default() -> Self {
        Picker {
            open: false,
            query: TextEdit::new(""),
            installed: None,
        }
    }
}

impl Picker {
    pub fn show(&mut self) {
        self.open = true;
        self.query = TextEdit::new("");
        if self.installed.is_none() {
            self.installed = Some(fonts::installed());
        }
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// A family name the text system can keep: styles name families by `&'static str`, so each
/// name is kept once for the life of the window.
fn intern(name: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(kept) = names.get(name) {
        return kept;
    }
    let kept: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(name.to_string(), kept);
    kept
}

/// The family a stored name draws in: the default family for an empty name.
pub fn shown_family(stored: &str) -> &str {
    if stored.trim().is_empty() {
        fonts::DEFAULT_FAMILY
    } else {
        stored
    }
}

/// Interface text set in `family` itself, so a name previews its own face.
pub fn face_style(family: &str, size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).family(Family::Named(intern(shown_family(family))))
}

/// What the trailing lane says about a family: a bundled family's kind, or how many weights
/// an installed one has.
fn describe(f: &FamilyInfo) -> String {
    match f.category {
        Some(c) => crate::i18n::names::font_category(c).to_string(),
        None => tn!("font_picker.weights", f.weights.len()),
    }
}

/// The field that opens the list: a label over a box showing `family` in its own face. A
/// family that isn't here says so under the box.
pub fn field<S: 'static>(key: &str, label: &str, family: &str, open: fn(&mut S, &mut Tx)) -> El {
    let p = pal();
    let name = shown_family(family).to_string();
    let missing = !fonts::available(family);
    let boxed = row()
        .key(key)
        .role("button")
        .label(t!("font_picker.field_label", label = label, name = name))
        .focusable(true)
        .focus_ring(1.5, 0.0, p.accent)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press(p.press)
        .w_full()
        .h(theme::FIELD_H)
        .pl(12.0)
        .pr(8.0)
        .gap(6.0)
        .center_y()
        .radius(theme::R_CONTROL)
        .fill(p.field)
        .border(1.0, if missing { p.warn } else { p.field_line })
        .on_press_tx(open)
        .child(
            text(name.clone())
                .key("name")
                .font(face_style(&name, 18.0, 400.0))
                .color(p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        )
        .child(
            icon(&theme::icons::CHEVRON_DOWN, 16.0)
                .key("chevron")
                .color(p.ink2)
                .a11y_hidden(),
        );
    let mut c = col()
        .key(format!("{key}-group"))
        .w_full()
        .gap(6.0)
        .child(
            text(label)
                .key("label")
                .font(ty::SMALL)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(boxed);
    if missing {
        c = c.child(
            text(t!("font_picker.missing", family = fonts::DEFAULT_FAMILY))
                .key("missing")
                .role("status")
                .font(ty::SMALL)
                .color(p.warn)
                .wrap(),
        );
    }
    c
}

fn group_label(key: &str, words: &str, count: Option<usize>) -> El {
    let p = pal();
    let mut r = row().key(key).h(24.0).px(12.0).gap(8.0).center_y().child(
        text(words)
            .font(ty::OVERLINE)
            .text_case(rune::TextCase::Uppercase)
            .color(p.ink2),
    );
    if let Some(n) = count {
        r = r.child(text(crate::i18n::count(n)).font(ty::COUNT).color(p.ink3));
    }
    r
}

/// The open list under the field `opener`, and the scrim that closes it on a click outside.
/// `access` reaches the picker in state; `choose` applies the family picked.
pub fn menu<S: 'static>(
    opener: &str,
    picker: &Picker,
    current: &str,
    access: fn(&mut S) -> &mut Picker,
    choose: fn(&mut S, &str),
) -> [El; 2] {
    let p = pal();
    let query = picker.query.text.trim().to_lowercase();
    let matches = |f: &&FamilyInfo| query.is_empty() || f.name.to_lowercase().contains(&query);
    let current = shown_family(current).to_string();
    let back = opener.to_string();
    let option = |index: usize, f: &FamilyInfo| -> El {
        let selected = f.name.eq_ignore_ascii_case(&current);
        let name = f.name.clone();
        let back = back.clone();
        // Fixed lanes: the name in its own face, what kind it is, and the check.
        let check = el().key("check").size(16.0, 16.0).center();
        let check = if selected {
            check.child(
                icon(&theme::icons::CHECK, 16.0)
                    .color(p.accent)
                    .a11y_hidden(),
            )
        } else {
            check
        };
        row()
            .key(format!("font-{index}"))
            .role("option")
            .label(t!(
                "font_picker.option_label",
                name = f.name,
                kind = describe(f)
            ))
            .checked(selected)
            .focusable(true)
            .focus_ring(2.0, 0.0, p.accent)
            .cursor(Cursor::Pointer)
            .hover(p.hover)
            .press(p.press)
            .w_full()
            .h(40.0)
            .px(12.0)
            .gap(12.0)
            .center_y()
            .radius(theme::R_CONTROL)
            .fill(if selected {
                p.select
            } else {
                Color::TRANSPARENT
            })
            .on_press_tx(move |s: &mut S, tx: &mut Tx| {
                choose(s, &name);
                access(s).close();
                tx.focus(back.clone(), true);
            })
            .child(
                text(f.name.clone())
                    .key("name")
                    .font(face_style(&f.name, 18.0, 400.0))
                    .color(p.ink)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden(),
            )
            .child(
                text(describe(f))
                    .key("kind")
                    .font(ty::SMALL)
                    .color(p.ink3)
                    .w(80.0)
                    .truncate()
                    .a11y_hidden(),
            )
            .child(check)
    };
    let mut list = col().key("font-list").w_full().gap(4.0);
    let bundled = fonts::bundled();
    let shown: Vec<&FamilyInfo> = bundled.iter().filter(matches).collect();
    if !shown.is_empty() {
        list = list.child(group_label(
            "bundled-label",
            t!("font_picker.bundled"),
            None,
        ));
        for (i, f) in shown.into_iter().enumerate() {
            list = list.child(option(i, f));
        }
    }
    let installed = picker.installed.as_deref().unwrap_or_default();
    let found: Vec<&FamilyInfo> = installed.iter().filter(matches).collect();
    if !found.is_empty() {
        list = list.child(group_label(
            "installed-label",
            t!("font_picker.installed"),
            Some(found.len()),
        ));
        for (i, f) in found.iter().take(INSTALLED_SHOWN).enumerate() {
            list = list.child(option(1000 + i, f));
        }
        if found.len() > INSTALLED_SHOWN {
            list = list.child(
                text(tn!("font_picker.more", found.len() - INSTALLED_SHOWN))
                    .key("more")
                    .font(ty::SMALL)
                    .color(p.ink3)
                    .px(12.0)
                    .py(8.0),
            );
        }
    } else if installed.is_empty() && query.is_empty() {
        list = list.child(
            text(t!("font_picker.none_installed"))
                .key("none-installed")
                .font(ty::SMALL)
                .color(p.ink3)
                .px(12.0)
                .py(8.0),
        );
    }
    if !query.is_empty() && list_is_empty(&bundled, installed, &query) {
        list = list.child(
            text(t!("font_picker.no_match", query = picker.query.text.trim()))
                .key("no-match")
                .font(ty::BODY)
                .color(p.ink2)
                .px(12.0)
                .py(12.0),
        );
    }
    let close_back = opener.to_string();
    let search = row()
        .key("font-search-box")
        .w_full()
        .h(theme::FIELD_H)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .radius(theme::R_CONTROL)
        .fill(p.tint)
        .focus_within_ring(1.5, 0.0, p.accent)
        .child(
            icon(&theme::icons::SEARCH, 16.0)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(
            text_input(&picker.query, ty::FIELD)
                .key("font-search")
                .label(t!("font_picker.search"))
                .single_line()
                .placeholder(t!("font_picker.search"), p.ink3)
                .color(p.ink)
                .caret(p.accent, p.accent.alpha(0.24))
                .grow(1.0)
                .min_w(0.0)
                .on_edit(move |s: &mut S| &mut access(s).query),
        );
    let popover = col()
        .key("font-menu")
        .role("listbox")
        .label(t!("font_picker.list_label"))
        // Beside the field, over the desk, so the controls around it stay in view.
        .anchored_fit(opener, Side::Left, Align::Start, 12.0)
        .w(360.0)
        .max_h(480.0)
        .padding(8.0)
        .gap(6.0)
        .radius(theme::R_ROW + 2.0)
        .fill(p.popover)
        .border(1.0, p.rule)
        .float()
        .focus_group()
        .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                access(s).close();
                tx.focus(close_back.clone(), true);
                true
            } else {
                false
            }
        })
        .child(search)
        .child(
            list.scroll(ScrollSpec {
                stick_bottom: false,
            })
            .shrink()
            .min_h(0.0),
        );
    let scrim = el()
        .key("font-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .a11y_hidden()
        .on_press(move |s: &mut S| access(s).close());
    [scrim, popover]
}

fn list_is_empty(bundled: &[FamilyInfo], installed: &[FamilyInfo], query: &str) -> bool {
    !bundled
        .iter()
        .chain(installed)
        .any(|f| f.name.to_lowercase().contains(query))
}
