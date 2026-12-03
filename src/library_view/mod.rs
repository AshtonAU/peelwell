//! The project library: a floating sidebar with the project tree beside a desk of design
//! tiles. Selecting a project shows its overview; selecting a design opens it on the bench
//! without closing unsaved work.
use std::path::{Path, PathBuf};

use rune::{
    Color, Cursor, Cx, El, FileDialogOptions, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el,
    icon, row, spacer, text, text_input,
};

use crate::library::{
    ContextMenu, ContextTarget, Filter, Group, HomeList, PAGE, Preview, Record, now,
};
use crate::ui::{Action, PROJECT_EXT, Prompt, Studio, Target, Tone, fmt_size, ribbon_name};
use crate::ui_theme::{Elevation, FLOAT_GAP, Pal, R_CONTROL, R_PANEL, R_ROW, icons, pal, ty};
use crate::ui_widgets::{
    FieldSpec, Kind, Segment, button, field, hairline, icon_button, icon_text_button, name_title,
    overline, page_head, page_head_with, page_title, search_box, underline_tabs,
};

mod cards;
mod dialogs;
mod pages;
mod sidebar;

pub(crate) use cards::*;
pub(crate) use dialogs::*;
use pages::*;
use sidebar::*;

const SIDEBAR_W: f32 = 256.0;
/// The space between the sidebar and the page, and the page's own margins.
const SIDEBAR_GAP: f32 = 32.0;
const PAGE_PAD_L: f32 = 40.0;
const PAGE_PAD_R: f32 = 48.0;
/// Designs listed under a project in the sidebar before "more" links to its overview.
const TREE_CHILDREN: usize = 12;

/// Where the page's content starts in a window `width` points wide.
pub fn page_left(width: f32) -> f32 {
    if width >= 860.0 {
        FLOAT_GAP + SIDEBAR_W + SIDEBAR_GAP + PAGE_PAD_L
    } else {
        FLOAT_GAP
    }
}

pub fn open_recent(s: &mut Studio) {
    let Some(path) = s.library.pending.take() else {
        return;
    };
    let relocate = s.library.relocating.take();
    s.open_path_linked(&path, relocate);
    if s.library_open {
        s.library.refresh();
    }
}

pub(crate) fn request_path(s: &mut Studio, tx: &mut Tx, path: &Path, relocate: Option<String>) {
    s.library.pending = Some(path.to_path_buf());
    s.library.relocating = relocate;
    s.request(Action::OpenRecent, tx);
}

fn locate_file(s: &mut Studio, tx: &mut Tx, old: PathBuf, id: String) {
    if s.job.is_some() {
        return s.say(Tone::Warn, t!("library.locate.busy"));
    }
    let options = FileDialogOptions {
        title: t!("library.locate.dialog_title").into(),
        directory: old.parent().filter(|p| p.is_dir()).map(Path::to_path_buf),
        ..Default::default()
    }
    .filter(t!("library.locate.file_type"), &[PROJECT_EXT, "json"]);
    tx.open_file(options, move |s: &mut Studio, result, tx| match result {
        Ok(Some(path)) => request_path(s, tx, &path, Some(id.clone())),
        Ok(None) => (),
        Err(e) => s.say(Tone::Bad, t!("library.locate.picker_failed", error = e)),
    });
}

/// Opens the project picker for a design with an empty search and new-project field.
pub fn open_assign(s: &mut Studio, tx: &mut Tx, target: Target) {
    s.library.picker = TextEdit::new("");
    s.library.new_name = TextEdit::new("");
    s.library.new_error = None;
    s.prompt = Some(Prompt::FileDesign(target));
    tx.focus("picker-query", true);
}

pub(crate) fn go(s: &mut Studio, filter: Filter) {
    s.library.menu_open = None;
    s.library.tile_menu = None;
    s.library.context = None;
    if s.library.filter != filter {
        s.library.shown = PAGE;
        s.library.renaming = None;
    }
    s.library.filter = filter;
}

fn select_group(s: &mut Studio, id: &str) {
    go(s, Filter::Group(id.to_string()));
    if let Err(e) = s.library.set_collapsed(id, false) {
        s.say(Tone::Bad, e);
    }
}

fn toggle_group(s: &mut Studio, id: &str) {
    let collapsed = s.library.group(id).is_some_and(|g| g.collapsed);
    if let Err(e) = s.library.set_collapsed(id, !collapsed) {
        s.say(Tone::Bad, e);
    }
}

fn action_button(
    p: Pal,
    label: &str,
    key: &str,
    action: Action,
    primary: bool,
    enabled: bool,
) -> El {
    button(
        p,
        key,
        label,
        if primary {
            Kind::Primary
        } else {
            Kind::Secondary
        },
        enabled,
        move |s, tx| {
            if action == Action::New {
                s.library.new_for = None;
            }
            s.request(action, tx)
        },
    )
}

fn new_design_in(p: Pal, key: &str, group: &str, enabled: bool) -> El {
    let group = group.to_string();
    button(
        p,
        key,
        t!("library.new_design"),
        Kind::Primary,
        enabled,
        move |s, tx| {
            s.library.new_for = Some(group.clone());
            s.request(Action::New, tx);
        },
    )
    .help(t!("library.new_design_in_project_help"))
}

pub(crate) fn query(s: &Studio) -> String {
    s.library.search.text.trim().to_lowercase()
}

fn title_of(r: &Record) -> &str {
    if r.title.trim().is_empty() {
        t!("library.untitled_design")
    } else {
        &r.title
    }
}

/// A design row's accessible name: "Open Pantry jars, 2 variants" or, when its file has gone
/// missing, "Locate …". `details` are its facts, in order.
fn design_label(title: &str, missing: bool, details: &[String]) -> String {
    let details = details.join(", ");
    if missing {
        t!(
            "library.design.locate_label",
            title = title,
            details = details
        )
    } else {
        t!(
            "library.design.open_label",
            title = title,
            details = details
        )
    }
}

fn open_record(s: &mut Studio, tx: &mut Tx, id: &str) {
    s.library.pending_variant = None;
    open_design(s, tx, id);
}

/// Opens a design on one of its variants. The name guards against a reordered file.
fn open_variant(s: &mut Studio, tx: &mut Tx, id: &str, index: usize, name: &str) {
    if s.doc_id.as_deref() == Some(id) {
        let at = s
            .project
            .variants
            .iter()
            .position(|v| v.name == name)
            .unwrap_or(index);
        s.select_variant(at);
        s.open_tab(crate::ui::Tab::Artwork);
        return;
    }
    s.library.pending_variant = Some((index, name.to_string()));
    open_design(s, tx, id);
}

fn open_design(s: &mut Studio, tx: &mut Tx, id: &str) {
    let Some(r) = s.library.record(id) else {
        return;
    };
    let (path, id) = (r.path.clone(), r.id.clone());
    if s.library.unavailable.contains(&id) {
        locate_file(s, tx, path, id);
    } else if s.doc_id.as_deref() == Some(id.as_str()) {
        // Already on the bench, perhaps with unsaved edits: just go back to it.
        s.library_open = false;
    } else {
        request_path(s, tx, &path, None);
    }
}

/// Opens the menu for `target` at a right-click's point, with its first item focused.
fn open_context(s: &mut Studio, target: ContextTarget, at: [f32; 2], opener: String, tx: &mut Tx) {
    if s.job.is_some() {
        return;
    }
    s.library.menu_open = None;
    s.library.tile_menu = None;
    let first = match &target {
        ContextTarget::Design(id) => match s.library.record(id) {
            Some(r) => cards::tile_first(s, r),
            None => return,
        },
        ContextTarget::Project(_) => "menu-rename".to_string(),
    };
    s.library.context = Some(ContextMenu { target, at, opener });
    tx.focus_when_shown(first, true);
}

/// A design's tile or sidebar row: drag it onto a project to file it, or right-click it for
/// the same actions as its tile's ⋯ menu. Focus returns to `opener` when that menu closes.
fn filing_source(face: El, id: &str, opener: String) -> El {
    let id = id.to_owned();
    let menu_id = id.clone();
    face.on_secondary_press(move |s: &mut Studio, at, tx| {
        open_context(
            s,
            ContextTarget::Design(menu_id.clone()),
            [at.x, at.y],
            opener.clone(),
            tx,
        )
    })
    .on_drag(move |s: &mut Studio, d, tx| {
        if d.phase == rune::Phase::Down || d.cancelled() {
            s.library.filing_drag = None;
            return;
        }
        if s.library.filing_drag.is_none() && d.dx.hypot(d.dy) < 5.0 {
            return;
        }
        let point = d.window_point();
        let released = d.phase == rune::Phase::Up;
        if !released {
            s.library.filing_drag = Some(crate::library::FilingDrag {
                design: id.clone(),
                point,
                over: None,
            });
        }
        let design = id.clone();
        tx.element_at_in(
            "sidebar-slot",
            point[0],
            point[1],
            move |s: &mut Studio, hit, _| {
                let target = hit.as_ref().and_then(|hit| {
                    hit.path().split('/').find_map(|key| {
                        let group = key.strip_prefix("g-")?;
                        if group == "unfiled" {
                            Some(Filter::Unfiled)
                        } else {
                            s.library.group(group).map(|g| Filter::Group(g.id.clone()))
                        }
                    })
                });
                if released {
                    s.library.filing_drag = None;
                    let group = match target {
                        Some(Filter::Unfiled) => None,
                        Some(Filter::Group(id)) => Some(id),
                        _ => return,
                    };
                    s.file_design(&Target::Record(design), group);
                } else if let Some(drag) = &mut s.library.filing_drag {
                    drag.over = target;
                }
            },
        );
    })
}

fn filing_target(s: &Studio, p: Pal, row: El, target: &Filter) -> El {
    if s.library
        .filing_drag
        .as_ref()
        .and_then(|drag| drag.over.as_ref())
        == Some(target)
    {
        row.fill(p.select).border(2., p.accent)
    } else {
        row
    }
}

// ---- Page ----------------------------------------------------------------------------------

pub fn view(s: &Studio, cx: &mut Cx<Studio>) -> El {
    let p = pal();
    let size = cx.layout_size("library-root").unwrap_or([1240.0, 820.0]);
    let width = size[0];
    let with_nav = width >= 860.0;
    let (pad_l, pad_r) = if with_nav {
        (PAGE_PAD_L, PAGE_PAD_R)
    } else {
        (22.0, 22.0)
    };
    let body_width = width
        - if with_nav {
            FLOAT_GAP + SIDEBAR_W + SIDEBAR_GAP
        } else {
            0.0
        };
    let content = body_width - pad_l - pad_r;
    let compact = body_width < 640.0;
    let lib = &s.library;
    let parts = match &lib.filter {
        Filter::Home => home_page(s, p, content, compact),
        Filter::Unfiled => unfiled_page(s, p, compact, content),
        Filter::Stock => crate::stock_view::page(s, p, compact),
        Filter::Assets if s.features().assets => crate::asset_view::page(s, p, compact),
        Filter::Assets => home_page(s, p, content, compact),
        Filter::Group(id) => match lib.group(id) {
            Some(g) => group_page(s, p, g, compact, content),
            None => home_page(s, p, content, compact),
        },
    };
    let mut body = col()
        .key("library-content")
        .w_full()
        .pl(pad_l)
        .pr(pad_r)
        .pt(if with_nav { 40.0 } else { 22.0 })
        .pb(80.0)
        .gap(26.0);
    if !with_nav {
        body = body.child(sidebar_search(s, p)).child(
            row()
                .key("small-nav")
                .w_full()
                .gap(4.0)
                .center_y()
                .child(button(
                    p,
                    "small-home",
                    t!("library.nav.all_designs"),
                    Kind::Quiet,
                    true,
                    |s, _| go(s, Filter::Home),
                ))
                .child(button(
                    p,
                    "small-unfiled",
                    t!("library.nav.quick_labels"),
                    Kind::Quiet,
                    true,
                    |s, _| go(s, Filter::Unfiled),
                ))
                .child(button(
                    p,
                    "small-stock",
                    t!("inventory.title"),
                    Kind::Quiet,
                    true,
                    |s, _| s.open_stock(),
                ))
                .child(if s.features().assets {
                    button(
                        p,
                        "small-assets",
                        t!("library.nav.assets"),
                        Kind::Quiet,
                        true,
                        |s, _| go(s, Filter::Assets),
                    )
                } else {
                    el().key("small-assets")
                })
                .child(spacer())
                .child(icon_button(
                    p,
                    "small-settings",
                    &icons::GEAR,
                    t!("common.settings"),
                    true,
                    |s, _| s.show_settings(),
                )),
        );
    }
    if s.prefs.needs_replacement()
        && let Some(warning) = &s.prefs.problem
    {
        body = body.child(
            col()
                .key("settings-warning")
                .gap(8.0)
                .items_start()
                .child(
                    text(warning)
                        .key("reason")
                        .role("alert")
                        .font(ty::BODY)
                        .color(p.warn)
                        .wrap(),
                )
                .child(button(
                    p,
                    "settings-warning-open",
                    t!("common.settings"),
                    Kind::Secondary,
                    true,
                    |s: &mut Studio, _| s.show_settings(),
                )),
        );
    }
    if let Some(warning) = &lib.warning {
        let mut warning = col().key("catalogue-warning").gap(8.0).items_start().child(
            text(warning)
                .key("library-warning")
                .role("alert")
                .font(ty::BODY)
                .color(p.warn)
                .wrap(),
        );
        if lib.can_rebuild {
            warning = warning.child(button(
                p,
                "rebuild-catalogue",
                t!("catalogue.rebuild"),
                Kind::Secondary,
                true,
                |s: &mut Studio, _| s.library.rebuild_catalogue(),
            ));
        }
        body = body.child(warning);
    }
    for part in parts {
        body = body.child(part);
    }
    let mut shell = row().key("library-shell").w_full().grow(1.0).min_h(0.0);
    if with_nav {
        shell = shell
            .child(
                col()
                    .key("sidebar-slot")
                    .h_full()
                    .pl(FLOAT_GAP)
                    .py(FLOAT_GAP)
                    .child(sidebar(s, p)),
            )
            .child(el().key("sidebar-gap").w(SIDEBAR_GAP).a11y_hidden());
    }
    shell = shell.child(
        col()
            .key("library-scroll")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(body),
    );
    let mut root = col()
        .key("library-root")
        .w_full()
        .h_full()
        .fill(p.chrome)
        .child(shell);
    if let (Some(open), Filter::Group(id)) = (&lib.menu_open, &lib.filter)
        && open == id
        && let Some(g) = lib.group(id)
    {
        let [scrim, menu] = project_menu(p, g, "project-more".into(), None);
        root = root.child(scrim).child(menu);
    }
    if let Some(id) = tile_menu_target(s)
        && let Some([scrim, menu]) = tile_menu(s, p, id)
    {
        root = root.child(scrim).child(menu);
    }
    if let Some([scrim, menu]) = context_menu(s, p) {
        root = root.child(scrim).child(menu);
    }
    if let Some(drag) = &lib.filing_drag
        && let Some(record) = lib.record(&drag.design)
    {
        root = root.child(
            row()
                .key("filing-ghost")
                .absolute(
                    (drag.point[0] + 12.).clamp(0., (width - 208.).max(0.)),
                    drag.point[1] + 12.,
                )
                .max_w(200.)
                .h(32.)
                .px(12.)
                .center_y()
                .gap(8.)
                .radius(R_CONTROL)
                .fill(p.popover)
                .float()
                .a11y_hidden()
                .child(icon(&icons::QUICK, 16.).key("icon").color(p.accent))
                .child(
                    text(title_of(record))
                        .key("title")
                        .font(ty::BUTTON)
                        .color(p.ink)
                        .truncate(),
                ),
        );
    }
    root
}

/// The menu a right-click opened, while its design or project is still in the library.
fn context_menu(s: &Studio, p: Pal) -> Option<[El; 2]> {
    let ctx = s.library.context.as_ref()?;
    match &ctx.target {
        ContextTarget::Design(id) => Some(cards::design_menu(
            s,
            p,
            s.library.record(id)?,
            ctx.opener.clone(),
            Some(ctx.at),
        )),
        ContextTarget::Project(id) => Some(project_menu(
            p,
            s.library.group(id)?,
            ctx.opener.clone(),
            Some(ctx.at),
        )),
    }
}

/// The design whose tile menu is open, while its tile still shows where the menu opened.
fn tile_menu_target(s: &Studio) -> Option<&str> {
    let (id, index) = s.library.tile_menu.as_ref()?;
    let listed = listed(s);
    (*index < s.library.shown && listed.get(*index).is_some_and(|r| &r.id == id))
        .then_some(id.as_str())
}

/// Closes a tile menu once searching or another change removes its tile or moves it to
/// another place, so the menu never hangs over a different design. Run before each frame;
/// true when it closed one.
pub fn settle_tile_menu(s: &mut Studio) -> bool {
    if s.library.tile_menu.is_none() || tile_menu_target(s).is_some() {
        return false;
    }
    s.library.tile_menu = None;
    true
}
