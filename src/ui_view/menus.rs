//! The ⋯ menus, drawn in the window because Linux has no native pop-up menus. Arrow keys move,
//! Enter chooses, Escape or a click outside closes them and returns focus to their button.

use super::*;

pub(crate) type Pick = Box<dyn Fn(&mut Studio, &mut Tx)>;

/// One choice in a ⋯ menu.
pub(crate) struct Item {
    key: std::borrow::Cow<'static, str>,
    label: String,
    hint: String,
    glyph: Option<&'static rune::Icon>,
    enabled: bool,
    checked: Option<bool>,
    danger: bool,
    /// Starts a new group of choices, with space above it.
    group: bool,
    pick: Pick,
}

impl Item {
    pub(crate) fn new(
        key: impl Into<std::borrow::Cow<'static, str>>,
        label: impl Into<String>,
        enabled: bool,
        pick: Pick,
    ) -> Item {
        Item {
            key: key.into(),
            label: label.into(),
            hint: String::new(),
            glyph: None,
            enabled,
            danger: false,
            checked: None,
            group: false,
            pick,
        }
    }
    /// Starts a new group of choices, set apart by space rather than a rule.
    pub(crate) fn group(mut self) -> Item {
        self.group = true;
        self
    }
    pub(crate) fn hint(mut self, hint: impl Into<String>) -> Item {
        self.hint = hint.into();
        self
    }
    pub(crate) fn checked(mut self, selected: bool) -> Self {
        self.checked = Some(selected);
        self
    }
    pub(crate) fn icon(mut self, glyph: &'static rune::Icon) -> Self {
        self.glyph = Some(glyph);
        self
    }
    pub(crate) fn danger(mut self) -> Item {
        self.danger = true;
        self
    }
}

/// Where keyboard focus goes when a menu opens: its first enabled item, or the menu itself
/// (`menu`, its key) when every item is disabled, so arrow keys and Escape reach the menu
/// rather than staying on the button that opened it.
pub(crate) fn first_enabled(items: &[Item], menu: &'static str) -> String {
    items
        .iter()
        .find(|it| it.enabled)
        .map_or(menu, |it| &it.key)
        .to_owned()
}

/// The document menu's first focus, for the button that opens it.
pub(super) fn document_focus(s: &Studio) -> String {
    first_enabled(&document_items(s), DOCUMENT_MENU)
}

/// The variant menu's first focus, for the button that opens it.
pub(super) fn variant_focus(s: &Studio) -> String {
    first_enabled(&variant_items(s), VARIANT_MENU)
}

const DOCUMENT_MENU: &str = "document-menu";
const VARIANT_MENU: &str = "variant-menu";

fn item(p: Pal, it: Item, close: fn(&mut Studio)) -> El {
    let Item {
        key,
        label,
        hint,
        glyph,
        enabled,
        danger,
        checked,
        group,
        pick,
    } = it;
    let ink = match (enabled, danger) {
        (false, _) => p.ink_off,
        (true, true) => p.bad,
        (true, false) => p.ink,
    };
    let mut r = row()
        .key(key)
        .role("menuitem")
        .label(label.clone())
        .w_full()
        .h(CONTROL_H)
        .px(10.0)
        .gap(16.0)
        .center_y()
        .radius(R_CONTROL);
    if let Some(selected) = checked {
        r = r.role("menuitemradio").checked(selected);
        if !selected && !hint.is_empty() {
            r = r.label(format!("{label}. {hint}"));
        }
    }
    if group {
        r = r.mt(6.0);
    }
    if let Some(g) = glyph {
        r = r.gap(8.).child(icon(g, 16.).color(p.ink2).a11y_hidden());
    }
    r = r.child(
        text(label)
            .key("text")
            .font(ty::BODY)
            .color(ink)
            .grow(1.0)
            .min_w(0.0)
            .truncate()
            .a11y_hidden(),
    );
    if !hint.is_empty() {
        r = r.child(
            text(hint)
                .key("hint")
                .font(ty::SMALL)
                .color(if enabled { p.ink3 } else { p.ink_off })
                .a11y_hidden(),
        );
    }
    if enabled {
        r.focusable(true)
            .focus_ring(2.0, 0.0, p.accent)
            .hover(p.hover)
            .press(p.press)
            .cursor(Cursor::Pointer)
            .on_press_tx(move |s: &mut Studio, tx| {
                close(s);
                pick(s, tx);
            })
    } else {
        r.disabled(true)
    }
}

fn document_items(s: &Studio) -> Vec<Item> {
    let busy = s.job.is_some();
    let unlinked = s.doc_id.is_none() && s.path.is_some();
    let project = s.doc_group().map_or_else(
        || t!("menu.document.quick_label").to_string(),
        |g| g.name.clone(),
    );
    vec![
        Item::new(
            "save-as",
            t!("menu.document.save_as"),
            !busy,
            Box::new(|s, tx| s.save_as(tx, AfterSave::Nothing)),
        )
        .hint(shortcut("Shift+S")),
        Item::new(
            "duplicate-project",
            t!("menu.document.duplicate"),
            !busy,
            Box::new(|s, tx| s.request(Action::Duplicate, tx)),
        ),
        Item::new(
            "rename-design",
            t!("menu.document.rename"),
            !busy,
            Box::new(|s, tx| {
                s.tab = Tab::Artwork;
                s.layer_panel = false;
                s.master_inspector = true;
                tx.focus_when_shown("field-title", true);
            }),
        ),
        Item::new(
            "show-in-folder",
            t!("menu.document.show_in_folder"),
            s.path.is_some(),
            Box::new(|s, _| {
                if let Some(path) = s.path.clone() {
                    crate::desktop::reveal(s, &path);
                }
            }),
        ),
        Item::new(
            "export-png",
            t!("menu.document.export_png"),
            s.export_source().is_ok(),
            Box::new(|s, tx| s.export_png(tx)),
        )
        .hint(shortcut("E"))
        .group(),
        Item::new(
            "export-artwork",
            t!("menu.document.export_artwork"),
            !s.project.variants.is_empty(),
            Box::new(|s, tx| s.export_artwork(tx, false)),
        ),
        Item::new(
            "export-artwork-sheet",
            t!("menu.document.export_artwork_sheet"),
            !s.project.variants.is_empty(),
            Box::new(|s, tx| s.export_artwork(tx, true)),
        ),
        Item::new(
            "export-pages",
            t!("menu.document.export_pages"),
            true,
            Box::new(|s, _| s.export_pages_dialog(false)),
        ),
        Item::new(
            "design-sheet",
            t!("menu.document.design_sheet"),
            !s.project.variants.is_empty(),
            Box::new(|s, tx| s.proof_sheet_dialog(tx, false)),
        ),
        Item::new(
            "approved-sheet",
            t!("menu.document.approved_sheet"),
            !s.project.approvals.is_empty(),
            Box::new(|s, tx| s.proof_sheet_dialog(tx, true)),
        ),
        Item::new(
            "mast-file",
            if s.doc_group().is_some() {
                t!("menu.document.move_to_project")
            } else {
                t!("menu.document.choose_project")
            },
            !unlinked,
            Box::new(|s, tx| crate::library_view::open_assign(s, tx, crate::ui::Target::Current)),
        )
        .hint(project)
        .group(),
    ]
}

fn variant_items(s: &Studio) -> Vec<Item> {
    let busy = s.job.is_some();
    let count = s.project.variants.len();
    let index = s.selected;
    let approved = s.proof_approval.is_some();
    let mut items = vec![
        Item::new(
            "approve-variant",
            t!("menu.variant.approve"),
            !busy && !approved && s.proof_error.is_none(),
            Box::new(|s, tx| s.approve(tx)),
        )
        .hint(if approved {
            t!("menu.variant.approved").to_string()
        } else {
            shortcut("Enter")
        }),
        Item::new(
            "variant-up",
            t!("menu.variant.move_up"),
            !busy && index > 0,
            Box::new(|s, _| s.move_variant(true)),
        )
        .group(),
        Item::new(
            "variant-down",
            t!("menu.variant.move_down"),
            !busy && index + 1 < count,
            Box::new(|s, _| s.move_variant(false)),
        ),
        Item::new(
            "duplicate-variant",
            t!("menu.variant.duplicate"),
            !busy && count < peelwell::units::MAX_VARIANTS,
            Box::new(|s, tx| s.duplicate_variant(tx)),
        )
        .group(),
        Item::new(
            "remove-variant",
            if count > 1 {
                t!("menu.variant.remove")
            } else {
                t!("menu.variant.remove_last")
            },
            count > 1 && !busy,
            Box::new(move |s, _| s.prompt = Some(Prompt::RemoveVariant(index))),
        )
        .danger(),
    ];
    if let Some(v) = s.project.variants.get(index)
        && peelwell::fields::usage(&s.project.master, v, &peelwell::fields::Context::now(v))
            .is_ok_and(|usage| usage.serial)
    {
        // After Duplicate variant, with the other actions that make or restart variants.
        items.insert(
            4,
            Item::new(
                "variant-series",
                t!("menu.variant.new_series"),
                !busy && !s.has_invalid_fields(),
                Box::new(|s, _| s.open_series_choice()),
            ),
        );
    }
    items
}

/// The open menu and the scrim under it that closes it, both for the root.
pub(super) fn menu_layer(s: &Studio, p: Pal, menu: Menu, height: f32) -> [El; 2] {
    let close = |s: &mut Studio| s.menu = None;
    match menu {
        Menu::Layer(index) => crate::layer_view::layer_menu(s, index),
        Menu::AddArtwork => super::canvas_controls::add_menu(s, p),
        Menu::TableSize => super::canvas_controls::table_menu(s, p),
        Menu::Table(index) => crate::layer_view::table_menu(s, index),
        Menu::Zoom => super::canvas_controls::zoom_menu(s, p),
        Menu::GridStep => super::canvas_controls::grid_menu(s, p),
        Menu::Document => popup(
            p,
            Popup {
                key: DOCUMENT_MENU,
                opener: "mast-more".into(),
                label: t!("menu.document.label").into(),
                width: 260.0,
                close,
            },
            document_items(s),
        ),
        Menu::Variant => popup(
            p,
            Popup {
                key: VARIANT_MENU,
                opener: "variant-more".into(),
                label: t!("menu.variant.label").into(),
                width: 240.0,
                close,
            },
            variant_items(s),
        ),
        Menu::Printer | Menu::Calibration => super::press::printer_panel(s, p, height),
        Menu::ImportColumn(column) => crate::order_view::column_menu(s, p, column),
        Menu::QueueAdd => super::press::print_queue::pick_menu(s, p),
        Menu::DotCheck => super::dot_check::list(s, p),
    }
}

/// Where a ⋯ menu hangs and how it closes.
pub(crate) struct Popup {
    pub key: &'static str,
    /// The button that opened it: the menu hangs under it and focus returns to it.
    pub opener: String,
    pub label: String,
    pub width: f32,
    pub close: fn(&mut Studio),
}

/// A ⋯ menu under its button, and the scrim that closes it on a click outside.
pub(crate) fn popup(p: Pal, spec: Popup, items: Vec<Item>) -> [El; 2] {
    popup_at(p, spec, items, None)
}

/// [`popup`], or with `at` (a point in window points) a context menu opened there by a
/// right-click, the Menu key or Shift+F10. Focus still returns to `opener` when it closes.
pub(crate) fn popup_at(p: Pal, spec: Popup, items: Vec<Item>, at: Option<[f32; 2]>) -> [El; 2] {
    let Popup {
        key,
        opener,
        label,
        width,
        close,
    } = spec;
    let back = opener.clone();
    // With nothing to choose, the menu itself takes focus so Escape still closes it.
    let none_enabled = !items.iter().any(|it| it.enabled);
    let point = format!("{key}-point");
    let (anchor, align) = match at {
        Some(_) => (point.clone(), Align::Start),
        None => (opener, Align::End),
    };
    let mut list = col()
        .key(key)
        .role("menu")
        .label(label)
        .anchored(
            anchor,
            Side::Bottom,
            align,
            if at.is_some() { 2.0 } else { 6.0 },
        )
        .w(width)
        .padding(6.0)
        .gap(2.0)
        .radius(R_ROW + 2.0)
        .fill(p.popover)
        .border(1.0, p.rule)
        .float()
        .focus_group()
        .on_key(move |s: &mut Studio, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                close(s);
                tx.focus(back.clone(), true);
                true
            } else {
                false
            }
        });
    if items.len() > 12 {
        list = list.max_h(432.).scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    }
    if none_enabled {
        list = list.focusable(true);
    }
    for it in items {
        list = list.child(item(p, it, close));
    }
    let mut scrim = menu_scrim(close);
    if let Some([x, y]) = at {
        scrim = scrim.child(el().key(point).absolute(x, y).size(1.0, 1.0));
    }
    [scrim, list]
}

/// Dismiss a menu from either mouse button outside it.
pub(super) fn menu_scrim(close: fn(&mut Studio)) -> El {
    el().key("menu-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .a11y_hidden()
        .on_press(close)
        .on_secondary_press(move |s: &mut Studio, _, _| close(s))
}
