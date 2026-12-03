//! The artwork stack, front to back. Group headings are a view over stored membership.
use super::*;
use crate::ui::Menu;
use crate::ui_theme::icons;
use crate::ui_view::menus::{Item, Popup, first_enabled};
use crate::ui_widgets::{Kind, Segment, button, segmented};
use rune::{Icon, Key, Phase, ScrollSpec, icon, spacer};
use std::collections::BTreeMap;
use std::rc::Rc;

pub(crate) fn scope_switch(s: &Studio) -> El {
    row().w_full().px(12.).pt(12.).child(
        segmented(
            pal(),
            "rail-scope",
            t!("layers.scope.label"),
            "tab",
            vec![
                Segment {
                    key: "back-variants",
                    label: t!("layers.scope.variants").into(),
                    selected: !s.layer_panel,
                    on: Box::new(|s| {
                        s.layer_panel = false;
                        s.canvas.selected.clear();
                        s.canvas.inline = None;
                        s.properties.fonts.close();
                        s.sync_layer_fields();
                    }),
                },
                Segment {
                    key: "show-layers",
                    label: t!("layers.scope.layers").into(),
                    selected: s.layer_panel,
                    on: Box::new(Studio::open_layers),
                },
            ],
        )
        .grow(1.),
    )
}

#[derive(Clone, Copy)]
enum ListRow {
    Group(u32),
    Layer(usize),
}

impl ListRow {
    fn key(self) -> String {
        match self {
            Self::Group(id) => format!("group-{id}"),
            Self::Layer(i) => format!("layer-{i}"),
        }
    }
}

fn rows(s: &Studio) -> Vec<ListRow> {
    let layers = &s.project.master.layers;
    let mut groups = BTreeMap::<u32, Vec<usize>>::new();
    for (i, layer) in layers.iter().enumerate().rev() {
        if let Some(id) = layer.group {
            groups.entry(id).or_default().push(i);
        }
    }
    let mut rows = Vec::with_capacity(layers.len() + groups.len());
    for (i, layer) in layers.iter().enumerate().rev() {
        match layer.group {
            None => rows.push(ListRow::Layer(i)),
            Some(id) => {
                if let Some(children) = groups.remove(&id) {
                    rows.push(ListRow::Group(id));
                    if !s.properties.collapsed.contains(&id) {
                        rows.extend(children.into_iter().map(ListRow::Layer));
                    }
                }
            }
        }
    }
    rows
}

fn navigate(
    s: &mut Studio,
    visible: &[ListRow],
    pos: usize,
    ev: &rune::KeyEvent,
    tx: &mut Tx,
) -> bool {
    if ev.mods.alt || !matches!(ev.key, Key::Up | Key::Down) {
        return false;
    }
    let n = if ev.key == Key::Up {
        pos.saturating_sub(1)
    } else {
        (pos + 1).min(visible.len() - 1)
    };
    if let ListRow::Layer(i) = visible[n] {
        s.pick_row(i, ev.mods.shift);
    }
    tx.focus(visible[n].key(), true);
    tx.scroll_into_view(visible[n].key());
    true
}

pub(crate) fn palette(s: &Studio, width: f32) -> El {
    let p = pal();
    let layers = &s.project.master.layers;
    let template = s.project.master.built_in_layout();
    let header = row()
        .w_full()
        .px(16.)
        .center_y()
        .gap(8.)
        .child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("layers.header.artwork"),
        ))
        .child(
            text(crate::i18n::count(
                layers.len() + if template { 4 } else { 0 },
            ))
            .font(ty::COUNT)
            .color(p.ink2),
        )
        .child(spacer())
        .child(crate::ui_view::canvas_controls::add_button(s));
    let mut list = col()
        .key("layer-list")
        .role("list")
        .label(t!("layers.list.label"))
        .w_full()
        .px(8.);
    if layers.is_empty() && template {
        list = list.child(rail_row(
            "add-text",
            &icons::PLUS,
            t!("layers.add_text"),
            None,
            false,
            s.job.is_none(),
            |s, tx| {
                s.add_artwork("Text");
                if let Some(i) = s.layer_index() {
                    tx.focus_when_shown(format!("layer-{i}"), true);
                }
            },
        ));
    }
    if layers.is_empty() && !template {
        list = list.child(
            col()
                .w_full()
                .px(8.)
                .py(16.)
                .gap(8.)
                .child(
                    text(t!("layers.empty.title"))
                        .font(ty::ROW_TITLE)
                        .color(p.ink),
                )
                .child(
                    text(t!("layers.empty.detail"))
                        .font(ty::META)
                        .color(p.ink2)
                        .wrap(),
                )
                .child(row().pt(8.).child(button(
                    p,
                    "add-text",
                    t!("layers.add_text"),
                    Kind::Primary,
                    s.job.is_none(),
                    |s, tx| {
                        s.add_artwork("Text");
                        if let Some(i) = s.layer_index() {
                            tx.focus_when_shown(format!("layer-{i}"), true);
                        }
                    },
                ))),
        );
    }
    let visible = Rc::new(rows(s));
    for (position, entry) in visible.iter().copied().enumerate() {
        let node = match entry {
            ListRow::Group(id) => {
                let collapsed = s.properties.collapsed.contains(&id);
                let visible = visible.clone();
                row()
                    .key(entry.key())
                    .role("button")
                    .label(if collapsed {
                        t!("layers.group.expand", id = id)
                    } else {
                        t!("layers.group.collapse", id = id)
                    })
                    .focusable(true)
                    .focus_ring(2., 0., p.accent)
                    .h(theme::FIELD_H)
                    .w_full()
                    .px(8.)
                    .gap(8.)
                    .center_y()
                    .radius(theme::R_ROW)
                    .hover(p.hover)
                    .cursor(Cursor::Pointer)
                    .child(
                        icon(
                            if collapsed {
                                &icons::CHEVRON
                            } else {
                                &icons::CHEVRON_DOWN
                            },
                            12.,
                        )
                        .color(p.ink2),
                    )
                    .child(icon(&icons::LAYER_GROUP, 16.).color(p.ink2))
                    .child(
                        text(t!("layers.group.title", id = id))
                            .font(ty::BUTTON_STRONG)
                            .color(p.ink),
                    )
                    .on_key(move |s: &mut Studio, ev, tx| match ev.key {
                        Key::Left => {
                            s.properties.collapsed.insert(id);
                            true
                        }
                        Key::Right => {
                            s.properties.collapsed.remove(&id);
                            true
                        }
                        _ => navigate(s, &visible, position, ev, tx),
                    })
                    .on_press(move |s: &mut Studio| {
                        if !s.properties.collapsed.remove(&id) {
                            s.properties.collapsed.insert(id);
                        }
                    })
            }
            ListRow::Layer(i) => layer_row(s, i, position, visible.clone()),
        };
        list = list.child(node);
    }
    // The built-in layout draws behind every placed layer, so it ends the front-to-back stack.
    if template {
        for field in peelwell::TemplateField::ALL {
            let scope = if matches!(
                field,
                peelwell::TemplateField::Name | peelwell::TemplateField::Detail
            ) {
                t!("layers.template.per_variant")
            } else {
                t!("layers.template.from_template")
            };
            let selected = s.canvas.template == Some(field) && s.canvas.selected.is_empty();
            list = list.child(rail_row(
                &format!("template-{}", field.label().to_ascii_lowercase()),
                &icons::LOCK,
                crate::i18n::names::template_field(field),
                Some(scope),
                selected,
                s.job.is_none(),
                move |s, tx| crate::canvas::select_template(s, field, false, tx),
            ));
        }
        list = list.child(rail_row(
            "convert-template",
            &icons::PENCIL,
            t!("layers.template.convert"),
            None,
            false,
            s.job.is_none(),
            |s, _| match s.project.master.convert_template() {
                Ok(()) => {
                    s.canvas.template = None;
                    s.select_layer(0);
                    s.touch();
                }
                Err(reason) => s.say(Tone::Warn, reason),
            },
        ));
    }
    // Objects the import couldn't convert stay listed, so each can be seen and removed.
    let unconverted = s.project.master.unconverted();
    for (i, object) in unconverted.iter().enumerate() {
        list = list.child(unsupported_row(
            i,
            object["type"].as_str().unwrap_or("?"),
            object,
            s.job.is_none(),
        ));
    }
    let mut panel = crate::ui_widgets::sheet("layers", pal())
        .key("layers-panel")
        .w(width)
        .h_full()
        .min_h(0.)
        .gap(12.)
        .child(scope_switch(s))
        .child(header)
        .child(
            col()
                .key("layer-scroll")
                .grow(1.)
                .w_full()
                .min_h(0.)
                .scroll_edge_fade(16.)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        );
    let mut footer = col().key("layers-footer").w_full().px(8.).pb(8.).gap(2.);
    if s.copied_artwork.is_some() {
        footer = footer.child(rail_row(
            "paste-artwork",
            &icons::PLUS,
            t!("layers.footer.paste"),
            None,
            false,
            true,
            |s, _| {
                if let Some(data) = s.copied_artwork.clone() {
                    s.paste_layers(&rune::ClipboardContent::new(data));
                }
            },
        ));
    }
    if s.project.master.unconverted().is_empty() {
        let shown = s.project.master.imported.is_none();
        footer = footer.child(rail_row(
            "background",
            if shown { &icons::EYE_OFF } else { &icons::EYE },
            if shown {
                t!("layers.footer.hide_template")
            } else {
                t!("layers.footer.show_template")
            },
            None,
            false,
            true,
            |s, _| {
                if let Err(reason) = s
                    .project
                    .master
                    .set_built_in_layout(!s.project.master.built_in_layout())
                {
                    return s.say(crate::ui::Tone::Bad, reason);
                }
                s.touch();
            },
        ));
    }
    panel = panel.child(footer);
    panel
}

fn lane(
    key: String,
    title: String,
    glyph: &'static Icon,
    active: bool,
    act: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    let p = pal();
    row()
        .key(key)
        .role("button")
        .label(title.clone())
        .help(title)
        .size(24., theme::CONTROL_H)
        .center()
        .radius(theme::R_CONTROL)
        .focusable(true)
        .focus_ring(2., 0., p.accent)
        .hover(p.hover)
        .cursor(Cursor::Pointer)
        .group_opacity(if active { 1. } else { 0. }, 1.)
        .child(
            icon(glyph, 16.)
                .color(if active { p.ink } else { p.ink2 })
                .a11y_hidden(),
        )
        .on_press_tx(act)
}

/// A row in the layer rail's lane, shaped like a layer row: a muted 16-point glyph in a fixed
/// slot, the title where layer names start, and an optional quiet note in the trailing lane.
/// The template's own parts, and actions on the stack, are rows rather than buttons so the
/// rail reads as one list.
fn rail_row(
    key: &str,
    glyph: &'static Icon,
    title: &str,
    note: Option<&str>,
    selected: bool,
    enabled: bool,
    act: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    let p = pal();
    let mut r = row()
        .key(key)
        .role("button")
        .label(match note {
            Some(n) => t!("layers.rail.with_note", title = title, note = n),
            None => title.to_string(),
        })
        .w_full()
        .h(theme::FIELD_H)
        .px(8.)
        .gap(8.)
        .center_y()
        .radius(theme::R_ROW)
        .child(
            icon(glyph, 16.)
                .key("icon")
                .color(if enabled { p.ink2 } else { p.ink_off })
                .a11y_hidden(),
        )
        .child(
            text(title)
                .key("title")
                .font(if selected {
                    ty::BUTTON_STRONG
                } else {
                    ty::BUTTON
                })
                .color(if enabled { p.ink } else { p.ink_off })
                .grow(1.)
                .min_w(0.)
                .truncate()
                .a11y_hidden(),
        );
    if let Some(n) = note {
        r = r.child(
            text(n)
                .key("note")
                .font(ty::SMALL)
                .color(p.ink3)
                .a11y_hidden(),
        );
    }
    if selected {
        r = r.fill(p.select).checked(true);
    }
    if !enabled {
        return r.disabled(true);
    }
    r.focusable(true)
        .focus_ring(2., 0., p.accent)
        .hover(p.hover)
        .press(p.press)
        .cursor(Cursor::Pointer)
        .on_press_tx(act)
}

/// An imported object that couldn't be converted: shown, never selectable, and removable.
fn unsupported_row(index: usize, kind: &str, object: &serde_json::Value, enabled: bool) -> El {
    let p = pal();
    let title = t!("layers.unsupported.title", kind = kind);
    row()
        .key(format!("unsupported-{index}"))
        .role("group")
        .label(title.clone())
        .help(
            format!(
                "{} {}",
                crate::i18n::names::import_reason(object),
                t!("layers.unsupported.help")
            )
            .trim()
            .to_owned(),
        )
        .w_full()
        .h(theme::FIELD_H)
        .pl(8.)
        .gap(8.)
        .center_y()
        .radius(theme::R_ROW)
        .child(
            icon(&icons::PENDING, 16.)
                .key("icon")
                .color(p.warn)
                .a11y_hidden(),
        )
        .child(
            text(title)
                .key("title")
                .font(ty::BUTTON)
                .color(p.ink2)
                .grow(1.)
                .min_w(0.)
                .truncate()
                .a11y_hidden(),
        )
        .child(crate::ui_widgets::icon_button(
            p,
            "remove",
            &icons::CLOSE,
            &t!("layers.unsupported.remove", kind = kind),
            enabled,
            move |s, _| s.remove_unconverted(Some(index)),
        ))
}

fn layer_row(s: &Studio, i: usize, pos: usize, visible: Rc<Vec<ListRow>>) -> El {
    let p = pal();
    let l = &s.project.master.layers[i];
    let (glyph, kind) = match l.kind {
        LayerKind::Text { .. } => (&icons::ART_TEXT, t!("layers.kind.text")),
        LayerKind::Code {
            code: CodeKind::Qr, ..
        } => (&icons::ART_QR, t!("layers.kind.qr")),
        LayerKind::Code { .. } => (&icons::ART_BARCODE, t!("layers.kind.barcode")),
        LayerKind::Shape { .. } => (&icons::ART_RECT, t!("layers.kind.shape")),
        // The format's own name.
        LayerKind::Svg { .. } => (&icons::ART_IMAGE, "SVG"),
        LayerKind::Table { .. } => (&icons::ART_TABLE, t!("layers.kind.table")),
        LayerKind::Image { .. } => (&icons::ART_IMAGE, t!("layers.kind.image")),
    };
    if s.properties.renaming == Some(i) {
        return row()
            .key(format!("rename-row-{i}"))
            .w_full()
            .h(theme::FIELD_H)
            .px(8.)
            .gap(8.)
            .center_y()
            .radius(theme::R_ROW)
            .fill(p.select)
            .child(icon(glyph, 16.).color(p.ink2))
            .child(
                text_input(&s.properties.name_draft, ty::FIELD)
                    .key("rename-layer-input")
                    .role("textbox")
                    .label(t!("layers.row.rename_label"))
                    .single_line()
                    .grow(1.)
                    .min_w(0.)
                    .h(theme::CONTROL_H)
                    .color(p.ink)
                    .caret(p.accent, p.accent.alpha(0.24))
                    .focus_ring(1.5, 0., p.accent)
                    .on_edit(|s: &mut Studio| &mut s.properties.name_draft)
                    .on_input_key(move |s: &mut Studio, ev, tx| match ev.key {
                        Key::Escape => {
                            s.properties.renaming = None;
                            tx.focus(format!("layer-{i}"), true);
                            true
                        }
                        Key::Enter => {
                            let name = s.properties.name_draft.text.trim();
                            if name.is_empty() {
                                s.say(Tone::Warn, t!("layers.row.name_required"));
                            } else if let Err(e) = peelwell::Layer::validate_name(name) {
                                s.say(Tone::Warn, e);
                            } else {
                                let layer = &mut s.project.master.layers[i];
                                if layer.name != name {
                                    layer.name = name.to_owned();
                                    s.finish_canvas_edit();
                                }
                                s.properties.renaming = None;
                                tx.focus(format!("layer-{i}"), true);
                            }
                            true
                        }
                        _ => false,
                    }),
            );
    }
    let selected = s.canvas.selected.contains(&i);
    let drag_rows = visible.clone();
    let face = row()
        .key(format!("layer-{i}"))
        .role("option")
        .label(match (l.hidden, l.locked) {
            (false, false) => t!("layers.row.label", name = l.name, kind = kind),
            (true, false) => t!("layers.row.label_hidden", name = l.name, kind = kind),
            (false, true) => t!("layers.row.label_locked", name = l.name, kind = kind),
            (true, true) => t!("layers.row.label_hidden_locked", name = l.name, kind = kind),
        })
        .checked(selected)
        .focusable(true)
        .focus_ring(2., 0., p.accent)
        .radius(theme::R_CONTROL)
        .grow(1.)
        .min_w(0.)
        .h_full()
        .center_y()
        .gap(8.)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 16.).color(p.ink2).a11y_hidden())
        .child(
            text(l.name.clone())
                .font(if selected {
                    ty::BUTTON_STRONG
                } else {
                    ty::BUTTON
                })
                .color(if l.hidden { p.ink2 } else { p.ink })
                .grow(1.)
                .min_w(0.)
                .truncate()
                .help_when_truncated(l.name.clone()),
        )
        .on_press_tx(move |s: &mut Studio, tx| {
            s.pick_row(i, tx.mods().shift || tx.mods().ctrl || tx.mods().cmd)
        })
        .on_double_press_tx(move |s: &mut Studio, tx| s.rename_row(i, tx))
        .on_secondary_press(move |s: &mut Studio, at, tx| {
            s.layer_context(i, [at.x, at.y], format!("layer-{i}"), tx)
        })
        .on_key(move |s: &mut Studio, ev, tx| {
            if ev.mods.shift && ev.key == Key::Text(" ".into()) {
                s.pick_row(i, true);
                return true;
            }
            navigate(s, &visible, pos, ev, tx)
        })
        .on_drag(move |s: &mut Studio, d, tx| {
            if d.phase != Phase::Up || d.cancelled() {
                return;
            }
            let offset = (d.dy / theme::FIELD_H).round() as isize;
            if offset == 0 {
                return;
            }
            let pos = pos.saturating_add_signed(offset).min(drag_rows.len() - 1);
            if let ListRow::Layer(to) = drag_rows[pos]
                && to != i
                && peelwell::arrange::move_layer(&mut s.project.master.layers, i, to).is_ok()
            {
                s.select_layer(to);
                s.finish_canvas_edit();
                tx.focus(format!("layer-{to}"), true);
            }
        });
    let r = row()
        .key(format!("layer-row-{i}"))
        .w_full()
        .h(theme::FIELD_H)
        .pl(if l.group.is_some() { 24. } else { 8. })
        .pr(4.)
        .center_y()
        .radius(theme::R_ROW)
        .hover_group()
        .child(face)
        .child(lane(
            format!("layer-eye-{i}"),
            if l.hidden {
                t!("layers.row.show", name = l.name)
            } else {
                t!("layers.row.hide", name = l.name)
            },
            if l.hidden {
                &icons::EYE_OFF
            } else {
                &icons::EYE
            },
            l.hidden,
            move |s, _| {
                let layer = &mut s.project.master.layers[i];
                layer.hidden = !layer.hidden;
                s.finish_canvas_edit();
            },
        ))
        .child(lane(
            format!("layer-lock-{i}"),
            if l.locked {
                t!("layers.row.unlock", name = l.name)
            } else {
                t!("layers.row.lock", name = l.name)
            },
            if l.locked {
                &icons::LOCK
            } else {
                &icons::UNLOCK
            },
            l.locked,
            move |s, _| {
                let layer = &mut s.project.master.layers[i];
                layer.locked = !layer.locked;
                s.finish_canvas_edit();
            },
        ))
        .child(lane(
            format!("layer-menu-{i}"),
            t!("layers.row.actions", name = l.name),
            &icons::MORE,
            s.menu == Some(Menu::Layer(i)),
            move |s, tx| {
                if !s.canvas.selected.contains(&i) {
                    s.select_layer(i);
                }
                s.menu = Some(Menu::Layer(i));
                s.menu_at = None;
                tx.focus_when_shown(first_enabled(&items(s, i), "layer-actions"), true);
            },
        ));
    if selected {
        r.fill(p.select)
    } else {
        r.hover(p.hover)
    }
}

impl Studio {
    fn pick_row(&mut self, i: usize, extend: bool) {
        if extend {
            self.canvas.select(i, true);
            self.master_inspector = true;
            self.sync_layer_fields();
        } else {
            self.select_layer(i);
        }
    }
    fn rename_row(&mut self, i: usize, tx: &mut Tx) {
        if !self.project.master.layers[i].locked {
            self.select_layer(i);
            self.properties.renaming = Some(i);
            let mut draft = TextEdit::new(self.project.master.layers[i].name.clone());
            draft.set_selection(0, draft.text.len());
            self.properties.name_draft = draft;
            tx.focus_when_shown("rename-layer-input", true);
        }
    }
    pub(super) fn order_selected(&mut self, forward: bool, edge: bool, tx: &mut Tx) {
        let layers = &mut self.project.master.layers;
        let n = layers.len();
        if n < 2 || self.canvas.selected.is_empty() {
            return;
        }
        let mut selected = vec![false; n];
        for &i in &self.canvas.selected {
            if i >= n || layers[i].locked {
                return;
            }
            selected[i] = true;
        }
        let mut changed = false;
        // Traverse from the destination edge, retaining the order of both stacks.
        let mut boundary = 0;
        for j in 0..n {
            let i = if forward { n - 1 - j } else { j };
            if !selected[i] {
                continue;
            }
            let dest = if edge {
                boundary
            } else {
                boundary.max(j.saturating_sub(1))
            };
            boundary = dest + 1;
            let dest = if forward { n - 1 - dest } else { dest };
            if dest != i {
                if forward {
                    layers[i..=dest].rotate_left(1);
                } else {
                    layers[dest..=i].rotate_right(1);
                }
                selected.swap(i, dest);
                changed = true;
            }
        }
        if changed {
            self.canvas.selected = (0..n).filter(|&i| selected[i]).collect();
            self.finish_canvas_edit();
            let i = self.canvas.selected[0];
            tx.focus(format!("layer-{i}"), true);
            tx.scroll_into_view(format!("layer-{i}"));
        }
    }
}

fn items(s: &Studio, i: usize) -> Vec<Item> {
    let layers = &s.project.master.layers;
    let selected = &s.canvas.selected;
    let editable = !selected.is_empty()
        && selected
            .iter()
            .all(|&j| layers.get(j).is_some_and(|l| !l.locked));
    let grouped = selected
        .iter()
        .any(|&j| layers.get(j).is_some_and(|l| l.group.is_some()));
    let mut actions = Vec::new();
    for (key, title, forward, edge) in [
        ("layer-forward", t!("layers.menu.forward"), true, false),
        ("layer-backward", t!("layers.menu.backward"), false, false),
        ("layer-front", t!("layers.menu.front"), true, true),
        ("layer-back", t!("layers.menu.back"), false, true),
    ] {
        let n = selected.len();
        let can_move = editable
            && selected.iter().any(|&j| {
                if forward {
                    j < layers.len() - n
                } else {
                    j >= n
                }
            });
        let mut item = Item::new(
            key,
            title,
            can_move,
            Box::new(move |s, tx| s.order_selected(forward, edge, tx)),
        );
        if !edge {
            item = item.hint(if forward { "Alt ↑" } else { "Alt ↓" });
        }
        actions.push(item);
    }
    actions.extend([
        Item::new(
            "layer-duplicate",
            t!("common.duplicate"),
            !selected.is_empty() && layers.len() + selected.len() <= layer_limits::MAX_LAYERS,
            Box::new(|s, _| {
                if let Err(e) = s.insert_layers(s.copied_layers(), 4.) {
                    s.say(Tone::Bad, e);
                }
            }),
        ),
        Item::new(
            "layer-group",
            t!("layers.menu.group"),
            editable && peelwell::arrange::object_count(layers, selected) > 1,
            Box::new(|s, _| {
                let r = peelwell::arrange::group(&mut s.project.master.layers, &s.canvas.selected);
                s.arranged(r);
            }),
        ),
        Item::new(
            "layer-ungroup",
            t!("layers.menu.ungroup"),
            editable && grouped,
            Box::new(|s, _| {
                let r =
                    peelwell::arrange::ungroup(&mut s.project.master.layers, &s.canvas.selected);
                s.arranged(r);
            }),
        ),
        Item::new(
            "layer-rename",
            t!("common.rename"),
            editable && selected.len() == 1,
            Box::new(move |s, tx| s.rename_row(i, tx)),
        ),
        Item::new(
            "layer-delete",
            t!("common.delete"),
            editable,
            Box::new(|s, _| s.delete_selection()),
        )
        .danger(),
    ]);
    actions
}

/// Where focus goes when layer `i`'s actions open.
pub(super) fn layer_focus(s: &Studio, i: usize) -> String {
    first_enabled(&items(s, i), "layer-actions")
}

pub(crate) fn layer_menu(s: &Studio, i: usize) -> [El; 2] {
    // A context menu returns focus to the row or canvas object it opened on.
    let (at, opener) = match &s.menu_at {
        Some((at, opener)) => (Some(*at), opener.clone()),
        None => (None, format!("layer-menu-{i}")),
    };
    crate::ui_view::menus::popup_at(
        pal(),
        Popup {
            key: "layer-actions",
            opener,
            label: t!("layers.menu.label").into(),
            width: 208.,
            close: |s| s.menu = None,
        },
        items(s, i),
        at,
    )
}

impl Studio {
    /// Opens layer `i`'s actions at `at`, as its ⋯ menu would, selecting it first unless it's
    /// already part of the selection.
    pub(crate) fn layer_context(&mut self, i: usize, at: [f32; 2], opener: String, tx: &mut Tx) {
        if self.job.is_some() || i >= self.project.master.layers.len() {
            return;
        }
        if !self.canvas.selected.contains(&i) {
            self.select_layer(i);
        }
        self.canvas.inline = None;
        self.menu = Some(Menu::Layer(i));
        self.menu_at = Some((at, opener));
        tx.focus_when_shown(first_enabled(&items(self, i), "layer-actions"), true);
    }
}
