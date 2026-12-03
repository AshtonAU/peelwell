//! The top bar: the app mark and the document's breadcrumb and save state on the left, the
//! workspace tabs in the middle, and search, the document menu and the one committing action
//! on the right.

use super::*;

fn crumb_button(
    p: Pal,
    key: &str,
    words: &str,
    enabled: bool,
    f: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    let b = row()
        .key(key)
        .role("button")
        .h(CONTROL_H)
        .px(6.0)
        .center_y()
        .radius(R_CONTROL)
        .shrink()
        .min_w(0.0)
        .child(
            text(words)
                .key("text")
                .font(ty::CRUMB)
                .color(if enabled { p.mast_ink2 } else { p.ink_off })
                .truncate()
                .a11y_hidden(),
        );
    if enabled {
        b.focusable(true)
            .focus_ring(2.0, 2.0, p.accent)
            .hover(p.mast_hover)
            .press(p.mast_press)
            .cursor(Cursor::Pointer)
            .on_press_tx(f)
    } else {
        b.disabled(true)
    }
}

/// Roughly how much width the breadcrumb's words need: the mark, the project crumb, the
/// design's name and the save state.
fn breadcrumb_words(s: &Studio, state: &str) -> f32 {
    let crumb = match s.doc_group() {
        Some(g) => g.name.as_str(),
        None => t!("masthead.quick_label.text"),
    };
    use crate::ui_widgets::rough_width;
    100.0 + rough_width(crumb, 6.6) + rough_width(&s.project.title, 7.6) + rough_width(state, 6.2)
}

/// The left of the bar. It shares the bar's spare width with the actions, so the tabs sit in
/// the middle, but never takes less than its words need while `room` allows: a longer language
/// moves the tabs over rather than cutting the names short.
fn breadcrumb(s: &Studio, p: Pal, room: f32) -> El {
    let (state, dot) = if s.has_invalid_fields() {
        (t!("masthead.save_state.not_applied"), p.bad)
    } else if s.dirty() || s.path.is_none() {
        (t!("masthead.save_state.unsaved"), p.warn)
    } else {
        (t!("masthead.save_state.saved"), p.ok)
    };
    // The project crumb opens its overview; an unfiled design offers to file it.
    let project = match s.doc_group() {
        Some(g) => crumb_button(p, "mast-project", &g.name, true, |s: &mut Studio, _| {
            s.show_library()
        })
        .label(t!("masthead.project.label", name = g.name))
        .help(t!("masthead.project.help")),
        None => crumb_button(
            p,
            "mast-project",
            t!("masthead.quick_label.text"),
            s.doc_id.is_some() || s.path.is_none(),
            |s: &mut Studio, tx| {
                crate::library_view::open_assign(s, tx, crate::ui::Target::Current)
            },
        )
        .label(t!("masthead.quick_label.label"))
        .help(t!("masthead.quick_label.help")),
    };
    row()
        .key("mast-left")
        .grow(1.0)
        .min_w(breadcrumb_words(s, state).min(room).max(0.0))
        .gap(4.0)
        .center_y()
        .child(
            row()
                .key("library")
                .role("button")
                .label(t!("masthead.library.label"))
                .help(t!("masthead.library.help", shortcut = shortcut("K")))
                .size(CONTROL_H + 4.0, CONTROL_H + 4.0)
                .mr(4.0)
                .center()
                .radius(R_CONTROL)
                .focusable(true)
                .focus_ring(2.0, 1.0, p.accent)
                .hover(p.mast_hover)
                .press(p.mast_press)
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut Studio| s.show_library())
                .child(icon(&icons::LOGO, 26.0).key("mark").a11y_hidden()),
        )
        .child(project)
        .child(
            text("/")
                .key("crumb")
                .font(ty::HEADLINE)
                .color(p.rule)
                .a11y_hidden(),
        )
        .child(
            text(s.project.title.clone())
                .key("title")
                .font(ty::DOC)
                .color(p.mast_ink)
                .truncate()
                .shrink()
                .min_w(0.0)
                .px(6.0),
        )
        .child(
            row()
                .key("save-state")
                .gap(6.0)
                .ml(2.0)
                .center_y()
                .child(
                    el().key("dot")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(dot)
                        .a11y_hidden(),
                )
                .child(
                    text(state)
                        .key("save-status")
                        .font(ty::SMALL)
                        .color(p.mast_ink2),
                ),
        )
}

fn tabs(s: &Studio, p: Pal) -> El {
    let f = s.features();
    let ready = s.ready_count();
    let awaiting = s.awaiting_count();
    let mut nav = row()
        .key("navigation")
        .role("tablist")
        .label(t!("masthead.tabs.label"))
        .h(CONTROL_H + 4.0)
        .padding(3.0)
        .gap(2.0)
        .radius(R_ROW)
        .fill(p.tint)
        .focus_group();
    for (key, label, tab) in [
        ("design", t!("masthead.tabs.design"), Tab::Artwork),
        ("order", t!("masthead.tabs.order"), Tab::Order),
        ("press", t!("masthead.tabs.press"), Tab::Press),
        ("history", t!("masthead.tabs.history"), Tab::History),
    ]
    .into_iter()
    .filter(|(_, _, tab)| match tab {
        Tab::Order => f.order,
        Tab::History => f.history,
        _ => true,
    }) {
        let on = tab == s.tab;
        let badge = (tab == Tab::Press && ready > 0).then_some(ready);
        let mut item = row()
            .key(key)
            .role("tab")
            .label({
                // The tab's name and its independent counts, as a list of facts.
                let mut words = vec![label.to_string()];
                if let Some(n) = badge {
                    words.push(tn!("masthead.tabs.ready", n));
                }
                if tab == Tab::Press && awaiting > 0 {
                    words.push(tn!("masthead.tabs.to_count", awaiting));
                }
                words.join(", ")
            })
            .checked(on)
            .focus_selected(on)
            .focusable(true)
            .focus_ring(2.0, 1.0, p.accent)
            .h_full()
            .px(14.0)
            .gap(6.0)
            .center()
            .radius(R_CONTROL - 1.0)
            .cursor(Cursor::Pointer)
            .on_press_tx(move |s: &mut Studio, tx| {
                if tab == Tab::Order {
                    // The named approval and its frozen dots appear together on the first frame.
                    tx.instant();
                }
                s.open_tab(tab);
            })
            .child(
                text(label)
                    .key("text")
                    .font(ty::BUTTON)
                    .color(if on { p.ink } else { p.ink2 })
                    .a11y_hidden(),
            );
        if let Some(n) = badge {
            item = item.child(
                text(crate::i18n::count(n))
                    .key("badge")
                    .font(ty::COUNT)
                    .color(p.accent)
                    .a11y_hidden(),
            );
        }
        item = if on {
            item.fill(p.segment).raised()
        } else {
            item.hover(p.hover).press(p.press)
        };
        nav = nav.child(item);
    }
    nav
}

/// The search affordance: the library's search, as Ctrl+K opens it.
fn search(p: Pal, roomy: bool) -> El {
    let open = |s: &mut Studio, tx: &mut Tx| {
        s.show_library();
        tx.focus("library-query", true);
    };
    let b = row()
        .key("mast-search")
        .role("button")
        .label(t!("masthead.search.label"))
        .help(t!("masthead.search.help", shortcut = shortcut("K")))
        .h(CONTROL_H)
        .radius(R_CONTROL)
        .fill(p.tint)
        .focusable(true)
        .focus_ring(2.0, 2.0, p.accent)
        .hover(p.hover)
        .press(p.press)
        .cursor(Cursor::Pointer)
        .on_press_tx(open)
        .child(
            icon(&icons::SEARCH, 16.0)
                .key("icon")
                .color(p.ink2)
                .a11y_hidden(),
        );
    if !roomy {
        return b.w(CONTROL_H).center();
    }
    b.w(200.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .child(
            text(t!("common.search"))
                .key("text")
                .font(ty::BUTTON)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(spacer())
        .child(
            text(shortcut("K"))
                .key("keys")
                .font(ty::COUNT)
                .color(p.ink2)
                .a11y_hidden(),
        )
}

/// The one committing action for the selected variant: approve its proof, or print from the
/// approval it already has.
fn primary(s: &Studio, p: Pal) -> Option<El> {
    let v = s.project.variants.get(s.selected)?;
    // Order supplies its own primary action for the complete order.
    if !s.selected_variant_shown()
        || s.tab == Tab::Order
        || (s.tab == Tab::Artwork && s.proof_approval.is_some())
    {
        return None;
    }
    if s.project.numbering_choice_required(s.selected) == Ok(true) {
        return Some(
            icon_text_button(
                p,
                "start-series",
                None,
                t!("masthead.primary.new_series"),
                Kind::Primary,
                s.job.is_none() && !s.has_invalid_fields(),
                |s, _| s.open_series_choice(),
            )
            .help(t!("masthead.primary.new_series_help")),
        );
    }
    Some(match s.proof_approval {
        Some(id) => icon_text_button(
            p,
            "mast-to-press",
            None,
            t!("masthead.primary.open_in_press"),
            Kind::Primary,
            true,
            move |s: &mut Studio, _| {
                s.select_approval(id);
                s.open_tab(Tab::Press);
            },
        )
        .help(t!(
            "masthead.primary.open_in_press_help",
            name = v.name,
            id = id
        )),
        None => {
            let unsaved = s.dirty() || s.path.is_none();
            let blocker = s.approval_blocker();
            icon_text_button(
                p,
                "approve",
                Some(&icons::CHECK),
                if blocker.is_some() {
                    t!("masthead.primary.approval_blocked")
                } else if unsaved {
                    t!("masthead.primary.save_and_approve")
                } else {
                    t!("masthead.primary.approve")
                },
                Kind::Primary,
                s.proof_error.is_none() && s.job.is_none() && blocker.is_none(),
                |s: &mut Studio, tx| s.approve(tx),
            )
            .help(blocker.unwrap_or_else(|| {
                t!(
                    "masthead.primary.approve_help",
                    name = v.name,
                    shortcut = shortcut("Enter")
                )
            }))
        }
    })
}

/// Press's printer chip: the printer Peelwell would print with and its state. It opens the
/// printer panel.
fn printer_chip(s: &Studio, p: Pal, roomy: bool) -> El {
    let (tone, name, detail) = crate::printer_view::chip_words(s);
    let open = s.menu == Some(Menu::Printer);
    let model = if s.printer.as_deref() == Some(crate::ui::VIRTUAL_PRINTER) {
        Some(s.job_model().name.to_string())
    } else {
        s.selected_printer()
            .and_then(|pr| pr.model())
            .map(|m| m.name.to_string())
    };
    let display_name = match s.printer.as_deref() {
        Some(crate::ui::printer::SIMULATED_USB) => t!("masthead.printer.usb_simulator"),
        Some(port) if peelwell::device::is_usb_port(port) => port.trim_start_matches("/dev/"),
        _ => &name,
    };
    let mut chip = row()
        .key("printer-chip")
        .role("button")
        .label(t!("masthead.printer.label", name = name, detail = detail))
        .help(t!("masthead.printer.help"))
        .expanded(open)
        .h(CONTROL_H)
        .max_w(if roomy { 280.0 } else { 220.0 })
        .min_w(0.0)
        .shrink()
        .pl(12.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .radius(R_CONTROL)
        .fill(p.panel)
        .float()
        .focusable(true)
        .focus_ring(2.0, 2.0, p.accent)
        .hover(p.hover)
        .press(p.press)
        .cursor(Cursor::Pointer)
        .on_press_tx(move |s: &mut Studio, tx| {
            if open {
                s.menu = None;
            } else {
                s.menu = Some(Menu::Printer);
                tx.focus(super::press::printer_panel_focus(s, false), true);
            }
        })
        .child(
            el().key("dot")
                .size(8.0, 8.0)
                .radius(4.0)
                .fill(crate::printer_view::tone_dot(p, tone))
                .a11y_hidden(),
        )
        .child(
            text(display_name)
                .key("name")
                .font(ty::BUTTON)
                .color(p.ink)
                .shrink()
                .min_w(0.0)
                .truncate()
                .a11y_hidden(),
        );
    if let Some(m) = model.filter(|m| !display_name.split_whitespace().any(|word| word == m)) {
        chip = chip.child(
            text(format!("· {m}"))
                .key("model")
                .font(ty::BUTTON)
                .color(p.ink2)
                .a11y_hidden(),
        );
    }
    chip.child(
        icon(&icons::CHEVRON_DOWN, 16.0)
            .key("chevron")
            .color(p.ink2)
            .a11y_hidden(),
    )
}

pub(super) fn masthead(s: &Studio, p: Pal, width: f32) -> El {
    use crate::ui_widgets::rough_width;
    let busy = s.job.is_some();
    // What the tabs and the actions leave the breadcrumb, roughly: each tab's words and
    // padding, the committing action, Save, search and the menu, and the bar's own gaps.
    let tab_words: f32 = [
        t!("masthead.tabs.design"),
        t!("masthead.tabs.order"),
        t!("masthead.tabs.press"),
        t!("masthead.tabs.history"),
    ]
    .iter()
    .map(|label| rough_width(label, 6.7) + 30.0)
    .sum();
    let action_words = 260.0 + if width >= 1360.0 { 140.0 } else { 0.0 };
    let room = width - tab_words - action_words - 80.0;
    let menu_open = s.menu == Some(Menu::Document);
    let mut right = row()
        .key("mast-actions")
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .center_y()
        .justify_end();
    if s.tab == Tab::Press {
        right = right.child(printer_chip(s, p, width >= 1360.0));
    }
    if let Some(primary) = primary(s, p) {
        right = right.child(primary);
    }
    if s.dirty() || s.path.is_none() {
        right = right.child(
            button(
                p,
                "save",
                t!("common.save"),
                Kind::Secondary,
                !busy,
                |s: &mut Studio, tx| s.save(tx, AfterSave::Nothing),
            )
            .help(shortcut("S")),
        );
    }
    right = right.child(search(p, width >= 1360.0)).child(
        icon_button(
            p,
            "mast-more",
            &icons::MORE,
            t!("masthead.more.label"),
            true,
            move |s: &mut Studio, tx| {
                if menu_open {
                    s.menu = None;
                } else {
                    s.menu = Some(Menu::Document);
                    tx.focus(document_focus(s), true);
                }
            },
        )
        .expanded(menu_open)
        .help(t!("masthead.more.help")),
    );
    row()
        .key("masthead")
        .role("toolbar")
        .label(t!("masthead.toolbar"))
        .w_full()
        .h(MAST_H)
        .pl(16.0)
        .pr(FLOAT_GAP)
        .gap(16.0)
        .center_y()
        .child(breadcrumb(s, p, room))
        .child(tabs(s, p))
        .child(right)
}
