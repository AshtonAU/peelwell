//! Pointer gestures on the same dot coordinates used to render and approve a label.
use crate::ui::{Studio, Tone};
use peelwell::tables::{Area, Axis, Table};
use peelwell::{Layer, LayerKind, arrange, layer_limits};
use rune::{Drag, Phase, TextEdit, Tx};

const ZOOM_LEVELS: [u32; 10] = [1, 10, 25, 50, 75, 100, 200, 400, 600, 800];
pub(crate) const GRID_MM: [f32; 3] = [1., 2., 5.];

/// Both axes of the sheet end on device pixels. Rounding its shorter axis to
/// one pixel at low zoom can give it a different pitch from the longer one.
#[derive(Clone, Copy)]
pub(crate) struct ProofGrid {
    dots: [u32; 2],
    pub origin: [f32; 2],
    pub extent: [u32; 2],
    pub size: [f32; 2],
    pub pitch: [f32; 2],
    pub dpr: f32,
}

impl ProofGrid {
    pub fn new(dots: [u32; 2], scale: f32, dpr: f32) -> Self {
        let extent = dots.map(|n| (n as f32 * scale * dpr).round().max(1.) as u32);
        let size = extent.map(|n| n as f32 / dpr);
        Self {
            dots,
            origin: [0.; 2],
            extent,
            size,
            pitch: [size[0] / dots[0] as f32, size[1] / dots[1] as f32],
            dpr,
        }
    }
}

/// Window rectangles keep keyboard focus and accessibility on each object. For a
/// pointer, undo the screen pitch first: rotating a non-square dot on screen
/// does not map back to the rectangle the printer drew.
impl ProofGrid {
    /// Sample a device pixel centre using the whole label, including across tile edges.
    pub fn dot(self, axis: usize, pixel: i64) -> i64 {
        ((2 * pixel + 1) * i64::from(self.dots[axis])).div_euclid(2 * i64::from(self.extent[axis]))
    }

    fn label_point(self, window: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| {
            let pixel = ((window[i] - self.origin[i]) * self.dpr).floor();
            self.dot(i, pixel as i64) as f32 + 0.5
        })
    }

    fn pick_layer(self, s: &Studio, window: [f32; 2]) -> Option<(usize, [f32; 2])> {
        let point = self.label_point(window);
        s.project
            .master
            .layers
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, l)| {
                let p = l.local_point(point);
                let [w, h] = l.box_dots();
                (!l.hidden
                    && !l.locked
                    && (0.0..w as f32).contains(&p[0])
                    && (0.0..h as f32).contains(&p[1]))
                .then_some((i, p))
            })
    }

    fn pick_template(self, s: &Studio, window: [f32; 2]) -> Option<peelwell::TemplateField> {
        let point = self.label_point(window);
        peelwell::TemplateField::ALL
            .into_iter()
            .rev()
            .find(|field| {
                template_box(s, *field).is_some_and(|[x, y, w, h]| {
                    (x as f32..(x + w) as f32).contains(&point[0])
                        && (y as f32..(y + h) as f32).contains(&point[1])
                })
            })
    }

    pub fn pointer(self, element: rune::El) -> rune::El {
        // Rune keeps this scalar with the captured drag through its final release.
        const PAPER: f32 = 0.;
        const LAYER: f32 = 1.;
        const FIELD: f32 = 2.;
        element
            .hit()
            .on_drag(move |s: &mut Studio, d, tx| {
                if d.phase == Phase::Down {
                    if let Some((i, local)) = self.pick_layer(s, d.window_point()) {
                        // The event stays with this gesture even if a layer moves under the pointer.
                        d.data = LAYER;
                        press_layer(s, i, local, d.clicks, tx);
                        return;
                    }
                    if self.pick_template(s, d.window_point()).is_some() {
                        // Transfer text focus when the pointer releases its captured field.
                        d.data = FIELD;
                        return;
                    }
                }
                if d.data == FIELD && d.phase == Phase::Up && !d.cancelled() {
                    let [x, y] = d.window_point();
                    let pressed = self.pick_template(s, [x - d.dx, y - d.dy]);
                    if let Some(field) = pressed
                        && self.pick_template(s, [x, y]) == pressed
                    {
                        select_template(s, field, d.clicks >= 2, tx);
                    }
                    return;
                }
                if d.data == PAPER {
                    let mut sheet = *d;
                    let [x, y] = d.window_point();
                    sheet.start_x = x - self.origin[0] - d.dx;
                    sheet.start_y = y - self.origin[1] - d.dy;
                    marquee(s, &sheet, self.pitch, tx);
                } else if d.data == LAYER && !s.canvas.originals.is_empty() {
                    move_drag(s, Grip::Body, d, self.pitch, tx);
                }
            })
            .on_secondary_press(move |s: &mut Studio, at, tx| {
                let point = [at.x, at.y];
                if let Some((i, p)) = self.pick_layer(s, point) {
                    let opener = format!("canvas-layer-{i}");
                    if let Some((row, col)) = table_cell(s, i, p) {
                        let inside = s.canvas.selected == [i]
                            && s.canvas
                                .cells
                                .zip(table(s, i))
                                .is_some_and(|(c, t)| c.layer == i && c.area(t).contains(row, col));
                        if !inside {
                            if s.canvas.selected != [i] {
                                s.select_layer(i);
                            }
                            pick_cell(s, i, row, col, false);
                        }
                        s.table_context(i, point, opener, tx);
                    } else {
                        s.layer_context(i, point, opener, tx);
                    }
                }
            })
    }
}

pub(crate) fn scaled_rect(rect: [i32; 4], pitch: [f32; 2]) -> [f32; 4] {
    std::array::from_fn(|i| rect[i] as f32 * pitch[i % 2])
}

#[derive(Default)]
pub struct Canvas {
    pub selected: Vec<usize>,
    pub zoom: Option<u32>,
    pub grid_step: usize,
    pub grid_visible: bool,
    pub rulers: bool,
    pub pan: [f32; 2],
    pub device_scale: std::cell::Cell<f32>,
    pub guides: [Option<f32>; 2],
    pub marquee: Option<[f32; 4]>,
    pub inline: Option<usize>,
    pub template: Option<peelwell::TemplateField>,
    pub edit_template: bool,
    pub text: TextEdit,
    /// The text layer a double-click just opened for editing, and the clock then: a third
    /// click soon after selects all of it, as a triple-click does in a text field.
    pub inline_run: Option<(usize, f64)>,
    /// The variant field the open text layer shows in full (`{name}` or `{detail}`), which
    /// its editor changes instead of the layer: each variant keeps its own words.
    pub inline_field: Option<peelwell::TemplateField>,
    /// The cell the open editor writes to, when the layer being edited is a table.
    pub inline_cell: Option<(usize, usize)>,
    /// The cells chosen in a table: what the inspector's cell settings and the table menu act
    /// on.
    pub cells: Option<CellPick>,
    /// The rows and columns the Add ▸ Table picker has highlighted.
    pub table_size: [usize; 2],
    /// The table as it was when a divider drag began, to measure from and to restore.
    divider_origin: Option<Table>,
    endpoint_origin: Option<[f32; 4]>,
    endpoint_active: bool,
    originals: Vec<(usize, Geometry)>,
    previous_selection: Vec<usize>,
}

/// Twenty screen points beyond the turned top edge, expressed in local dots.
pub(crate) fn rotate_offset(angle: f32, pitch: [f32; 2]) -> f32 {
    let (sin, cos) = angle.to_radians().sin_cos();
    20. / (sin * pitch[0]).hypot(cos * pitch[1])
}
const SNAP_TOLERANCE: f32 = 5.0;

#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    angle: f32,
    radius: Option<f32>,
}

impl Geometry {
    fn read(layer: &Layer) -> Self {
        Self {
            x: layer.x,
            y: layer.y,
            w: layer.width,
            h: layer.height,
            angle: layer.rotation,
            radius: match &layer.kind {
                LayerKind::Text {
                    arc: Some(path), ..
                } => Some(path.radius),
                _ => None,
            },
        }
    }
    fn apply(self, layer: &mut Layer) {
        if let (
            Some(radius),
            LayerKind::Text {
                arc: Some(path), ..
            },
        ) = (self.radius, &mut layer.kind)
        {
            path.radius = radius;
        }
        (layer.x, layer.y, layer.width, layer.height, layer.rotation) =
            (self.x, self.y, self.w, self.h, self.angle);
    }
    fn bounds(self) -> [f32; 4] {
        peelwell::arrange::box_bounds(self.x, self.y, self.w, self.h, self.angle)
    }
}

/// Cells chosen in a table on the canvas: the layer, the cell the choice started from and the
/// one it reaches. The area between them grows to whole merged cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPick {
    pub layer: usize,
    pub anchor: (usize, usize),
    pub focus: (usize, usize),
}

impl CellPick {
    pub fn single(layer: usize, row: usize, column: usize) -> Self {
        Self {
            layer,
            anchor: (row, column),
            focus: (row, column),
        }
    }

    /// The chosen cells in `table`, kept inside it and grown to whole merged cells.
    pub fn area(&self, table: &Table) -> Area {
        let clamp = |(r, c): (usize, usize)| {
            (
                r.min(table.row_count() - 1),
                c.min(table.column_count() - 1),
            )
        };
        table.expand(Area::spanning(clamp(self.anchor), clamp(self.focus)))
    }
}

impl Canvas {
    pub fn active_edit(&self) -> bool {
        !self.originals.is_empty() || self.endpoint_active || self.divider_origin.is_some()
    }

    pub fn select(&mut self, index: usize, extend: bool) {
        self.inline = None;
        self.template = None;
        if self.cells.is_some_and(|c| c.layer != index || extend) {
            self.cells = None;
        }
        if !extend {
            self.selected.clear();
        }
        if let Some(pos) = self.selected.iter().position(|&i| i == index) {
            self.selected.remove(pos);
        } else {
            self.selected.push(index);
        }
    }
    pub fn set_zoom(&mut self, percent: Option<u32>) {
        self.zoom = percent;
        if percent.is_none() {
            self.pan = [0., 0.];
        }
    }
    pub fn next_zoom(percent: f32, increase: bool) -> Option<u32> {
        if increase {
            ZOOM_LEVELS
                .iter()
                .copied()
                .find(|&step| step as f32 > percent + 0.01)
        } else {
            ZOOM_LEVELS
                .iter()
                .rev()
                .copied()
                .find(|&step| (step as f32) < percent - 0.01)
        }
    }
    pub fn step_zoom(&mut self, percent: f32, increase: bool) {
        if let Some(level) = Self::next_zoom(percent, increase) {
            self.set_zoom(Some(level));
        }
    }
    pub fn scale(&self) -> Option<f32> {
        self.zoom.map(|percent| percent as f32 / 100.)
    }
    pub fn grid_mm(&self) -> f32 {
        if self.grid_visible {
            GRID_MM[self.grid_step]
        } else {
            0.
        }
    }
}

#[derive(Clone, Copy)]
pub enum Grip {
    Body,
    Resize(i8, i8),
    Rotate,
    Radius,
}

fn select_members(s: &mut Studio, index: usize, extend: bool) {
    let members = arrange::members(&s.project.master.layers, index);
    let already = s.canvas.selected.contains(&index);
    if !extend {
        s.canvas.selected.clear();
    }
    for i in members {
        if extend && already {
            s.canvas.selected.retain(|&j| i != j);
        } else if !s.canvas.selected.contains(&i) {
            s.canvas.selected.push(i);
        }
    }
    s.canvas.inline = None;
    s.canvas.template = None;
    s.layer_panel = true;
    s.master_inspector = true;
    s.sync_layer_fields();
}

pub fn template_box(s: &Studio, field: peelwell::TemplateField) -> Option<[i32; 4]> {
    let m = &s.project.master;
    let v = s.project.variants.get(s.selected)?;
    let mask = s.proof_mask.as_ref()?;
    (m.built_in_layout() && (s.canvas.template == Some(field) || !field.value(m, v).is_empty()))
        .then(|| field.geometry(m, mask.width as i32, mask.height as i32))
}

pub fn select_template(s: &mut Studio, field: peelwell::TemplateField, inline: bool, tx: &mut Tx) {
    s.canvas.selected.clear();
    s.canvas.inline = None;
    s.canvas.template = Some(field);
    s.canvas.edit_template = inline;
    s.master_inspector = matches!(
        field,
        peelwell::TemplateField::Brand | peelwell::TemplateField::Footer
    );
    let key = if inline {
        "canvas-template-input".into()
    } else {
        format!("field-{}", field.label().to_ascii_lowercase())
    };
    tx.focus_when_shown(key.clone(), true);
    if !inline {
        tx.scroll_into_view(key);
    }
}

fn mark_fields(edit: &mut TextEdit, project: &peelwell::Project) {
    let names = peelwell::fields::list_fields(&project.variants);
    let styles: Vec<_> = edit
        .marks()
        .iter()
        .filter(|m| !matches!(m.mark, rune::Mark::Pill(_)))
        .cloned()
        .collect();
    let marks = peelwell::fields::tokens(&edit.text)
        .filter(|(range, field)| {
            names.iter().any(|name| name == field)
                || (project.master.dynamic_fields
                    && peelwell::fields::uses_dynamic(&edit.text[range.clone()]))
        })
        .map(|(range, field)| rune::MarkRange::new(range, rune::Mark::Pill(field.to_string())))
        .chain(styles)
        .collect();
    edit.set_marks(marks);
}

/// What a text layer's editor selects when it opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextPick {
    /// The caret after the last character.
    End,
    /// Every character, so typing replaces the text.
    All,
    /// The word under a point in the layer, in dots from its top-left corner.
    Word([f32; 2]),
}

/// How long after a double-click a third click still counts as a triple-click, in seconds.
pub const TRIPLE_CLICK: f64 = 0.5;

pub fn begin_text(s: &mut Studio, index: usize, tx: &mut Tx) {
    begin_text_with(s, index, TextPick::End, tx);
}

/// Opens text layer `index` for editing on the canvas with `pick` selected.
pub fn begin_text_with(s: &mut Studio, index: usize, pick: TextPick, tx: &mut Tx) {
    s.end_typing();
    let Some(layer) = s.project.master.layers.get(index) else {
        return;
    };
    if layer.locked || layer.hidden || !matches!(layer.kind, LayerKind::Text { .. }) {
        return;
    }
    let field = match &layer.kind {
        LayerKind::Text { value, .. } => match value.trim() {
            "{name}" => Some(peelwell::TemplateField::Name),
            "{detail}" => Some(peelwell::TemplateField::Detail),
            _ => None,
        },
        _ => None,
    };
    let edit = crate::layer_view::span_edit::editor(&layer.kind);
    let layer = layer.clone();
    s.select_layer(index);
    s.canvas.inline = Some(index);
    s.canvas.inline_field = field;
    s.canvas.inline_cell = None;
    s.canvas.text = edit;
    if field.is_none() {
        mark_fields(&mut s.canvas.text, &s.project);
    }
    let edit = inline_edit(s);
    let (start, end) = match pick {
        TextPick::End => (edit.text.len(), edit.text.len()),
        TextPick::All => (0, edit.text.len()),
        TextPick::Word(point) => word_at(&edit.text, &layer, point),
    };
    edit.set_selection(start, end);
    tx.focus_when_shown("canvas-inline", true);
}

/// What the open canvas editor edits: the layer's own text, or the variant field it shows.
pub fn inline_edit(s: &mut Studio) -> &mut TextEdit {
    match s.canvas.inline_field {
        Some(peelwell::TemplateField::Name) => &mut s.f.name,
        Some(peelwell::TemplateField::Detail) => &mut s.f.detail,
        _ => &mut s.canvas.text,
    }
}

/// Applies the open canvas editor's text to whatever it edits.
pub fn change_inline(s: &mut Studio, tx: &mut Tx) {
    match s.canvas.inline_field {
        Some(peelwell::TemplateField::Name) => s.apply_name(tx),
        Some(peelwell::TemplateField::Detail) => s.apply_detail(tx),
        _ if s.canvas.inline_cell.is_some() => change_cell(s),
        _ => change_text(s),
    }
}

/// The editable text layer after (or with `back`, before) layer `from` in reading order: top
/// to bottom, then left to right. Wraps around; `None` when `from` is the only one.
pub fn next_text(s: &Studio, from: usize, back: bool) -> Option<usize> {
    let layers = &s.project.master.layers;
    let mut order: Vec<usize> = (0..layers.len())
        .filter(|&i| {
            let l = &layers[i];
            !l.locked && !l.hidden && matches!(l.kind, LayerKind::Text { .. })
        })
        .collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&layers[a], &layers[b]);
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    });
    let at = order.iter().position(|&i| i == from)?;
    let n = order.len();
    let next = if back { (at + n - 1) % n } else { (at + 1) % n };
    (next != at).then(|| order[next])
}

/// Selects all of the open editor's text, for the third click of a triple-click.
pub fn select_all_text(s: &mut Studio, tx: &mut Tx) {
    s.canvas.inline_run = None;
    let edit = inline_edit(s);
    let len = edit.text.len();
    edit.set_selection(0, len);
    tx.focus("canvas-inline", true);
}

/// The byte range of the word in `text` drawn nearest `point` (dots from the layer's top-left).
/// Lines are spread evenly down the box, and each line across the width its share of the
/// longest line takes, placed by the layer's alignment: close enough to pick a word on a
/// label, where a line is a few words.
fn word_at(text: &str, layer: &Layer, point: [f32; 2]) -> (usize, usize) {
    let lines: Vec<&str> = text.split('\n').collect();
    let row = ((point[1] / layer.height.max(1.)) * lines.len() as f32)
        .floor()
        .clamp(0., lines.len().saturating_sub(1) as f32) as usize;
    let line = lines[row];
    let line_start: usize = lines[..row].iter().map(|l| l.len() + 1).sum();
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    if chars.is_empty() {
        return (line_start, line_start);
    }
    let longest = lines
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(1)
        .max(1);
    let width = layer.width * chars.len() as f32 / longest as f32;
    let align = match &layer.kind {
        LayerKind::Text { align, .. } => align.as_str(),
        _ => "left",
    };
    let left = match align {
        "center" => (layer.width - width) / 2.,
        "right" => layer.width - width,
        _ => 0.,
    };
    let at = (((point[0] - left) / width.max(1.)) * chars.len() as f32)
        .floor()
        .clamp(0., (chars.len() - 1) as f32) as usize;
    let word = |c: char| c.is_alphanumeric() || c == '\'' || c == '_';
    let (mut from, mut to) = (at, at);
    if word(chars[at].1) {
        while from > 0 && word(chars[from - 1].1) {
            from -= 1;
        }
        while to + 1 < chars.len() && word(chars[to + 1].1) {
            to += 1;
        }
    }
    let end = chars.get(to + 1).map_or(line.len(), |&(byte, _)| byte);
    (line_start + chars[from].0, line_start + end)
}

pub fn change_text(s: &mut Studio) {
    if let Some(i) = s.canvas.inline
        && let Some(layer) = s.project.master.layers.get_mut(i)
        && !layer.locked
        && !layer.hidden
        && matches!(layer.kind, LayerKind::Text { .. })
    {
        if s.canvas.text.text.chars().count() > layer_limits::MAX_TEXT_CHARS {
            s.say(Tone::Bad, t!("canvas.text_limit"));
            return;
        }
        crate::layer_view::span_edit::save(&mut layer.kind, &s.canvas.text);
        s.project.master.dynamic_fields |= peelwell::fields::uses_dynamic(&s.canvas.text.text);
        mark_fields(&mut s.canvas.text, &s.project);
        s.touch_text("layer text", crate::ui::word_boundary(&s.canvas.text));
        s.sync_layer_fields();
    }
}

/// The table at layer `i`, when it is one.
pub fn table(s: &Studio, i: usize) -> Option<&Table> {
    match &s.project.master.layers.get(i)?.kind {
        LayerKind::Table { table } => Some(table),
        _ => None,
    }
}

/// Chooses the cell at `row`, `column` of table `i`, or with `extend` grows the choice to it.
pub fn pick_cell(s: &mut Studio, i: usize, row: usize, column: usize, extend: bool) {
    s.canvas.cells = Some(match s.canvas.cells {
        Some(pick) if extend && pick.layer == i => CellPick {
            focus: (row, column),
            ..pick
        },
        _ => CellPick::single(i, row, column),
    });
    s.sync_layer_fields();
}

/// Opens the cell at `row`, `column` of table `i` for editing on the canvas, with `pick`
/// selected (`Word` picks nothing in a cell and leaves the caret at the end).
pub fn begin_cell(
    s: &mut Studio,
    i: usize,
    row: usize,
    column: usize,
    pick: TextPick,
    tx: &mut Tx,
) {
    s.end_typing();
    let Some(layer) = s.project.master.layers.get(i) else {
        return;
    };
    let LayerKind::Table { table } = &layer.kind else {
        return;
    };
    if layer.locked || layer.hidden {
        return;
    }
    let (row, column) = table.anchor(
        row.min(table.row_count() - 1),
        column.min(table.column_count() - 1),
    );
    let text = table.cells[row][column].text.clone();
    if !s.canvas.selected.contains(&i) || s.canvas.selected.len() != 1 {
        s.select_layer(i);
    }
    s.canvas.cells = Some(CellPick::single(i, row, column));
    s.canvas.inline = Some(i);
    s.canvas.inline_field = None;
    s.canvas.inline_cell = Some((row, column));
    s.canvas.inline_run = None;
    s.canvas.text = TextEdit::new(text);
    mark_fields(&mut s.canvas.text, &s.project);
    let len = s.canvas.text.text.len();
    match pick {
        TextPick::All => s.canvas.text.set_selection(0, len),
        _ => s.canvas.text.set_selection(len, len),
    }
    s.sync_layer_fields();
    tx.focus_when_shown("canvas-cell-input", true);
}

/// Writes the open cell editor's text to its cell.
pub fn change_cell(s: &mut Studio) {
    let (Some(i), Some((row, column))) = (s.canvas.inline, s.canvas.inline_cell) else {
        return;
    };
    let Some(layer) = s.project.master.layers.get_mut(i) else {
        return;
    };
    if layer.locked || layer.hidden {
        return;
    }
    let LayerKind::Table { table } = &mut layer.kind else {
        return;
    };
    let Some(cell) = table.cells.get_mut(row).and_then(|r| r.get_mut(column)) else {
        return;
    };
    let before = std::mem::replace(&mut cell.text, s.canvas.text.text.clone());
    if let Err(e) = table.validate() {
        table.cells[row][column].text = before;
        s.say(Tone::Bad, e);
        return;
    }
    s.project.master.dynamic_fields |= peelwell::fields::uses_dynamic(&s.canvas.text.text);
    mark_fields(&mut s.canvas.text, &s.project);
    s.touch_text("table cell", crate::ui::word_boundary(&s.canvas.text));
    s.sync_layer_fields();
}

/// The drawn cell after (or with `back`, before) `from` in reading order, wrapping around.
pub fn next_cell(table: &Table, from: (usize, usize), back: bool) -> (usize, usize) {
    let order: Vec<(usize, usize)> = table.areas().iter().map(|a| (a.top, a.left)).collect();
    let at = order
        .iter()
        .position(|&c| c == table.anchor(from.0, from.1))
        .unwrap_or(0);
    let n = order.len();
    order[if back { (at + n - 1) % n } else { (at + 1) % n }]
}

/// Drags the divider after track `at` of table `i`: the tracks either side trade size.
pub fn divider(s: &mut Studio, i: usize, axis: Axis, at: usize, d: &Drag, pitch: [f32; 2]) {
    let dpi = s.project.master.dpi;
    let Some(layer) = s
        .project
        .master
        .layers
        .get(i)
        .filter(|l| !l.locked && !l.hidden)
    else {
        return;
    };
    let LayerKind::Table { table: current } = &layer.kind else {
        return;
    };
    if d.phase == Phase::Down {
        s.canvas.divider_origin = Some(current.clone());
        return;
    }
    let Some(origin) = s.canvas.divider_origin.clone() else {
        return;
    };
    let (sin, cos) = layer.rotation.to_radians().sin_cos();
    let (along, length, tracks) = match axis {
        Axis::Columns => (
            (d.dx / pitch[0] * cos + d.dy / pitch[1] * sin),
            layer.width,
            &origin.columns,
        ),
        Axis::Rows => (
            (d.dy / pitch[1] * cos - d.dx / pitch[0] * sin),
            layer.height,
            &origin.rows,
        ),
    };
    let edges = peelwell::tables::edges(tracks, length.round() as i32, dpi);
    let mut next = origin.clone();
    let mut refused = None;
    if !d.cancelled()
        && along.round() != 0.
        && let Err(e) = next.move_divider(axis, at, along.round(), &edges, dpi)
    {
        refused = Some(e);
        next = origin.clone();
    }
    let redraw = *current != next;
    if let LayerKind::Table { table } = &mut s.project.master.layers[i].kind {
        *table = next;
    }
    if let Some(e) = refused {
        s.say(Tone::Warn, e);
    }
    if redraw {
        s.refresh_proof();
    }
    if d.phase == Phase::Up {
        s.canvas.divider_origin = None;
        if table_changed(s, i, &origin) {
            s.finish_canvas_edit();
        }
    }
}

fn table_changed(s: &Studio, i: usize, origin: &Table) -> bool {
    table(s, i).is_some_and(|t| t != origin)
}

/// Smallest correction that brings any of three moving marks to a target within tolerance.
fn snap(marks: [f32; 3], targets: &[f32], delta: f32, tolerance: f32) -> (f32, Option<f32>) {
    let mut best = tolerance;
    let mut result = (delta, None);
    for mark in marks {
        for &target in targets {
            let diff = target - (mark + delta);
            if diff.abs() <= best {
                best = diff.abs();
                result = (delta + diff, Some(target));
            }
        }
    }
    result
}

fn movement(
    s: &Studio,
    pitch: [f32; 2],
    dx: f32,
    dy: f32,
    alt: bool,
) -> ([f32; 2], [Option<f32>; 2]) {
    let delta = [dx.round(), dy.round()];
    if alt || s.canvas.originals.is_empty() {
        return (delta, [None; 2]);
    }
    let mut box_ = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for (_, g) in &s.canvas.originals {
        let b = g.bounds();
        for axis in 0..2 {
            box_[axis] = box_[axis].min(b[axis]);
            box_[axis + 2] = box_[axis + 2].max(b[axis + 2]);
        }
    }
    let m = &s.project.master;
    let (w, h) = m.size_dots().unwrap_or((1, 1));
    let mut targets = [
        vec![0., w as f32 / 2., w as f32],
        vec![0., h as f32 / 2., h as f32],
    ];
    if let Some(model) = m.printer_model().filter(|model| model.dpi == m.dpi) {
        let across = usize::from(model.direction.sideways());
        let size = [w, h];
        if model.head_dots <= size[across] {
            targets[across].push(model.head_dots as f32);
        }
        if let Some(max) = model.max_feed_dots.filter(|&max| max <= size[1 - across]) {
            targets[1 - across].push(max as f32);
        }
    }
    for (i, layer) in m.layers.iter().enumerate() {
        if layer.hidden || s.canvas.selected.contains(&i) {
            continue;
        }
        let b = arrange::bounds(layer);
        for axis in 0..2 {
            targets[axis].extend([b[axis], (b[axis] + b[axis + 2]) / 2., b[axis + 2]]);
        }
    }
    let mut moved = delta;
    let mut guides = [None; 2];
    for axis in 0..2 {
        let a = box_[axis];
        let b = box_[axis + 2];
        (moved[axis], guides[axis]) = snap(
            [a, (a + b) / 2., b],
            &targets[axis],
            delta[axis],
            SNAP_TOLERANCE / pitch[axis],
        );
    }
    (moved, guides)
}

fn resize(g: Geometry, hx: i8, hy: i8, dx: f32, dy: f32) -> Geometry {
    let (sin, cos) = g.angle.to_radians().sin_cos();
    let hx = f32::from(hx);
    let hy = f32::from(hy);
    let w = (g.w + hx * (dx * cos + dy * sin))
        .round()
        .clamp(*layer_limits::SIZE.start(), *layer_limits::SIZE.end());
    let h = (g.h + hy * (dy * cos - dx * sin))
        .round()
        .clamp(*layer_limits::SIZE.start(), *layer_limits::SIZE.end());
    let w = if hx == 0. { g.w } else { w };
    let h = if hy == 0. { g.h } else { h };
    let (dw, dh) = (w - g.w, h - g.h);
    Geometry {
        x: g.x + (hx * dw * cos - hy * dh * sin - dw) / 2.,
        y: g.y + (hx * dw * sin + hy * dh * cos - dh) / 2.,
        w,
        h,
        ..g
    }
}

pub fn drag(s: &mut Studio, grip: Grip, d: &Drag, pitch: [f32; 2], tx: &mut Tx) {
    match d.phase {
        Phase::Down => remember_geometry(s),
        Phase::Move | Phase::Up => move_drag(s, grip, d, pitch, tx),
    }
}

fn table_cell(s: &Studio, i: usize, p: [f32; 2]) -> Option<(usize, usize)> {
    let l = &s.project.master.layers[i];
    let LayerKind::Table { table } = &l.kind else {
        return None;
    };
    let [w, h] = l.box_dots();
    Some(table.hit(p, w as i32, h as i32, s.project.master.dpi))
}

fn press_layer(s: &mut Studio, i: usize, local: [f32; 2], clicks: u32, tx: &mut Tx) {
    let extend = tx.mods().shift || tx.mods().ctrl;
    let cell = table_cell(s, i, local);
    if let Some((row, col)) = cell {
        if clicks >= 2 {
            s.canvas.originals.clear();
            begin_cell(s, i, row, col, TextPick::All, tx);
            return;
        }
        if tx.mods().shift && s.canvas.selected == [i] {
            pick_cell(s, i, row, col, true);
            return;
        }
    } else if clicks >= 2
        && !extend
        && matches!(s.project.master.layers[i].kind, LayerKind::Text { .. })
    {
        s.canvas.originals.clear();
        let pick = if clicks == 2 {
            TextPick::Word(local)
        } else {
            TextPick::All
        };
        begin_text_with(s, i, pick, tx);
        s.canvas.inline_run = (clicks == 2).then(|| (i, tx.clock()));
        tx.wake_after(std::time::Duration::from_secs_f64(TRIPLE_CLICK));
        return;
    }
    let members = arrange::members(&s.project.master.layers, i);
    if members.is_empty() {
        s.canvas.originals.clear();
        return;
    }
    if extend || !members.iter().all(|m| s.canvas.selected.contains(m)) {
        select_members(s, i, extend);
    }
    remember_geometry(s);
    if let Some((row, col)) = cell
        && s.canvas.selected == [i]
    {
        pick_cell(s, i, row, col, false);
    }
}

fn remember_geometry(s: &mut Studio) {
    s.canvas.originals = s
        .canvas
        .selected
        .iter()
        .filter_map(|&j| {
            let layer = s.project.master.layers.get(j)?;
            (!layer.locked).then(|| (j, Geometry::read(layer)))
        })
        .collect();
}

fn move_drag(s: &mut Studio, grip: Grip, d: &Drag, pitch: [f32; 2], tx: &mut Tx) {
    let dx = d.dx / pitch[0];
    let dy = d.dy / pitch[1];
    let (mut delta, mut guides) = if matches!(grip, Grip::Body) && (dx != 0. || dy != 0.) {
        movement(s, pitch, dx, dy, tx.mods().alt)
    } else {
        ([dx, dy], [None; 2])
    };
    if matches!(grip, Grip::Body) {
        // Stop all members together when the outermost one reaches the file limit.
        for (_, g) in &s.canvas.originals {
            for (axis, origin) in [g.x, g.y].into_iter().enumerate() {
                let bounded = delta[axis].clamp(
                    layer_limits::POSITION.start() - origin,
                    layer_limits::POSITION.end() - origin,
                );
                if bounded != delta[axis] {
                    guides[axis] = None;
                    delta[axis] = bounded;
                }
            }
        }
    }
    s.canvas.guides = guides;
    let mut redraw = false;
    let mut changed = false;
    for &(j, g) in &s.canvas.originals {
        let Some(layer) = s.project.master.layers.get_mut(j) else {
            continue;
        };
        let next = if d.cancelled() || (dx == 0. && dy == 0.) {
            g
        } else {
            match grip {
                Grip::Body => Geometry {
                    x: g.x + delta[0],
                    y: g.y + delta[1],
                    ..g
                },
                Grip::Resize(hx, hy) => resize(g, hx, hy, dx, dy),
                Grip::Radius => {
                    let LayerKind::Text {
                        arc: Some(path), ..
                    } = &layer.kind
                    else {
                        continue;
                    };
                    let (sin, cos) = g.angle.to_radians().sin_cos();
                    let [ux, uy] = path.radial();
                    let along = ux * (dx * cos + dy * sin) + uy * (dy * cos - dx * sin);
                    let radius = (g.radius.unwrap_or(path.radius) + along)
                        .round()
                        .clamp(*layer_limits::SIZE.start(), *layer_limits::SIZE.end());
                    Geometry {
                        radius: Some(radius),
                        ..g
                    }
                }
                Grip::Rotate => {
                    let (sin, cos) = g.angle.to_radians().sin_cos();
                    let r = g.h / 2. + rotate_offset(g.angle, pitch);
                    let angle = ((r * sin + dx).atan2(r * cos - dy)).to_degrees();
                    let step = if matches!(layer.kind, LayerKind::Code { .. }) {
                        90.
                    } else {
                        1.
                    };
                    Geometry {
                        angle: ((angle / step).round() * step).rem_euclid(360.),
                        ..g
                    }
                }
            }
        };
        if next.w * next.h <= peelwell::units::MAX_DOTS as f32
            && layer_limits::POSITION.contains(&next.x)
            && layer_limits::POSITION.contains(&next.y)
        {
            redraw |= Geometry::read(layer) != next;
            next.apply(layer);
        }
        changed |= Geometry::read(layer) != g;
    }
    // Dragging scales the cached dots. On release regenerate from the picture once,
    // and retain the old dots in case the final proof fails its quiet-zone check.
    let mut old_images = Vec::new();
    let mut conversion_error = None;
    if d.phase == Phase::Up && changed && matches!(grip, Grip::Resize(..)) {
        for &(j, original) in &s.canvas.originals {
            let layer = &mut s.project.master.layers[j];
            if (layer.width, layer.height) == (original.w, original.h) {
                continue;
            }
            if let LayerKind::Image {
                logo,
                source: Some(source),
                ..
            } = &mut layer.kind
            {
                match source.dots(layer.width.round() as u32, layer.height.round() as u32) {
                    Ok(next) => old_images.push((j, std::mem::replace(logo, next))),
                    Err(e) => {
                        conversion_error = Some(e);
                        break;
                    }
                }
            }
        }
    }
    if redraw || conversion_error.is_some() || !old_images.is_empty() {
        s.refresh_proof();
        if let Some(error) = conversion_error.or_else(|| s.proof_error.take()) {
            for (j, old) in old_images {
                if let LayerKind::Image { logo, .. } = &mut s.project.master.layers[j].kind {
                    *logo = old;
                }
            }
            // A code may no longer fit, or a layer may cross its protected quiet zone.
            // Keep the captured handle alive so the pointer can return to a valid place.
            for &(j, original) in &s.canvas.originals {
                if let Some(layer) = s.project.master.layers.get_mut(j) {
                    original.apply(layer);
                }
            }
            s.refresh_proof();
            s.say(Tone::Warn, error);
            changed = false;
        }
    }
    if d.phase == Phase::Up {
        s.canvas.guides = [None; 2];
        s.canvas.originals.clear();
        if changed {
            s.finish_canvas_edit();
        }
    }
}

/// Move one end in the line's own coordinate space. A cancelled gesture restores the
/// original representation, including an omitted pair on older horizontal lines.
pub fn endpoint(s: &mut Studio, i: usize, end: usize, d: &Drag, pitch: [f32; 2]) {
    let Some(layer) = s.project.master.layers.get_mut(i) else {
        return;
    };
    if layer.locked || layer.hidden {
        return;
    }
    let LayerKind::Shape { options, .. } = &mut layer.kind else {
        return;
    };
    if d.phase == Phase::Down {
        s.canvas.endpoint_origin = options.endpoints;
        s.canvas.endpoint_active = true;
        return;
    }
    let origin = s.canvas.endpoint_origin;
    let mut ends = origin.unwrap_or([0., 0.5, 1., 0.5]);
    let (sin, cos) = layer.rotation.to_radians().sin_cos();
    ends[end] =
        (ends[end] + (d.dx / pitch[0] * cos + d.dy / pitch[1] * sin) / layer.width).clamp(0., 1.);
    ends[end + 1] = (ends[end + 1]
        + (d.dy / pitch[1] * cos - d.dx / pitch[0] * sin) / layer.height)
        .clamp(0., 1.);
    let before = options.endpoints;
    if d.cancelled() || (d.dx == 0. && d.dy == 0.) {
        options.endpoints = origin;
    } else if ends[..2] != ends[2..] {
        options.endpoints = Some(ends);
    }
    let changed = options.endpoints != origin;
    let redraw = options.endpoints != before;
    if d.phase == Phase::Up {
        s.canvas.endpoint_active = false;
    }
    if redraw {
        s.refresh_proof();
        if let Some(error) = s.proof_error.take() {
            if let LayerKind::Shape { options, .. } = &mut s.project.master.layers[i].kind {
                options.endpoints = origin;
            }
            s.refresh_proof();
            s.say(Tone::Warn, error);
            return;
        }
    }
    if d.phase == Phase::Up && changed {
        s.finish_canvas_edit();
    }
}

pub fn marquee(s: &mut Studio, d: &Drag, pitch: [f32; 2], tx: &mut Tx) {
    if d.phase == Phase::Down {
        s.canvas.previous_selection.clone_from(&s.canvas.selected);
        s.canvas.inline = None;
        s.canvas.template = None;
    }
    let (x, y) = (d.start_x / pitch[0], d.start_y / pitch[1]);
    let (end_x, end_y) = (x + d.dx / pitch[0], y + d.dy / pitch[1]);
    let b = [x.min(end_x), y.min(end_y), x.max(end_x), y.max(end_y)];
    s.canvas.selected = if tx.mods().shift || tx.mods().ctrl || d.cancelled() {
        s.canvas.previous_selection.clone()
    } else {
        Vec::new()
    };
    if !d.cancelled() && (d.dx.abs() > 2. || d.dy.abs() > 2.) {
        for (i, layer) in s.project.master.layers.iter().enumerate() {
            let l = arrange::bounds(layer);
            if !layer.hidden
                && !layer.locked
                && l[0] <= b[2]
                && l[1] <= b[3]
                && l[2] >= b[0]
                && l[3] >= b[1]
            {
                for j in arrange::members(&s.project.master.layers, i) {
                    if !s.canvas.selected.contains(&j) {
                        s.canvas.selected.push(j);
                    }
                }
            }
        }
    }
    s.canvas.marquee = (d.phase == Phase::Move).then_some(b);
    if !s.canvas.selected.is_empty() {
        s.master_inspector = true;
        s.layer_panel = true;
    }
    s.sync_layer_fields();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nearest_edge_or_centre_wins_within_screen_tolerance() {
        assert_eq!(
            snap([5., 10., 15.], &[0., 25., 49.], 9., 2.),
            (10., Some(25.))
        );
        assert_eq!(snap([5., 10., 15.], &[30.], 9., 2.), (9., None));
    }
    #[test]
    fn rotated_edge_resizes_about_the_opposite_edge() {
        let g = Geometry {
            x: 0.,
            y: 0.,
            w: 20.,
            h: 10.,
            angle: 90.,
            radius: None,
        };
        let n = resize(g, 1, 0, 0., 10.);
        assert_eq!((n.w, n.h), (30., 10.));
        assert!((n.x + 5.).abs() < 0.001 && (n.y - 5.).abs() < 0.001);
    }
}
