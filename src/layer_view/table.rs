//! A table in the Design inspector: the chosen cell's words and type, the table's structure
//! and track sizes, and its rules. The canvas's table menu offers the same structure actions.
use super::*;
use crate::canvas::{CellPick, TextPick};
use crate::ui::Menu;
use crate::ui_view::menus::Item;
use peelwell::tables::{Area, Axis, Table};

use crate::settings::fmt_len;

impl Studio {
    /// Places a new `rows` by `columns` table clear of the label's ink and opens its first
    /// cell for typing.
    pub(crate) fn add_table(&mut self, rows: usize, columns: usize, tx: &mut Tx) {
        if self.project.master.layers.len() >= layer_limits::MAX_LAYERS {
            self.say(Tone::Warn, t!("layer.error.layer_limit"));
            return;
        }
        let (w, h) = match self.project.master.size_dots() {
            Ok(size) => size,
            Err(e) => return self.say(Tone::Bad, e),
        };
        let table = match Table::new(rows, columns) {
            Ok(table) => table,
            Err(e) => {
                self.say(Tone::Bad, e);
                return;
            }
        };
        let (w, h) = (w as f32, h as f32);
        let row_dots = 4. * peelwell::units::dots_per_mm(self.project.master.dpi);
        let size = [w * 0.8, (rows as f32 * row_dots).min(h * 0.8)];
        let ([x, y], [width, height], _) = self.placement([w, h], size, 0.5);
        let i = self.project.master.layers.len();
        self.project.master.layers.push(Layer {
            locked: false,
            hidden: false,
            group: None,
            name: self.fresh_name("Table"),
            x,
            y,
            width,
            height,
            rotation: 0.,
            kind: LayerKind::Table { table },
        });
        self.select_layer(i);
        self.touch();
        crate::canvas::begin_cell(self, i, 0, 0, TextPick::End, tx);
    }

    /// The selected table, the chosen cells (the whole table when none are), and whether
    /// cells were chosen.
    pub(crate) fn table_target(&self) -> Option<(usize, Area, bool)> {
        let i = self.layer_index()?;
        let LayerKind::Table { table } = &self.project.master.layers[i].kind else {
            return None;
        };
        Some(match self.canvas.cells.filter(|c| c.layer == i) {
            Some(pick) => (i, pick.area(table), true),
            None => (
                i,
                Area::spanning((0, 0), (table.row_count() - 1, table.column_count() - 1)),
                false,
            ),
        })
    }

    /// Changes the selected table with `f` as one undoable edit, choosing the area `f` returns.
    /// The table is checked first, so a change the file couldn't hold is refused and said.
    /// Returns whether the change was made.
    fn change_table(
        &mut self,
        structural: bool,
        f: impl FnOnce(&mut Table, Area) -> Result<Option<Area>, String>,
    ) -> bool {
        let Some((i, area, _)) = self.table_target() else {
            return false;
        };
        let layer = &mut self.project.master.layers[i];
        if layer.locked {
            return false;
        }
        let LayerKind::Table { table } = &mut layer.kind else {
            return false;
        };
        let mut next = table.clone();
        match f(&mut next, area).and_then(|pick| next.validate().map(|()| pick)) {
            Ok(pick) => {
                let changed = *table != next;
                *table = next;
                if let Some(a) = pick {
                    self.canvas.cells = Some(CellPick {
                        layer: i,
                        anchor: (a.top, a.left),
                        focus: (a.bottom, a.right),
                    });
                }
                if structural {
                    self.canvas.inline = None;
                    self.canvas.inline_cell = None;
                }
                // A structural change moves the chosen cells, so the fields follow them; a
                // setting typed in a field keeps the field as typed.
                match (changed, structural) {
                    (true, true) => self.finish_canvas_edit(),
                    (true, false) => self.touch(),
                    (false, _) => self.sync_layer_fields(),
                }
                true
            }
            Err(e) => {
                self.say(Tone::Warn, e);
                false
            }
        }
    }

    /// Adds a row (or column) before the chosen cells, or with `after` after them.
    pub(crate) fn table_insert(&mut self, axis: Axis, after: bool) {
        self.change_table(true, |t, a| {
            let at = match (axis, after) {
                (Axis::Rows, false) => a.top,
                (Axis::Rows, true) => a.bottom + 1,
                (Axis::Columns, false) => a.left,
                (Axis::Columns, true) => a.right + 1,
            };
            t.insert(axis, at)?;
            Ok(Some(match axis {
                Axis::Rows => Area::cell(at, a.left),
                Axis::Columns => Area::cell(a.top, at),
            }))
        });
    }

    /// Removes the rows (or columns) the chosen cells cover.
    pub(crate) fn table_remove(&mut self, axis: Axis) {
        self.change_table(true, |t, a| {
            let (first, last) = match axis {
                Axis::Rows => (a.top, a.bottom),
                Axis::Columns => (a.left, a.right),
            };
            let count = match axis {
                Axis::Rows => t.row_count(),
                Axis::Columns => t.column_count(),
            };
            if last - first + 1 >= count {
                return Err(match axis {
                    Axis::Rows => t!("table.error.keep_row"),
                    Axis::Columns => t!("table.error.keep_column"),
                }
                .into());
            }
            for at in (first..=last).rev() {
                t.remove(axis, at)?;
            }
            let (rows, columns) = (t.row_count(), t.column_count());
            Ok(Some(Area::cell(
                a.top.min(rows - 1),
                a.left.min(columns - 1),
            )))
        });
    }

    pub(crate) fn table_merge(&mut self) {
        self.change_table(true, |t, a| t.merge(a).map(Some));
    }

    pub(crate) fn table_split(&mut self) {
        self.change_table(true, |t, a| {
            t.split(a);
            Ok(Some(Area::cell(a.top, a.left)))
        });
    }

    /// Restyles the chosen cells, or the whole table's style when none are chosen.
    fn restyle_cells(
        &mut self,
        f: impl Fn(&mut peelwell::tables::CellStyle),
        clear: impl Fn(&mut peelwell::tables::CellStyle),
    ) {
        self.change_table(false, |t, a| {
            t.restyle(a, f, clear);
            Ok(None)
        });
    }

    /// Sets the chosen cells in `family`.
    pub(crate) fn set_table_family(&mut self, family: String) {
        self.restyle_cells(|s| s.font = Some(family.clone()), |s| s.font = None);
    }

    fn set_cell_weight(&mut self, weight: u16) {
        self.restyle_cells(|s| s.weight = Some(weight), |s| s.weight = None);
    }

    fn toggle_header(&mut self) {
        self.change_table(false, |t, _| {
            t.header = !t.header;
            Ok(None)
        });
    }

    fn toggle_rule(&mut self, which: fn(&mut peelwell::tables::Borders) -> &mut bool) {
        self.change_table(false, |t, _| {
            let on = which(&mut t.borders);
            *on = !*on;
            Ok(None)
        });
    }
}

/// The table's field values: the chosen cell's words and type, the chosen column and row,
/// and the rule thickness.
pub(super) fn sync(s: &Studio, vals: &mut [String; FIELDS.len()]) {
    let Some((i, area, _)) = s.table_target() else {
        return;
    };
    let layer = &s.project.master.layers[i];
    let LayerKind::Table { table } = &layer.kind else {
        return;
    };
    let dpi = s.project.master.dpi;
    let mm = |dots: f32| peelwell::units::fractional_mm(dots, f32::from(dpi));
    let style = table.resolved(area.top, area.left, dpi);
    if table.area_at(area.top, area.left) == area {
        vals[Field::Table(TableField::CellText).index()] =
            table.cells[area.top][area.left].text.clone();
    }
    vals[Field::Table(TableField::CellSize).index()] = fmt(peelwell::units::dots_to_points(
        style.font_size,
        f32::from(dpi),
    ));
    vals[Field::Table(TableField::CellPadding).index()] = fmt_len(mm(style.padding));
    vals[Field::Table(TableField::ColumnWidth).index()] =
        table.columns[area.left].map(fmt_len).unwrap_or_default();
    vals[Field::Table(TableField::RowHeight).index()] =
        table.rows[area.top].map(fmt_len).unwrap_or_default();
    vals[Field::Table(TableField::Rule).index()] = table.borders.stroke.to_string();
}

/// Applies a table field to the selected cells.
pub(super) fn edit(s: &mut Studio, which: TableField) {
    let value = s.properties.fields[Field::Table(which).index()]
        .text
        .trim()
        .to_string();
    let dpi = f32::from(s.project.master.dpi);
    let number = || -> Result<f32, String> {
        peelwell::units::parse_number(&value)
            .ok_or_else(|| t!("layer.error.number_required").to_string())
    };
    let length = || {
        peelwell::units::parse_length(&value, crate::settings::inches())
            .ok_or_else(|| t!("layer.error.number_required").to_string())
    };
    let result: Result<(), String> = match which {
        TableField::CellText => {
            let words = s.properties.fields[Field::Table(TableField::CellText).index()]
                .text
                .clone();
            // The canvas editor would write its older copy back over this.
            s.canvas.inline = None;
            s.canvas.inline_cell = None;
            let before = s.project.master.dynamic_fields;
            s.project.master.dynamic_fields |= peelwell::fields::uses_dynamic(&words);
            let written = s.change_table(false, move |t, a| {
                if t.area_at(a.top, a.left) != a {
                    return Err(t!("table.error.one_cell").into());
                }
                t.cells[a.top][a.left].text = words;
                Ok(None)
            });
            if !written {
                s.project.master.dynamic_fields = before;
            }
            Ok(())
        }
        TableField::CellSize => number().and_then(|pt| {
            let dots = peelwell::units::points_to_dots(pt, dpi);
            if !layer_limits::EDITABLE_FONT_SIZE.contains(&dots) {
                return Err(t!("table.error.type_size").into());
            }
            s.restyle_cells(|st| st.font_size = Some(dots), |st| st.font_size = None);
            Ok(())
        }),
        TableField::CellPadding => length().and_then(|len| {
            let dots = peelwell::units::fractional_dots(len, dpi);
            if !peelwell::tables::PADDING.contains(&dots) {
                return Err(t!("table.error.padding").into());
            }
            s.restyle_cells(|st| st.padding = Some(dots), |st| st.padding = None);
            Ok(())
        }),
        TableField::ColumnWidth | TableField::RowHeight => {
            let axis = if which == TableField::ColumnWidth {
                Axis::Columns
            } else {
                Axis::Rows
            };
            let size = if value.is_empty() || value.eq_ignore_ascii_case("auto") {
                Ok(None)
            } else {
                length().map(Some)
            };
            size.map(|mm| {
                s.change_table(false, |t, a| {
                    let at = match axis {
                        Axis::Rows => a.top,
                        Axis::Columns => a.left,
                    };
                    t.set_track(axis, at, mm)?;
                    Ok(None)
                });
            })
        }
        TableField::Rule => value
            .parse::<u8>()
            .ok()
            .filter(|n| peelwell::tables::STROKE_DOTS.contains(n))
            .ok_or_else(|| {
                t!(
                    "table.error.thickness",
                    min = peelwell::tables::STROKE_DOTS.start(),
                    max = peelwell::tables::STROKE_DOTS.end()
                )
            })
            .map(|n| {
                s.change_table(false, |t, _| {
                    t.borders.stroke = n;
                    Ok(None)
                });
            }),
    };
    s.properties.input_error = result.err();
}

/// "Row 2, column 1", "Rows 1–2, columns 1–3" or "Every cell", for the chosen area.
fn describe(area: Area, chosen: bool, table: &Table) -> String {
    if !chosen {
        return t!("table.place.every_cell").into();
    }
    if table.area_at(area.top, area.left) == area && !area.is_single() {
        return t!(
            "table.place.merged",
            row = area.top + 1,
            column = area.left + 1
        );
    }
    let (top, bottom, left, right) = (area.top + 1, area.bottom + 1, area.left + 1, area.right + 1);
    match (top == bottom, left == right) {
        (true, true) => t!("table.place.cell", row = top, column = left),
        (false, true) => t!(
            "table.place.rows",
            first_row = top,
            last_row = bottom,
            column = left
        ),
        (true, false) => t!(
            "table.place.columns",
            row = top,
            first_column = left,
            last_column = right
        ),
        (false, false) => t!(
            "table.place.area",
            first_row = top,
            last_row = bottom,
            first_column = left,
            last_column = right
        ),
    }
}

fn cell_words(s: &Studio) -> El {
    let p = pal();
    col()
        .key("field-cell-text")
        .w_full()
        .gap(6.)
        .child(
            text(t!("layer.text.label"))
                .font(ty::SMALL)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(
            col()
                .key("box")
                .w_full()
                .min_h(60.)
                .padding(10.)
                .radius(theme::R_CONTROL)
                .fill(p.field)
                .border(1., p.field_line)
                .cursor(Cursor::Text)
                .focus_within_ring(1.5, 0., p.accent)
                .child(
                    text_input(
                        &s.properties.fields[Field::Table(TableField::CellText).index()],
                        ty::FIELD,
                    )
                    .key(format!("value-{}", Field::Table(TableField::CellText)))
                    .label(t!("table.cell.input_label"))
                    .w_full()
                    .min_w(0.)
                    .color(p.ink)
                    .placeholder(t!("table.cell.empty"), p.ink3)
                    .caret(p.accent, p.accent.alpha(0.24))
                    .on_edit(|s: &mut Studio| {
                        &mut s.properties.fields[Field::Table(TableField::CellText).index()]
                    })
                    .on_input_key(|s: &mut Studio, e, _| s.history_key(e))
                    .on_input_change(|s: &mut Studio, _| {
                        s.edit(Field::Table(TableField::CellText))
                    }),
                ),
        )
}

/// Three quiet actions sharing a row.
fn actions(items: Vec<El>) -> El {
    let mut r = row().w_full().gap(8.);
    for item in items {
        r = r.child(item.grow(1.).min_w(0.));
    }
    r
}

/// An action that may not apply right now, fmt_len unavailable with why. `name` is what a
/// screen reader says, when the fmt_len `title` leans on its group's caption.
fn act(
    key: &str,
    title: &str,
    name: &str,
    why: Option<&str>,
    f: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    match why {
        Some(why) => {
            unavailable(key, title, why).label(t!("layer.unavailable", title = name, reason = why))
        }
        None => action(key, title, false, f).label(name),
    }
}

pub(super) fn controls(s: &Studio, table: &Table) -> El {
    let p = pal();
    let Some((_, area, chosen)) = s.table_target() else {
        return col();
    };
    let dpi = s.project.master.dpi;
    let style = table.resolved(area.top, area.left, dpi);
    let single = table.area_at(area.top, area.left) == area;

    let mut cell = col()
        .key("cell-section")
        .w_full()
        .gap(12.)
        .child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("table.cell.title"),
        ))
        .child(
            text(describe(area, chosen, table))
                .key("cell-place")
                .font(ty::BODY)
                .color(p.ink),
        );
    if chosen && single {
        cell = cell.child(cell_words(s));
    } else if !chosen {
        cell = cell.child(
            text(t!("table.cell.hint"))
                .key("cell-hint")
                .font(ty::SMALL)
                .color(p.ink3)
                .wrap(),
        );
    }

    let family = fonts::info(&style.font);
    let weights = family
        .as_ref()
        .map(|f| f.weights.clone())
        .unwrap_or_else(|| vec![400, 700]);
    let drawn = fonts::nearest(&weights, style.weight);
    let named = weights.len() <= 3;
    let weight_choices = weights
        .iter()
        .map(|&w| Choice {
            key: format!("cell-weight-{w}"),
            label: if named {
                weight_name(w).to_string()
            } else {
                w.to_string()
            },
            selected: drawn == Some(w),
            on: Box::new(move |s: &mut Studio| s.set_cell_weight(w)),
        })
        .collect();
    let italic = style.italic;
    let slant = if family.as_ref().is_none_or(|f| f.italic) {
        crate::ui_widgets::toggle_button(
            p,
            "cell-italic",
            t!("layer.type.italic"),
            italic,
            true,
            move |s, _| s.restyle_cells(|st| st.italic = Some(!italic), |st| st.italic = None),
        )
        .grow(1.)
    } else {
        unavailable(
            "cell-italic",
            t!("layer.type.italic"),
            t!("layer.type.no_italic"),
        )
        .grow(1.)
    };
    let pick = |key: &'static str,
                options: &[(&'static str, &'static str)],
                current: &str,
                set: fn(&mut peelwell::tables::CellStyle, Option<String>)|
     -> Vec<Choice> {
        options
            .iter()
            .map(|&(value, label)| Choice {
                key: format!("{key}-{value}"),
                label: label.into(),
                selected: current == value,
                on: Box::new(move |s: &mut Studio| {
                    s.restyle_cells(
                        move |st| set(st, Some(value.into())),
                        move |st| set(st, None),
                    )
                }),
            })
            .collect()
    };
    let aligns = pick(
        "cell-align",
        &[
            ("left", t!("layer.align.left")),
            ("center", t!("layer.align.centre")),
            ("right", t!("layer.align.right")),
        ],
        &style.align,
        |st, v| st.align = v,
    );
    let valigns = pick(
        "cell-valign",
        &[
            ("top", t!("layer.valign.top")),
            ("middle", t!("layer.valign.middle")),
            ("bottom", t!("layer.valign.bottom")),
        ],
        &style.valign,
        |st, v| st.valign = v,
    );
    let wrap = style.wrap;
    let modes = Wrap::ALL
        .into_iter()
        .map(|mode| Choice {
            key: format!("cell-wrap-{}", mode.name()),
            label: wrap_name(mode).into(),
            selected: wrap == mode,
            on: Box::new(move |s: &mut Studio| {
                s.restyle_cells(move |st| st.wrap = Some(mode), |st| st.wrap = None)
            }),
        })
        .collect();
    let unit = crate::ui::unit();
    let type_section = col()
        .key("cell-type-section")
        .w_full()
        .gap(12.)
        .child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("layer.type.title"),
        ))
        .child(font_picker::field(
            "font-field",
            t!("layer.type.font"),
            &style.font,
            |s: &mut Studio, tx: &mut Tx| {
                s.properties.fonts.show();
                tx.focus("font-search", true);
            },
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "cell-weight-group",
            t!("layer.type.weight"),
            choices("cell-weight", t!("layer.type.weight"), weight_choices),
        ))
        .child(
            row()
                .key("cell-style-toggles")
                .w_full()
                .gap(8.)
                .child(slant),
        )
        .child(pair(
            field(s, Field::Table(TableField::CellSize), t!("layer.type.size")),
            field(
                s,
                Field::Table(TableField::CellPadding),
                &t!("table.type.padding", unit = unit),
            ),
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "cell-wrap-group",
            t!("layer.box.fit"),
            choices("cell-wrap", t!("table.type.fit_label"), modes),
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "cell-align-group",
            t!("layer.box.align"),
            choices("cell-align", t!("layer.box.align_label"), aligns),
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "cell-valign-group",
            t!("layer.box.vertical"),
            choices("cell-valign", t!("layer.box.vertical_label"), valigns),
        ));

    let (rows, columns) = (table.row_count(), table.column_count());
    let whole_rows = area.bottom - area.top + 1 >= rows;
    let whole_columns = area.right - area.left + 1 >= columns;
    let full = |n: usize, max: usize| (n >= max).then_some(t!("table.structure.largest"));
    let structure = col()
        .key("table-structure")
        .w_full()
        .gap(12.)
        .child(
            row()
                .key("structure-head")
                .w_full()
                .center_y()
                .child(crate::ui_widgets::overline(
                    pal(),
                    "label",
                    t!("table.structure.title"),
                ))
                .child(rune::spacer())
                .child(
                    text(format!(
                        "{} · {}",
                        tn!("count.rows", rows),
                        tn!("count.columns", columns)
                    ))
                    .key("table-counts")
                    .font(ty::SMALL)
                    .color(p.ink2),
                ),
        )
        .child(crate::ui_widgets::labelled(
            pal(),
            "table-rows",
            t!("table.structure.rows"),
            actions(vec![
                act(
                    "table-row-above",
                    t!("table.structure.above"),
                    t!("table.structure.row_above"),
                    full(rows, peelwell::tables::MAX_ROWS),
                    |s, _| s.table_insert(Axis::Rows, false),
                ),
                act(
                    "table-row-below",
                    t!("table.structure.below"),
                    t!("table.structure.row_below"),
                    full(rows, peelwell::tables::MAX_ROWS),
                    |s, _| s.table_insert(Axis::Rows, true),
                ),
                act(
                    "table-row-delete",
                    t!("common.delete"),
                    t!("table.structure.delete_rows"),
                    whole_rows.then_some(t!("table.structure.keeps_row")),
                    |s, _| s.table_remove(Axis::Rows),
                ),
            ]),
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "table-columns",
            t!("table.structure.columns"),
            actions(vec![
                act(
                    "table-column-left",
                    t!("table.structure.left"),
                    t!("table.structure.column_left"),
                    full(columns, peelwell::tables::MAX_COLUMNS),
                    |s, _| s.table_insert(Axis::Columns, false),
                ),
                act(
                    "table-column-right",
                    t!("table.structure.right"),
                    t!("table.structure.column_right"),
                    full(columns, peelwell::tables::MAX_COLUMNS),
                    |s, _| s.table_insert(Axis::Columns, true),
                ),
                act(
                    "table-column-delete",
                    t!("common.delete"),
                    t!("table.structure.delete_columns"),
                    whole_columns.then_some(t!("table.structure.keeps_column")),
                    |s, _| s.table_remove(Axis::Columns),
                ),
            ]),
        ))
        .child(pair(
            act(
                "table-merge",
                t!("table.merge.title"),
                t!("table.merge.label"),
                (single || !chosen).then_some(t!("table.merge.why")),
                |s, _| s.table_merge(),
            ),
            act(
                "table-split",
                t!("table.split.title"),
                t!("table.split.label"),
                (!table.has_merge(area)).then_some(t!("table.split.why")),
                |s, _| s.table_split(),
            ),
        ))
        .child(pair(
            field_hint(
                s,
                Field::Table(TableField::ColumnWidth),
                &t!("table.structure.column_width", unit = unit),
                t!("table.structure.shared"),
            ),
            field_hint(
                s,
                Field::Table(TableField::RowHeight),
                &t!("table.structure.row_height", unit = unit),
                t!("table.structure.shared"),
            ),
        ));

    let b = table.borders;
    let switch = |key: &'static str, label: &'static str, on: bool, f: fn(&mut Studio)| {
        crate::ui_widgets::toggle_button(p, key, label, on, true, move |s, _| f(s))
    };
    let rules = col()
        .key("table-rules")
        .w_full()
        .gap(12.)
        .child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("table.rules.title"),
        ))
        .child(pair(
            switch("rule-outer", t!("table.rules.outer"), b.outer, |s| {
                s.toggle_rule(|b| &mut b.outer)
            }),
            switch("rule-rows", t!("table.rules.rows"), b.horizontal, |s| {
                s.toggle_rule(|b| &mut b.horizontal)
            }),
        ))
        .child(pair(
            switch("rule-columns", t!("table.rules.columns"), b.vertical, |s| {
                s.toggle_rule(|b| &mut b.vertical)
            }),
            switch(
                "table-header",
                t!("table.rules.header"),
                table.header,
                |s| s.toggle_header(),
            ),
        ))
        .child(field_with(
            s,
            Field::Table(TableField::Rule),
            t!("table.rules.thickness"),
            "",
            Some(Stepping {
                key: "rule",
                step: 1.,
                min: f32::from(*peelwell::tables::STROKE_DOTS.start()),
                max: f32::from(*peelwell::tables::STROKE_DOTS.end()),
            }),
        ));

    col()
        .key("table-controls")
        .w_full()
        .gap(24.)
        .child(cell)
        .child(type_section)
        .child(structure)
        .child(rules)
}

impl Studio {
    /// Opens the chosen cells' actions at `at`, as a right-click on a cell of table `i` does.
    pub(crate) fn table_context(&mut self, i: usize, at: [f32; 2], opener: String, tx: &mut Tx) {
        if self.job.is_some() || crate::canvas::table(self, i).is_none() {
            return;
        }
        self.canvas.inline = None;
        self.canvas.inline_cell = None;
        self.menu = Some(Menu::Table(i));
        self.menu_at = Some((at, opener));
        tx.focus_when_shown(
            crate::ui_view::menus::first_enabled(&menu_items(self, i), "table-actions"),
            true,
        );
    }
}

/// The chosen cells' actions, at the point a cell was right-clicked, ending with the way to
/// the table layer's own actions.
pub(crate) fn table_menu(s: &Studio, i: usize) -> [El; 2] {
    let (at, opener) = match &s.menu_at {
        Some((at, opener)) => (Some(*at), opener.clone()),
        None => (None, format!("canvas-layer-{i}")),
    };
    let mut items = menu_items(s, i);
    items.push(
        Item::new(
            "table-layer-actions",
            t!("table.menu.layer_actions"),
            true,
            Box::new(move |s, tx| {
                s.menu = Some(Menu::Layer(i));
                tx.focus_when_shown(super::list::layer_focus(s, i), true);
            }),
        )
        .group(),
    );
    crate::ui_view::menus::popup_at(
        pal(),
        crate::ui_view::menus::Popup {
            key: "table-actions",
            opener,
            label: t!("table.menu.label").into(),
            width: 224.,
            close: |s| s.menu = None,
        },
        items,
        at,
    )
}

/// The actions on the chosen cells of table `i`.
fn menu_items(s: &Studio, i: usize) -> Vec<Item> {
    let Some((target, area, _)) = s.table_target().filter(|t| t.0 == i) else {
        return Vec::new();
    };
    let Some(table) = crate::canvas::table(s, target) else {
        return Vec::new();
    };
    let editable = !s.project.master.layers[i].locked;
    let (rows, columns) = (table.row_count(), table.column_count());
    let single = table.area_at(area.top, area.left) == area;
    vec![
        Item::new(
            "table-insert-row-above",
            t!("table.menu.insert_row_above"),
            editable && rows < peelwell::tables::MAX_ROWS,
            Box::new(|s, _| s.table_insert(Axis::Rows, false)),
        ),
        Item::new(
            "table-insert-row-below",
            t!("table.menu.insert_row_below"),
            editable && rows < peelwell::tables::MAX_ROWS,
            Box::new(|s, _| s.table_insert(Axis::Rows, true)),
        ),
        Item::new(
            "table-insert-column-left",
            t!("table.menu.insert_column_left"),
            editable && columns < peelwell::tables::MAX_COLUMNS,
            Box::new(|s, _| s.table_insert(Axis::Columns, false)),
        ),
        Item::new(
            "table-insert-column-right",
            t!("table.menu.insert_column_right"),
            editable && columns < peelwell::tables::MAX_COLUMNS,
            Box::new(|s, _| s.table_insert(Axis::Columns, true)),
        ),
        Item::new(
            "table-merge-cells",
            t!("table.merge.title"),
            editable && !single,
            Box::new(|s, _| s.table_merge()),
        )
        .group(),
        Item::new(
            "table-split-cell",
            t!("table.split.title"),
            editable && table.has_merge(area),
            Box::new(|s, _| s.table_split()),
        ),
        Item::new(
            "table-delete-row",
            if area.top == area.bottom {
                t!("table.menu.delete_row")
            } else {
                t!("table.menu.delete_rows")
            },
            editable && area.bottom - area.top + 1 < rows,
            Box::new(|s, _| s.table_remove(Axis::Rows)),
        )
        .danger()
        .group(),
        Item::new(
            "table-delete-column",
            if area.left == area.right {
                t!("table.menu.delete_column")
            } else {
                t!("table.menu.delete_columns")
            },
            editable && area.right - area.left + 1 < columns,
            Box::new(|s, _| s.table_remove(Axis::Columns)),
        )
        .danger(),
    ]
}
