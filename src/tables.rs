//! Tables: a grid of rows and columns placed as one layer, with merged cells, rules and an
//! inverted header row. Each cell's text is set as a text layer of its own would be, so fields,
//! shaping and numbered proofs behave exactly as they do for text.
//!
//! Column widths and row heights are millimetres. A track without a size shares what the fixed
//! tracks leave; when every track is fixed they scale together to fill the layer, so the grid
//! always covers the layer's box.
use crate::layers::{ALIGNS, FONT_SIZE, MAX_TEXT_CHARS, VALIGNS, WEIGHT};
use crate::{LayerKind, Wrap};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Rows a table may have.
pub const MAX_ROWS: usize = 64;
/// Columns a table may have.
pub const MAX_COLUMNS: usize = 32;
/// Characters across every cell of one table.
pub const MAX_TABLE_CHARS: usize = 8192;
/// A fixed column width or row height, in millimetres.
pub const TRACK_MM: RangeInclusive<f32> = 0.1..=250.0;
/// The smallest a drag leaves a column or row, in millimetres.
pub const DRAG_MM: f32 = 2.0;
/// A rule's thickness, in dots.
pub const STROKE_DOTS: RangeInclusive<u8> = 1..=32;
/// Space between a cell's rules and its text, in dots.
pub const PADDING: RangeInclusive<f32> = 0.0..=1024.0;
/// The type size a cell uses when neither it nor its table names one, in millimetres.
pub const DEFAULT_TYPE_MM: f32 = 2.5;
/// The padding a cell uses when neither it nor its table names one, in millimetres.
pub const DEFAULT_PADDING_MM: f32 = 0.5;
/// The rule thickness of a new table, in dots.
pub const DEFAULT_STROKE: u8 = 2;

fn one() -> u16 {
    1
}
fn is_one(n: &u16) -> bool {
    *n == 1
}
fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}
fn default_stroke() -> u8 {
    DEFAULT_STROKE
}
fn is_default_stroke(n: &u8) -> bool {
    *n == DEFAULT_STROKE
}

/// A grid of cells in a layer's box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    /// Each column's width in millimetres, or `None` to share the remaining width.
    pub columns: Vec<Option<f32>>,
    /// Each row's height in millimetres, or `None` to share the remaining height.
    pub rows: Vec<Option<f32>>,
    /// Row by row, one cell per column. A merged cell's span covers its neighbours, whose own
    /// text is empty and never drawn.
    pub cells: Vec<Vec<Cell>>,
    #[serde(default, skip_serializing_if = "Borders::is_default")]
    pub borders: Borders,
    /// The first row prints inverted: paper text on an inked cell.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub header: bool,
    /// Typography every cell uses unless it sets its own.
    #[serde(default, skip_serializing_if = "CellStyle::is_empty")]
    pub style: CellStyle,
}

/// One cell: its text, how far it spans, and any typography of its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub row_span: u16,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub col_span: u16,
    #[serde(flatten)]
    pub style: CellStyle,
}

impl Default for Cell {
    fn default() -> Self {
        Self::new("")
    }
}

impl Cell {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            row_span: 1,
            col_span: 1,
            style: CellStyle::default(),
        }
    }
}

/// Typography for a cell or a whole table. Absent settings fall back to the table's, then to
/// the defaults: the default family at 400 (700 in the header row), upright, 2.5 mm type,
/// left and middle, wrapped and shrunk to fit, with 0.5 mm of padding.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellStyle {
    /// The font family; empty is [`crate::fonts::DEFAULT_FAMILY`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// The type size in dots; the largest size, when the text shrinks to fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    /// `"left"`, `"center"`, `"right"` or `"justify"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    /// `"top"`, `"middle"` or `"bottom"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valign: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<Wrap>,
    /// Space inside the rules, in dots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding: Option<f32>,
}

impl CellStyle {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(font) = &self.font {
            crate::fonts::validate_family(font)?;
        }
        if self.weight.is_some_and(|w| !WEIGHT.contains(&w)) {
            return Err("A cell's weight is 1–1000.".into());
        }
        if self.font_size.is_some_and(|s| !FONT_SIZE.contains(&s)) {
            return Err("A cell's type size is 1–8192 dots.".into());
        }
        if self
            .align
            .as_ref()
            .is_some_and(|a| !ALIGNS.contains(&a.as_str()))
        {
            return Err(format!("A cell aligns {}.", ALIGNS.join(", ")));
        }
        if self
            .valign
            .as_ref()
            .is_some_and(|a| !VALIGNS.contains(&a.as_str()))
        {
            return Err(format!("A cell sits {}.", VALIGNS.join(", ")));
        }
        if self.padding.is_some_and(|p| !PADDING.contains(&p)) {
            return Err("A cell's padding is 0–1024 dots.".into());
        }
        Ok(())
    }

    /// Scales its lengths by `k`, for a design moving to another resolution.
    pub(crate) fn scale(&mut self, k: f32) {
        if let Some(size) = &mut self.font_size {
            *size = (*size * k).clamp(*FONT_SIZE.start(), *FONT_SIZE.end());
        }
        if let Some(padding) = &mut self.padding {
            *padding = (*padding * k).clamp(*PADDING.start(), *PADDING.end());
        }
    }
}

/// The table's rules. Each kind is on or off, and all share one thickness.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Borders {
    /// The rule around the table.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub outer: bool,
    /// Rules between rows.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub horizontal: bool,
    /// Rules between columns.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub vertical: bool,
    /// Thickness in dots.
    #[serde(default = "default_stroke", skip_serializing_if = "is_default_stroke")]
    pub stroke: u8,
}

impl Default for Borders {
    fn default() -> Self {
        Self {
            outer: true,
            horizontal: true,
            vertical: true,
            stroke: DEFAULT_STROKE,
        }
    }
}

impl Borders {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A cell's typography with every fallback applied, in dots at the design's resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub font: String,
    pub weight: u16,
    pub italic: bool,
    pub font_size: f32,
    pub align: String,
    pub valign: String,
    pub wrap: Wrap,
    pub padding: f32,
}

/// Which way a structural change runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Rows,
    Columns,
}

impl Axis {
    pub fn name(self) -> &'static str {
        match self {
            Axis::Rows => "row",
            Axis::Columns => "column",
        }
    }
}

/// A rectangle of cells, first row and column to last, inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub top: usize,
    pub left: usize,
    pub bottom: usize,
    pub right: usize,
}

impl Area {
    pub fn cell(row: usize, column: usize) -> Self {
        Self {
            top: row,
            left: column,
            bottom: row,
            right: column,
        }
    }

    /// The rectangle with `a` and `b` at opposite corners.
    pub fn spanning(a: (usize, usize), b: (usize, usize)) -> Self {
        Self {
            top: a.0.min(b.0),
            left: a.1.min(b.1),
            bottom: a.0.max(b.0),
            right: a.1.max(b.1),
        }
    }

    pub fn contains(&self, row: usize, column: usize) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&column)
    }

    fn overlaps(&self, other: &Area) -> bool {
        self.top <= other.bottom
            && other.top <= self.bottom
            && self.left <= other.right
            && other.left <= self.right
    }

    pub fn is_single(&self) -> bool {
        self.top == self.bottom && self.left == self.right
    }
}

/// Integer edges for `tracks` across `length` dots: one more than there are tracks, from 0 to
/// `length`. Fixed tracks keep their size when shared tracks take the rest; otherwise every
/// track scales in proportion so the grid fills the length exactly.
pub fn edges(tracks: &[Option<f32>], length: i32, dpi: u16) -> Vec<i32> {
    let length = length.max(0);
    let dots = |mm: f32| crate::units::fractional_dots(mm, f32::from(dpi));
    let fixed: f32 = tracks.iter().flatten().map(|&mm| dots(mm)).sum();
    let shared = tracks.iter().filter(|t| t.is_none()).count();
    let total = length as f32;
    let sizes: Vec<f32> = if shared > 0 && fixed < total {
        let each = (total - fixed) / shared as f32;
        tracks.iter().map(|t| t.map_or(each, dots)).collect()
    } else {
        // Fixed tracks over-fill the box, or there are only fixed tracks: every track scales,
        // a shared one counting as an average fixed one.
        let fixed_count = tracks.len() - shared;
        let average = if fixed_count > 0 {
            fixed / fixed_count as f32
        } else {
            1.0
        };
        let natural: Vec<f32> = tracks.iter().map(|t| t.map_or(average, dots)).collect();
        let sum: f32 = natural.iter().sum();
        let k = if sum > 0.0 { total / sum } else { 0.0 };
        natural.iter().map(|n| n * k).collect()
    };
    let mut out = Vec::with_capacity(tracks.len() + 1);
    let mut at = 0.0_f32;
    out.push(0);
    for size in sizes {
        at += size;
        out.push((at.round() as i32).min(length));
    }
    if let Some(last) = out.last_mut() {
        *last = length;
    }
    out
}

impl Table {
    /// An empty grid of `rows` by `columns` sharing the layer's box equally, with every rule.
    pub fn new(rows: usize, columns: usize) -> Result<Self, String> {
        check_counts(rows, columns)?;
        Ok(Self {
            columns: vec![None; columns],
            rows: vec![None; rows],
            cells: vec![vec![Cell::new(""); columns]; rows],
            borders: Borders::default(),
            header: false,
            style: CellStyle::default(),
        })
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    pub fn validate(&self) -> Result<(), String> {
        check_counts(self.rows.len(), self.columns.len())?;
        if self.cells.len() != self.rows.len()
            || self.cells.iter().any(|r| r.len() != self.columns.len())
        {
            return Err("A table needs one cell for every row and column.".into());
        }
        if self
            .rows
            .iter()
            .chain(&self.columns)
            .flatten()
            .any(|mm| !TRACK_MM.contains(mm))
        {
            return Err(format!(
                "A fixed row or column is {}–{} mm.",
                TRACK_MM.start(),
                TRACK_MM.end()
            ));
        }
        if !STROKE_DOTS.contains(&self.borders.stroke) {
            return Err(format!(
                "A table's rules are {}–{} dots thick.",
                STROKE_DOTS.start(),
                STROKE_DOTS.end()
            ));
        }
        self.style.validate()?;
        let mut owner = vec![None; self.rows.len() * self.columns.len()];
        let mut chars = 0;
        for (r, row) in self.cells.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                cell.style.validate()?;
                let count = cell.text.chars().count();
                if count > MAX_TEXT_CHARS {
                    return Err(format!("A cell holds up to {MAX_TEXT_CHARS} characters."));
                }
                chars += count;
                if cell.row_span == 0 || cell.col_span == 0 {
                    return Err("A cell spans at least one row and column.".into());
                }
                if owner[r * self.columns.len() + c].is_some() {
                    // A covered cell can't start a merge of its own.
                    if cell.row_span != 1 || cell.col_span != 1 {
                        return Err("Merged cells overlap.".into());
                    }
                    continue;
                }
                let bottom = r + usize::from(cell.row_span) - 1;
                let right = c + usize::from(cell.col_span) - 1;
                if bottom >= self.rows.len() || right >= self.columns.len() {
                    return Err("A merged cell runs past the edge of its table.".into());
                }
                for rr in r..=bottom {
                    for cc in c..=right {
                        let slot = &mut owner[rr * self.columns.len() + cc];
                        if slot.is_some() {
                            return Err("Merged cells overlap.".into());
                        }
                        *slot = Some((r, c));
                    }
                }
            }
        }
        if chars > MAX_TABLE_CHARS {
            return Err(format!(
                "A table holds up to {MAX_TABLE_CHARS} characters across its cells."
            ));
        }
        Ok(())
    }

    /// The cell whose text shows at `row`, `column`: itself, or the merged cell covering it.
    pub fn anchor(&self, row: usize, column: usize) -> (usize, usize) {
        for (r, line) in self.cells.iter().enumerate().take(row + 1) {
            for (c, cell) in line.iter().enumerate().take(column + 1) {
                if r + usize::from(cell.row_span) > row
                    && c + usize::from(cell.col_span) > column
                    && (r, c) != (row, column)
                    && self.is_anchor(r, c)
                {
                    return (r, c);
                }
            }
        }
        (row, column)
    }

    /// Whether the cell at `row`, `column` draws: it isn't covered by a merged neighbour.
    pub fn is_anchor(&self, row: usize, column: usize) -> bool {
        // Spans can't overlap, so a cell is covered when an earlier cell's span reaches it.
        !self
            .cells
            .iter()
            .enumerate()
            .take(row + 1)
            .any(|(r, line)| {
                line.iter().enumerate().take(column + 1).any(|(c, cell)| {
                    (r, c) != (row, column)
                        && r + usize::from(cell.row_span) > row
                        && c + usize::from(cell.col_span) > column
                })
            })
    }

    /// Every drawn cell as the area it covers, row by row.
    pub fn areas(&self) -> Vec<Area> {
        let mut covered = vec![false; self.rows.len() * self.columns.len()];
        let mut out = Vec::new();
        for (r, row) in self.cells.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if covered[r * self.columns.len() + c] {
                    continue;
                }
                let area = Area {
                    top: r,
                    left: c,
                    bottom: (r + usize::from(cell.row_span) - 1).min(self.rows.len() - 1),
                    right: (c + usize::from(cell.col_span) - 1).min(self.columns.len() - 1),
                };
                for rr in area.top..=area.bottom {
                    for cc in area.left..=area.right {
                        covered[rr * self.columns.len() + cc] = true;
                    }
                }
                out.push(area);
            }
        }
        out
    }

    /// The drawn cell covering `row`, `column`, as the area it covers.
    pub fn area_at(&self, row: usize, column: usize) -> Area {
        let (r, c) = self.anchor(row, column);
        let cell = &self.cells[r][c];
        Area {
            top: r,
            left: c,
            bottom: r + usize::from(cell.row_span) - 1,
            right: c + usize::from(cell.col_span) - 1,
        }
    }

    /// `area` grown until no merged cell crosses its edge.
    pub fn expand(&self, mut area: Area) -> Area {
        loop {
            let before = area;
            for other in self.areas() {
                if other.overlaps(&area) {
                    area.top = area.top.min(other.top);
                    area.left = area.left.min(other.left);
                    area.bottom = area.bottom.max(other.bottom);
                    area.right = area.right.max(other.right);
                }
            }
            if area == before {
                return area;
            }
        }
    }

    /// The text every drawn cell contributes, for fields and serial checks.
    pub fn texts(&self) -> Vec<&str> {
        self.areas()
            .into_iter()
            .map(|a| self.cells[a.top][a.left].text.as_str())
            .collect()
    }

    /// The cell at `row`, `column` with every fallback applied, at `dpi`.
    pub fn resolved(&self, row: usize, column: usize, dpi: u16) -> Resolved {
        let own = &self.cells[row][column].style;
        let base = &self.style;
        let mm = |v: f32| crate::units::fractional_dots(v, f32::from(dpi));
        let header = self.header && row == 0;
        Resolved {
            font: own
                .font
                .clone()
                .or_else(|| base.font.clone())
                .unwrap_or_default(),
            weight: own.weight.or(base.weight).unwrap_or(if header {
                crate::fonts::BOLD
            } else {
                crate::fonts::REGULAR
            }),
            italic: own.italic.or(base.italic).unwrap_or(false),
            font_size: own
                .font_size
                .or(base.font_size)
                .unwrap_or_else(|| mm(DEFAULT_TYPE_MM).max(1.0)),
            align: own
                .align
                .clone()
                .or_else(|| base.align.clone())
                .unwrap_or_else(|| "left".into()),
            valign: own
                .valign
                .clone()
                .or_else(|| base.valign.clone())
                .unwrap_or_else(|| "middle".into()),
            wrap: own.wrap.or(base.wrap).unwrap_or(Wrap::Fit),
            padding: own
                .padding
                .or(base.padding)
                .unwrap_or_else(|| mm(DEFAULT_PADDING_MM)),
        }
    }

    /// The text layer a cell's words are set as: its typography, kerned and multilingual like
    /// new text, inverted in the header row.
    pub fn text_kind(&self, row: usize, column: usize, dpi: u16) -> LayerKind {
        let r = self.resolved(row, column, dpi);
        let mut kind = LayerKind::text(
            self.cells[row][column].text.clone(),
            r.font_size,
            crate::is_bold(r.weight),
            &r.align,
        );
        if let LayerKind::Text {
            font,
            weight,
            italic,
            valign,
            wrap,
            invert,
            ..
        } = &mut kind
        {
            *font = r.font;
            *weight = (r.weight != crate::text_weight(crate::is_bold(r.weight), None))
                .then_some(r.weight);
            *italic = r.italic;
            *valign = r.valign;
            *wrap = r.wrap;
            *invert = self.header && row == 0;
        }
        kind
    }

    /// Every family a drawn cell names, as stored: empty for the default family.
    pub fn families(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for a in self.areas() {
            let family = self.cells[a.top][a.left]
                .style
                .font
                .as_deref()
                .or(self.style.font.as_deref())
                .unwrap_or("");
            if !out.contains(&family) {
                out.push(family);
            }
        }
        out
    }

    /// Every font face the table draws with: family, weight and slant.
    pub fn faces(&self, dpi: u16) -> Vec<(String, u16, bool)> {
        let mut out: Vec<(String, u16, bool)> = Vec::new();
        for a in self.areas() {
            let r = self.resolved(a.top, a.left, dpi);
            let face = (r.font, r.weight, r.italic);
            if !out.contains(&face) {
                out.push(face);
            }
        }
        out
    }

    /// The column edges and row edges for a box `width` by `height` dots.
    pub fn grid(&self, width: i32, height: i32, dpi: u16) -> (Vec<i32>, Vec<i32>) {
        (
            edges(&self.columns, width, dpi),
            edges(&self.rows, height, dpi),
        )
    }

    /// Where the cell `area` sits, `[x, y, width, height]` in dots from the box's corner.
    pub fn cell_rect(&self, area: Area, xs: &[i32], ys: &[i32]) -> [i32; 4] {
        let (x, y) = (xs[area.left], ys[area.top]);
        [x, y, xs[area.right + 1] - x, ys[area.bottom + 1] - y]
    }

    /// The part of a cell's rectangle inside its rules and padding, where its text is set.
    pub fn text_box(&self, area: Area, xs: &[i32], ys: &[i32], dpi: u16) -> [i32; 4] {
        self.text_box_at_stroke(area, xs, ys, dpi, i32::from(self.borders.stroke))
    }

    pub(crate) fn text_box_at_stroke(
        &self,
        area: Area,
        xs: &[i32],
        ys: &[i32],
        dpi: u16,
        s: i32,
    ) -> [i32; 4] {
        let [x, y, w, h] = self.cell_rect(area, xs, ys);
        let b = &self.borders;
        let (after, before) = (s - s / 2, s / 2);
        let left = match area.left {
            0 if b.outer => s,
            0 => 0,
            _ if b.vertical => after,
            _ => 0,
        };
        let right = match area.right + 1 == self.columns.len() {
            true if b.outer => s,
            true => 0,
            false if b.vertical => before,
            false => 0,
        };
        let top = match area.top {
            0 if b.outer => s,
            0 => 0,
            _ if b.horizontal => after,
            _ => 0,
        };
        let bottom = match area.bottom + 1 == self.rows.len() {
            true if b.outer => s,
            true => 0,
            false if b.horizontal => before,
            false => 0,
        };
        let pad = self.resolved(area.top, area.left, dpi).padding.round() as i32;
        [
            x + left + pad,
            y + top + pad,
            w - left - right - 2 * pad,
            h - top - bottom - 2 * pad,
        ]
    }

    /// The row and column under a point `[x, y]` in dots from the box's corner.
    pub fn hit(&self, point: [f32; 2], width: i32, height: i32, dpi: u16) -> (usize, usize) {
        let (xs, ys) = self.grid(width, height, dpi);
        let find = |edges: &[i32], at: f32| {
            edges
                .windows(2)
                .position(|e| at < e[1] as f32)
                .unwrap_or(edges.len().saturating_sub(2))
        };
        (find(&ys, point[1]), find(&xs, point[0]))
    }

    fn tracks_mut(&mut self, axis: Axis) -> &mut Vec<Option<f32>> {
        match axis {
            Axis::Rows => &mut self.rows,
            Axis::Columns => &mut self.columns,
        }
    }

    /// Adds a row or column at `at`, so the one there and those after move along. It takes the
    /// size of the track before it and each cell that track's typography; a merged cell it
    /// passes through grows to cover it.
    pub fn insert(&mut self, axis: Axis, at: usize) -> Result<(), String> {
        let (rows, columns) = (self.rows.len(), self.columns.len());
        let count = match axis {
            Axis::Rows => rows,
            Axis::Columns => columns,
        };
        if at > count {
            return Err(format!("There's no {} {} here.", axis.name(), at + 1));
        }
        match axis {
            Axis::Rows => check_counts(rows + 1, columns)?,
            Axis::Columns => check_counts(rows, columns + 1)?,
        }
        // The track before the new one lends it its size and style, as the row above does in a
        // spreadsheet; a track added first takes them from the one after.
        let neighbour = at.saturating_sub(1).min(count - 1);
        let size = self.tracks_mut(axis)[neighbour];
        self.tracks_mut(axis).insert(at, size);
        // Merged cells that start before the new track and run past it grow over it.
        let areas = self.areas();
        for a in &areas {
            let (start, end) = match axis {
                Axis::Rows => (a.top, a.bottom),
                Axis::Columns => (a.left, a.right),
            };
            if start < at && end >= at {
                let cell = &mut self.cells[a.top][a.left];
                match axis {
                    Axis::Rows => cell.row_span += 1,
                    Axis::Columns => cell.col_span += 1,
                }
            }
        }
        let fresh = |source: &Cell| Cell {
            style: source.style.clone(),
            ..Cell::new("")
        };
        match axis {
            Axis::Rows => {
                let line = self.cells[neighbour].iter().map(fresh).collect();
                self.cells.insert(at, line);
            }
            Axis::Columns => {
                for line in &mut self.cells {
                    let cell = fresh(&line[neighbour]);
                    line.insert(at, cell);
                }
            }
        }
        Ok(())
    }

    /// Removes the row or column at `at`. A merged cell through it shrinks; one that starts in
    /// it moves its text and span to the next track it covers.
    pub fn remove(&mut self, axis: Axis, at: usize) -> Result<(), String> {
        let count = match axis {
            Axis::Rows => self.rows.len(),
            Axis::Columns => self.columns.len(),
        };
        if at >= count {
            return Err(format!("There's no {} {} here.", axis.name(), at + 1));
        }
        if count == 1 {
            return Err(format!("A table keeps at least one {}.", axis.name()));
        }
        for a in self.areas() {
            let (start, end) = match axis {
                Axis::Rows => (a.top, a.bottom),
                Axis::Columns => (a.left, a.right),
            };
            if start > at || end < at || start == end {
                continue;
            }
            if start == at {
                // The cell moves to the next track it covers, which outlives the removal.
                let mut cell = std::mem::take(&mut self.cells[a.top][a.left]);
                let (r, c) = match axis {
                    Axis::Rows => {
                        cell.row_span -= 1;
                        (a.top + 1, a.left)
                    }
                    Axis::Columns => {
                        cell.col_span -= 1;
                        (a.top, a.left + 1)
                    }
                };
                self.cells[a.top][a.left] = Cell {
                    style: cell.style.clone(),
                    ..Cell::new("")
                };
                self.cells[r][c] = cell;
            } else {
                let cell = &mut self.cells[a.top][a.left];
                match axis {
                    Axis::Rows => cell.row_span -= 1,
                    Axis::Columns => cell.col_span -= 1,
                }
            }
        }
        self.tracks_mut(axis).remove(at);
        match axis {
            Axis::Rows => {
                self.cells.remove(at);
            }
            Axis::Columns => {
                for line in &mut self.cells {
                    line.remove(at);
                }
            }
        }
        Ok(())
    }

    /// Joins `area`, grown to whole merged cells, into its top-left cell. The other cells'
    /// words join it on lines of their own, in reading order.
    pub fn merge(&mut self, area: Area) -> Result<Area, String> {
        if area.bottom >= self.rows.len() || area.right >= self.columns.len() {
            return Err("Those cells aren't all in the table.".into());
        }
        let area = self.expand(area);
        if area.is_single() {
            return Err("Choose two or more cells to merge.".into());
        }
        let mut words = Vec::new();
        for a in self.areas() {
            if area.contains(a.top, a.left) {
                let text = std::mem::take(&mut self.cells[a.top][a.left].text);
                if !text.trim().is_empty() {
                    words.push(text);
                }
            }
        }
        for r in area.top..=area.bottom {
            for c in area.left..=area.right {
                if (r, c) != (area.top, area.left) {
                    let style = self.cells[r][c].style.clone();
                    self.cells[r][c] = Cell {
                        style,
                        ..Cell::new("")
                    };
                }
            }
        }
        let anchor = &mut self.cells[area.top][area.left];
        anchor.text = words.join("\n");
        anchor.row_span = span_of(area.bottom - area.top + 1)?;
        anchor.col_span = span_of(area.right - area.left + 1)?;
        Ok(area)
    }

    /// Splits every merged cell in `area` back into single cells. The text stays in the first.
    pub fn split(&mut self, area: Area) -> bool {
        let mut changed = false;
        for a in self.areas() {
            if a.overlaps(&area) && !a.is_single() {
                let cell = &mut self.cells[a.top][a.left];
                cell.row_span = 1;
                cell.col_span = 1;
                changed = true;
            }
        }
        changed
    }

    /// Whether any merged cell meets `area`.
    pub fn has_merge(&self, area: Area) -> bool {
        self.areas()
            .iter()
            .any(|a| a.overlaps(&area) && !a.is_single())
    }

    /// Sets a column or row to `mm`, or back to sharing with `None`.
    pub fn set_track(&mut self, axis: Axis, at: usize, mm: Option<f32>) -> Result<(), String> {
        if mm.is_some_and(|v| !TRACK_MM.contains(&v)) {
            return Err(format!(
                "A fixed {} is {}–{} mm.",
                axis.name(),
                TRACK_MM.start(),
                TRACK_MM.end()
            ));
        }
        let tracks = self.tracks_mut(axis);
        let slot = tracks
            .get_mut(at)
            .ok_or_else(|| format!("There's no {} {} here.", axis.name(), at + 1))?;
        *slot = mm;
        Ok(())
    }

    /// Moves the divider after track `at` by `delta` dots, as dragging it does: the tracks on
    /// either side trade size and both become fixed, so no other track moves. `edges` are the
    /// current edges along that axis.
    pub fn move_divider(
        &mut self,
        axis: Axis,
        at: usize,
        delta: f32,
        edges: &[i32],
        dpi: u16,
    ) -> Result<(), String> {
        if at + 2 >= edges.len() {
            return Err("That divider is the table's edge.".into());
        }
        let per_mm = crate::units::dots_per_mm(dpi);
        let a = (edges[at + 1] - edges[at]) as f32;
        let b = (edges[at + 2] - edges[at + 1]) as f32;
        // A drag stops short of hiding a track; a track already smaller stays as it is.
        let min = |size: f32| (DRAG_MM * per_mm).min(size);
        let delta = delta.clamp((min(a) - a).min(0.0), (b - min(b)).max(0.0));
        let round = |dots: f32| ((dots / per_mm) * 100.0).round() / 100.0;
        let first = round(a + delta).max(*TRACK_MM.start());
        let second = round(b - delta).max(*TRACK_MM.start());
        let tracks = self.tracks_mut(axis);
        tracks[at] = Some(first);
        tracks[at + 1] = Some(second);
        Ok(())
    }

    /// Applies `f` to the style of every drawn cell in `area`. When `area` covers the whole
    /// table the table's own style changes instead, and the cells' copies of that setting go.
    pub fn restyle(
        &mut self,
        area: Area,
        f: impl Fn(&mut CellStyle),
        clear: impl Fn(&mut CellStyle),
    ) {
        let whole = area.top == 0
            && area.left == 0
            && area.bottom + 1 >= self.rows.len()
            && area.right + 1 >= self.columns.len();
        if whole {
            f(&mut self.style);
            for line in &mut self.cells {
                for cell in line {
                    clear(&mut cell.style);
                }
            }
            return;
        }
        for a in self.areas() {
            if a.overlaps(&area) {
                f(&mut self.cells[a.top][a.left].style);
            }
        }
    }

    /// The table's length settings scaled by `k`, for a design moving to another resolution.
    pub(crate) fn scale(&mut self, k: f32) {
        self.borders.stroke = ((f32::from(self.borders.stroke) * k).round() as u8)
            .clamp(*STROKE_DOTS.start(), *STROKE_DOTS.end());
        self.style.scale(k);
        for line in &mut self.cells {
            for cell in line {
                cell.style.scale(k);
            }
        }
    }
}

fn span_of(n: usize) -> Result<u16, String> {
    u16::try_from(n).map_err(|_| "That merge is too large.".to_string())
}

fn check_counts(rows: usize, columns: usize) -> Result<(), String> {
    if !(1..=MAX_ROWS).contains(&rows) || !(1..=MAX_COLUMNS).contains(&columns) {
        return Err(format!(
            "A table has 1–{MAX_ROWS} rows and 1–{MAX_COLUMNS} columns."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(rows: usize, columns: usize) -> Table {
        let mut t = Table::new(rows, columns).unwrap();
        for (r, line) in t.cells.iter_mut().enumerate() {
            for (c, cell) in line.iter_mut().enumerate() {
                cell.text = format!("{r}{c}");
            }
        }
        t
    }

    #[test]
    fn shared_tracks_take_what_fixed_ones_leave() {
        // 10 mm at 254 dpi is 100 dots; 300 - 100 leaves 100 for each shared column.
        assert_eq!(
            edges(&[Some(10.), None, None], 300, 254),
            vec![0, 100, 200, 300]
        );
        // Only fixed tracks: they scale to fill.
        assert_eq!(edges(&[Some(10.), Some(30.)], 200, 254), vec![0, 50, 200]);
        // Over-full fixed tracks scale too, with a shared one counted as their average.
        assert_eq!(edges(&[Some(20.), None], 100, 254), vec![0, 50, 100]);
        assert_eq!(edges(&[None, None, None], 100, 300), vec![0, 33, 67, 100]);
    }

    #[test]
    fn merging_joins_words_and_splitting_restores_cells() {
        let mut t = grid(3, 3);
        let area = t.merge(Area::spanning((0, 0), (1, 1))).unwrap();
        assert_eq!(area, Area::spanning((0, 0), (1, 1)));
        t.validate().unwrap();
        assert_eq!(t.cells[0][0].text, "00\n01\n10\n11");
        assert_eq!((t.cells[0][0].row_span, t.cells[0][0].col_span), (2, 2));
        assert!(!t.is_anchor(1, 1));
        assert_eq!(t.anchor(1, 1), (0, 0));
        assert_eq!(t.areas().len(), 6);
        // A selection that cuts through a merge grows to hold it.
        let grown = t.merge(Area::spanning((1, 1), (1, 2))).unwrap();
        assert_eq!(grown, Area::spanning((0, 0), (1, 2)));
        assert!(t.split(Area::cell(1, 1)));
        t.validate().unwrap();
        assert_eq!(t.areas().len(), 9);
        assert!(t.cells[0][0].text.starts_with("00\n01"));
        assert_eq!(t.cells[1][1].text, "");
        assert!(t.merge(Area::cell(2, 2)).is_err());
    }

    #[test]
    fn inserting_and_removing_tracks_keeps_merges_whole() {
        let mut t = grid(3, 3);
        t.merge(Area::spanning((0, 0), (0, 2))).unwrap();
        t.insert(Axis::Columns, 1).unwrap();
        t.validate().unwrap();
        assert_eq!(t.cells[0][0].col_span, 4);
        assert_eq!(t.column_count(), 4);
        t.remove(Axis::Columns, 0).unwrap();
        t.validate().unwrap();
        // The merged cell moved to the next column it covered, with its text.
        assert_eq!(t.cells[0][0].col_span, 3);
        assert!(t.cells[0][0].text.starts_with("00"));
        t.insert(Axis::Rows, 3).unwrap();
        assert_eq!(t.row_count(), 4);
        t.remove(Axis::Rows, 0).unwrap();
        t.validate().unwrap();
        assert_eq!(t.cells[0][1].text, "11");
        let mut single = grid(1, 1);
        assert!(single.remove(Axis::Rows, 0).is_err());
        assert!(single.insert(Axis::Rows, 3).is_err());
    }

    #[test]
    fn dragging_a_divider_trades_size_between_neighbours() {
        let mut t = grid(1, 3);
        let xs = edges(&t.columns, 300, 254);
        t.move_divider(Axis::Columns, 0, 20., &xs, 254).unwrap();
        assert_eq!(t.columns, vec![Some(12.), Some(8.), None]);
        assert_eq!(edges(&t.columns, 300, 254), vec![0, 120, 200, 300]);
        // A drag leaves the other side at least 2 mm.
        let xs = edges(&t.columns, 300, 254);
        t.move_divider(Axis::Columns, 0, 500., &xs, 254).unwrap();
        assert_eq!(t.columns, vec![Some(18.), Some(2.), None]);
        assert!(t.move_divider(Axis::Columns, 2, 1., &xs, 254).is_err());
    }

    #[test]
    fn styles_fall_back_from_cell_to_table_to_defaults() {
        let mut t = grid(2, 2);
        t.header = true;
        t.style.font_size = Some(30.);
        t.cells[1][1].style.align = Some("right".into());
        let header = t.resolved(0, 0, 300);
        assert_eq!((header.weight, header.font_size), (700, 30.));
        let body = t.resolved(1, 1, 300);
        assert_eq!((body.weight, body.align.as_str()), (400, "right"));
        assert_eq!(body.wrap, Wrap::Fit);
        t.restyle(
            Area::spanning((0, 0), (1, 1)),
            |s| s.align = Some("center".into()),
            |s| s.align = None,
        );
        assert_eq!(t.style.align.as_deref(), Some("center"));
        assert_eq!(t.cells[1][1].style.align, None);
        assert!(matches!(
            t.text_kind(0, 0, 300),
            LayerKind::Text {
                invert: true,
                bold: true,
                ..
            }
        ));
    }

    #[test]
    fn invalid_grids_are_refused() {
        let mut t = grid(2, 2);
        t.cells[0][0].row_span = 3;
        assert!(t.validate().is_err());
        let mut t = grid(2, 2);
        t.cells[1].pop();
        assert!(t.validate().is_err());
        let mut t = grid(2, 2);
        t.cells[0][0].col_span = 2;
        t.cells[0][1].row_span = 2;
        assert!(t.validate().unwrap_err().contains("overlap"));
        let mut t = grid(2, 2);
        t.columns[0] = Some(0.0);
        assert!(t.validate().is_err());
        let mut t = grid(2, 2);
        t.borders.stroke = 0;
        assert!(t.validate().is_err());
        assert!(Table::new(0, 2).is_err());
        assert!(Table::new(MAX_ROWS + 1, 2).is_err());
    }

    #[test]
    fn text_boxes_sit_inside_their_rules_and_padding() {
        let mut t = grid(2, 2);
        t.style.padding = Some(0.);
        t.borders.stroke = 4;
        let (xs, ys) = t.grid(100, 60, 300);
        assert_eq!(t.text_box(Area::cell(0, 0), &xs, &ys, 300), [4, 4, 44, 24]);
        assert_eq!(
            t.text_box(Area::cell(1, 1), &xs, &ys, 300),
            [52, 32, 44, 24]
        );
        t.borders.outer = false;
        assert_eq!(t.text_box(Area::cell(0, 0), &xs, &ys, 300), [0, 0, 48, 28]);
        assert_eq!(t.hit([75., 10.], 100, 60, 300), (0, 1));
        assert_eq!(t.hit([99.9, 59.9], 100, 60, 300), (1, 1));
    }
}
