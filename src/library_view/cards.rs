//! Pieces shared by the library pages: search box, design tiles and their grid, samples,
//! empty states and page headings.

use super::*;
use crate::ui_view::menus::{Item, Popup, first_enabled};

/// The space between tiles across and down.
const TILE_GAP_X: f32 = 24.0;
const TILE_GAP_Y: f32 = 32.0;
const TILE_MIN: f32 = 280.0;
const TILE_MAX: f32 = 360.0;

/// When a design was last opened or saved, in the compact form a tile has room for:
/// "used just now", "used 5m ago".
pub(super) fn used_ago(timestamp: u64) -> String {
    crate::i18n::used_ago(now().saturating_sub(timestamp))
}

pub(crate) fn empty_state(p: Pal, heading: &str, detail: &str, clear: bool) -> El {
    let mut empty = col()
        .key("empty")
        .w_full()
        .px(28.0)
        .py(26.0)
        .gap(6.0)
        .radius(R_PANEL)
        .fill(p.tint)
        .child(text(heading).key("title").font(ty::TILE_TITLE).color(p.ink))
        .child(
            text(detail)
                .key("explanation")
                .font(ty::BODY)
                .color(p.ink2)
                .max_w(560.0)
                .wrap(),
        );
    if clear {
        empty = empty.child(row().key("clear-row").pt(8.0).child(button(
            p,
            "clear",
            t!("library.empty.clear_search"),
            Kind::Secondary,
            true,
            |s, _| s.library.search = TextEdit::new(""),
        )));
    }
    empty
}

/// How many tiles fit across `width` points, and how wide each is.
pub(super) fn tile_grid(width: f32) -> (usize, f32) {
    let width = width.max(TILE_MIN);
    let columns = ((width + TILE_GAP_X) / (TILE_MIN + TILE_GAP_X))
        .floor()
        .clamp(1.0, 6.0) as usize;
    let each = (width - TILE_GAP_X * (columns as f32 - 1.0)) / columns as f32;
    (columns, each.min(TILE_MAX))
}

/// Tiles laid out `width` points across, a row at a time.
fn grid(key: &str, width: f32, tiles: Vec<El>) -> El {
    let (columns, _) = tile_grid(width);
    let mut list = col().key(key.to_string()).w_full().gap(TILE_GAP_Y);
    let mut tiles = tiles.into_iter().peekable();
    let mut r = 0;
    while tiles.peek().is_some() {
        let mut line = row().key(format!("tiles-{r}")).w_full().gap(TILE_GAP_X);
        for tile in tiles.by_ref().take(columns) {
            line = line.child(tile);
        }
        list = list.child(line);
        r += 1;
    }
    list
}

/// A paged grid of design tiles, or its empty state.
pub(super) fn design_list(
    s: &Studio,
    p: Pal,
    rows: &[&Record],
    width: f32,
    show_group: bool,
    empty: El,
) -> El {
    let list = col().key("designs").w_full().gap(TILE_GAP_Y);
    if rows.is_empty() {
        return list.child(empty);
    }
    let (_, tile_w) = tile_grid(width);
    let tiles = rows
        .iter()
        .take(s.library.shown)
        .enumerate()
        .map(|(i, r)| design_tile(s, p, r, i, tile_w, show_group))
        .collect();
    let mut list = list.child(grid("tile-grid", width, tiles));
    if rows.len() > s.library.shown {
        let remaining = rows.len() - s.library.shown;
        list = list.child(
            row()
                .key("more")
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    text(tn!(
                        "library.list.showing",
                        rows.len(),
                        shown = crate::i18n::count(s.library.shown)
                    ))
                    .key("count")
                    .font(ty::META)
                    .color(p.ink2),
                )
                .child(button(
                    p,
                    "show-more",
                    &tn!("library.list.show_more", remaining.min(PAGE)),
                    Kind::Secondary,
                    true,
                    |s, _| s.library.shown += PAGE,
                )),
        );
    }
    list
}

/// The quiet plate a proof sits on, `w` by `h` points.
fn plate(p: Pal, w: f32, h: f32) -> El {
    col()
        .key("plate")
        .size(w, h)
        .center()
        .radius(R_PANEL)
        .fill(p.tint)
}

/// The artwork on a plate, at most `max_w` by `max_h` points, lifted like a real label.
fn plate_art(preview: &Preview, max_w: f32, max_h: f32) -> El {
    let w = max_w.min(max_h * preview.ratio);
    el().key("artwork")
        .size(w, w / preview.ratio)
        .radius(3.0)
        .pixels(&preview.pixels)
        .label_lift()
        .a11y_hidden()
}

/// The tile's second line: where it lives, its variants, and how far printing has got.
fn tile_sub(s: &Studio, p: Pal, r: &Record, show_group: bool) -> (El, String) {
    let missing = s.library.unavailable.contains(&r.id);
    let q = query(s);
    let mut line = row().key("sub").w_full().gap(12.0).center_y().px(2.0);
    let quiet = |key: &str, words: String| {
        text(words)
            .key(key.to_string())
            .font(ty::META)
            .color(p.ink2)
            .shrink()
            .min_w(0.0)
            .truncate()
    };
    if missing {
        let words = t!("library.card.missing").to_string();
        line = line.child(
            text(words.clone())
                .key("missing")
                .font(ty::META)
                .color(p.warn)
                .truncate(),
        );
        return (line, words);
    }
    let mut parts = Vec::new();
    if show_group {
        parts.push(s.library.group_of(r).map_or_else(
            || t!("library.card.quick_label").to_string(),
            |g| g.name.clone(),
        ));
    }
    parts.push(tn!("count.variants", r.variant_count));
    if let Some(v) = r.matching_variant(&q) {
        // The match is what the search found, so it gets a line of its own.
        let matched = if v.detail.is_empty() {
            t!("library.card.matches_variant", name = v.name)
        } else {
            t!(
                "library.card.matches_variant_detail",
                name = v.name,
                detail = v.detail
            )
        };
        let spoken = format!("{}, {matched}", parts.join(", "));
        for (i, part) in parts.into_iter().enumerate() {
            line = line.child(quiet(&format!("fact-{i}"), part));
        }
        let found = row().key("match").w_full().px(2.0).child(
            text(matched)
                .key("text")
                .font(ty::META)
                .color(p.ink)
                .shrink()
                .min_w(0.0)
                .truncate(),
        );
        return (
            col()
                .key("sub")
                .w_full()
                .gap(4.0)
                .child(line.key("facts"))
                .child(found),
            spoken,
        );
    }
    let mut spoken = parts.join(", ");
    if r.proofs == 0 && !show_group {
        let used = used_ago(r.last_used);
        spoken.push_str(&format!(", {used}"));
        parts.push(used);
    }
    // Facts sit apart in space rather than strung together with separators.
    for (i, part) in parts.into_iter().enumerate() {
        line = line.child(quiet(&format!("fact-{i}"), part));
    }
    if r.proofs == 0 {
        return (line, spoken);
    }
    if r.printed == 0 {
        let approved = tn!("library.card.approved", r.proofs);
        spoken.push_str(&format!(", {approved}"));
        line = line.child(
            row()
                .key("approved")
                .gap(4.0)
                .center_y()
                .child(
                    icon(&icons::APPROVED, 14.0)
                        .key("mark")
                        .color(p.ok)
                        .a11y_hidden(),
                )
                .child(text(approved).key("text").font(ty::META_STRONG).color(p.ok)),
        );
    } else {
        let printed = tn!(
            "library.card.printed",
            r.ordered,
            printed = crate::i18n::count(r.printed)
        );
        spoken.push_str(&format!(", {printed}"));
        line = line
            .child(crate::ui_widgets::progress_bar(p, "progress", r.printed, r.ordered).w(64.0))
            .child(
                text(printed)
                    .key("printed")
                    .font(ty::META)
                    .color(p.ink2)
                    .shrink()
                    .min_w(0.0)
                    .truncate(),
            );
    }
    if r.unconfirmed > 0 {
        let pending = tn!("library.card.unconfirmed", r.unconfirmed);
        spoken.push_str(&format!(", {pending}"));
        line = line.child(
            text(pending)
                .key("unconfirmed")
                .font(ty::META_STRONG)
                .color(p.warn),
        );
    }
    (line, spoken)
}

/// A saved design as a tile: its proof on a plate, then its title, size and model, then its
/// project, variants and printing progress. The design menu
/// shows on hover or when keyboard focus reaches the tile.
pub(super) fn design_tile(
    s: &Studio,
    p: Pal,
    r: &Record,
    index: usize,
    tile_w: f32,
    show_group: bool,
) -> El {
    let enabled = s.job.is_none();
    let missing = s.library.unavailable.contains(&r.id);
    let on_bench = s.doc_id.as_deref() == Some(r.id.as_str());
    let title = title_of(r);
    let plate_h = (tile_w * 206.0 / 328.0).clamp(150.0, 228.0);
    let mut face = plate(p, tile_w, plate_h);
    match s.library.preview(&r.id) {
        // The stored thumbnail is sampled from the rendered 1-bit mask in the first variant's
        // stock and ribbon; keep its exact aspect.
        Some(preview) => {
            face = face.child(plate_art(
                &preview,
                tile_w * 250.0 / 328.0,
                plate_h * 140.0 / 206.0,
            ))
        }
        None => {
            face = face.child(
                text(t!("library.card.no_preview"))
                    .key("none")
                    .font(ty::META)
                    .color(p.ink2),
            )
        }
    }
    if r.pinned {
        face = face.child(
            icon(&icons::PIN, 16.0)
                .key("pin")
                .absolute(12.0, 12.0)
                .color(p.accent)
                .a11y_hidden(),
        );
    }
    if on_bench {
        face = face.child(
            row()
                .key("bench")
                .absolute(12.0, plate_h - 34.0)
                .h(22.0)
                .px(8.0)
                .gap(6.0)
                .center_y()
                .radius(6.0)
                .fill(p.panel)
                .a11y_hidden()
                .child(
                    el().key("dot")
                        .size(6.0, 6.0)
                        .radius(3.0)
                        .fill(if s.dirty() { p.warn } else { p.ok }),
                )
                .child(
                    text(t!("library.card.on_bench"))
                        .key("text")
                        .font(ty::SMALL)
                        .color(p.ink),
                ),
        );
    }
    // The hover and focus ring around the plate.
    face = face.child(
        el().key("ring")
            .absolute(0.0, 0.0)
            .size(tile_w, plate_h)
            .radius(R_PANEL)
            .border(1.5, if on_bench { p.accent } else { p.ink })
            .group_opacity(if on_bench { 1.0 } else { 0.0 }, 1.0)
            .a11y_hidden(),
    );
    let measure = match &r.printer {
        Some(model) => format!("{} · {model}", fmt_size(r.width_mm, r.height_mm)),
        None => fmt_size(r.width_mm, r.height_mm),
    };
    let (mut sub, mut spoken) = tile_sub(s, p, r, show_group);
    if let Some((reference, status)) = &r.job {
        let status = crate::order_view::business::status_name(*status);
        let summary = if reference.is_empty() {
            status.to_owned()
        } else {
            format!("{reference} · {status}")
        };
        spoken.push_str(&format!(", {summary}"));
        sub = col().key("tile-meta").w_full().gap(4.).child(sub).child(
            text(summary)
                .key("job")
                .px(2.)
                .font(ty::META_STRONG)
                .color(p.ink2)
                .truncate(),
        );
    }
    let id = r.id.clone();
    // A search that matched one of the design's variants opens the design at that variant.
    let q = query(s);
    let matched = r.matching_variant(&q).and_then(|v| {
        r.variants
            .iter()
            .position(|x| std::ptr::eq(x, v))
            .map(|i| (i, v.name.clone()))
    });
    let mut open = col()
        .key("open")
        .w_full()
        .gap(14.0)
        .radius(R_PANEL)
        .role("button")
        .label({
            let mut details = vec![measure.clone(), spoken];
            if r.pinned {
                details.push(t!("library.design.pinned").into());
            }
            if on_bench {
                details.push(t!("library.design.on_bench").into());
            }
            design_label(title, missing, &details)
        })
        .child(face)
        .child(
            col()
                .key("words")
                .w_full()
                .gap(4.0)
                .a11y_hidden()
                .child(
                    row()
                        .key("meta")
                        .w_full()
                        .px(2.0)
                        .gap(10.0)
                        .center_y()
                        .child(
                            text(title)
                                .key("title")
                                .font(ty::TILE_TITLE)
                                .color(p.ink)
                                .truncate()
                                .grow(1.0)
                                .min_w(0.0),
                        )
                        .child(text(measure).key("size").font(ty::MONO_SMALL).color(p.ink2)),
                )
                .child(sub),
        );
    if enabled {
        open = filing_source(open, &r.id, format!("tile-more-{}", r.id))
            .focusable(true)
            .focus_ring(2.0, 4.0, p.accent)
            .cursor(Cursor::Pointer)
            .on_press_tx(move |s: &mut Studio, tx| match &matched {
                Some((index, name)) => open_variant(s, tx, &id, *index, name),
                None => open_record(s, tx, &id),
            });
    } else {
        open = open.disabled(true);
    }
    let menu_open = s
        .library
        .tile_menu
        .as_ref()
        .is_some_and(|(open, _)| open == &r.id);
    let menu_id = r.id.clone();
    // Keyed by the design, so the menu hangs from this tile wherever filtering moves it.
    let more_key = format!("tile-more-{}", r.id);
    let more = row()
        .key(more_key)
        .role("button")
        .label(t!("library.card.more_label", title = title))
        .help(t!("library.card.more_help"))
        .expanded(menu_open)
        .absolute(tile_w - 40.0, 10.0)
        .size(30.0, 30.0)
        .center()
        .radius(R_CONTROL)
        .fill(p.panel)
        .float()
        .focusable(true)
        .focus_ring(2.0, 2.0, p.accent)
        .hover(p.hover)
        .press(p.press)
        .cursor(Cursor::Pointer)
        .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
        .on_press_tx(move |s: &mut Studio, tx| {
            if menu_open {
                s.library.tile_menu = None;
            } else {
                s.library.tile_menu = Some((menu_id.clone(), index));
                if let Some(r) = s.library.record(&menu_id) {
                    tx.focus(first_enabled(&tile_items(s, r), TILE_MENU), true);
                }
            }
        })
        .child(
            icon(&icons::MORE, 16.0)
                .key("icon")
                .color(p.ink)
                .a11y_hidden(),
        );
    col()
        .key(format!("card-{index}"))
        .w(tile_w)
        .hover_group()
        .child(open)
        .child(more)
}

const TILE_MENU: &str = "tile-menu";

/// The ⋯ menu for design `id`, hanging from its tile.
pub(super) fn tile_menu(s: &Studio, p: Pal, id: &str) -> Option<[El; 2]> {
    let r = s.library.record(id)?;
    Some(design_menu(s, p, r, format!("tile-more-{}", r.id), None))
}

/// A design's actions: under its tile's ⋯, or at `at` where a right-click on its tile or
/// sidebar row opened them. Focus returns to `opener`.
pub(super) fn design_menu(
    s: &Studio,
    p: Pal,
    r: &Record,
    opener: String,
    at: Option<[f32; 2]>,
) -> [El; 2] {
    crate::ui_view::menus::popup_at(
        p,
        Popup {
            key: TILE_MENU,
            opener,
            label: t!("library.card.menu_label", title = title_of(r)),
            width: 230.0,
            close: |s| {
                s.library.tile_menu = None;
                s.library.context = None;
            },
        },
        tile_items(s, r),
        at,
    )
}

/// The first enabled item of design `r`'s actions, where focus starts when they open.
pub(super) fn tile_first(s: &Studio, r: &Record) -> String {
    first_enabled(&tile_items(s, r), TILE_MENU)
}

/// A design tile's ⋯ choices.
fn tile_items(s: &Studio, r: &Record) -> Vec<Item> {
    let missing = s.library.unavailable.contains(&r.id);
    let enabled = s.job.is_none();
    let mut items = Vec::new();
    if missing {
        let (path, locate_id) = (r.path.clone(), r.id.clone());
        items.push(Item::new(
            "tile-first",
            t!("library.card.menu.locate"),
            enabled,
            Box::new(move |s, tx| locate_file(s, tx, path.clone(), locate_id.clone())),
        ));
    } else {
        let (pin_id, path) = (r.id.clone(), r.path.clone());
        let pinned = r.pinned;
        items.push(Item::new(
            "tile-first",
            if pinned {
                t!("library.card.menu.unpin")
            } else {
                t!("library.card.menu.pin")
            },
            true,
            Box::new(move |s, _| {
                if let Err(e) = s.library.pin(&pin_id, !pinned) {
                    s.say(Tone::Warn, e);
                }
            }),
        ));
        let rename_id = r.id.clone();
        items.push(Item::new(
            "tile-rename",
            t!("library.card.menu.rename"),
            enabled,
            Box::new(move |s, tx| {
                if let Some(r) = s.library.record(&rename_id) {
                    s.library.design_name = TextEdit::new(&r.title);
                    s.prompt = Some(Prompt::RenameDesign(rename_id.clone()));
                    tx.focus("field-design-name", true);
                }
            }),
        ));
        let copy_id = r.id.clone();
        items.push(Item::new(
            "tile-duplicate",
            t!("library.card.menu.duplicate"),
            enabled,
            Box::new(move |s, tx| s.duplicate_record(&copy_id, tx)),
        ));
        items.push(Item::new(
            "tile-show",
            t!("library.card.menu.show_in_folder"),
            true,
            Box::new(move |s, _| crate::desktop::reveal(s, &path)),
        ));
    }
    let move_id = r.id.clone();
    items.push(
        Item::new(
            "tile-move",
            t!("library.card.menu.move"),
            true,
            Box::new(move |s, tx| open_assign(s, tx, Target::Record(move_id.clone()))),
        )
        .hint(s.library.group_of(r).map_or_else(
            || t!("library.card.quick_label").to_string(),
            |g| g.name.clone(),
        )),
    );
    let remove_id = r.id.clone();
    items.push(Item::new(
        "tile-remove",
        t!("library.card.menu.remove"),
        enabled,
        Box::new(move |s, tx| {
            s.prompt = Some(Prompt::RemoveDesign(remove_id.clone()));
            tx.focus("cancel", true);
        }),
    ));
    items
}

/// The bundled sample design, as tiles that open it at each variant.
pub(super) fn samples(s: &Studio, p: Pal, width: f32, enabled: bool) -> El {
    let (columns, tile_w) = tile_grid(width);
    let tile_w = if columns >= s.library.samples.len() {
        tile_w
    } else {
        ((width - TILE_GAP_X * (s.library.samples.len() as f32 - 1.0))
            / s.library.samples.len().max(1) as f32)
            .max(160.0)
    };
    let plate_h = (tile_w * 160.0 / 328.0).clamp(110.0, 170.0);
    let mut tiles = row().key("specimens").w_full().gap(TILE_GAP_X);
    for item in &s.library.samples {
        let variant = item.variant;
        let finish = t!(
            "library.sample.finish",
            ribbon = ribbon_name(item.ribbon),
            stock = crate::ui::stock_in_sentence(item.stock)
        );
        let mut tile = col()
            .key(format!("sample-{variant}"))
            .w(tile_w)
            .gap(12.0)
            .radius(R_PANEL)
            .role("button")
            .label(t!(
                "library.sample.open_label",
                name = item.name,
                finish = finish
            ))
            .hover_group()
            .child(
                plate(p, tile_w, plate_h)
                    .child(plate_art(&item.preview, tile_w * 0.62, plate_h * 0.62))
                    .child(
                        el().key("ring")
                            .absolute(0.0, 0.0)
                            .size(tile_w, plate_h)
                            .radius(R_PANEL)
                            .border(1.5, p.ink)
                            .group_opacity(0.0, 1.0)
                            .a11y_hidden(),
                    ),
            )
            .child(
                row()
                    .key("details")
                    .w_full()
                    .px(2.0)
                    .gap(10.0)
                    .center_y()
                    .a11y_hidden()
                    .child(
                        text(&item.name)
                            .key("name")
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0)
                            .font(ty::TILE_TITLE)
                            .color(p.ink),
                    )
                    .child(text(finish).key("finish").font(ty::META).color(p.ink2)),
            );
        if enabled {
            tile = tile
                .focusable(true)
                .focus_ring(2.0, 4.0, p.accent)
                .cursor(Cursor::Pointer)
                .on_press_tx(move |s: &mut Studio, tx| {
                    s.request(Action::SampleVariant(variant), tx)
                });
        } else {
            tile = tile.disabled(true).focusable(false);
        }
        tiles = tiles.child(tile);
    }
    col()
        .key("sample-collection")
        .w_full()
        .gap(18.0)
        .child(
            row()
                .key("sample-heading")
                .w_full()
                .items_end()
                .gap(16.0)
                .child(
                    col()
                        .key("sample-title")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(overline(p, "over", t!("library.sample.overline")))
                        .child(
                            row()
                                .key("names")
                                .gap(12.0)
                                .items_end()
                                .child(
                                    text("Field collection")
                                        .key("name")
                                        .font(ty::PAGE_TITLE)
                                        .color(p.ink),
                                )
                                .child(
                                    text(format!(
                                        "{} · {}",
                                        // The sample project's three variants.
                                        tn!("count.variants", 3),
                                        fmt_size(40.0, 20.0)
                                    ))
                                    .key("details")
                                    .font(ty::META)
                                    .color(p.ink2)
                                    .pb(4.0),
                                ),
                        ),
                )
                .child(action_button(
                    p,
                    t!("library.sample.open_button"),
                    "open-sample",
                    Action::Sample,
                    false,
                    enabled,
                )),
        )
        .child(tiles)
}

/// A section inside a page: a small-caps title, then its content.
pub(crate) fn section(p: Pal, key: &str, title: &str, children: Vec<El>) -> El {
    let mut c = col()
        .key(key.to_string())
        .w_full()
        .gap(16.0)
        .child(overline(p, "section-title", title));
    for child in children {
        c = c.child(child);
    }
    c
}
