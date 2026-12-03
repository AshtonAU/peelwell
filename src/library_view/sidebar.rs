//! The sidebar, a floating sheet: the wordmark and search, All designs, Quick labels and
//! Assets, the collapsible project tree, and the printer and Settings at its foot.

use super::*;

pub(super) fn sidebar_search(s: &Studio, p: Pal) -> El {
    search_box(
        p,
        "library-query",
        &s.library.search,
        t!("library.sidebar.search_label"),
        t!("library.sidebar.search_placeholder"),
        |s| &mut s.library.search,
    )
    .child(
        text(crate::ui_view::shortcut("K"))
            .key("keys")
            .font(ty::MONO_SMALL)
            .color(p.ink3)
            .a11y_hidden(),
    )
}

/// A row in the sidebar's top list: an icon, a name and a count.
fn nav_item(
    p: Pal,
    key: &str,
    glyph: &'static rune::Icon,
    name: &str,
    count: usize,
    active: bool,
    on: impl Fn(&mut Studio) + 'static,
) -> El {
    crate::ui_widgets::pressable(
        row()
            .key(key)
            .w_full()
            .h(34.0)
            .px(10.0)
            .gap(10.0)
            .center_y()
            .radius(R_CONTROL)
            .fill(if active { p.select } else { Color::TRANSPARENT })
            .role("button")
            .label(format!("{name}, {}", crate::i18n::count(count)))
            .checked(active),
        p,
    )
    .on_press(on)
    .child(
        icon(glyph, 16.0)
            .key("icon")
            .color(if active { p.accent } else { p.ink2 })
            .a11y_hidden(),
    )
    .child(
        text(name)
            .key("name")
            .font(if active { ty::BODY_BOLD } else { ty::BODY })
            .color(p.ink)
            .grow(1.0)
            .min_w(0.0)
            .truncate()
            .a11y_hidden(),
    )
    .child(
        text(crate::i18n::count(count))
            .key("count")
            .font(ty::MONO_SMALL)
            .color(p.ink2)
            .a11y_hidden(),
    )
}

fn nav(s: &Studio, p: Pal) -> El {
    let lib = &s.library;
    let q = query(s);
    let mut list = col().key("nav").w_full().gap(2.0).child(nav_item(
        p,
        "nav-home",
        &icons::GRID,
        t!("library.nav.all_designs"),
        // While searching, the counts are of what matches.
        if q.is_empty() {
            lib.designs.len()
        } else {
            lib.designs
                .iter()
                .filter(|row| lib.matches(row, &q))
                .count()
        },
        lib.filter == Filter::Home,
        |s| go(s, Filter::Home),
    ));
    // Assets come before Quick labels, so the quick labels' own tree opens straight under
    // them, next to the projects' trees.
    if s.features().assets {
        list = list.child(nav_item(
            p,
            "nav-assets",
            &icons::STACK,
            t!("library.nav.assets"),
            s.assets.items.len(),
            lib.filter == Filter::Assets,
            |s| go(s, Filter::Assets),
        ));
    }
    list = list.child(nav_item(
        p,
        "nav-stock",
        &icons::ROLL,
        t!("inventory.title"),
        s.stock_ui
            .inventory
            .as_ref()
            .map_or(0, |i| i.rolls.len() + i.ribbons.len()),
        lib.filter == Filter::Stock,
        Studio::open_stock,
    ));
    let show_unfiled = !q.is_empty() || lib.filter == Filter::Unfiled;
    let unfiled = show_unfiled.then(|| unfiled_rows(s));
    list = list.child(filing_target(
        s,
        p,
        nav_item(
            p,
            "g-unfiled",
            &icons::QUICK,
            t!("library.nav.quick_labels"),
            unfiled
                .as_ref()
                .map_or_else(|| lib.unfiled_count(), Vec::len),
            lib.filter == Filter::Unfiled,
            |s| go(s, Filter::Unfiled),
        ),
        &Filter::Unfiled,
    ));
    // Like a project's, the quick labels open in the tree, with their variant rows, while
    // they're shown or searched.
    if let Some(unfiled) = unfiled.filter(|rows| !rows.is_empty()) {
        let node = col()
            .key("unfiled-tree")
            .role("tree")
            .label(t!("library.nav.quick_labels"))
            .w_full()
            .gap(1.0)
            .focus_group();
        list = list.child(tree_children(s, p, node, &unfiled, None));
    }
    list
}

pub(super) fn new_project_field(s: &Studio, p: Pal) -> El {
    let mut c = col()
        .key("new-project-form")
        .w_full()
        .gap(6.0)
        .pb(6.0)
        .child(
            row()
                .key("new-project-box")
                .w_full()
                .h(34.0)
                .px(10.0)
                .center_y()
                .fill(p.field)
                .border(
                    1.0,
                    if s.library.new_error.is_some() {
                        p.bad
                    } else {
                        p.field_line
                    },
                )
                .radius(R_CONTROL)
                .cursor(Cursor::Text)
                .focus_within_ring(1.5, 0.0, p.accent)
                .child(
                    text_input(&s.library.new_name, ty::BUTTON)
                        .key("field-new-project")
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .label(t!("library.sidebar.new_project_label"))
                        .placeholder(t!("library.project_name_placeholder"), p.ink3)
                        .color(p.ink)
                        .caret(p.accent, p.accent.alpha(0.24))
                        .on_edit(|s: &mut Studio| &mut s.library.new_name)
                        .on_submit(|s: &mut Studio, tx: &mut Tx| create_project(s, tx))
                        .on_input_key(|s: &mut Studio, ev: &KeyEvent, _: &mut Tx| {
                            if ev.key == Key::Escape {
                                s.library.adding = false;
                                true
                            } else {
                                false
                            }
                        }),
                ),
        );
    if let Some(e) = &s.library.new_error {
        c = c.child(
            text(e.clone())
                .key("error")
                .px(2.0)
                .font(ty::SMALL)
                .color(p.bad)
                .wrap(),
        );
    }
    c.child(
        text(t!("library.sidebar.new_project_hint"))
            .key("hint")
            .px(2.0)
            .font(ty::SMALL)
            .color(p.ink3),
    )
}

pub(super) fn create_project(s: &mut Studio, tx: &mut Tx) {
    let name = s.library.new_name.text.clone();
    match s.library.create_group(&name) {
        Ok(id) => {
            s.library.adding = false;
            s.library.new_name = TextEdit::new("");
            s.library.new_error = None;
            select_group(s, &id);
            s.say(
                Tone::Good,
                t!("library.sidebar.project_added", project = name.trim()),
            );
            tx.focus(format!("g-{id}"), true);
        }
        Err(e) => s.library.new_error = Some(e),
    }
}

/// A disclosure triangle that opens and closes a tree row without selecting it. Pointer only:
/// the row's arrow keys do the same from the keyboard.
fn disclosure(p: Pal, open: bool, on: impl Fn(&mut Studio) + 'static) -> El {
    row()
        .key("chevron")
        .size(18.0, 22.0)
        .center()
        .radius(4.0)
        .hover(p.hover)
        .cursor(Cursor::Pointer)
        .tab_index(-1)
        .a11y_hidden()
        .on_press(on)
        .child(
            icon(
                if open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON
                },
                14.0,
            )
            .key("glyph")
            .color(p.ink3),
        )
}

/// One project in the tree: a disclosure row, then its designs when open.
pub(super) fn tree_group(s: &Studio, p: Pal, g: &Group, q: &str) -> Option<El> {
    let lib = &s.library;
    let all = lib.designs(Some(&g.id));
    let group_hit = lib.group_matches(g, q);
    let designs: Vec<&Record> = if q.is_empty() || group_hit {
        all.clone()
    } else {
        all.iter().copied().filter(|r| lib.matches(r, q)).collect()
    };
    if !q.is_empty() && !group_hit && designs.is_empty() {
        return None;
    }
    // A search opens every project with a match so the hit is visible.
    let open = !g.collapsed || !q.is_empty();
    let selected = lib.filter == Filter::Group(g.id.clone());
    let hint = lib.group_hint(g);
    let (id, toggle_id, key_id, menu_group, first_child) = (
        g.id.clone(),
        g.id.clone(),
        g.id.clone(),
        g.id.clone(),
        designs.first().map(|r| r.id.clone()),
    );
    let mut label = vec![g.name.clone(), tn!("count.designs", all.len())];
    if g.pinned {
        label.push(t!("library.design.pinned").into());
    }
    if let Some(h) = &hint {
        label.push(h.clone());
    }
    let label = label.join(", ");
    let mut names = col().key("names").grow(1.0).min_w(0.0).gap(1.0).child(
        text(&g.name)
            .key("name")
            .font(if selected { ty::BODY_BOLD } else { ty::BODY })
            .color(p.ink)
            .truncate(),
    );
    if let Some(h) = hint {
        names = names.child(text(h).key("hint").font(ty::SMALL).color(p.ink3).truncate());
    }
    let mut head = row()
        .key(format!("g-{}", g.id))
        .w_full()
        .min_h(34.0)
        .py(4.0)
        .pl(4.0)
        .pr(10.0)
        .gap(6.0)
        .center_y()
        .radius(R_CONTROL)
        .fill(if selected {
            p.select
        } else {
            Color::TRANSPARENT
        })
        .role("treeitem")
        .label(label)
        .level(1)
        .expanded(open)
        .checked(selected)
        .focus_selected(selected)
        .focusable(true)
        .focus_ring(2.0, 0.0, p.accent)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press(p.press)
        .on_press(move |s: &mut Studio| select_group(s, &id))
        .on_secondary_press(move |s: &mut Studio, at, tx| {
            open_context(
                s,
                ContextTarget::Project(menu_group.clone()),
                [at.x, at.y],
                format!("g-{menu_group}"),
                tx,
            )
        })
        .on_key(
            move |s: &mut Studio, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                Key::Right => {
                    let collapsed = s.library.group(&key_id).is_some_and(|g| g.collapsed);
                    if collapsed {
                        if let Err(e) = s.library.set_collapsed(&key_id, false) {
                            s.say(Tone::Bad, e);
                        }
                    } else if let Some(child) = &first_child {
                        tx.focus(format!("d-{child}"), true);
                    }
                    true
                }
                Key::Left => {
                    if let Err(e) = s.library.set_collapsed(&key_id, true) {
                        s.say(Tone::Bad, e);
                    }
                    true
                }
                _ => false,
            },
        )
        .child(if all.is_empty() {
            // Nothing to open: the slot stays so names line up.
            el().key("chevron").size(18.0, 22.0).a11y_hidden()
        } else {
            disclosure(p, open, move |s: &mut Studio| toggle_group(s, &toggle_id))
        })
        .child(names);
    if g.pinned {
        head = head.child(
            icon(&icons::PIN, 14.0)
                .key("pin")
                .color(p.accent)
                .a11y_hidden(),
        );
    }
    head = head.child(
        text(crate::i18n::count(designs.len()))
            .key("count")
            .font(ty::MONO_SMALL)
            .color(p.ink2)
            .a11y_hidden(),
    );
    let mut node = col()
        .key(format!("node-{}", g.id))
        .w_full()
        .gap(1.0)
        .child(filing_target(s, p, head, &Filter::Group(g.id.clone())));
    if open {
        node = tree_children(s, p, node, &designs, Some(&g.id));
    }
    Some(node)
}

pub(super) fn tree_children(
    s: &Studio,
    p: Pal,
    mut node: El,
    designs: &[&Record],
    group: Option<&str>,
) -> El {
    for r in designs.iter().take(TREE_CHILDREN) {
        // A design and its variant rows are siblings in the project's list, so the tree's
        // arrow keys move through them in order.
        for row in tree_design(s, p, r, group) {
            node = node.child(row);
        }
    }
    if designs.len() > TREE_CHILDREN {
        let more = designs.len() - TREE_CHILDREN;
        let target = group.map(str::to_string);
        node = node.child(
            row()
                .key("more")
                .w_full()
                .h(28.0)
                .pl(50.0)
                .center_y()
                .radius(R_CONTROL)
                .role("treeitem")
                .level(2)
                .label(tn!("library.tree.more_label", more))
                .focusable(true)
                .focus_ring(2.0, 0.0, p.accent)
                .cursor(Cursor::Pointer)
                .hover(p.hover)
                .on_press(move |s: &mut Studio| match &target {
                    Some(g) => go(s, Filter::Group(g.clone())),
                    None => go(s, Filter::Unfiled),
                })
                .child(
                    text(tn!("library.tree.more", more))
                        .key("text")
                        .font(ty::META)
                        .color(p.ink2),
                ),
        );
    }
    node
}

pub(super) fn tree_design(s: &Studio, p: Pal, r: &Record, group: Option<&str>) -> Vec<El> {
    let on_bench = s.doc_id.as_deref() == Some(r.id.as_str());
    let missing = s.library.unavailable.contains(&r.id);
    let q = query(s);
    let has_variants = !r.variants.is_empty();
    // A search that matches a variant shows it.
    let open =
        has_variants && (s.library.expanded.contains(&r.id) || r.matching_variant(&q).is_some());
    let (id, key_id, toggle_id) = (r.id.clone(), r.id.clone(), r.id.clone());
    let parent = group.map_or("g-unfiled".to_string(), |g| format!("g-{g}"));
    let first_variant = format!("v-{}-0", r.id);
    let mut line = row()
        .key(format!("d-{}", r.id))
        .w_full()
        .h(30.0)
        .pl(22.0)
        .pr(10.0)
        .gap(4.0)
        .center_y()
        .radius(R_CONTROL)
        .fill(if on_bench { p.card } else { Color::TRANSPARENT })
        .role("treeitem")
        .level(2)
        .label({
            let mut details = vec![tn!("count.variants", r.variant_count)];
            if on_bench {
                details.push(t!("library.design.on_bench").into());
            }
            design_label(title_of(r), missing, &details)
        })
        .focusable(true)
        .focus_ring(2.0, 0.0, p.accent)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press(p.press)
        .on_press_tx(move |s: &mut Studio, tx| open_record(s, tx, &id))
        .on_key(
            move |s: &mut Studio, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                Key::Right if has_variants => {
                    if s.library.expanded.contains(&key_id) {
                        tx.focus(first_variant.clone(), true);
                    } else {
                        s.library.expanded.insert(key_id.clone());
                    }
                    true
                }
                Key::Left => {
                    if !s.library.expanded.remove(&key_id) {
                        tx.focus(parent.clone(), true);
                    }
                    true
                }
                _ => false,
            },
        );
    line = if has_variants {
        line.child(disclosure(p, open, move |s: &mut Studio| {
            if !s.library.expanded.remove(&toggle_id) {
                s.library.expanded.insert(toggle_id.clone());
            }
        }))
    } else {
        line.child(el().key("spacer").w(18.0))
    };
    line = line.child(
        text(title_of(r))
            .key("title")
            .font(ty::META)
            .color(if missing {
                p.warn
            } else if on_bench {
                p.ink
            } else {
                p.ink2
            })
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );
    if r.pinned {
        line = line.child(
            icon(&icons::PIN, 12.0)
                .key("pin")
                .color(p.ink3)
                .a11y_hidden(),
        );
    }
    if on_bench {
        line = line.child(
            el().key("bench")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(if s.dirty() { p.warn } else { p.ok })
                .a11y_hidden(),
        );
    }
    let line = filing_source(line.expanded(open), &r.id, format!("d-{}", r.id));
    if !open {
        return vec![line];
    }
    let mut rows = vec![line];
    for (i, v) in r.variants.iter().enumerate() {
        let selected = on_bench && s.selected == i && !s.library_open;
        let (id, name, back) = (r.id.clone(), v.name.clone(), format!("d-{}", r.id));
        let label = if v.detail.is_empty() {
            v.name.clone()
        } else {
            format!("{} · {}", v.name, v.detail)
        };
        rows.push(
            row()
                .key(format!("v-{}-{i}", r.id))
                .w_full()
                .h(26.0)
                .pl(44.0)
                .pr(10.0)
                .center_y()
                .radius(R_CONTROL)
                .fill(if selected {
                    p.select
                } else {
                    Color::TRANSPARENT
                })
                .role("treeitem")
                .level(3)
                .label(t!(
                    "library.tree.open_variant",
                    title = title_of(r),
                    variant = label
                ))
                .focusable(true)
                .focus_ring(2.0, 0.0, p.accent)
                .cursor(Cursor::Pointer)
                .hover(p.hover)
                .press(p.press)
                .on_press_tx(move |s: &mut Studio, tx| open_variant(s, tx, &id, i, &name))
                .on_key(move |_: &mut Studio, ev: &KeyEvent, tx: &mut Tx| {
                    if ev.key == Key::Left {
                        tx.focus(back.clone(), true);
                        true
                    } else {
                        false
                    }
                })
                .child(
                    text(label)
                        .key("name")
                        .font(ty::SMALL)
                        .color(p.ink3)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    }
    rows
}

pub(super) fn tree(s: &Studio, p: Pal) -> El {
    let lib = &s.library;
    let q = query(s);
    let mut list = col()
        .key("project-tree")
        .role("tree")
        .label(t!("library.sidebar.projects"))
        .w_full()
        .gap(1.0)
        .focus_group();
    let mut shown = 0;
    let mut groups: Vec<&Group> = lib.projects.iter().collect();
    if s.prefs.settings.project_order == crate::settings::ProjectOrder::Name {
        groups.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }
    for g in groups {
        if let Some(node) = tree_group(s, p, g, &q) {
            list = list.child(node);
            shown += 1;
        }
    }
    if shown == 0 {
        list = list.child(
            text(if q.is_empty() {
                t!("library.sidebar.no_projects")
            } else {
                t!("library.sidebar.no_project_matches")
            })
            .key("tree-empty")
            .px(10.0)
            .py(6.0)
            .font(ty::META)
            .color(p.ink2)
            .wrap(),
        );
    }
    list
}

/// The printer Peelwell would print with, in a dot and two short lines.
fn printer_foot(s: &Studio, p: Pal) -> El {
    let (tone, name, detail) = crate::printer_view::chip_words(s);
    let dot = crate::printer_view::tone_dot(p, tone);
    row()
        .key("printer-foot")
        .grow(1.0)
        .min_w(0.0)
        .min_h(40.0)
        .px(6.0)
        .py(4.0)
        .gap(10.0)
        .center_y()
        .radius(R_CONTROL)
        .role("button")
        .label(t!(
            "library.sidebar.printer_label",
            printer = name,
            detail = detail
        ))
        .help(t!("library.sidebar.printer_help"))
        .focusable(true)
        .focus_ring(2.0, 0.0, p.accent)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press(p.press)
        .on_press(|s: &mut Studio| {
            s.show_settings();
            s.settings_page = crate::settings_view::Page::Printing;
        })
        .child(
            el().key("dot")
                .size(8.0, 8.0)
                .radius(4.0)
                .fill(dot)
                .a11y_hidden(),
        )
        .child(
            col()
                .key("words")
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden()
                .child(
                    text(name)
                        .key("name")
                        .font(ty::BUTTON)
                        .color(p.ink)
                        .truncate(),
                )
                .child(
                    // A longer translation takes a second line rather than being cut short.
                    text(detail)
                        .key("detail")
                        .font(ty::SMALL)
                        .color(p.ink2)
                        .wrap()
                        .max_lines(2),
                ),
        )
}

pub(super) fn sidebar(s: &Studio, p: Pal) -> El {
    let lib = &s.library;
    let heading = row()
        .key("projects-heading")
        .w_full()
        .pt(22.0)
        .pb(6.0)
        .pl(10.0)
        .center_y()
        .child(overline(p, "caption", t!("library.sidebar.projects")).grow(1.0))
        .child(icon_button(
            p,
            "new-project",
            &icons::PLUS,
            t!("library.sidebar.new_project"),
            !lib.adding,
            |s, tx| {
                s.library.adding = true;
                s.library.new_name = TextEdit::new("");
                s.library.new_error = None;
                tx.focus("field-new-project", true);
            },
        ));
    let mut scroll = col().key("tree-content").w_full().gap(2.0);
    if lib.adding {
        scroll = scroll.child(new_project_field(s, p));
    }
    scroll = scroll.child(tree(s, p));
    let mut side = col()
        .key("workspace-nav")
        .w(SIDEBAR_W)
        .h_full()
        .px(10.0)
        .pt(18.0)
        .pb(12.0)
        .fill(p.panel)
        .radius(R_PANEL)
        .float()
        .child(
            row()
                .key("brand")
                .px(8.0)
                .pb(18.0)
                .gap(10.0)
                .center_y()
                .child(icon(&icons::LOGO, 28.0).key("reel-mark").a11y_hidden())
                .child(
                    text("Peelwell")
                        .key("name")
                        .font(ty::SIDEBAR_WORDMARK)
                        .color(p.ink),
                ),
        )
        .child(
            col()
                .key("search-slot")
                .w_full()
                .px(4.0)
                .pb(14.0)
                .child(sidebar_search(s, p)),
        )
        .child(nav(s, p))
        .child(heading)
        .child(
            col()
                .key("tree-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(scroll),
        );
    // An unsaved design isn't in the tree yet; keep a way back to it.
    if lib.has_workspace && s.doc_id.is_none() {
        side = side.child(
            row()
                .key("resume-project")
                .w_full()
                .h(34.0)
                .px(10.0)
                .mt(6.0)
                .center_y()
                .gap(8.0)
                .role("button")
                .label(t!("library.sidebar.resume", title = s.project.title))
                .focusable(true)
                .focus_ring(2.0, 0.0, p.accent)
                .cursor(Cursor::Pointer)
                .hover(p.hover)
                .press(p.press)
                .radius(R_CONTROL)
                .on_press(|s: &mut Studio| s.library_open = false)
                .child(
                    el().key("indicator")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(if s.dirty() { p.warn } else { p.ok }),
                )
                .child(
                    text(t!("library.sidebar.on_bench", title = s.project.title))
                        .key("title")
                        .font(ty::META)
                        .truncate()
                        .shrink()
                        .color(p.ink),
                ),
        );
    }
    side.child(
        row()
            .key("sidebar-foot")
            .w_full()
            .mt(8.0)
            .pt(10.0)
            .gap(4.0)
            .center_y()
            .border_sides([1.0, 0.0, 0.0, 0.0], p.rule)
            .child(printer_foot(s, p))
            .child(
                icon_button(
                    p,
                    "open-settings",
                    &icons::GEAR,
                    t!("common.settings"),
                    true,
                    |s, _| s.show_settings(),
                )
                .help(t!(
                    "library.sidebar.settings_help",
                    shortcut = crate::ui_view::shortcut(",")
                )),
            ),
    )
}
