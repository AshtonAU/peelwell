//! Library dialogs and menus: filing a design under a project, adding designs, deleting a
//! project, identity conflicts and the project menu.

use super::*;

pub(crate) fn picker_row(
    p: Pal,
    key: String,
    title: &str,
    detail: &str,
    chosen: bool,
    label: String,
) -> El {
    crate::ui_widgets::pressable(
        row()
            .key(key)
            .w_full()
            .h(48.0)
            .px(12.0)
            .gap(12.0)
            .center_y()
            .radius(R_CONTROL)
            .role("radio")
            .label(label)
            .checked(chosen)
            .focus_selected(chosen)
            .fill(if chosen { p.select } else { Color::TRANSPARENT }),
        p,
    )
    .child({
        // A radio in a fixed slot, centred on the row whatever its text.
        let ring = el()
            .key("mark")
            .size(16.0, 16.0)
            .center()
            .radius(8.0)
            .border(1.5, if chosen { p.accent } else { p.ink3 })
            .a11y_hidden();
        if chosen {
            ring.child(el().key("dot").size(8.0, 8.0).radius(4.0).fill(p.accent))
        } else {
            ring
        }
    })
    .child(
        col()
            .key("text")
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(title)
                    .key("title")
                    .font(ty::BODY_BOLD)
                    .color(p.ink)
                    .truncate(),
            )
            .child(
                text(detail)
                    .key("detail")
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .truncate(),
            ),
    )
}

pub(crate) fn scroll_list(key: &str, max_h: f32, list: El) -> El {
    col()
        .key(key.to_string())
        .w_full()
        .max_h(max_h)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
}

/// File a design under an existing project, a new one, or none.
pub fn file_dialog(s: &Studio, p: Pal, target: &Target) -> (String, Vec<El>, Vec<El>) {
    let lib = &s.library;
    let (design, current) = match target {
        Target::Current => (
            Some(s.project.title.clone()),
            s.doc_group().map(|g| g.id.clone()),
        ),
        Target::Record(id) => match lib.record(id) {
            Some(r) => (Some(title_of(r).to_string()), r.group.clone()),
            None => (None, None),
        },
    };
    let q = lib.picker.text.trim().to_lowercase();
    let none = target.clone();
    let mut list = col()
        .key("choices")
        .role("radiogroup")
        .label(t!("library.file.projects"))
        .w_full()
        .gap(2.0)
        .focus_group()
        .focus_follows()
        .child(
            picker_row(
                p,
                "choice-none".into(),
                t!("library.file.no_project"),
                t!("library.file.no_project_detail"),
                current.is_none(),
                t!("library.file.no_project").into(),
            )
            .on_press(move |s: &mut Studio| {
                s.prompt = None;
                s.file_design(&none, None);
            }),
        );
    let matches: Vec<&Group> = lib
        .projects
        .iter()
        .filter(|g| lib.group_matches(g, &q))
        .collect();
    for (i, g) in matches.iter().enumerate() {
        let count = lib.designs(Some(&g.id)).len();
        let mut detail = tn!("count.designs", count);
        if let Some(h) = lib.group_hint(g) {
            detail = format!("{h} · {detail}");
        }
        let (target, id) = (target.clone(), g.id.clone());
        list = list.child(
            picker_row(
                p,
                format!("choice-{i}"),
                &g.name,
                &detail,
                current.as_deref() == Some(g.id.as_str()),
                format!("{}, {detail}", g.name),
            )
            .on_press(move |s: &mut Studio| {
                s.prompt = None;
                s.file_design(&target, Some(id.clone()));
            }),
        );
    }
    if matches.is_empty() && !lib.projects.is_empty() {
        list = list.child(
            text(t!("library.file.no_match"))
                .key("no-match")
                .px(10.0)
                .py(8.0)
                .font(ty::SMALL)
                .color(p.ink2),
        );
    }
    let mut body = vec![];
    if !lib.projects.is_empty() {
        body.push(search_box(
            p,
            "picker-query",
            &lib.picker,
            t!("library.file.search_label"),
            t!("library.file.search_placeholder"),
            |s| &mut s.library.picker,
        ));
    }
    body.push(scroll_list("choices-scroll", 260.0, list));
    body.push(hairline(p, "new-rule"));
    let mut new_box = col().key("new-project").w_full().gap(6.0).child(field(
        p,
        &lib.new_name,
        FieldSpec::text(
            "picker-new-project",
            t!("library.file.new_project"),
            |s| &mut s.library.new_name,
            |_: &mut Studio, _: &mut Tx| {},
        )
        .placeholder(t!("library.project_name_placeholder")),
    ));
    if let Some(e) = &lib.new_error {
        new_box = new_box.child(text(e.clone()).key("error").font(ty::SMALL).color(p.bad));
    }
    body.push(new_box);
    let add_target = target.clone();
    let actions = vec![
        spacer(),
        button(
            p,
            "cancel",
            t!("common.cancel"),
            Kind::Secondary,
            true,
            |s, _| s.prompt = None,
        ),
        button(
            p,
            "confirm",
            t!("library.file.create_and_move"),
            Kind::Primary,
            !lib.new_name.text.trim().is_empty(),
            move |s, _| {
                let name = s.library.new_name.text.clone();
                match s.library.create_group(&name) {
                    Ok(id) => {
                        s.prompt = None;
                        s.library.new_error = None;
                        s.file_design(&add_target, Some(id));
                    }
                    Err(e) => s.library.new_error = Some(e),
                }
            },
        ),
    ];
    let title = match design {
        Some(design) => t!("library.file.title", design = design),
        None => t!("library.file.title_unknown").into(),
    };
    (title, body, actions)
}

/// File existing designs under a project. Several can be added before closing.
pub fn add_designs_dialog(s: &Studio, p: Pal, group: &str) -> (String, Vec<El>, Vec<El>) {
    let lib = &s.library;
    let name = lib.group(group).map(|g| g.name.clone());
    let q = lib.picker.text.trim().to_lowercase();
    let candidates: Vec<&Record> = lib
        .designs
        .iter()
        .filter(|r| r.group.as_deref() != Some(group) && lib.matches(r, &q))
        .collect();
    let mut list = col().key("candidates").w_full().gap(2.0);
    for (i, r) in candidates.iter().take(40).enumerate() {
        let place = lib.group_of(r).map_or_else(
            || t!("library.add.quick_label").to_string(),
            |g| t!("library.add.now_in", project = g.name),
        );
        let detail = format!("{place} · {}", tn!("count.variants", r.variant_count));
        let (id, gid) = (r.id.clone(), group.to_string());
        list = list.child(
            picker_row(
                p,
                format!("candidate-{i}"),
                title_of(r),
                &detail,
                false,
                match &name {
                    Some(name) => t!(
                        "library.add.candidate_label",
                        title = title_of(r),
                        project = name,
                        detail = detail
                    ),
                    None => t!(
                        "library.add.candidate_label_unknown",
                        title = title_of(r),
                        detail = detail
                    ),
                },
            )
            .role("button")
            .on_press(move |s: &mut Studio| {
                s.file_design(&Target::Record(id.clone()), Some(gid.clone()))
            }),
        );
    }
    if candidates.is_empty() {
        list = list.child(
            text(if q.is_empty() {
                t!("library.add.none_left")
            } else {
                t!("library.add.no_match")
            })
            .key("none")
            .px(10.0)
            .py(8.0)
            .font(ty::SMALL)
            .color(p.ink2)
            .wrap(),
        );
    } else if candidates.len() > 40 {
        list = list.child(
            text(tn!("library.add.overflow", candidates.len() - 40))
                .key("overflow")
                .px(10.0)
                .py(8.0)
                .font(ty::SMALL)
                .color(p.ink2),
        );
    }
    (
        match &name {
            Some(name) => t!("library.add.title", project = name),
            None => t!("library.add.title_unknown").into(),
        },
        vec![
            text(t!("library.add.explain"))
                .key("body")
                .font(ty::SMALL)
                .color(p.ink2)
                .wrap(),
            search_box(
                p,
                "picker-query",
                &lib.picker,
                t!("library.add.search_label"),
                t!("library.add.search_placeholder"),
                |s| &mut s.library.picker,
            ),
            scroll_list("candidates-scroll", 300.0, list),
        ],
        vec![
            spacer(),
            button(
                p,
                "confirm",
                t!("common.done"),
                Kind::Primary,
                true,
                |s, _| s.prompt = None,
            )
            .default_button(),
        ],
    )
}

pub fn rename_design_dialog(s: &Studio, p: Pal, id: &str) -> (String, Vec<El>, Vec<El>) {
    let mut body = vec![field(
        p,
        &s.library.design_name,
        FieldSpec::text(
            "design-name",
            t!("library.rename_design.field"),
            |s| &mut s.library.design_name,
            |_, _| {},
        ),
    )];
    if s.doc_id.as_deref() == Some(id) && s.dirty() {
        body.push(
            text(t!("library.rename_design.saves_edits"))
                .key("hint")
                .font(ty::SMALL)
                .color(p.ink2)
                .wrap(),
        );
    }
    let id = id.to_owned();
    (
        t!("library.rename_design.title").into(),
        body,
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            ),
            button(
                p,
                "confirm",
                t!("common.rename"),
                Kind::Primary,
                !s.library.design_name.text.trim().is_empty(),
                move |s, tx| s.rename_record(&id, tx),
            )
            .default_button(),
        ],
    )
}

pub fn remove_design_dialog(s: &Studio, p: Pal, id: &str) -> (String, Vec<El>, Vec<El>) {
    let title = match s.library.record(id) {
        Some(r) => t!("library.remove.title", title = title_of(r)),
        None => t!("library.remove.title_unknown").into(),
    };
    let id = id.to_owned();
    (
        title,
        vec![
            text(t!("library.remove.explain"))
                .key("body")
                .font(ty::BODY)
                .color(p.ink2)
                .wrap(),
        ],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            )
            .default_button(),
            button(
                p,
                "confirm",
                t!("library.remove.confirm"),
                Kind::Danger,
                true,
                move |s, _| {
                    s.prompt = None;
                    match s.library.remove(&id) {
                        Ok(()) => s.say(Tone::Info, t!("library.remove.done")),
                        Err(e) => s.say(Tone::Bad, e),
                    }
                },
            ),
        ],
    )
}

pub fn delete_dialog(s: &Studio, p: Pal, group: &str) -> (String, Vec<El>, Vec<El>) {
    let name = s.library.group(group).map(|g| g.name.clone());
    let count = s.library.designs(Some(group)).len();
    let id = group.to_string();
    (
        match &name {
            Some(name) => t!("library.delete_project.title", project = name),
            None => t!("library.delete_project.title_unknown").into(),
        },
        vec![
            text(tn!("library.delete_project.explain", count))
                .key("body")
                .font(ty::BODY)
                .color(p.ink2)
                .wrap(),
        ],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            )
            .default_button(),
            button(
                p,
                "confirm",
                t!("library.delete_project.confirm"),
                Kind::Danger,
                true,
                move |s, _| {
                    s.prompt = None;
                    match s.library.delete_group(&id) {
                        Ok(()) => {
                            go(s, Filter::Home);
                            s.say(
                                Tone::Info,
                                match &name {
                                    Some(name) => t!("library.delete_project.done", project = name),
                                    None => t!("library.delete_project.done_unknown").into(),
                                },
                            );
                        }
                        Err(e) => s.say(Tone::Bad, e),
                    }
                },
            ),
        ],
    )
}

pub fn conflict_dialog(
    s: &Studio,
    p: Pal,
    id: &str,
    original: &Path,
) -> (String, Vec<El>, Vec<El>) {
    let (copy_source, claim_id) = (id.to_string(), id.to_string());
    let here = s
        .path
        .as_ref()
        .map_or_else(String::new, |p| p.display().to_string());
    (
        t!("library.conflict.title").to_string(),
        vec![
            text(t!(
                "library.conflict.explain",
                original = original.display(),
                here = here
            ))
            .key("body")
            .font(ty::BODY)
            .color(p.ink2)
            .wrap(),
            text(t!("library.conflict.copy_explain"))
                .key("copy")
                .font(ty::SMALL)
                .color(p.ink2)
                .wrap(),
        ],
        vec![
            button(
                p,
                "claim",
                t!("library.conflict.use_this"),
                Kind::Quiet,
                true,
                move |s, _| s.claim_original(claim_id.clone()),
            )
            .help(t!("library.conflict.use_this_help")),
            spacer(),
            button(
                p,
                "cancel",
                t!("library.conflict.not_now"),
                Kind::Secondary,
                true,
                |s, _| {
                    s.prompt = None;
                    s.say(Tone::Info, t!("library.conflict.unlinked"));
                },
            ),
            button(
                p,
                "confirm",
                t!("library.conflict.register"),
                Kind::Primary,
                true,
                move |s, _| s.register_copy(copy_source.clone()),
            )
            .default_button(),
        ],
    )
}

/// The project's secondary actions, under its ⋯ on its page or at `at` where a right-click
/// on its sidebar row opened them: rename, pin and delete. Focus returns to `opener`.
pub(super) fn project_menu(p: Pal, g: &Group, opener: String, at: Option<[f32; 2]>) -> [El; 2] {
    use crate::ui_view::menus::{Item, Popup, popup_at};
    let (rename_id, name, pin_id, delete_id) =
        (g.id.clone(), g.name.clone(), g.id.clone(), g.id.clone());
    let pinned = g.pinned;
    let back = opener.clone();
    popup_at(
        p,
        Popup {
            key: "project-menu",
            opener,
            label: t!("library.project.menu_label", project = g.name),
            width: 230.0,
            close: |s| {
                s.library.menu_open = None;
                s.library.context = None;
            },
        },
        vec![
            Item::new(
                "menu-rename",
                t!("library.project.menu.rename"),
                true,
                Box::new(move |s, tx| {
                    // The name is edited in the project page's heading.
                    if s.library.filter != Filter::Group(rename_id.clone()) {
                        super::select_group(s, &rename_id);
                    }
                    s.library.renaming = Some(rename_id.clone());
                    // Start with the whole name selected so typing replaces it.
                    let mut edit = TextEdit::new(&name);
                    edit.set_selection(0, edit.text.len());
                    s.library.rename = edit;
                    s.library.rename_error = None;
                    tx.focus("field-rename", true);
                }),
            ),
            Item::new(
                "menu-pin",
                if pinned {
                    t!("library.project.menu.unpin")
                } else {
                    t!("library.project.menu.pin")
                },
                true,
                Box::new(move |s, tx| {
                    if let Err(e) = s.library.pin_group(&pin_id, !pinned) {
                        s.say(Tone::Bad, e);
                    }
                    tx.focus(back.clone(), true);
                }),
            ),
            Item::new(
                "menu-delete",
                t!("library.project.menu.delete"),
                true,
                Box::new(move |s, tx| {
                    s.prompt = Some(Prompt::DeleteGroup(delete_id.clone()));
                    // The safe default, with its ring showing however the menu was opened.
                    tx.focus_when_shown("cancel", true);
                }),
            )
            .danger(),
        ],
        at,
    )
}
