//! Batch workbench. Group live variants by the stock and ribbon the operator loads together.

pub(crate) mod business;

use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc,
};

use peelwell::{Ribbon, Stock, Variant, batch};
use rune::{
    Color, Cursor, El, FileDialogOptions, ScrollSpec, Tx, col, el, icon, row, spacer, text,
};

use crate::i18n::{count, tr};
use crate::ui::{Numeric, Prompt, Studio, Tone, ribbon_name, stock_name};
use crate::ui_theme::{
    Elevation, FIELD_H, FLOAT_GAP, Pal, R_CONTROL, R_PANEL, R_ROW, icons, ribbon_chip, ty,
};
use crate::ui_widgets::{
    FieldSpec, Kind, button, field, hairline, icon_text_button, overline, page_head, page_title,
    swatch_row,
};

pub struct CsvImport {
    pub file: PathBuf,
    pub project_path: Option<PathBuf>,
    pub revision: u64,
    pub preview: Result<batch::CsvPreview, String>,
    columns: Vec<(String, String)>,
    mapping: Vec<rune::TextEdit>,
    /// Columns that create a field named in their text box rather than picking one.
    custom: Vec<bool>,
    sheets: Vec<String>,
    sheet: usize,
    pub replace: bool,
    loading: bool,
    numeric_page: usize,
    error_page: usize,
    request_id: u64,
    worker: mpsc::Sender<Request>,
}

enum Source {
    Sheet(usize),
    Mapping(Vec<String>),
}

struct Request {
    queued: Option<mpsc::Sender<()>>,
    id: u64,
    source: Source,
    existing: usize,
}

struct SheetColumns {
    columns: Vec<(String, String)>,
    mapping: Vec<String>,
}

fn preview_orders(
    source_path: PathBuf,
    requests: mpsc::Receiver<Request>,
    handle: rune::AppHandle<Studio>,
) {
    let mut file = batch::OrderFile::open(&source_path);
    let names = file.as_ref().map(|f| f.sheets.clone()).unwrap_or_default();
    let mut table = None;
    while let Ok(request) = requests.recv() {
        let request = requests.try_iter().last().unwrap_or(request);
        let mut columns = None;
        let result = (|| {
            let mapping = match request.source {
                Source::Sheet(index) => {
                    let next = file.as_mut().map_err(|e| e.clone())?.read_sheet(index)?;
                    let mapping = next.default_mapping();
                    columns = Some(SheetColumns {
                        mapping: mapping.clone(),
                        columns: next
                            .headers
                            .iter()
                            .enumerate()
                            .map(|(i, h)| {
                                let sample = next
                                    .rows
                                    .iter()
                                    .filter_map(|r| r.as_ref().ok()?.get(i))
                                    .filter(|v| !v.is_empty())
                                    .take(3)
                                    .map(String::as_str)
                                    .collect::<Vec<_>>()
                                    .join(" · ");
                                (h.clone(), sample)
                            })
                            .collect(),
                    });
                    table = Some(next);
                    mapping
                }
                Source::Mapping(mapping) => mapping,
            };
            table
                .as_ref()
                .ok_or(t!("order.import.choose_sheet"))?
                .preview(&mapping, request.existing)
        })();
        let queued = request.queued;
        let names = names.clone();
        handle.update(move |studio, _| {
            let fields = existing_fields(&studio.project.variants);
            if let Some(review) = studio.csv_import.as_mut()
                && review.request_id == request.id
            {
                review.sheets = names;
                if let Some(info) = columns {
                    review.columns = info.columns;
                    review.custom = info
                        .mapping
                        .iter()
                        .map(|key| !key.is_empty() && listed(key, &fields).is_none())
                        .collect();
                    review.mapping = info.mapping.iter().map(rune::TextEdit::new).collect();
                }
                review.preview = result;
                review.loading = false;
            }
        });
        if let Some(queued) = queued {
            let _ = queued.send(());
        }
    }
}
impl CsvImport {
    pub fn open(
        file: PathBuf,
        project_path: Option<PathBuf>,
        revision: u64,
        existing: usize,
        handle: rune::AppHandle<Studio>,
    ) -> Result<Self, String> {
        let (worker, requests) = mpsc::channel::<Request>();
        let source_path = file.clone();
        std::thread::Builder::new()
            .name("order-preview".into())
            .spawn(move || {
                preview_orders(source_path, requests, handle);
            })
            .map_err(|e| e.to_string())?;
        let mut state = Self {
            file,
            project_path,
            revision,
            preview: Err(String::new()),
            columns: vec![],
            mapping: vec![],
            custom: vec![],
            sheets: vec![],
            sheet: 0,
            replace: false,
            loading: true,
            numeric_page: 0,
            error_page: 0,
            request_id: 0,
            worker,
        };
        state.select_sheet(0, existing);
        Ok(state)
    }

    fn submit(&mut self, source: Source, existing: usize) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.request_id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.loading = true;
        self.numeric_page = 0;
        self.error_page = 0;
        self.preview = Err(t!("order.import.reading").into());
        // A scripted frame can advance as soon as the worker has posted its update.
        let pending = rune::tooling::is_headless().then(mpsc::channel);
        if self
            .worker
            .send(Request {
                queued: pending.as_ref().map(|(sent, _)| sent.clone()),
                id: self.request_id,
                source,
                existing: if self.replace { 0 } else { existing },
            })
            .is_err()
            || pending.is_some_and(|(sender, ready)| {
                drop(sender);
                ready.recv().is_err()
            })
        {
            self.preview = Err(t!("order.import.reader_stopped").into());
            self.loading = false;
        }
    }

    fn select_sheet(&mut self, index: usize, existing: usize) {
        self.sheet = index;
        self.columns.clear();
        self.mapping.clear();
        self.custom.clear();
        self.submit(Source::Sheet(index), existing);
    }

    /// Fills `column` from a listed label field, or ignores it when `key` is empty. A field
    /// can fill one column only, so another column that had it is ignored instead.
    fn choose(&mut self, column: usize, key: &str, existing: usize) {
        if column >= self.mapping.len() || column >= self.custom.len() {
            return;
        }
        if !key.is_empty() {
            for (i, other) in self.mapping.iter_mut().enumerate() {
                if i != column && other.text.trim() == key {
                    *other = rune::TextEdit::new("");
                    self.custom[i] = false;
                }
            }
        }
        self.mapping[column] = rune::TextEdit::new(key);
        self.custom[column] = false;
        self.refresh(existing);
    }

    /// Makes `column` create a new field, named after its header when that name is free.
    fn new_field(&mut self, column: usize, fields: &[String], existing: usize) {
        let Some((header, _)) = self.columns.get(column) else {
            return;
        };
        if column >= self.mapping.len() || column >= self.custom.len() {
            return;
        }
        let header = header.trim();
        let taken = listed(header, fields).is_some()
            || self.mapping.iter().any(|m| m.text.trim() == header);
        let name = if taken || peelwell::fields::validate_name(header).is_err() {
            ""
        } else {
            header
        };
        self.mapping[column] = rune::TextEdit::new(name);
        self.custom[column] = true;
        self.refresh(existing);
    }

    fn refresh(&mut self, existing: usize) {
        if self.mapping.is_empty() {
            return;
        }
        let mapping = self
            .mapping
            .iter()
            .map(|e| e.text.trim().to_owned())
            .collect();
        self.submit(Source::Mapping(mapping), existing);
    }
}

/// The label fields every design has, by key and as listed.
const BUILT_INS: [(&str, rune_i18n::Key); 5] = [
    ("name", k!("order.field.name")),
    ("detail", k!("order.field.detail")),
    ("quantity", k!("order.field.quantity")),
    ("stock", k!("order.field.stock")),
    ("ribbon", k!("order.field.ribbon")),
];

/// The design's own named fields, beyond name and detail.
fn existing_fields(variants: &[Variant]) -> Vec<String> {
    peelwell::fields::list_fields(variants)
        .into_iter()
        .skip(2)
        .collect()
}

/// How a mapped key reads in the list, when it is a built-in or an existing field.
fn listed(key: &str, fields: &[String]) -> Option<String> {
    BUILT_INS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, label)| tr(*label).to_owned())
        .or_else(|| fields.iter().find(|f| *f == key).cloned())
}

/// The list a column's label field is chosen from: built-ins, the design's fields, a new
/// field or nothing.
pub(crate) fn column_menu(s: &Studio, p: Pal, column: usize) -> [El; 2] {
    use crate::ui_view::menus::{Item, Pick, Popup, popup};
    let spec = Popup {
        key: "map-menu",
        opener: format!("map-{column}"),
        label: t!("order.mapping.label_field").into(),
        width: FIELD_LANE,
        close: |s| s.menu = None,
    };
    let Some(review) = s.csv_import.as_ref().filter(|r| column < r.mapping.len()) else {
        return popup(p, spec, Vec::new());
    };
    let current = review.mapping[column].text.trim().to_owned();
    let custom = review.custom[column];
    let fields = existing_fields(&s.project.variants);
    let hint = |key: &str| {
        if !custom && current == key {
            "✓".to_owned()
        } else {
            review
                .mapping
                .iter()
                .position(|m| !key.is_empty() && m.text.trim() == key)
                .filter(|&i| i != column)
                .map(|i| t!("order.mapping.used_by", column = review.columns[i].0))
                .unwrap_or_default()
        }
    };
    let pick = |key: String| -> Pick {
        Box::new(move |s: &mut Studio, tx: &mut Tx| {
            let existing = s.project.variants.len();
            if let Some(r) = &mut s.csv_import {
                r.choose(column, &key, existing);
            }
            tx.focus(format!("map-{column}"), true);
        })
    };
    let mut items: Vec<Item> = BUILT_INS
        .iter()
        .map(|(key, label)| {
            Item::new(
                format!("map-option-{key}"),
                tr(*label),
                true,
                pick((*key).into()),
            )
            .checked(!custom && current == *key)
            .hint(hint(key))
        })
        .collect();
    items.extend(fields.iter().enumerate().map(|(i, field)| {
        Item::new(
            format!("map-option-field-{i}"),
            field.clone(),
            true,
            pick(field.clone()),
        )
        .checked(!custom && current == *field)
        .hint(hint(field))
    }));
    items.push(
        Item::new(
            "map-option-new",
            t!("order.mapping.new_field_option"),
            true,
            Box::new(move |s: &mut Studio, tx: &mut Tx| {
                let existing = s.project.variants.len();
                let fields = existing_fields(&s.project.variants);
                if let Some(r) = &mut s.csv_import {
                    r.new_field(column, &fields, existing);
                }
                tx.focus_when_shown(format!("map-name-{column}"), true);
            }),
        )
        .checked(custom)
        .hint(if custom { "✓" } else { "" }),
    );
    items.push(
        Item::new(
            "map-option-ignore",
            t!("order.mapping.ignore"),
            true,
            pick(String::new()),
        )
        .checked(!custom && current.is_empty())
        .hint(if !custom && current.is_empty() {
            "✓"
        } else {
            ""
        }),
    );
    popup(p, spec, items)
}

/// The column lanes of the mapping table, so headings, choices and samples line up.
const NUMERIC_PAGE: usize = 12;
const PREVIEW_ROWS: usize = 20;
const SOURCE_LANE: f32 = 160.0;
const FIELD_LANE: f32 = 220.0;
/// Samples need only a short run of values; past this the table gets harder to scan.
const MAPPING_MAX_W: f32 = 880.0;

/// The control that shows and changes the label field a column fills.
fn column_choice(s: &Studio, p: Pal, state: &CsvImport, column: usize) -> El {
    let header = &state.columns[column].0;
    let open = move |s: &mut Studio, tx: &mut Tx| {
        s.menu = Some(crate::ui::Menu::ImportColumn(column));
        tx.focus_when_shown("map-option-name", true);
    };
    let chevron = |key: &str| {
        icon(&icons::CHEVRON_DOWN, 16.0)
            .key(key.to_owned())
            .color(p.ink2)
            .a11y_hidden()
    };
    let open_menu = s.menu == Some(crate::ui::Menu::ImportColumn(column));
    if state.custom[column] {
        let input = rune::text_input(&state.mapping[column], ty::FIELD)
            .key(format!("map-name-{column}"))
            .label(t!("order.mapping.new_field_label", column = header))
            .single_line()
            .grow(1.0)
            .min_w(0.0)
            .color(p.ink)
            .placeholder(t!("order.mapping.field_name"), p.ink3)
            .on_edit(move |s: &mut Studio| {
                s.csv_import
                    .as_mut()
                    .and_then(|review| review.mapping.get_mut(column))
                    .unwrap_or(&mut s.expired_mapping_edit)
            })
            .on_input_change(|s: &mut Studio, _| {
                if let Some(review) = &mut s.csv_import {
                    review.refresh(s.project.variants.len());
                }
            });
        return row()
            .key(format!("map-new-{column}"))
            .w(FIELD_LANE)
            .h(FIELD_H)
            .pl(12.0)
            .pr(2.0)
            .gap(8.0)
            .center_y()
            .radius(R_CONTROL)
            .fill(p.field)
            .border(1.0, p.field_line)
            .child(
                text(t!("order.mapping.new_tag"))
                    .key("new-tag")
                    .font(ty::SMALL)
                    .color(p.ink3)
                    .a11y_hidden(),
            )
            .child(input)
            .child(
                row()
                    .key(format!("map-{column}"))
                    .role("button")
                    .label(t!("order.mapping.choose_another", column = header))
                    .checked(open_menu)
                    .focusable(true)
                    .focus_ring(1.5, 0.0, p.accent)
                    .cursor(Cursor::Pointer)
                    .hover(p.hover)
                    .press(p.press)
                    .size(32.0, 32.0)
                    .center()
                    .radius(R_CONTROL)
                    .on_press_tx(open)
                    .child(chevron("chevron")),
            );
    }
    let key = state.mapping[column].text.trim();
    let fields = existing_fields(&s.project.variants);
    let (shown, ink) = if key.is_empty() {
        (t!("order.mapping.ignore").to_owned(), p.ink3)
    } else {
        (
            listed(key, &fields).unwrap_or_else(|| key.to_owned()),
            p.ink,
        )
    };
    row()
        .key(format!("map-{column}"))
        .role("button")
        .label(t!(
            "order.mapping.choice_label",
            column = header,
            field = shown
        ))
        .checked(open_menu)
        .focusable(true)
        .focus_ring(1.5, 0.0, p.accent)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press(p.press)
        .w(FIELD_LANE)
        .h(FIELD_H)
        .pl(12.0)
        .pr(8.0)
        .gap(6.0)
        .center_y()
        .radius(R_CONTROL)
        .fill(p.field)
        .border(1.0, p.field_line)
        .on_press_tx(open)
        .child(
            text(shown)
                .key("value")
                .font(ty::FIELD)
                .color(ink)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        )
        .child(chevron("chevron"))
}

/// A quiet line naming the formula cells whose saved results were read.
fn formula_note(p: Pal, cells: &[batch::FormulaCell]) -> El {
    const LISTED: usize = 6;
    let places = cells
        .iter()
        .take(LISTED)
        .map(|c| t!("order.import.formula_place", row = c.row, column = c.column))
        .collect::<Vec<_>>()
        .join("; ");
    let places = match cells.len().saturating_sub(LISTED) {
        0 => places,
        n => t!(
            "order.import.formula_places_more",
            places = places,
            more = count(n)
        ),
    };
    text(tn!(
        "order.import.formula_note",
        cells.len(),
        places = places
    ))
    .key("formula-note")
    .font(ty::SMALL)
    .color(p.ink2)
    .wrap()
}

/// A ribbon and stock loaded together: "Black on Gold".
fn material_name(ribbon: Ribbon, stock: Stock) -> String {
    t!(
        "order.material",
        ribbon = ribbon_name(ribbon),
        stock = stock_name(stock)
    )
}

use crate::ui_widgets::sheet;

/// A stock swatch with a stripe of its ribbon, ringed so dark materials read on a sheet.
fn material_mark(p: Pal, paper: [u8; 3], ribbon: Ribbon) -> El {
    el().key("stock")
        .size(24.0, 18.0)
        .radius(4.0)
        .border(1.0, p.chip_line)
        .fill(crate::ui_theme::paper_chip(paper))
        .a11y_hidden()
        .child(
            el().key("ribbon")
                .absolute(5.0, 7.0)
                .size(14.0, 3.0)
                .radius(1.0)
                .fill(ribbon_chip(ribbon)),
        )
}

pub(crate) fn approve_order_button(s: &Studio, p: Pal, kind: Kind) -> El {
    button(
        p,
        "approve-order",
        t!("order.approve_all"),
        kind,
        s.job.is_none() && !s.has_invalid_fields(),
        Studio::review_order,
    )
}
pub(crate) fn queue_order_button(s: &Studio, p: Pal, kind: Kind) -> El {
    button(
        p,
        "queue-order-all",
        t!("order.queue_all"),
        kind,
        !s.queue.loading && !s.project.approvals.is_empty(),
        |s, _| s.enqueue_order(),
    )
}

pub fn view(s: &Studio, p: Pal, width: f32, dpr: f32) -> El {
    if let Some(review) = &s.csv_import {
        return import_review(s, p, review);
    }
    let (_, inspector_w) = crate::ui_view::panel_widths(width);
    let left_padding = if width >= 1280.0 { 40.0 } else { 28.0 };
    let table_width = width - inspector_w - FLOAT_GAP - left_padding - 28.0;
    let variants = &s.project.variants;
    let mut groups = col().key("material-groups").w_full().gap(16.0);
    let mut runs = 0;
    for stock in Stock::ALL {
        for ribbon in Ribbon::ALL {
            let mut by_product = std::collections::BTreeMap::<Option<&str>, Vec<_>>::new();
            for (index, variant) in variants
                .iter()
                .enumerate()
                .filter(|(_, v)| v.stock == stock && v.ribbon == ribbon)
            {
                by_product
                    .entry(variant.stock_product.as_ref().map(|p| p.id.as_str()))
                    .or_default()
                    .push((index, variant));
            }
            for members in by_product.into_values() {
                runs += 1;
                groups = groups.child(material_group(s, p, stock, ribbon, members, table_width));
            }
        }
    }
    let total: u32 = variants.iter().map(|v| v.quantity).sum();
    let summary = t!(
        "order.summary.totals",
        labels = tn!("count.labels", total),
        variants = tn!("count.variants", variants.len()),
        runs = tn!("count.material_runs", runs)
    );
    let busy = s.job.is_some();
    // The actions go under the title when the title, its note and the buttons won't share
    // the line, which longer languages reach at the narrower window sizes.
    let (import, add) = (t!("order.import_button"), t!("order.add_variant"));
    let header_words = crate::ui_widgets::rough_width(t!("order.title"), 22.0)
        + crate::ui_widgets::rough_width(&summary, 6.2)
        + crate::ui_widgets::rough_width(import, 6.7)
        + crate::ui_widgets::rough_width(add, 6.7)
        + 120.0;
    let compact = width < 1000.0 || header_words > table_width;
    let heading = page_head(
        p,
        compact,
        page_title(p, t!("order.title"), compact),
        Some(summary),
        vec![
            button(
                p,
                "order-import",
                import,
                Kind::Secondary,
                !busy,
                Studio::import_csv_dialog,
            ),
            icon_text_button(
                p,
                "order-add",
                Some(&icons::PLUS),
                add,
                Kind::Secondary,
                !busy,
                Studio::add_variant,
            ),
        ],
    );
    let body = col()
        .key("order-rows-body")
        .w_full()
        .pl(left_padding)
        .pr(28.0)
        .pt(24.0)
        .pb(80.0)
        .gap(16.0)
        .child(heading)
        .child(business::toolbar(s, p))
        .child(overline(p, "groups-label", t!("order.material_runs")).mt(12.0))
        .child(groups)
        .child(overline(p, "exports-heading", t!("order.exports.title")).mt(16.0))
        .child(exports(s, p));
    row()
        .key("order-workspace")
        .grow(1.0)
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .pt(8.0)
        .pr(FLOAT_GAP)
        .pb(FLOAT_GAP)
        .child(
            col()
                .key("order-rows-scroll")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
        .child(
            sheet("order-properties", p).w(inspector_w).h_full().child(
                col()
                    .key("order-properties-scroll")
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(inspector(s, p, dpr)),
            ),
        )
}

fn import_review(s: &Studio, p: Pal, state: &CsvImport) -> El {
    let current = s.csv_review_current(state);
    let file = state.file.file_name().unwrap_or_default().to_string_lossy();
    let header = col()
        .key("import-head")
        .w_full()
        .gap(8.0)
        .child(overline(p, "breadcrumb", t!("order.import.breadcrumb")))
        .child(page_title(p, t!("order.import.title"), false))
        .child(text(file.as_ref()).font(ty::LEDE).color(p.ink2).truncate());
    let mut body = col()
        .key("import-content")
        .w_full()
        .px(40.0)
        .pt(24.0)
        .pb(32.0)
        .gap(20.0)
        .child(header);
    let mut total_rows = 0;
    let mut ready = false;
    if !current {
        body = body.child(import_message(
            p,
            "stale",
            t!("order.import.stale_title"),
            t!("order.import.stale_detail"),
        ));
    }
    if !state.sheets.is_empty() {
        body = body.child(sheet_picker(p, state));
    }
    if !state.columns.is_empty() && state.custom.len() == state.columns.len() {
        body = body.child(column_mapping(s, p, state));
    }
    match &state.preview {
        Err(_) if state.loading => {
            body = body.child(
                text(t!("order.import.reading"))
                    .font(ty::BODY)
                    .color(p.ink2),
            );
        }
        Err(e) => {
            body = body.child(import_message(
                p,
                "file-error",
                t!("order.import.file_error"),
                e,
            ))
        }
        Ok(preview) => {
            total_rows = preview.variants.len() as u32;
            ready = current && preview.errors.is_empty() && total_rows > 0;
            if !preview.formulas.is_empty() {
                body = body.child(formula_note(p, &preview.formulas));
            }
            if !preview.numeric_text.is_empty() {
                let mut note = col()
                    .key("numeric-text")
                    .gap(4.)
                    .child(
                        text(t!("order.import.numeric_title"))
                            .font(ty::BODY_BOLD)
                            .color(p.ink),
                    )
                    .child(
                        text(t!("order.import.numeric_detail"))
                            .font(ty::BODY)
                            .color(p.ink2)
                            .wrap(),
                    );
                for (i, value) in preview
                    .numeric_text
                    .iter()
                    .enumerate()
                    .skip(state.numeric_page * NUMERIC_PAGE)
                    .take(NUMERIC_PAGE)
                {
                    note = note.child(
                        text(value)
                            .key(format!("numeric-{i}"))
                            .font(ty::BODY)
                            .color(p.ink)
                            .wrap(),
                    );
                }
                if preview.numeric_text.len() > NUMERIC_PAGE {
                    note = note.child(page_controls(
                        p,
                        "numeric-pages",
                        state.numeric_page,
                        preview.numeric_text.len().div_ceil(NUMERIC_PAGE),
                        |r| &mut r.numeric_page,
                    ));
                }
                body = body.child(note);
            }
            if !preview.errors.is_empty() {
                let mut issues = col()
                    .key("diagnostics")
                    .w_full()
                    .padding(16.0)
                    .gap(6.0)
                    .radius(R_ROW)
                    .fill(p.bad_wash)
                    .child(
                        text(t!("order.import.errors_title"))
                            .font(ty::BODY_BOLD)
                            .color(p.bad),
                    );
                for (index, error) in preview
                    .errors
                    .iter()
                    .enumerate()
                    .skip(state.error_page * PREVIEW_ROWS)
                    .take(PREVIEW_ROWS)
                {
                    issues = issues.child(
                        text(error.to_owned())
                            .key(format!("issue-{index}"))
                            .font(ty::BODY)
                            .color(p.ink)
                            .wrap(),
                    );
                }
                if preview.errors.len() > PREVIEW_ROWS {
                    issues = issues.child(page_controls(
                        p,
                        "error-pages",
                        state.error_page,
                        preview.errors.len().div_ceil(PREVIEW_ROWS),
                        |r| &mut r.error_page,
                    ));
                }
                body = body.child(issues);
            }
            body = body.child(preview_table(p, preview, total_rows));
        }
    }
    let footer = import_footer(s, p, state, current, ready, total_rows);
    col()
        .key("order-import-review")
        .role("group")
        .label(t!("order.import.label"))
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .pb(FLOAT_GAP)
        .child(
            col()
                .key("review-scroll")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
        .child(
            col()
                .key("review-foot")
                .w_full()
                .px(FLOAT_GAP)
                .child(footer),
        )
}

fn sheet_picker(p: Pal, state: &CsvImport) -> El {
    let mut tabs = row().key("sheets").gap(8.0).center_y().child(overline(
        p,
        "label",
        t!("order.import.sheet"),
    ));
    for (i, name) in state.sheets.iter().enumerate() {
        tabs = tabs.child(button(
            p,
            &format!("sheet-{i}"),
            name,
            if state.sheet == i {
                Kind::Secondary
            } else {
                Kind::Quiet
            },
            true,
            move |s, _| {
                if let Some(review) = &mut s.csv_import {
                    review.select_sheet(i, s.project.variants.len());
                }
            },
        ));
    }
    tabs.scroll_x()
}

fn column_mapping(s: &Studio, p: Pal, state: &CsvImport) -> El {
    let heading = |words: &str, lane: Option<f32>| {
        let t = text(words).font(ty::META_STRONG).color(p.ink2);
        match lane {
            Some(w) => t.w(w),
            None => t.grow(1.0).min_w(0.0),
        }
    };
    let mut table = col()
        .key("mapping-table")
        .w_full()
        .max_w(MAPPING_MAX_W)
        .gap(8.0)
        .child(
            row()
                .key("mapping-head")
                .w_full()
                .gap(16.0)
                .child(heading(
                    t!("order.mapping.source_column"),
                    Some(SOURCE_LANE),
                ))
                .child(heading(t!("order.mapping.label_field"), Some(FIELD_LANE)))
                .child(heading(t!("order.mapping.sample_values"), None)),
        );
    for (i, (header, samples)) in state.columns.iter().enumerate() {
        table = table.child(
            row()
                .key(format!("column-{i}"))
                .w_full()
                .gap(16.0)
                .center_y()
                .child(
                    text(header)
                        .w(SOURCE_LANE)
                        .font(ty::BODY_BOLD)
                        .color(p.ink)
                        .truncate(),
                )
                .child(column_choice(s, p, state, i))
                .child(
                    text(samples)
                        .grow(1.0)
                        .min_w(0.0)
                        .font(ty::SMALL)
                        .color(p.ink2)
                        .truncate(),
                ),
        );
    }
    sheet("column-mapping", p)
        .w_full()
        .padding(20.0)
        .gap(12.0)
        .child(overline(p, "columns", t!("order.mapping.title")))
        .child(table)
}

fn preview_table(p: Pal, preview: &batch::CsvPreview, total_rows: u32) -> El {
    let parsed_total: u32 = preview.variants.iter().map(|v| v.quantity).sum();
    let mut review = sheet("review-rows", p)
        .grow(1.0)
        .min_w(0.0)
        .padding(22.0)
        .gap(8.0)
        .child(overline(p, "records-label", t!("order.import.valid_rows")))
        .child(
            text(format!(
                "{}, {}",
                tn!("count.variants", total_rows),
                tn!("count.labels", parsed_total)
            ))
            .font(ty::CARD_TITLE)
            .color(p.ink),
        );
    for (i, v) in preview.variants.iter().take(PREVIEW_ROWS).enumerate() {
        let mut name = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(text(&v.name).font(ty::BODY_BOLD).color(p.ink).truncate());
        if !v.detail.is_empty() {
            name = name.child(text(&v.detail).font(ty::SMALL).color(p.ink2).truncate());
        }
        if !v.fields.is_empty() {
            let values = v
                .fields
                .iter()
                .map(|(k, v)| format!("{k} · {v}"))
                .collect::<Vec<_>>()
                .join("    ");
            name = name.child(text(values).font(ty::SMALL).color(p.ink2).truncate());
        }
        let label = material_name(v.ribbon, v.stock);
        review = review
            .child(hairline(p, &format!("review-rule-{i}")))
            .child(
                row()
                    .key(format!("review-row-{i}"))
                    .w_full()
                    .min_h(34.0)
                    .gap(12.0)
                    .center_y()
                    .child(name)
                    .child(text(label).font(ty::SMALL).color(p.ink2))
                    .child(text(count(v.quantity)).w(58.0).font(ty::COUNT).color(p.ink)),
            );
    }
    if total_rows as usize > PREVIEW_ROWS {
        review = review.child(
            text(tn!(
                "order.import.showing_first",
                total_rows,
                shown = PREVIEW_ROWS
            ))
            .font(ty::SMALL)
            .color(p.ink2),
        );
    }
    let mut details = sheet("review-details", p)
        .w(300.0)
        .padding(20.0)
        .gap(12.0)
        .child(overline(
            p,
            "stock-label",
            t!("order.import.material_totals"),
        ));
    for stock in Stock::ALL {
        for ribbon in Ribbon::ALL {
            let qty: u32 = preview
                .variants
                .iter()
                .filter(|v| v.stock == stock && v.ribbon == ribbon)
                .map(|v| v.quantity)
                .sum();
            if qty > 0 {
                details = details.child(
                    row()
                        .key(format!("material-{stock:?}-{ribbon:?}"))
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(material_mark(p, stock.rgb(), ribbon))
                        .child(
                            text(material_name(ribbon, stock))
                                .font(ty::BODY)
                                .color(p.ink),
                        )
                        .child(spacer().grow(1.0))
                        .child(text(count(qty)).font(ty::COUNT).color(p.ink)),
                );
            }
        }
    }
    if !preview.columns.iter().any(|c| c == "stock")
        || !preview.columns.iter().any(|c| c == "ribbon")
    {
        details = details.child(
            text(t!("order.import.default_materials"))
                .font(ty::SMALL)
                .color(p.ink2)
                .wrap(),
        );
    }
    row()
        .key("review-data")
        .w_full()
        .gap(24.0)
        .child(review)
        .child(details)
}

fn import_footer(
    s: &Studio,
    p: Pal,
    state: &CsvImport,
    current: bool,
    ready: bool,
    total_rows: u32,
) -> El {
    let existing = s.project.variants.len() as u32;
    let proposed = if ready {
        tn!(
            "order.import.after_import",
            if state.replace {
                total_rows
            } else {
                existing + total_rows
            }
        )
    } else {
        tn!("order.import.currently", existing)
    };
    row()
        .key("review-actions")
        .w_full()
        .px(20.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .radius(R_PANEL)
        .fill(p.panel)
        .float()
        // Append or Replace is one choice, so it reads as one control.
        .child({
            let open = current && !state.loading;
            let choose = move |replace: bool| -> Box<dyn Fn(&mut Studio)> {
                Box::new(move |s: &mut Studio| {
                    if open && let Some(r) = &mut s.csv_import {
                        r.replace = replace;
                        r.refresh(s.project.variants.len());
                    }
                })
            };
            crate::ui_widgets::segmented_sized(
                p,
                "import-mode",
                t!("order.import.mode_label"),
                "radio",
                vec![
                    crate::ui_widgets::Segment {
                        key: "append-mode",
                        label: t!("order.import.append").into(),
                        selected: !state.replace,
                        on: choose(false),
                    },
                    crate::ui_widgets::Segment {
                        key: "replace-mode",
                        label: t!("common.replace").into(),
                        selected: state.replace,
                        on: choose(true),
                    },
                ],
                crate::ui_theme::CONTROL_H,
            )
        })
        .child(text(proposed).font(ty::BODY).color(p.ink2).truncate())
        .child(spacer().grow(1.0))
        .child(button(
            p,
            "cancel-import",
            t!("common.cancel"),
            Kind::Quiet,
            true,
            |s, _| s.csv_import = None,
        ))
        .child(button(
            p,
            "choose-csv",
            t!("order.import.choose_another"),
            Kind::Secondary,
            s.job.is_none(),
            Studio::import_csv_dialog,
        ))
        .child(button(
            p,
            "commit-import",
            &if state.replace {
                tn!("order.import.commit_replace", total_rows)
            } else {
                tn!("order.import.commit_append", total_rows)
            },
            Kind::Primary,
            ready,
            |s, _| s.commit_csv_review(),
        ))
}

fn page_controls(
    p: Pal,
    key: &str,
    page: usize,
    pages: usize,
    select: fn(&mut CsvImport) -> &mut usize,
) -> El {
    row()
        .key(key)
        .gap(8.)
        .center_y()
        .child(button(
            p,
            "previous",
            t!("order.pages.previous"),
            Kind::Quiet,
            page > 0,
            move |s, _| {
                if let Some(review) = s.csv_import.as_mut() {
                    *select(review) = page.saturating_sub(1);
                }
            },
        ))
        .child(
            text(t!(
                "order.pages.position",
                page = count(page + 1),
                pages = count(pages)
            ))
            .font(ty::BODY)
            .color(p.ink2),
        )
        .child(button(
            p,
            "next",
            t!("order.pages.next"),
            Kind::Quiet,
            page + 1 < pages,
            move |s, _| {
                if let Some(review) = s.csv_import.as_mut() {
                    *select(review) = (page + 1).min(pages - 1);
                }
            },
        ))
}

fn import_message(p: Pal, key: &str, title: &str, description: &str) -> El {
    col()
        .key(key)
        .w_full()
        .radius(R_ROW)
        .padding(16.0)
        .gap(4.0)
        .fill(p.bad_wash)
        .child(text(title).font(ty::BODY_BOLD).color(p.bad))
        .child(text(description).font(ty::BODY).color(p.ink).wrap())
}

/// Additional cartridge colours on hand for the design's printer. Keep a colour visible
/// when a design is opened on a workstation without that cartridge.
fn other_ribbons(s: &Studio) -> Vec<Ribbon> {
    let family = s.project.master.printer_name();
    let selected = s.project.variants.get(s.selected).map(|v| v.ribbon);
    Ribbon::ALL
        .into_iter()
        .filter(|r| {
            !r.classic()
                && (Some(*r) == selected
                    || s.stock_ui.inventory.as_ref().is_some_and(|stock| {
                        stock.ribbons.iter().any(|item| {
                            item.remaining_mm > 0
                                && item.fits(family)
                                && Ribbon::from_name(&item.colour) == Some(*r)
                        })
                    }))
        })
        .collect()
}

pub(crate) fn ribbon_more(s: &Studio, p: Pal) -> Option<El> {
    let ribbon = s.project.variants.get(s.selected)?.ribbon;
    let first = *other_ribbons(s).first()?;
    let focus = format!("ribbon-{}", first.name().to_ascii_lowercase());
    let label = if ribbon.classic() {
        t!("order.ribbon_on_hand")
    } else {
        ribbon_name(ribbon)
    };
    Some(button(
        p,
        "order-ribbon-more",
        label,
        Kind::Secondary,
        true,
        move |s, tx| {
            s.prompt = Some(Prompt::ChooseRibbon);
            tx.focus(focus.clone(), true);
        },
    ))
}

pub fn ribbon_dialog(s: &Studio, p: Pal) -> (String, Vec<El>, Vec<El>) {
    let options = other_ribbons(s)
        .into_iter()
        .map(|r| {
            button(
                p,
                &format!("ribbon-{}", r.name().to_ascii_lowercase()),
                ribbon_name(r),
                Kind::Secondary,
                true,
                move |s, tx| {
                    s.set_ribbon(r);
                    s.prompt = None;
                    tx.focus("order-ribbon-more", true);
                },
            )
        })
        .collect();
    let cancel = button(
        p,
        "cancel",
        t!("common.cancel"),
        Kind::Quiet,
        true,
        |s, tx| {
            s.prompt = None;
            tx.focus("order-ribbon-more", true);
        },
    );
    (
        t!("order.ribbon_on_hand").into(),
        options,
        vec![spacer(), cancel],
    )
}

fn material_group(
    s: &Studio,
    p: Pal,
    stock: Stock,
    ribbon: Ribbon,
    members: Vec<(usize, &Variant)>,
    table_width: f32,
) -> El {
    let selected = members.first().and_then(|(_, v)| v.stock_product.as_ref());
    let title = selected.map_or_else(
        || material_name(ribbon, stock),
        |p| format!("{} · {}", p.name, ribbon_name(ribbon)),
    );
    let sum: u32 = members.iter().map(|(_, v)| v.quantity).sum();
    let head = row()
        .key("header")
        .w_full()
        .h(48.0)
        .px(18.0)
        .gap(12.0)
        .center_y()
        .child(material_mark(p, members[0].1.paper_rgb(), ribbon))
        .child(text(&title).font(ty::BODY_BOLD).color(p.ink))
        .child(spacer().grow(1.0))
        .child(
            text(tn!("count.labels", sum))
                .font(ty::MONO_SMALL)
                .color(p.ink2),
        );
    let mut group = sheet(
        &selected.map_or_else(
            || format!("group-{stock:?}-{ribbon:?}"),
            |p| format!("group-{stock:?}-{ribbon:?}-{}", p.id),
        ),
        p,
    )
    .role("group")
    .label(title)
    .w_full()
    .pb(6.0)
    .child(head);
    let master = &s.project.master;
    if let Some(model) = master.printer_model() {
        let (across_mm, along_mm) =
            peelwell::labels::roll_size(&model, master.width_mm, master.height_mm);
        let size = peelwell::labels::Preset {
            across_mm,
            along_mm,
        };
        let product = s.product_for_stock(&model, master.media(), stock, selected, size);
        if let Some(line) = product.and_then(|p| s.coverage(p, sum)) {
            group = group.child(
                text(line)
                    .key("stock-coverage")
                    .px(16.)
                    .pb(8.)
                    .font(ty::META)
                    .color(p.ink2)
                    .wrap(),
            );
        }
    }
    let fields: std::collections::BTreeSet<_> = s
        .project
        .variants
        .iter()
        .flat_map(|v| v.fields.keys())
        .collect();
    let mut table = col().key("field-table").w_full();
    let needs_scroll = !fields.is_empty() && 280. + fields.len() as f32 * 144. > table_width;
    if !fields.is_empty() {
        if needs_scroll {
            table = table.min_w(280. + fields.len() as f32 * 144.);
        }
        let mut header = row()
            .key("column-titles")
            .w_full()
            .px(18.)
            .gap(12.)
            .center_y()
            .h(FIELD_H)
            .child(
                text(t!("order.table.variant"))
                    .grow(1.)
                    .font(ty::META_STRONG)
                    .color(p.ink2),
            );
        for key in &fields {
            header = header.child(
                text(key.as_str())
                    .w(132.)
                    .font(ty::META_STRONG)
                    .color(p.ink2)
                    .truncate(),
            );
        }
        table = table.child(
            header.child(
                text(t!("order.table.quantity"))
                    .w(72.)
                    .font(ty::META_STRONG)
                    .color(p.ink2),
            ),
        );
    }
    for (index, variant) in members {
        let selected = s.selected == index;
        let mut name = col().grow(1.0).min_w(0.0).gap(2.0).child(
            text(&variant.name)
                .font(ty::ROW_TITLE)
                .color(p.ink)
                .truncate(),
        );
        if !variant.detail.is_empty() {
            name = name.child(
                text(&variant.detail)
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .truncate(),
            );
        }
        let mut item = row()
            .key(format!("variant-{index}"))
            .role("button")
            .label(tn!(
                "order.variant.row_label",
                variant.quantity,
                name = variant.name
            ))
            .checked(selected)
            .focusable(true)
            .focus_selected(selected)
            .focus_ring(2.0, 0.0, p.accent)
            .w_full()
            .h(52.0)
            .gap(12.0)
            .px(12.0)
            .center_y()
            .radius(R_ROW)
            .fill(if selected {
                p.select
            } else {
                Color::TRANSPARENT
            })
            .hover(p.hover)
            .press(p.press)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Studio| s.select_variant(index))
            .child(name);
        for (n, key) in fields.iter().enumerate() {
            let field_key = key.to_string();
            let input_key = format!("order-field-{index}-{n}");
            let value = variant.fields.get(*key).map(String::as_str).unwrap_or("");
            let cell = if selected
                && s.job.is_none()
                && let Some(edit) = s.order_field_edits.get(*key)
            {
                let edit_key = field_key.clone();
                let input_key_for_history = input_key.clone();
                rune::text_input(edit, ty::FIELD)
                    .key(&input_key)
                    .label(t!(
                        "order.variant.field_label",
                        field = field_key,
                        variant = variant.name
                    ))
                    .single_line()
                    .w(132.)
                    .h(FIELD_H)
                    .px(8.)
                    .fill(p.field)
                    .radius(R_CONTROL)
                    .focus_ring(1.5, 0., p.accent)
                    .color(p.ink)
                    .placeholder(t!("order.variant.empty"), p.ink3)
                    .on_edit(move |s: &mut Studio| {
                        s.order_field_edits
                            .entry(edit_key.clone())
                            .or_insert_with(|| rune::TextEdit::new(""))
                    })
                    .on_input_change(move |s: &mut Studio, _| {
                        if s.job.is_some() || s.selected != index {
                            return;
                        }
                        let Some(edit) = s.order_field_edits.get(&field_key) else {
                            return;
                        };
                        let Some(v) = s.project.variants.get_mut(index) else {
                            return;
                        };
                        let mut fields = v.fields.clone();
                        fields.insert(field_key.clone(), edit.text.clone());
                        if let Err(error) = peelwell::fields::validate_fields(&fields) {
                            s.say(Tone::Bad, error);
                            return;
                        }
                        v.fields = fields;
                        let boundary = crate::ui::word_boundary(edit);
                        s.touch_text(&input_key_for_history, boundary);
                        s.refresh_variant_status();
                    })
            } else {
                let target = input_key.clone();
                button(
                    p,
                    &input_key,
                    if value.is_empty() { "—" } else { value },
                    Kind::Quiet,
                    s.job.is_none(),
                    move |s, tx| {
                        s.select_variant(index);
                        tx.focus(target.clone(), true);
                    },
                )
                .w(132.)
                .justify_start()
                .label(t!(
                    "order.variant.edit_field",
                    field = field_key,
                    variant = variant.name
                ))
            };
            item = item.child(cell);
        }
        item = item.child(
            row()
                .key("quantity")
                .w(72.0)
                .justify_end()
                .child(text(count(variant.quantity)).font(ty::MONO).color(p.ink)),
        );
        table = table.child(
            col()
                .key(format!("line-{index}"))
                .w_full()
                .px(6.0)
                .child(item),
        );
    }
    group = if !needs_scroll {
        group.child(table)
    } else {
        group.child(col().key("columns-scroll").w_full().scroll_x().child(table))
    };
    group
}

fn inspector(s: &Studio, p: Pal, dpr: f32) -> El {
    let body = col()
        .key("order-variant-panel")
        .w_full()
        .padding(20.0)
        .gap(14.0)
        .child(overline(p, "inspector-label", t!("order.inspector.title")));
    let Some(v) = s.project.variants.get(s.selected) else {
        return body.child(
            text(t!("order.inspector.empty"))
                .font(ty::BODY)
                .color(p.ink2),
        );
    };
    let approval = s
        .proof_approval
        .and_then(|id| s.project.approvals.iter().find(|a| a.id == id));
    let proof_status = match approval {
        Some(a) => t!("order.inspector.approved_proof", id = a.id),
        None => t!("order.inspector.draft_proof").into(),
    };
    let mut body = body.child(
        text(&v.name)
            .role("heading")
            .font(ty::PAGE_TITLE)
            .color(p.ink)
            .truncate(),
    );
    if let Some(mask) = approval.map(|a| &a.mask).or(s.proof_mask.as_ref()) {
        let colours = if !s.features().finishes {
            [[255; 3], [0; 3]]
        } else if let Some(a) = approval {
            [a.paper_rgb(), a.ribbon.rgb()]
        } else {
            [v.paper_rgb(), v.ribbon.rgb()]
        };
        let scale = (200.0 / mask.width.max(1) as f32).min(92.0 / mask.height.max(1) as f32);
        let grid = crate::canvas::ProofGrid::new([mask.width, mask.height], scale, dpr);
        let [w, h] = grid.extent;
        body = body.child(
            col()
                .key("order-preview")
                .w_full()
                .h(128.0)
                .center()
                .fill(p.tint)
                .radius(R_ROW)
                .child(
                    el().key("pixels")
                        .role("img")
                        .label(t!("order.inspector.proof_image", name = v.name))
                        .size(grid.size[0], grid.size[1])
                        .radius(2.0)
                        .label_lift()
                        .child(s.print_pixels(mask, colours, grid, [0, 0, w, h])),
                ),
        );
    }
    body = body
        .child({
            let ink = if approval.is_some() { p.ok } else { p.ink2 };
            row()
                .key("proof-status")
                .gap(6.0)
                .center_y()
                .child(
                    icon(
                        if approval.is_some() {
                            &icons::APPROVED
                        } else {
                            &icons::PENDING
                        },
                        16.0,
                    )
                    .key("icon")
                    .color(ink)
                    .a11y_hidden(),
                )
                .child(text(proof_status).font(ty::META_STRONG).color(ink))
        })
        .child(hairline(p, "variant-rule"));
    if s.job.is_some() {
        return body.child(
            text(t!("order.inspector.printing"))
                .font(ty::BODY)
                .color(p.ink2),
        );
    }
    let stocks = crate::ui_widgets::stock_swatches(p, v, |s| s.name().into());
    let ribbons = crate::ui_widgets::ribbon_swatches(p, v, |r| r.name().into());
    let mut inks = col()
        .key("ribbons")
        .gap(8.)
        .child(overline(p, "label", t!("order.inspector.ribbon")))
        .child(swatch_row(
            "order-ribbon",
            t!("order.inspector.ribbon"),
            ribbons,
        ));
    if let Some(more) = ribbon_more(s, p) {
        inks = inks.child(more);
    }
    let selected = s.selected;
    body.child(field(
        p,
        &s.f.name,
        FieldSpec::text(
            "order-name",
            t!("order.inspector.name"),
            |s| &mut s.f.name,
            Studio::apply_name,
        )
        .document(),
    ))
    .child(field(
        p,
        &s.f.detail,
        FieldSpec::text(
            "order-detail",
            t!("order.inspector.detail"),
            |s| &mut s.f.detail,
            Studio::apply_detail,
        )
        .document()
        .placeholder(t!("order.inspector.optional")),
    ))
    .child(field(
        p,
        &s.f.quantity,
        FieldSpec::text(
            "order-quantity",
            t!("order.inspector.quantity"),
            |s| &mut s.f.quantity,
            Studio::apply_quantity,
        )
        .document()
        .number(Numeric::Quantity, Some(t!("order.inspector.quantity_unit")))
        .error(s.errors.quantity.as_ref()),
    ))
    .child(
        col()
            .key("stocks")
            .gap(10.0)
            .pt(4.0)
            .child(overline(p, "label", t!("order.inspector.stock")))
            .child(swatch_row(
                "order-stock",
                t!("order.inspector.stock"),
                stocks,
            ))
            .child(button(
                p,
                "order-product",
                v.stock_product
                    .as_ref()
                    .map_or(t!("order.choose_product"), |p| p.name.as_str()),
                Kind::Secondary,
                true,
                |s, _| s.choose_order_product(),
            )),
    )
    .child(inks)
    .child(hairline(p, "actions-rule"))
    .child(
        button(
            p,
            "order-remove",
            t!("order.inspector.remove"),
            Kind::Danger,
            s.project.variants.len() > 1,
            move |s, _| s.prompt = Some(Prompt::RemoveVariant(selected)),
        )
        .w_full(),
    )
}

fn exports(s: &Studio, p: Pal) -> El {
    let choices = [
        (
            "csv",
            t!("order.exports.csv.title"),
            t!("order.exports.csv.detail"),
            t!("order.exports.csv.help"),
            true,
            export_csv as fn(&mut Studio, &mut Tx),
        ),
        (
            "pages",
            t!("order.exports.pages.title"),
            t!("order.exports.pages.detail"),
            t!("order.exports.pages.help"),
            true,
            |s, _| s.export_pages_dialog(true),
        ),
        (
            "draft",
            t!("order.exports.draft.title"),
            t!("order.exports.draft.detail"),
            t!("order.exports.draft.help"),
            !s.project.variants.is_empty(),
            |s, tx| s.proof_sheet_dialog(tx, false),
        ),
        (
            "approved",
            t!("order.exports.approved.title"),
            t!("order.exports.approved.detail"),
            t!("order.exports.approved.help"),
            !s.project.approvals.is_empty(),
            |s, tx| s.proof_sheet_dialog(tx, true),
        ),
        (
            "png",
            t!("order.exports.png.title"),
            t!("order.exports.png.detail"),
            t!("order.exports.png.help"),
            s.proof_mask.is_some(),
            Studio::export_png,
        ),
        (
            "artwork",
            t!("order.exports.artwork.title"),
            t!("order.exports.artwork.detail"),
            t!("order.exports.artwork.help"),
            !s.project.variants.is_empty(),
            |s, tx| s.export_artwork(tx, false),
        ),
        (
            "artwork-sheet",
            t!("order.exports.artwork_sheet.title"),
            t!("order.exports.artwork_sheet.detail"),
            t!("order.exports.artwork_sheet.help"),
            !s.project.variants.is_empty(),
            |s, tx| s.export_artwork(tx, true),
        ),
    ];
    let mut block = sheet("order-exports", p).w_full().px(18.0).py(4.0);
    let last = choices.len() - 1;
    for (i, (key, label, description, help, enabled, action)) in choices.into_iter().enumerate() {
        let item = row()
            .key(key)
            .w_full()
            .min_h(60.0)
            .gap(12.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(3.0)
                    .child(text(label).font(ty::BODY_BOLD).color(p.ink))
                    .child(text(description).font(ty::META).color(p.ink2)),
            )
            .child(
                button(
                    p,
                    &format!("export-{key}"),
                    t!("common.export"),
                    Kind::Secondary,
                    enabled,
                    action,
                )
                .help(help),
            );
        block = block.child(item);
        if i < last {
            block = block.child(hairline(p, &format!("rule-{key}")));
        }
    }
    block
}

fn export_csv(s: &mut Studio, tx: &mut Tx) {
    let project = s.project.clone();
    let source = s.path.clone();
    let stem = project.title.replace(['/', '\\'], "-");
    let dialog = FileDialogOptions {
        title: t!("order.export_csv.dialog").into(),
        file_name: Some(format!("{stem}-order.csv")),
        directory: source
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf),
        ..Default::default()
    }
    .filter(t!("order.export_csv.filter"), &["csv"]);
    tx.save_file(dialog, move |s: &mut Studio, result, _| match result {
        Ok(Some(mut path)) => {
            if path.extension().is_none() {
                path.set_extension("csv");
            }
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
            {
                s.say(Tone::Warn, t!("order.export_csv.not_csv"));
                return;
            }
            if peelwell::dirs::guard_export(&path, source.as_deref()).is_err() {
                s.say(Tone::Warn, t!("order.export_csv.same_file"));
                return;
            }
            match batch::export_csv(&project, &path) {
                Ok(()) => s.say(
                    Tone::Good,
                    t!("order.export_csv.done", path = path.display()),
                ),
                Err(e) => s.say(Tone::Bad, t!("order.export_csv.failed", error = e)),
            }
        }
        Ok(None) => {}
        Err(e) => s.say(Tone::Bad, t!("order.export_csv.dialog_failed", error = e)),
    });
}
