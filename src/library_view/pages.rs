//! The library's main pages: home, one project's overview and quick labels.

use super::*;

/// "4 designs, 11 variants" for a set of designs.
fn tally(designs: &[&Record]) -> String {
    let variants: usize = designs.iter().map(|r| r.variant_count).sum();
    format!(
        "{}, {}",
        tn!("count.designs", designs.len()),
        tn!("count.variants", variants)
    )
}

/// The designs the page in view shows as tiles, in order: what a tile's position means.
pub(super) fn listed(s: &Studio) -> Vec<&Record> {
    let lib = &s.library;
    match &lib.filter {
        Filter::Unfiled => unfiled_rows(s),
        Filter::Stock => Vec::new(),
        Filter::Assets if s.features().assets => Vec::new(),
        Filter::Group(id) => match lib.group(id) {
            Some(g) => group_rows(s, g),
            None => home_rows(s),
        },
        Filter::Home | Filter::Assets => home_rows(s),
    }
}

pub(super) fn home_rows(s: &Studio) -> Vec<&Record> {
    let lib = &s.library;
    let q = query(s);
    let source: Vec<&Record> = match lib.list {
        // Pinned designs lead the full list, so they stay within reach.
        HomeList::All if q.is_empty() => {
            let (mut pinned, rest): (Vec<&Record>, Vec<&Record>) =
                lib.designs.iter().partition(|r| r.pinned);
            pinned.extend(rest);
            pinned
        }
        HomeList::All => lib.designs.iter().collect(),
        HomeList::Recent => lib.recent().collect(),
        HomeList::Pinned => lib.designs.iter().filter(|r| r.pinned).collect(),
    };
    source.into_iter().filter(|r| lib.matches(r, &q)).collect()
}

fn group_rows<'a>(s: &'a Studio, g: &Group) -> Vec<&'a Record> {
    let q = query(s);
    s.library
        .designs(Some(&g.id))
        .into_iter()
        .filter(|r| s.library.matches(r, &q))
        .collect()
}

pub(super) fn unfiled_rows(s: &Studio) -> Vec<&Record> {
    let q = query(s);
    s.library
        .designs(None)
        .into_iter()
        .filter(|r| s.library.matches(r, &q))
        .collect()
}

pub(super) fn home_page(s: &Studio, p: Pal, width: f32, compact: bool) -> Vec<El> {
    let lib = &s.library;
    let enabled = s.job.is_none();
    let q = query(s);
    let all: Vec<&Record> = lib.designs.iter().collect();
    let compact_header = compact || width < 800.0;
    // With nothing saved yet, the page's one job is the first label: its card leads.
    let first_launch = all.is_empty() && q.is_empty();
    let mut out = vec![page_head(
        p,
        compact_header,
        page_title(p, t!("library.home.title"), compact_header),
        (!all.is_empty()).then(|| tally(&all)),
        vec![
            action_button(
                p,
                if compact_header {
                    t!("library.home.import_short")
                } else {
                    t!("library.home.import")
                },
                "import-design",
                Action::Import,
                false,
                enabled,
            ),
            action_button(
                p,
                t!("library.home.open_file"),
                "open",
                Action::Open,
                false,
                enabled,
            ),
            icon_text_button(
                p,
                "create",
                Some(&icons::PLUS),
                t!("library.new_design"),
                if first_launch {
                    Kind::Secondary
                } else {
                    Kind::Primary
                },
                enabled,
                |s, tx| {
                    s.library.new_for = None;
                    s.request(Action::New, tx)
                },
            ),
        ],
    )];
    let samples_on = s.prefs.settings.show_samples;
    let tabs: Vec<Segment> = [
        ("list-all", t!("library.home.tab_all"), HomeList::All),
        (
            "list-recent",
            t!("library.home.tab_recent"),
            HomeList::Recent,
        ),
        (
            "list-pinned",
            t!("library.home.tab_pinned"),
            HomeList::Pinned,
        ),
    ]
    .into_iter()
    .map(|(key, label, list)| Segment {
        key,
        label: label.into(),
        selected: lib.list == list,
        on: Box::new(move |s: &mut Studio| {
            s.library.list = list;
            s.library.shown = PAGE;
        }),
    })
    .collect();
    let rows = home_rows(s);
    let shown = crate::i18n::count(rows.len());
    let note = if !q.is_empty() {
        format!("{} · {shown}", t!("library.search_results"))
    } else {
        match lib.list {
            HomeList::All => String::new(),
            HomeList::Recent => format!(
                "{} · {shown}",
                tn!("library.home.recent_note", crate::library::RECENT_LIMIT)
            ),
            HomeList::Pinned => format!("{} · {shown}", t!("library.home.pinned_note")),
        }
    };
    out.push(underline_tabs(
        p,
        "list-tabs",
        t!("library.home.tabs_label"),
        tabs,
        (!note.is_empty()).then(|| text(note).key("list-note").font(ty::META).color(p.ink2)),
    ));
    let empty = if !q.is_empty() {
        empty_state(
            p,
            t!("library.home.empty.search_title"),
            t!("library.home.empty.search_detail"),
            true,
        )
    } else {
        match lib.list {
            HomeList::All => empty_state(
                p,
                t!("library.home.empty.all_title"),
                t!("library.home.empty.all_detail"),
                false,
            ),
            HomeList::Recent => empty_state(
                p,
                t!("library.home.empty.recent_title"),
                t!("library.home.empty.recent_detail"),
                false,
            ),
            HomeList::Pinned => empty_state(
                p,
                t!("library.home.empty.pinned_title"),
                t!("library.home.empty.pinned_detail"),
                false,
            ),
        }
    };
    if first_launch && lib.list == HomeList::All {
        out.push(first_label(p, samples_on, enabled));
        if samples_on {
            out.push(samples(s, p, width, enabled));
        }
        return out;
    }
    if samples_on && q.is_empty() && lib.designs.is_empty() {
        out.push(samples(s, p, width, enabled));
        out.push(hairline(p, "starter-rule"));
    }
    out.push(
        col()
            .key("design-list")
            .w_full()
            .pt(8.0)
            .child(design_list(s, p, &rows, width, true, empty)),
    );
    if samples_on && q.is_empty() && !lib.designs.is_empty() && lib.list == HomeList::All {
        out.push(hairline(p, "sample-rule"));
        out.push(samples(s, p, width, enabled));
    }
    out
}

/// The empty library's one next step: start a label, or look at the sample or bring a
/// design over from another app.
fn first_label(p: Pal, samples_on: bool, enabled: bool) -> El {
    let quiet = |key: &str, label: &str, action: Action| {
        button(p, key, label, Kind::Quiet, enabled, move |s, tx| {
            s.request(action, tx)
        })
    };
    let mut actions = row()
        .key("first-actions")
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            icon_text_button(
                p,
                "first-design",
                Some(&icons::PLUS),
                t!("library.new_design"),
                Kind::Primary,
                enabled,
                |s, tx| {
                    s.library.new_for = None;
                    s.request(Action::New, tx)
                },
            )
            .help(t!("library.home.first.new_help")),
        );
    if samples_on {
        actions = actions.child(quiet(
            "first-sample",
            t!("library.sample.open_button"),
            Action::Sample,
        ));
    }
    actions = actions.child(quiet(
        "first-import",
        t!("library.home.import"),
        Action::Import,
    ));
    col()
        .key("first-label")
        .w_full()
        .px(28.0)
        .py(24.0)
        .gap(6.0)
        .radius(R_PANEL)
        .fill(p.tint)
        .child(
            text(t!("library.home.first.title"))
                .key("title")
                .font(ty::CARD_TITLE)
                .color(p.ink),
        )
        .child(
            text(t!("library.home.first.detail"))
                .key("detail")
                .font(ty::BODY)
                .color(p.ink2)
                .max_w(560.0)
                .wrap(),
        )
        .child(actions.pt(10.0))
}

pub(super) fn rename_field(s: &Studio, p: Pal, id: &str) -> El {
    let (save_id, submit_id) = (id.to_string(), id.to_string());
    let mut c = col().key("rename").w_full().max_w(620.0).gap(6.0).child(
        row()
            .key("rename-row")
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                row()
                    .key("rename-box")
                    .grow(1.0)
                    .min_w(0.0)
                    .h(52.0)
                    .px(14.0)
                    .center_y()
                    .fill(p.field)
                    .border(
                        1.0,
                        if s.library.rename_error.is_some() {
                            p.bad
                        } else {
                            p.field_line
                        },
                    )
                    .radius(R_ROW)
                    .cursor(Cursor::Text)
                    .focus_within_ring(1.5, 0.0, p.accent)
                    .child(
                        text_input(&s.library.rename, ty::PAGE_TITLE)
                            .key("field-rename")
                            .single_line()
                            .grow(1.0)
                            .min_w(0.0)
                            .label(t!("library.project.name_field"))
                            .color(p.ink)
                            .caret(p.accent, p.accent.alpha(0.24))
                            .on_edit(|s: &mut Studio| &mut s.library.rename)
                            .on_submit(move |s: &mut Studio, _: &mut Tx| save_rename(s, &submit_id))
                            .on_input_key(|s: &mut Studio, ev: &KeyEvent, _: &mut Tx| {
                                if ev.key == Key::Escape {
                                    s.library.renaming = None;
                                    true
                                } else {
                                    false
                                }
                            }),
                    ),
            )
            .child(button(
                p,
                "rename-cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.library.renaming = None,
            ))
            .child(button(
                p,
                "rename-save",
                t!("common.rename"),
                Kind::Primary,
                true,
                move |s, _| save_rename(s, &save_id),
            )),
    );
    if let Some(e) = &s.library.rename_error {
        c = c.child(text(e.clone()).key("error").font(ty::SMALL).color(p.bad));
    }
    c
}

pub(super) fn save_rename(s: &mut Studio, id: &str) {
    let name = s.library.rename.text.clone();
    match s.library.rename_group(id, &name) {
        Ok(()) => {
            s.library.renaming = None;
            s.library.rename_error = None;
            s.say(
                Tone::Good,
                t!("library.project.renamed", project = name.trim()),
            );
        }
        Err(e) => s.library.rename_error = Some(e),
    }
}

pub(super) fn group_page(s: &Studio, p: Pal, g: &Group, compact: bool, width: f32) -> Vec<El> {
    let lib = &s.library;
    let enabled = s.job.is_none();
    let q = query(s);
    let (add_id, more_id) = (g.id.clone(), g.id.clone());
    let renaming = lib.renaming.as_deref() == Some(g.id.as_str());
    let designs = lib.designs(Some(&g.id));
    let proofs: usize = designs.iter().map(|r| r.proofs).sum();
    let ordered: u64 = designs.iter().map(|r| r.ordered).sum();
    let printed: u64 = designs.iter().map(|r| r.printed).sum();
    let unconfirmed: u64 = designs.iter().map(|r| r.unconfirmed).sum();
    // Two facts: how many designs, and how far their printing has got.
    let mut note = tn!("count.designs", designs.len());
    if proofs > 0 {
        let progress = tn!(
            "library.project.printed",
            ordered,
            printed = crate::i18n::count(printed)
        );
        note.push_str(&format!(", {progress}"));
    }
    if let Some(h) = lib.group_hint(g) {
        note = format!("{h}. {note}");
    }
    let menu_open = lib.menu_open.as_deref() == Some(g.id.as_str());
    let actions = vec![
        button(
            p,
            "add-designs",
            t!("library.project.add_designs"),
            Kind::Secondary,
            true,
            move |s, tx| {
                s.library.picker = TextEdit::new("");
                s.prompt = Some(Prompt::AddDesigns(add_id.clone()));
                tx.focus("picker-query", true);
            },
        )
        .help(t!("library.project.add_designs_help")),
        new_design_in(p, "project-new-design", &g.id, enabled),
        icon_button(
            p,
            "project-more",
            &icons::MORE,
            &t!("library.project.more_label", project = g.name),
            true,
            move |s, tx| {
                if s.library.menu_open.as_deref() == Some(more_id.as_str()) {
                    s.library.menu_open = None;
                } else {
                    s.library.menu_open = Some(more_id.clone());
                    tx.focus("menu-rename", true);
                }
            },
        )
        .expanded(menu_open)
        .help(t!("library.project.more_help")),
    ];
    let mut out = if renaming {
        vec![rename_field(s, p, &g.id)]
    } else {
        // Keep the project name and its production counts in the same readable lane.
        let long = g.name.chars().count() > 24;
        let title = if long && !compact {
            name_title(p, &g.name, compact).font(ty::PAGE_TITLE)
        } else {
            name_title(p, &g.name, compact)
        };
        vec![page_head_with(p, compact, true, title, Some(note), actions)]
    };
    if unconfirmed > 0 {
        out.push(
            text(tn!("library.project.unconfirmed", unconfirmed))
                .key("stat-unconfirmed")
                .font(ty::META_STRONG)
                .color(p.warn),
        );
    }
    let rows = group_rows(s, g);
    let empty = if !q.is_empty() {
        empty_state(
            p,
            t!("library.project.empty.search_title"),
            t!("library.project.empty.search_detail"),
            true,
        )
    } else {
        empty_state(
            p,
            t!("library.project.empty.title"),
            t!("library.project.empty.detail"),
            false,
        )
    };
    out.push(section(
        p,
        "project-designs",
        &if q.is_empty() {
            t!("library.project.designs_section").to_string()
        } else {
            format!(
                "{} · {}",
                t!("library.search_results"),
                crate::i18n::count(rows.len())
            )
        },
        vec![design_list(s, p, &rows, width, false, empty)],
    ));
    // Related work: independent copies of these designs saved elsewhere.
    let mut related: Vec<El> = Vec::new();
    let ids: Vec<&str> = designs.iter().map(|r| r.id.as_str()).collect();
    for (i, r) in lib
        .designs
        .iter()
        .filter(|r| {
            r.group.as_deref() != Some(g.id.as_str())
                && r.source.as_deref().is_some_and(|src| ids.contains(&src))
        })
        .enumerate()
    {
        let id = r.id.clone();
        let detail = match lib.group_of(r) {
            Some(o) => t!("library.project.copy_in", project = o.name),
            None => t!("library.project.copy_in_quick_labels").into(),
        };
        related.push(
            related_link(p, format!("copy-{i}"), title_of(r), &detail)
                .on_press_tx(move |s: &mut Studio, tx| open_record(s, tx, &id)),
        );
    }
    if !related.is_empty() {
        let mut list = col().key("related-list").w_full().gap(2.0);
        for r in related {
            list = list.child(r);
        }
        out.push(hairline(p, "related-rule"));
        out.push(section(
            p,
            "related",
            t!("library.project.related_section"),
            vec![list],
        ));
    }
    out
}

pub(super) fn related_link(p: Pal, key: String, title: &str, detail: &str) -> El {
    row()
        .key(key)
        .w_full()
        .max_w(720.0)
        .h(44.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .radius(R_CONTROL)
        .role("button")
        .label(format!("{title}, {detail}"))
        .focusable(true)
        .focus_ring(2.0, 0.0, p.accent)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press(p.press)
        .child(
            text(title)
                .key("title")
                .font(ty::BODY_BOLD)
                .color(p.ink)
                .truncate()
                .shrink(),
        )
        .child(
            text(detail)
                .key("detail")
                .font(ty::META)
                .color(p.ink2)
                .truncate()
                .shrink(),
        )
}

pub(super) fn unfiled_page(s: &Studio, p: Pal, compact: bool, width: f32) -> Vec<El> {
    let lib = &s.library;
    let enabled = s.job.is_none();
    let q = query(s);
    let all = lib.designs(None);
    let rows = unfiled_rows(s);
    vec![
        page_head(
            p,
            compact,
            page_title(p, t!("library.unfiled.title"), compact),
            Some(tally(&all)),
            vec![action_button(
                p,
                t!("library.new_design"),
                "create",
                Action::New,
                true,
                enabled,
            )],
        ),
        text(t!("library.unfiled.explain"))
            .key("explain")
            .font(ty::BODY)
            .color(p.ink2)
            .max_w(720.0)
            .wrap(),
        section(
            p,
            "unfiled-designs",
            &if q.is_empty() {
                t!("library.unfiled.designs_section").to_string()
            } else {
                format!(
                    "{} · {}",
                    t!("library.search_results"),
                    crate::i18n::count(rows.len())
                )
            },
            vec![design_list(
                s,
                p,
                &rows,
                width,
                false,
                empty_state(
                    p,
                    t!("library.unfiled.empty.title"),
                    t!("library.unfiled.empty.detail"),
                    !q.is_empty(),
                ),
            )],
        ),
    ]
}
