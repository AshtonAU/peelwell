//! Tables as agents see them: tracks in millimetres or "auto", cells as text or objects, merges
//! as rectangles and rules as switches. Structure changes go through the same table functions
//! the app uses.

use serde_json::{Map, Value, json};

use super::args::Args;
use super::convert::{dots, font_family, mm, round2};
use crate::Wrap;
use crate::tables::{Area, Axis, CellStyle, Table};

/// The layer arguments only tables take.
pub const TABLE_KEYS: &[&str] = &[
    "columns",
    "rows",
    "cells",
    "merges",
    "borders",
    "header",
    "cell_style",
];

const STYLE_KEYS: &[&str] = &[
    "font",
    "weight",
    "italic",
    "font_size_mm",
    "align",
    "valign",
    "wrap",
    "padding_mm",
];

fn track_json(track: &Option<f32>) -> Value {
    track.map_or(json!("auto"), |mm| json!(round2(mm)))
}

fn style_json(style: &CellStyle, dpi: u16) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(font) = &style.font {
        out.insert("font".into(), json!(super::convert::family_name(font)));
    }
    if let Some(w) = style.weight {
        out.insert("weight".into(), json!(w));
    }
    if let Some(i) = style.italic {
        out.insert("italic".into(), json!(i));
    }
    if let Some(size) = style.font_size {
        out.insert("font_size_mm".into(), json!(mm(size, dpi)));
    }
    if let Some(a) = &style.align {
        out.insert("align".into(), json!(a));
    }
    if let Some(v) = &style.valign {
        out.insert("valign".into(), json!(v));
    }
    if let Some(w) = style.wrap {
        out.insert("wrap".into(), json!(w.name()));
    }
    if let Some(p) = style.padding {
        out.insert("padding_mm".into(), json!(mm(p, dpi)));
    }
    out
}

/// A table's fields for `read_design`: the tracks as set and as drawn, every cell (covered
/// cells as null), the merges, the rules and the header.
pub fn table_json(extra: &mut Map<String, Value>, table: &Table, size: [f32; 2], dpi: u16) {
    let (xs, ys) = table.grid(size[0].round() as i32, size[1].round() as i32, dpi);
    let drawn = |edges: &[i32]| -> Vec<f64> {
        edges
            .windows(2)
            .map(|e| mm((e[1] - e[0]) as f32, dpi))
            .collect()
    };
    extra.insert(
        "columns".into(),
        json!(table.columns.iter().map(track_json).collect::<Vec<_>>()),
    );
    extra.insert(
        "rows".into(),
        json!(table.rows.iter().map(track_json).collect::<Vec<_>>()),
    );
    extra.insert("column_widths_mm".into(), json!(drawn(&xs)));
    extra.insert("row_heights_mm".into(), json!(drawn(&ys)));
    let cells: Vec<Vec<Value>> = table
        .cells
        .iter()
        .enumerate()
        .map(|(r, line)| {
            line.iter()
                .enumerate()
                .map(|(c, cell)| {
                    if !table.is_anchor(r, c) {
                        return Value::Null;
                    }
                    let mut out = style_json(&cell.style, dpi);
                    out.insert("text".into(), json!(cell.text));
                    Value::Object(out)
                })
                .collect()
        })
        .collect();
    extra.insert("cells".into(), json!(cells));
    let merges: Vec<Value> = table
        .areas()
        .into_iter()
        .filter(|a| !a.is_single())
        .map(|a| {
            json!({
                "row": a.top,
                "column": a.left,
                "rows": a.bottom - a.top + 1,
                "columns": a.right - a.left + 1,
            })
        })
        .collect();
    extra.insert("merges".into(), json!(merges));
    let b = table.borders;
    extra.insert(
        "borders".into(),
        json!({"outer": b.outer, "horizontal": b.horizontal, "vertical": b.vertical, "stroke_dots": b.stroke}),
    );
    extra.insert("header".into(), json!(table.header));
    extra.insert(
        "cell_style".into(),
        Value::Object(style_json(&table.style, dpi)),
    );
}

/// The row and column counts a new table starts from: `rows` and `columns` as counts or track
/// lists, or the shape of `cells`.
pub fn new_table(a: &Args) -> Result<Table, String> {
    let count = |key: &str, fallback: Option<usize>| -> Result<usize, String> {
        match a.get(key) {
            Some(Value::Number(n)) => n
                .as_u64()
                .map(|n| n as usize)
                .ok_or_else(|| format!("\"{key}\" must be a count or a list of sizes.")),
            Some(Value::Array(items)) => Ok(items.len()),
            Some(_) => Err(format!("\"{key}\" must be a count or a list of sizes.")),
            None => fallback.ok_or_else(|| {
                format!("A table needs \"{key}\": a count, or sizes in mm (\"auto\" shares).")
            }),
        }
    };
    let shape = match a.get("cells") {
        Some(Value::Array(rows)) => Some((
            rows.len(),
            rows.iter()
                .map(|r| r.as_array().map_or(0, Vec::len))
                .max()
                .unwrap_or(0),
        )),
        _ => None,
    };
    let rows = count("rows", shape.map(|s| s.0))?;
    let columns = count("columns", shape.map(|s| s.1))?;
    Table::new(rows, columns)
}

/// Applies the table arguments present in `a`: tracks first, then merges, then cells, so a
/// call can reshape a table and fill it at once.
pub fn update_table(table: &mut Table, a: &Args, dpi: u16) -> Result<(), String> {
    for (key, axis) in [("rows", Axis::Rows), ("columns", Axis::Columns)] {
        let Some(value) = a.get(key) else { continue };
        let (wanted, sizes) = match value {
            Value::Number(n) => (
                n.as_u64()
                    .ok_or_else(|| format!("\"{key}\" must be a count or a list of sizes."))?
                    as usize,
                None,
            ),
            Value::Array(items) => (items.len(), Some(items)),
            _ => return Err(format!("\"{key}\" must be a count or a list of sizes.")),
        };
        resize(table, axis, wanted)?;
        if let Some(sizes) = sizes {
            for (i, size) in sizes.iter().enumerate() {
                let mm = match size {
                    Value::Null => None,
                    Value::String(s) if s == "auto" => None,
                    Value::Number(n) => Some(n.as_f64().unwrap_or(f64::NAN) as f32),
                    _ => {
                        return Err(format!(
                            "\"{key}\" holds sizes in mm, or \"auto\" to share what's left."
                        ));
                    }
                };
                table.set_track(axis, i, mm)?;
            }
        }
    }
    if let Some(merges) = a.get("merges") {
        let merges = merges
            .as_array()
            .ok_or("\"merges\" must be an array of {row, column, rows, columns}.")?;
        table.split(Area::spanning(
            (0, 0),
            (table.row_count() - 1, table.column_count() - 1),
        ));
        for m in merges {
            let m = Args::of(
                m.as_object()
                    .ok_or("Each merge is an object {row, column, rows, columns}.")?,
            );
            m.only(&["row", "column", "rows", "columns"])?;
            let at = |key: &str| -> Result<usize, String> {
                m.opt_u32(key)?
                    .map(|n| n as usize)
                    .ok_or_else(|| format!("A merge needs \"{key}\"."))
            };
            let (row, column) = (at("row")?, at("column")?);
            let (rows, columns) = (at("rows")?.max(1), at("columns")?.max(1));
            let area = Area {
                top: row,
                left: column,
                bottom: row + rows - 1,
                right: column + columns - 1,
            };
            if table.has_merge(area) {
                return Err(format!(
                    "The merge at row {row}, column {column} overlaps another merge."
                ));
            }
            table
                .merge(area)
                .map_err(|e| format!("The merge at row {row}, column {column} doesn't fit: {e}"))?;
        }
    }
    if let Some(cells) = a.get("cells") {
        let cells = cells
            .as_array()
            .ok_or("\"cells\" is an array of rows, each an array of cells.")?;
        if cells.len() > table.row_count() {
            return Err(format!(
                "\"cells\" has {} rows but the table has {}.",
                cells.len(),
                table.row_count()
            ));
        }
        for (r, line) in cells.iter().enumerate() {
            if line.is_null() {
                continue;
            }
            let line = line
                .as_array()
                .ok_or("Each row of \"cells\" is an array of cells, or null to leave it.")?;
            if line.len() > table.column_count() {
                return Err(format!(
                    "Row {r} of \"cells\" has {} cells but the table has {} columns.",
                    line.len(),
                    table.column_count()
                ));
            }
            for (c, cell) in line.iter().enumerate() {
                let (text, style) = match cell {
                    Value::Null => continue,
                    Value::String(s) => (Some(s.as_str()), None),
                    Value::Object(map) => {
                        let cell = Args::of(map);
                        cell.only(&[STYLE_KEYS, &["text"]].concat())?;
                        (cell.opt_str("text")?, Some(cell))
                    }
                    _ => {
                        return Err(
                            "A cell is text, an object {text, font, …} or null to leave it.".into(),
                        );
                    }
                };
                if !table.is_anchor(r, c) {
                    if text.is_some_and(|t| !t.is_empty()) || style.is_some() {
                        return Err(format!(
                            "Row {r}, column {c} is covered by a merged cell; give it null."
                        ));
                    }
                    continue;
                }
                let target = &mut table.cells[r][c];
                if let Some(text) = text {
                    target.text = text.to_string();
                }
                if let Some(style) = style {
                    apply_style(&mut target.style, &style, dpi)?;
                }
            }
        }
    }
    if let Some(style) = a.get("cell_style") {
        let style = Args::of(
            style
                .as_object()
                .ok_or("\"cell_style\" is an object such as {\"font_size_mm\": 2.5}.")?,
        );
        style.only(STYLE_KEYS)?;
        apply_style(&mut table.style, &style, dpi)?;
    }
    if let Some(borders) = a.get("borders") {
        let b = Args::of(
            borders
                .as_object()
                .ok_or("\"borders\" is an object {outer, horizontal, vertical, stroke_dots}.")?,
        );
        b.only(&["outer", "horizontal", "vertical", "stroke_dots"])?;
        if let Some(v) = b.opt_bool("outer")? {
            table.borders.outer = v;
        }
        if let Some(v) = b.opt_bool("horizontal")? {
            table.borders.horizontal = v;
        }
        if let Some(v) = b.opt_bool("vertical")? {
            table.borders.vertical = v;
        }
        if let Some(v) = b.opt_u32("stroke_dots")? {
            table.borders.stroke = u8::try_from(v)
                .ok()
                .filter(|s| crate::tables::STROKE_DOTS.contains(s))
                .ok_or("\"stroke_dots\" is 1–32.")?;
        }
    }
    if let Some(header) = a.opt_bool("header")? {
        table.header = header;
    }
    table.validate()
}

/// Adds or removes tracks at the end until there are `wanted`.
fn resize(table: &mut Table, axis: Axis, wanted: usize) -> Result<(), String> {
    let count = |t: &Table| match axis {
        Axis::Rows => t.row_count(),
        Axis::Columns => t.column_count(),
    };
    if wanted == 0 {
        return Err(format!("A table keeps at least one {}.", axis.name()));
    }
    while count(table) < wanted {
        table.insert(axis, count(table))?;
    }
    while count(table) > wanted {
        table.remove(axis, count(table) - 1)?;
    }
    Ok(())
}

fn apply_style(style: &mut CellStyle, a: &Args, dpi: u16) -> Result<(), String> {
    if let Some(family) = a.opt_str("font")? {
        style.font = Some(font_family("font", family)?);
    }
    if let Some(w) = a.opt_u32("weight")? {
        style.weight = Some(super::convert::font_weight(w)?);
    }
    if let Some(i) = a.opt_bool("italic")? {
        style.italic = Some(i);
    }
    if let Some(size) = a.opt_f32("font_size_mm")? {
        style.font_size = Some(crate::layers::checked_font_size(dots(size, dpi))?);
    }
    for (key, slot, options) in [
        ("align", &mut style.align, &crate::layer_limits::ALIGNS[..]),
        (
            "valign",
            &mut style.valign,
            &crate::layer_limits::VALIGNS[..],
        ),
    ] {
        if let Some(v) = a.opt_str(key)? {
            *slot = Some(super::convert::text_choice(key, v, options)?);
        }
    }
    if let Some(w) = a.opt_str("wrap")? {
        style.wrap = Some(Wrap::from_name(w.trim()).ok_or(
            "\"wrap\" must be one of: shrink (one line per break, shrinking to fit), wrap (wrap at the chosen size), fit (wrap and shrink to fit the cell).",
        )?);
    }
    if let Some(p) = a.opt_f32("padding_mm")? {
        if p < 0.0 {
            return Err("\"padding_mm\" can't be negative.".into());
        }
        style.padding = Some(dots(p, dpi));
    }
    Ok(())
}

/// The schema of the table arguments.
pub fn schema() -> Value {
    let track = json!({"oneOf": [
        {"type": "integer", "minimum": 1, "description": "A count; new tracks share the space."},
        {"type": "array", "items": {"type": ["number", "string", "null"]}, "description": "One size per track in mm, or \"auto\" to share what fixed tracks leave."}
    ]});
    let style = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "font": {"type": "string", "description": "A family from list_fonts."},
            "weight": {"type": "integer", "minimum": 1, "maximum": 1000},
            "italic": {"type": "boolean"},
            "font_size_mm": {"type": "number", "description": "Type size; the largest size when the text shrinks to fit. Default 2.5 mm."},
            "align": {"type": "string", "enum": ["left", "center", "right", "justify"]},
            "valign": {"type": "string", "enum": ["top", "middle", "bottom"]},
            "wrap": {"type": "string", "enum": ["shrink", "wrap", "fit"], "description": "fit (default) wraps and shrinks until the text fits its cell."},
            "padding_mm": {"type": "number", "minimum": 0, "description": "Space inside the rules. Default 0.5 mm."},
        },
    });
    let mut cell_style = style.clone();
    cell_style["properties"]["text"] =
        json!({"type": "string", "description": "Accepts named, date, time and serial fields."});
    json!({
        "columns": {"description": "Table: column count, or each column's width in mm (\"auto\" shares the remaining width). Changing the count adds or removes columns at the right.", "oneOf": track["oneOf"]},
        "rows": {"description": "Table: row count, or each row's height in mm (\"auto\" shares). Changing the count adds or removes rows at the bottom.", "oneOf": track["oneOf"]},
        "cells": {"type": "array", "description": "Table: rows of cells from the top; a row may be null to leave it. A cell is its text, an object with text and typography, or null to leave it. Cells covered by a merge must be null.", "items": {"oneOf": [{"type": "null"}, {"type": "array", "items": {"oneOf": [{"type": "string"}, {"type": "null"}, cell_style]}}]}},
        "merges": {"type": "array", "description": "Table: every merged cell, replacing the current ones. Rows and columns count from 0. Merging joins the covered cells' text into the first.", "items": {"type": "object", "required": ["row", "column", "rows", "columns"], "additionalProperties": false, "properties": {"row": {"type": "integer", "minimum": 0}, "column": {"type": "integer", "minimum": 0}, "rows": {"type": "integer", "minimum": 1}, "columns": {"type": "integer", "minimum": 1}}}},
        "borders": {"type": "object", "description": "Table: rules, each on or off (all on by default), and their thickness in printer dots (default 2).", "additionalProperties": false, "properties": {"outer": {"type": "boolean"}, "horizontal": {"type": "boolean"}, "vertical": {"type": "boolean"}, "stroke_dots": {"type": "integer", "minimum": 1, "maximum": 32}}},
        "header": {"type": "boolean", "description": "Table: print the first row inverted (paper text on ink), bold unless a weight is set."},
        "cell_style": {"description": "Table: typography for every cell that doesn't set its own.", "type": "object", "additionalProperties": false, "properties": style["properties"]},
    })
}
