//! Artwork insertion and the view controls above the proof.
use super::menus::{Item, Popup, popup};
use super::*;
use crate::canvas;
use rune::{FileDialogOptions, Icon};

const ADD: &str = "add-artwork";
const ZOOM: &str = "canvas-zoom-fit";
const GRID: &str = "grid-step";

pub(crate) fn add_button(s: &Studio) -> El {
    icon_text_button(
        pal(),
        ADD,
        Some(&icons::PLUS),
        t!("common.add"),
        Kind::Quiet,
        s.job.is_none() && s.project.master.layers.len() < peelwell::layer_limits::MAX_LAYERS,
        |s, tx| {
            s.menu = Some(Menu::AddArtwork);
            tx.focus("artwork-text", true);
        },
    )
    .label(t!("canvas.add.label"))
    .help(t!("canvas.add.help"))
}

pub(super) fn precision_bar(s: &Studio, p: Pal, percent: f32) -> El {
    let zoom = t!(
        "canvas.zoom.percent",
        percent = crate::i18n::count(percent.round_ties_even() as i64)
    );
    let cluster = row()
        .key("canvas-precision")
        .role("toolbar")
        .label(t!("canvas.precision.label"))
        .h(CONTROL_H + 8.)
        .px(4.)
        .gap(4.)
        .center_y()
        .radius(R_ROW)
        .fill(p.panel)
        .float()
        .child(
            icon_button(
                p,
                "canvas-zoom-out",
                &icons::MINUS,
                t!("canvas.zoom.out"),
                canvas::Canvas::next_zoom(percent, false).is_some(),
                move |s, _| s.canvas.step_zoom(percent, false),
            )
            .help(t!("canvas.zoom.out")),
        )
        .child(
            button(p, ZOOM, &zoom, Kind::Quiet, true, |s, tx| {
                s.menu = Some(Menu::Zoom);
                tx.focus("zoom-fit", true);
            })
            .help(t!("canvas.zoom.help")),
        )
        .child(
            icon_button(
                p,
                "canvas-zoom-in",
                &icons::PLUS,
                t!("canvas.zoom.in"),
                canvas::Canvas::next_zoom(percent, true).is_some(),
                move |s, _| s.canvas.step_zoom(percent, true),
            )
            .help(t!("canvas.zoom.in")),
        )
        .child(el().w(4.).a11y_hidden())
        .child(
            icon_button(
                p,
                "canvas-rulers",
                &icons::RULER,
                t!("canvas.rulers.label"),
                true,
                |s, _| {
                    s.canvas.rulers = !s.canvas.rulers;
                },
            )
            .help(t!("canvas.rulers.help"))
            .role("switch")
            .checked(s.canvas.rulers)
            .fill(if s.canvas.rulers { p.select } else { p.panel }),
        )
        .child(
            icon_button(
                p,
                "canvas-grid",
                &icons::CANVAS_GRID,
                t!("canvas.grid.show"),
                true,
                |s, _| {
                    s.canvas.grid_visible = !s.canvas.grid_visible;
                },
            )
            .help(t!(
                "canvas.grid.help",
                size = canvas::GRID_MM[s.canvas.grid_step]
            ))
            .role("switch")
            .checked(s.canvas.grid_visible)
            .fill(if s.canvas.grid_visible {
                p.select
            } else {
                p.panel
            }),
        )
        .child(
            icon_button(
                p,
                GRID,
                &icons::CHEVRON_DOWN,
                t!("canvas.grid.spacing"),
                true,
                |s, tx| {
                    s.menu = Some(Menu::GridStep);
                    tx.focus("grid-1", true);
                },
            )
            .help(t!("canvas.grid.spacing_help")),
        );
    row()
        .w_full()
        .px(FLOAT_GAP)
        .center_y()
        .child(spacer())
        .child(cluster)
}

fn popup_spec(key: &'static str, opener: &str, label: &str, width: f32) -> Popup {
    Popup {
        key,
        opener: opener.into(),
        label: label.into(),
        width,
        close: |s| s.menu = None,
    }
}

pub(super) fn zoom_menu(s: &Studio, p: Pal) -> [El; 2] {
    let items = [
        ("zoom-fit", t!("canvas.zoom.fit").to_string(), None),
        (
            "zoom-100",
            t!("canvas.zoom.percent", percent = crate::i18n::count(100)),
            Some(100),
        ),
        (
            "zoom-200",
            t!("canvas.zoom.percent", percent = crate::i18n::count(200)),
            Some(200),
        ),
    ]
    .into_iter()
    .map(|(key, label, level)| {
        let item = Item::new(
            key,
            label,
            true,
            Box::new(move |s, tx| {
                s.canvas.set_zoom(level);
                tx.focus(ZOOM, true);
            }),
        );
        if s.canvas.zoom == level {
            item.hint("✓")
        } else {
            item
        }
    })
    .collect();
    popup(
        p,
        popup_spec("zoom-menu", ZOOM, t!("canvas.zoom.menu"), 144.),
        items,
    )
}

pub(super) fn grid_menu(s: &Studio, p: Pal) -> [El; 2] {
    let items = canvas::GRID_MM
        .iter()
        .enumerate()
        .map(|(i, mm)| {
            let key = ["grid-1", "grid-2", "grid-5"][i];
            let item = Item::new(
                key,
                format!("{mm} mm"),
                true,
                Box::new(move |s, tx| {
                    s.canvas.grid_step = i;
                    s.canvas.grid_visible = true;
                    tx.focus(GRID, true);
                }),
            );
            // The check marks the grid that's showing; with the grid off, picking a spacing
            // turns it on.
            if i == s.canvas.grid_step && s.canvas.grid_visible {
                item.hint("✓")
            } else {
                item
            }
        })
        .collect();
    popup(
        p,
        popup_spec("grid-menu", GRID, t!("canvas.grid.spacing"), 144.),
        items,
    )
}

fn import_image(s: &mut Studio, tx: &mut Tx) {
    let generation = s.generation;
    tx.open_file(
        FileDialogOptions {
            title: t!("canvas.image.dialog_title").into(),
            ..Default::default()
        }
        .filter(t!("canvas.image.filter"), &peelwell::image_prep::EXTENSIONS),
        move |s: &mut Studio, result, tx| {
            if s.generation != generation {
                return;
            }
            match result {
                Ok(Some(path)) => match s.add_image(path) {
                    Ok(()) => {
                        if let Some(i) = s.layer_index() {
                            tx.focus(format!("layer-{i}"), true);
                        }
                    }
                    Err(e) => s.say(Tone::Bad, e),
                },
                Err(e) => s.say(Tone::Bad, e.to_string()),
                Ok(None) => {}
            }
        },
    );
}

const TABLE_GRID_KEY: &str = "table-size-grid";
/// The largest table the picker offers, rows by columns. The inspector adds more.
const TABLE_PICKER: [usize; 2] = [8, 8];

/// Add ▸ Table's picker: a grid of cells to sweep out a table's rows and columns, by pointer
/// or with the arrow keys, and Enter or a click to place it.
pub(super) fn table_menu(s: &Studio, p: Pal) -> [El; 2] {
    let [rows, columns] = s.canvas.table_size;
    let close = |s: &mut Studio| s.menu = None;
    let mut grid = col().key("cells").gap(4.).a11y_hidden();
    for r in 0..TABLE_PICKER[0] {
        let mut line = row().key(format!("row-{r}")).gap(4.);
        for c in 0..TABLE_PICKER[1] {
            let on = r < rows && c < columns;
            line = line.child(
                el().key(format!("table-size-{}x{}", r + 1, c + 1))
                    .size(18., 18.)
                    .radius(4.)
                    .fill(if on { p.accent } else { p.tint })
                    .border(1., if on { p.accent } else { p.rule })
                    .cursor(Cursor::Pointer)
                    .hit()
                    .on_pointer_move(move |s: &mut Studio, _| s.canvas.table_size = [r + 1, c + 1])
                    .on_press_tx(move |s: &mut Studio, tx| {
                        s.menu = None;
                        s.add_table(r + 1, c + 1, tx);
                    }),
            );
        }
        grid = grid.child(line);
    }
    let size = format!("{rows} × {columns}");
    let panel = col()
        .key(TABLE_GRID_KEY)
        .role("dialog")
        .label(t!(
            "canvas.table.size_label",
            rows = tn!("count.rows", rows),
            columns = tn!("count.columns", columns)
        ))
        .anchored(ADD, Side::Bottom, Align::End, 6.)
        .padding(12.)
        .gap(12.)
        .radius(R_ROW + 2.)
        .fill(p.popover)
        .border(1., p.rule)
        .float()
        .focusable(true)
        .focus_ring(2., 0., p.accent)
        .on_key(|s: &mut Studio, ev: &KeyEvent, tx: &mut Tx| {
            let [r, c] = &mut s.canvas.table_size;
            match ev.key {
                Key::Escape => {
                    s.menu = None;
                    tx.focus(ADD, true);
                }
                Key::Enter => {
                    let [rows, columns] = s.canvas.table_size;
                    s.menu = None;
                    s.add_table(rows, columns, tx);
                }
                Key::Up => *r = r.saturating_sub(1).max(1),
                Key::Down => *r = (*r + 1).min(TABLE_PICKER[0]),
                Key::Left => *c = c.saturating_sub(1).max(1),
                Key::Right => *c = (*c + 1).min(TABLE_PICKER[1]),
                _ => return false,
            }
            true
        })
        .child(
            row()
                .key("head")
                .w_full()
                .center_y()
                .child(
                    text(t!("canvas.table.title"))
                        .font(ty::BODY_BOLD)
                        .color(p.ink)
                        .a11y_hidden(),
                )
                .child(spacer())
                .child(
                    text(size)
                        .key("size")
                        .font(ty::MONO)
                        .color(p.ink2)
                        .a11y_hidden(),
                ),
        )
        .child(grid)
        .child(
            text(t!("canvas.table.hint"))
                .key("hint")
                .font(ty::SMALL)
                .color(p.ink3)
                .a11y_hidden(),
        );
    [super::menus::menu_scrim(close), panel]
}

pub(super) fn add_menu(s: &Studio, p: Pal) -> [El; 2] {
    let entries: &[(&str, &str, &str, &Icon)] = &[
        // The title is shown; the kind names the artwork to add and stays English.
        (
            "artwork-text",
            t!("canvas.add.text"),
            "Text",
            &icons::ART_TEXT,
        ),
        ("add-qr", t!("canvas.add.qr"), "QR", &icons::ART_QR),
        (
            "add-barcode",
            t!("canvas.add.barcode"),
            "Code 128",
            &icons::ART_BARCODE,
        ),
        (
            "add-table",
            t!("canvas.add.table"),
            "Table",
            &icons::ART_TABLE,
        ),
        (
            "add-rectangle",
            t!("canvas.add.rectangle"),
            "Rectangle",
            &icons::ART_RECT,
        ),
        (
            "add-rounded-rectangle",
            t!("canvas.add.rounded_rectangle"),
            "Rounded rectangle",
            &icons::ART_ROUNDED,
        ),
        (
            "add-ellipse",
            t!("canvas.add.ellipse"),
            "Ellipse",
            &icons::ART_ELLIPSE,
        ),
        (
            "add-triangle",
            t!("canvas.add.triangle"),
            "Triangle",
            &icons::ART_TRIANGLE,
        ),
        (
            "add-polygon",
            t!("canvas.add.polygon"),
            "Polygon",
            &icons::ART_POLYGON,
        ),
        ("add-line", t!("canvas.add.line"), "Line", &icons::ART_LINE),
        (
            "add-arrow",
            t!("canvas.add.arrow"),
            "Arrow",
            &icons::ART_ARROW,
        ),
    ];
    let mut items: Vec<_> = entries
        .iter()
        .map(|&(key, title, kind, icon)| {
            let item = Item::new(
                key,
                title,
                true,
                Box::new(move |s, tx| {
                    if kind == "Table" {
                        s.canvas.table_size = [3, 2];
                        s.menu = Some(Menu::TableSize);
                        tx.focus_when_shown(TABLE_GRID_KEY, true);
                        return;
                    }
                    s.add_artwork(kind);
                    if kind == "Code 128" {
                        tx.focus_when_shown("code-code128", true);
                    } else if kind == "QR" {
                        s.edit_code_value(tx);
                    } else if let Some(i) = s.layer_index() {
                        tx.focus(format!("layer-{i}"), true);
                    }
                }),
            )
            .icon(icon);
            // Text and codes, then shapes, then pictures: groups set apart by space.
            if key == "add-rectangle" {
                item.group()
            } else {
                item
            }
        })
        .collect();
    items.push(
        Item::new(
            "add-image",
            t!("canvas.add.image"),
            true,
            Box::new(import_image),
        )
        .icon(&icons::ART_IMAGE)
        .group(),
    );
    items.push(
        Item::new(
            "paste-image",
            t!("canvas.add.paste_image"),
            true,
            Box::new(|s, tx| {
                let generation = s.generation;
                tx.read_clipboard(move |s: &mut Studio, content: &rune::ClipboardContent, _| {
                    if generation != s.generation {
                        return;
                    }
                    if !s.paste_image(content) {
                        s.say(Tone::Warn, t!("canvas.add.no_clipboard_image"));
                    }
                });
            }),
        )
        .icon(&icons::PASTE),
    );
    items.push(
        Item::new(
            "add-asset",
            t!("canvas.add.asset"),
            s.features().assets,
            Box::new(|s, _| s.open_assets()),
        )
        .icon(&icons::GRID),
    );
    popup(
        p,
        popup_spec("artwork-menu", ADD, t!("canvas.add.label"), 192.),
        items,
    )
}
