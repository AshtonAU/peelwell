//! Artwork properties and the layer list in the Design workspace.
use crate::shape_view::Measure;
use crate::{
    font_picker,
    ui::{Studio, Tone},
    ui_theme as theme,
};
use peelwell::{CodeKind, ImageSource, Layer, LayerKind, Wrap, fonts, layer_limits};
use rune::{Cursor, El, TextEdit, Tx, col, icon, row, text, text_input};
use std::path::PathBuf;
use std::rc::Rc;
use theme::{Elevation, pal, ty};
mod elements;
mod fields;
#[cfg(feature = "background-removal")]
pub(crate) fn apply_foreground(s: &mut Studio, mask: Vec<u8>) {
    elements::adjust(s, |_, src| src.mask_png = mask.into());
}
mod list;
mod spread;
pub(crate) use elements::logo_dither;
pub(crate) mod span_edit;
mod table;
pub(crate) use list::{layer_menu, palette, scope_switch};
pub(crate) use table::table_menu;

fn unavailable(key: &str, title: &str, why: &str) -> El {
    row()
        .key(key)
        .role("button")
        .label(t!("layer.unavailable", title = title, reason = why))
        .disabled(true)
        .h(theme::CONTROL_H)
        .px(12.)
        .center()
        .radius(theme::R_CONTROL)
        .fill(pal().tint)
        .child(text(title).font(ty::BUTTON).color(pal().ink_off))
}
fn action(
    key: &str,
    title: &str,
    active: bool,
    act: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(title)
        .checked(active)
        .focusable(true)
        // The same focus ring as the main window; the selection fill marks the active state.
        .focus_ring(2., 2., pal().accent)
        .cursor(Cursor::Pointer)
        .hover(pal().hover)
        .press(pal().press)
        .h(theme::CONTROL_H)
        .px(12.)
        .center()
        .radius(theme::R_CONTROL)
        .fill(if active { pal().select } else { pal().tint })
        .child(
            text(title)
                .min_w(0.)
                .truncate()
                .font(if active {
                    ty::BUTTON_STRONG
                } else {
                    ty::BUTTON
                })
                .color(if active { pal().accent } else { pal().ink }),
        )
        .on_press_tx(act)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum TableField {
    CellText,
    CellSize,
    CellPadding,
    ColumnWidth,
    RowHeight,
    Rule,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    Value,
    X,
    Y,
    Width,
    Height,
    Rotation,
    Font,
    Letter,
    Line,
    DatePattern,
    DateOffset,
    Start,
    Step,
    Padding,
    Prefix,
    Suffix,
    NewFieldName,
    NewFieldValue,
    ArcRadius,
    ArcStart,
    Outline,
    Shape(Measure),
    Table(TableField),
}

use Field::{
    ArcRadius, ArcStart, DateOffset, DatePattern, Font, Height, Letter, Line, Name, NewFieldName,
    NewFieldValue, Outline, Padding, Prefix, Rotation, Start, Step, Suffix, Value, Width, X, Y,
};

/// Field order also supplies the stable accessibility keys used by saved scripts.
const FIELDS: [Field; 35] = [
    Name,
    Value,
    X,
    Y,
    Width,
    Height,
    Rotation,
    Font,
    Letter,
    Line,
    DatePattern,
    DateOffset,
    Start,
    Step,
    Padding,
    Prefix,
    Suffix,
    NewFieldName,
    NewFieldValue,
    ArcRadius,
    ArcStart,
    Outline,
    Field::Shape(Measure::Stroke),
    Field::Shape(Measure::Radius),
    Field::Shape(Measure::Sides),
    Field::Shape(Measure::Endpoint(0)),
    Field::Shape(Measure::Endpoint(1)),
    Field::Shape(Measure::Endpoint(2)),
    Field::Shape(Measure::Endpoint(3)),
    Field::Table(TableField::CellText),
    Field::Table(TableField::CellSize),
    Field::Table(TableField::CellPadding),
    Field::Table(TableField::ColumnWidth),
    Field::Table(TableField::RowHeight),
    Field::Table(TableField::Rule),
];

impl Field {
    fn index(self) -> usize {
        FIELDS
            .iter()
            .position(|&field| field == self)
            .expect("inspector field")
    }
}

impl std::fmt::Display for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.index().fmt(f)
    }
}

/// A font weight's name, as the weight choices show it.
pub(super) fn weight_name(weight: u16) -> &'static str {
    match weight {
        0..=149 => t!("layer.weight.thin"),
        150..=249 => t!("layer.weight.extra_light"),
        250..=349 => t!("layer.weight.light"),
        350..=449 => t!("layer.weight.regular"),
        450..=549 => t!("layer.weight.medium"),
        550..=649 => t!("layer.weight.semi_bold"),
        650..=749 => t!("layer.weight.bold"),
        750..=849 => t!("layer.weight.extra_bold"),
        _ => t!("layer.weight.black"),
    }
}

fn fmt(value: f32) -> String {
    if value.fract().abs() < 0.001 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

pub struct Properties {
    fields: [TextEdit; FIELDS.len()],
    elements: elements::Elements,
    spread: spread::PreviewCache,
    field_menu: Option<fields::Section>,
    pub fonts: font_picker::Picker,
    pub(crate) input_error: Option<String>,
    arrange_target: peelwell::arrange::Target,
    optical: bool,
    collapsed: std::collections::BTreeSet<u32>,
    renaming: Option<usize>,
    name_draft: TextEdit,
}
impl Default for Properties {
    fn default() -> Self {
        Self {
            elements: elements::Elements::new(),
            spread: Default::default(),
            fields: std::array::from_fn(|_| TextEdit::new("")),
            field_menu: None,
            fonts: Default::default(),
            input_error: None,
            arrange_target: peelwell::arrange::Target::Selection,
            optical: false,
            collapsed: Default::default(),
            renaming: None,
            name_draft: TextEdit::new(""),
        }
    }
}
impl Studio {
    pub fn layer_index(&self) -> Option<usize> {
        match self.canvas.selected.as_slice() {
            [i] if *i < self.project.master.layers.len() => Some(*i),
            _ => None,
        }
    }
    pub fn select_layer(&mut self, i: usize) {
        self.refinement.open = false;
        self.canvas.select(i, false);
        self.layer_panel = true;
        self.master_inspector = true;
        self.properties.fonts.close();
        self.sync_layer_fields();
    }
    /// Puts the cursor in the selected code's value with all of it selected, so typing
    /// replaces the sample a new code starts with.
    pub(crate) fn edit_code_value(&mut self, tx: &mut Tx) {
        let field = &mut self.properties.fields[Value.index()];
        let len = field.text.len();
        field.set_selection(0, len);
        tx.focus_when_shown(format!("value-{Value}"), true);
    }
    pub fn finish_canvas_edit(&mut self) {
        self.touch();
        self.sync_layer_fields();
    }
    pub fn sync_layer_fields(&mut self) {
        elements::sync(self);
        self.properties.renaming = None;
        self.properties.field_menu = None;
        let dpi = self.project.master.dpi as f32;
        let length =
            |dots: f32| crate::settings::fmt_len(peelwell::units::fractional_mm(dots, dpi));
        let mut vals: [String; FIELDS.len()] = std::array::from_fn(|_| String::new());
        if let Some(l) = self
            .layer_index()
            .and_then(|i| self.project.master.layers.get(i))
        {
            vals[Name.index()] = l.name.clone();
            vals[X.index()] = length(l.x);
            vals[Y.index()] = length(l.y);
            vals[Width.index()] = length(l.width);
            vals[Height.index()] = length(l.height);
            vals[Rotation.index()] = fmt(l.rotation);
            match &l.kind {
                LayerKind::Text {
                    value,
                    arc,
                    font_size,
                    letter_spacing,
                    line_height,
                    outline_dots,
                    ..
                } => {
                    vals[Value.index()] = value.clone();
                    vals[Outline.index()] = outline_dots.to_string();
                    vals[Font.index()] = fmt(peelwell::units::dots_to_points(*font_size, dpi));
                    if let Some(path) = arc {
                        vals[ArcRadius.index()] = length(path.radius);
                        vals[ArcStart.index()] = fmt(path.start_angle);
                    }
                    vals[Letter.index()] = length(*letter_spacing);
                    vals[Line.index()] = line_height.map(fmt).unwrap_or_default();
                }
                LayerKind::Code { value, .. } => vals[Value.index()] = value.clone(),
                LayerKind::Image { binding, .. } => {
                    vals[Value.index()] = binding
                        .as_ref()
                        .map(|b| b.pattern.clone())
                        .unwrap_or_else(|| "{name}.png".into())
                }
                LayerKind::Shape { .. } => {
                    for field in FIELDS {
                        if let Field::Shape(m) = field {
                            vals[field.index()] = m.shown(l, dpi);
                        }
                    }
                }
                LayerKind::Table { .. } => table::sync(self, &mut vals),
                _ => {}
            }
        }
        for (field, val) in self.properties.fields.iter_mut().zip(vals) {
            *field = TextEdit::new(val);
        }
        if let Some(i) = self.layer_index()
            && matches!(self.project.master.layers[i].kind, LayerKind::Text { .. })
        {
            self.properties.fields[Value.index()] =
                span_edit::editor(&self.project.master.layers[i].kind);
        }
        self.properties.input_error = None;
    }
    fn edit(&mut self, which: Field) {
        let Some(i) = self.layer_index() else { return };
        if self.project.master.layers[i].locked {
            return;
        }
        // Date and serial fields apply through their own controls.
        if matches!(
            which,
            DatePattern
                | DateOffset
                | Start
                | Step
                | Padding
                | Prefix
                | Suffix
                | NewFieldName
                | NewFieldValue
        ) {
            self.properties.input_error = None;
            return;
        }
        if let Field::Table(field) = which {
            table::edit(self, field);
            return;
        }
        let l = &mut self.project.master.layers[i];
        let value = self.properties.fields[which.index()].text.as_str();
        self.properties.input_error = None;
        match which {
            Name => {
                let value = value.trim();
                if value.is_empty() {
                    self.properties.input_error = Some(t!("layer.error.name_required").into());
                    return;
                }
                if let Err(e) = Layer::validate_name(value) {
                    self.properties.input_error = Some(e);
                    return;
                }
                l.name = value.to_owned();
            }
            Value => match &mut l.kind {
                LayerKind::Text { .. } => {
                    if value.chars().count() > layer_limits::MAX_TEXT_CHARS {
                        self.properties.input_error = Some(t!(
                            "layer.error.text_limit",
                            max = layer_limits::MAX_TEXT_CHARS
                        ));
                        return;
                    }
                    span_edit::save(&mut l.kind, &self.properties.fields[Value.index()]);
                    self.canvas.inline = None;
                }
                LayerKind::Code { value: v, .. } => {
                    if value.is_empty() || value.len() > layer_limits::MAX_CODE_BYTES {
                        self.properties.input_error = Some(t!(
                            "layer.error.code_payload",
                            max = layer_limits::MAX_CODE_BYTES
                        ));
                        return;
                    }
                    *v = value.to_owned();
                }
                _ => return,
            },
            Line => {
                let v = value.trim();
                let next = if v.is_empty() || v.eq_ignore_ascii_case("auto") {
                    None
                } else {
                    let range = layer_limits::LINE_HEIGHT;
                    match v.parse::<f32>() {
                        Ok(n) if range.contains(&n) => Some(n),
                        _ => {
                            self.properties.input_error = Some(t!(
                                "layer.error.line_height",
                                min = range.start(),
                                max = range.end()
                            ));
                            return;
                        }
                    }
                };
                if let LayerKind::Text { line_height, .. } = &mut l.kind {
                    *line_height = next;
                }
            }
            Outline => {
                let Ok(n) = value.trim().parse::<u8>() else {
                    self.properties.input_error =
                        Some(t!("layer.error.outline", max = layer_limits::MAX_OUTLINE));
                    return;
                };
                if n > layer_limits::MAX_OUTLINE {
                    self.properties.input_error =
                        Some(t!("layer.error.outline", max = layer_limits::MAX_OUTLINE));
                    return;
                }
                if let LayerKind::Text { outline_dots, .. } = &mut l.kind {
                    *outline_dots = n;
                }
            }
            Field::Shape(m) => {
                let Ok(n) = value.trim().parse::<f32>() else {
                    self.properties.input_error = Some(t!("layer.error.number_required").into());
                    return;
                };
                let dpi = self.project.master.dpi as f32;
                let mut candidate = l.clone();
                if let Err(e) = m
                    .set(&mut candidate, n, dpi)
                    .and_then(|()| candidate.validate())
                {
                    self.properties.input_error = Some(e);
                    return;
                }
                *l = candidate;
            }
            other => {
                let range = match other {
                    X | Y => layer_limits::POSITION,
                    Width | Height | ArcRadius => layer_limits::SIZE,
                    Rotation | ArcStart => -360.0..=360.,
                    Font => layer_limits::EDITABLE_FONT_SIZE,
                    Letter => layer_limits::LETTER_SPACING,
                    _ => return,
                };
                let dpi = f32::from(self.project.master.dpi);
                let n = match other {
                    X | Y | Height | Width | Letter | ArcRadius => {
                        peelwell::units::parse_length(value, crate::settings::inches())
                            .map(|mm| peelwell::units::fractional_dots(mm, dpi))
                    }
                    Font => peelwell::units::parse_number(value)
                        .map(|pt| peelwell::units::points_to_dots(pt, dpi)),
                    _ => peelwell::units::parse_number(value),
                };
                let Some(n) = n else {
                    self.properties.input_error = Some(t!("layer.error.number_required").into());
                    return;
                };
                if !range.contains(&n) {
                    self.properties.input_error = Some(t!("layer.error.out_of_range").into());
                    return;
                }
                if other == Rotation
                    && matches!(l.kind, LayerKind::Code { .. })
                    && !layer_limits::right_angle(n)
                {
                    self.properties.input_error = Some(t!("layer.error.code_rotation").into());
                    return;
                }
                let mut candidate = l.clone();
                match other {
                    X => candidate.x = n,
                    Y => candidate.y = n,
                    Width => candidate.width = n,
                    Height => candidate.height = n,
                    Rotation => candidate.rotation = n,
                    ArcRadius | ArcStart => {
                        if let LayerKind::Text {
                            arc: Some(path), ..
                        } = &mut candidate.kind
                        {
                            if other == ArcRadius {
                                path.radius = n
                            } else {
                                path.start_angle = n
                            }
                        }
                    }
                    Font => {
                        if let LayerKind::Text { font_size, .. } = &mut candidate.kind {
                            *font_size = n
                        }
                    }
                    Letter => {
                        if let LayerKind::Text { letter_spacing, .. } = &mut candidate.kind {
                            *letter_spacing = n
                        }
                    }
                    _ => return,
                }
                // The model's own check has the last word, so the editor can't save a layer
                // a file couldn't hold.
                let refresh = if matches!(other, Width | Height) {
                    peelwell::image_prep::refresh_layer(&mut candidate)
                } else {
                    Ok(())
                };
                if let Err(e) = refresh.and_then(|()| candidate.validate()) {
                    self.properties.input_error = Some(e);
                    return;
                }
                *l = candidate;
            }
        }
        if which == Value {
            self.project.master.dynamic_fields |= peelwell::fields::uses_dynamic(value);
        }
        if matches!(which, Name | Value) {
            self.touch_text(
                &format!("layer-{i}-{which}"),
                crate::ui::word_boundary(&self.properties.fields[which.index()]),
            );
        } else {
            self.touch()
        }
    }
    /// Applies `f` to the selected layer as one undoable change.
    fn restyle(&mut self, f: impl FnOnce(&mut LayerKind)) {
        let Some(i) = self.layer_index() else { return };
        if self.project.master.layers[i].locked {
            return;
        }
        let kind = &mut self.project.master.layers[i].kind;
        f(kind);
        if matches!(kind, LayerKind::Text { .. }) {
            let refresh = |field: &mut TextEdit| {
                let mut updated = span_edit::editor(kind);
                updated.anchor = field.anchor.min(updated.text.len());
                updated.focus = field.focus.min(updated.text.len());
                updated.sync_invariants();
                *field = updated;
            };
            refresh(&mut self.properties.fields[Value.index()]);
            if self.canvas.inline == Some(i) {
                refresh(&mut self.canvas.text);
            }
        }
        self.touch();
    }
    /// Sets the selected text in `family`. A newly chosen family is set with its kerning.
    pub fn set_family(&mut self, family: &str) {
        let stored = if family.eq_ignore_ascii_case(fonts::DEFAULT_FAMILY) {
            String::new()
        } else {
            family.to_string()
        };
        if self.table_target().is_some() {
            self.set_table_family(stored);
            return;
        }
        self.restyle(|kind| {
            if let LayerKind::Text { font, kerning, .. } = kind
                && *font != stored
            {
                *font = stored;
                *kerning = true;
            }
        });
    }
    /// Sets the selected text's weight. Bold follows it, so earlier releases still see bold
    /// text as bold, and the weight is only written when `bold` alone wouldn't give it.
    fn set_weight(&mut self, chosen: u16) {
        self.restyle(|kind| {
            if let LayerKind::Text {
                font, bold, weight, ..
            } = kind
            {
                let weights = fonts::info(font).map(|f| f.weights).unwrap_or_default();
                *bold = peelwell::is_bold(chosen);
                let plain = fonts::nearest(&weights, peelwell::text_weight(*bold, None));
                *weight = (plain != Some(chosen)).then_some(chosen);
            }
        });
    }
    /// Where new artwork goes and how big: clear of everything the label already prints,
    /// a step smaller (down to `min_scale`) when that's what it takes to fit. Without a
    /// proof to look at, it keeps clear of other layers' boxes instead.
    fn placement(
        &self,
        label: [f32; 2],
        artwork: [f32; 2],
        min_scale: f32,
    ) -> ([f32; 2], [f32; 2], bool) {
        let printed = self
            .proof_mask
            .as_ref()
            .filter(|m| [m.width as f32, m.height as f32] == label)
            .and_then(|m| peelwell::arrange::place_in_free_space(m, artwork, min_scale));
        match printed {
            Some(p) => (p.at, [artwork[0] * p.scale, artwork[1] * p.scale], p.clear),
            None => (
                peelwell::arrange::free_position(&self.project.master, label, artwork),
                artwork,
                true,
            ),
        }
    }
    pub(crate) fn add_artwork(&mut self, what: &str) {
        if self.project.master.layers.len() >= layer_limits::MAX_LAYERS {
            self.say(Tone::Warn, t!("layer.error.layer_limit"));
            return;
        }
        let (w, h) = match self.project.master.size_dots() {
            Ok(size) => size,
            Err(e) => return self.say(Tone::Bad, e),
        };
        let (w, h) = (w as f32, h as f32);
        let (kind, width, height) = match what {
            "Text" => (
                LayerKind::text("Label text", (h * 0.14).max(1.), false, "left"),
                w * 0.6,
                h * 0.2,
            ),
            "QR" | "Code 128" => {
                let code = if what == "QR" {
                    CodeKind::Qr
                } else {
                    CodeKind::Code128
                };
                let (width, height) = elements::code_box(code, w, h);
                let mut kind = LayerKind::code(code.sample(), code);
                if let LayerKind::Code { readable, .. } = &mut kind {
                    *readable = code.supports_caption();
                }
                (kind, width, height)
            }
            name => match crate::shape_view::new_kind(name) {
                Some(kind) => (kind, w * 0.45, h * 0.3),
                None => return,
            },
        };
        let name = self.fresh_name(kind.default_name());
        // Codes keep their module size readable; bars never shrink across.
        let min_scale = match what {
            "Code 128" => 1.,
            "QR" => 0.6,
            _ => 0.5,
        };
        let ([x, y], [width, height], _) = self.placement([w, h], [width, height], min_scale);
        let i = self.project.master.layers.len();
        self.project.master.layers.push(Layer {
            locked: false,
            hidden: false,
            group: None,
            name,
            x,
            y,
            width,
            height,
            rotation: 0.,
            kind,
        });
        self.select_layer(i);
        self.properties.elements.picking = what == "Code 128";
        self.touch();
    }
    /// "`what` 1", or the first number no layer's name has yet.
    fn fresh_name(&self, what: &str) -> String {
        let names: std::collections::HashSet<_> = self
            .project
            .master
            .layers
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        (1..)
            .map(|n| format!("{what} {n}"))
            .find(|name| !names.contains(name.as_str()))
            .expect("finite layer stack")
    }
    pub(crate) fn add_image(&mut self, path: PathBuf) -> Result<(), String> {
        if self.project.master.layers.len() >= layer_limits::MAX_LAYERS {
            return Err(t!("layer.error.layer_limit").into());
        }
        if peelwell::svg_artwork::is_svg_path(&path) {
            let layer = peelwell::svg_artwork::from_file(&self.project.master, &path)?;
            let i = self.project.master.layers.len();
            self.project.master.layers.push(layer);
            self.select_layer(i);
            self.touch();
            return Ok(());
        }
        let source = ImageSource::open(&path)?;
        self.insert_image_layer(
            source,
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        )
    }
    fn insert_image_layer(&mut self, source: ImageSource, name: String) -> Result<(), String> {
        if self.project.master.layers.len() >= layer_limits::MAX_LAYERS {
            return Err(t!("layer.error.design_full").into());
        }
        let (w, h) = self.project.master.size_dots()?;
        let (max_w, max_h) = peelwell::image_prep::picture_bounds(w as f32, h as f32);
        let (kind, width, height) = peelwell::image_prep::new_image(source, max_w, max_h)?;
        // Pictures shrink as far as a fifth of their size to stay off the other artwork.
        let ([x, y], [width, height], clear) =
            self.placement([w as f32, h as f32], [width, height], 0.2);
        let i = self.project.master.layers.len();
        self.project
            .master
            .layers
            .push(Layer::placed(name, [x, y, width, height], kind));
        self.select_layer(i);
        self.touch();
        if !clear {
            self.say(Tone::Info, t!("layer.image.placed_over_artwork"));
        }
        Ok(())
    }
}
/// A labelled field with the main window's anatomy: the value in its box and the unit
/// ("X · mm") shown as a suffix inside the field.
fn field(s: &Studio, idx: Field, title: &str) -> El {
    field_with(s, idx, title, "", None)
}
/// [`field`] with `hint` shown while it's empty.
fn field_hint(s: &Studio, idx: Field, title: &str, hint: &str) -> El {
    field_with(s, idx, title, hint, None)
}

/// How a stepped field moves: one step in its own units, and its limits.
#[derive(Clone, Copy)]
struct Stepping {
    key: &'static str,
    step: f32,
    min: f32,
    max: f32,
}

fn field_with(s: &Studio, idx: Field, title: &str, hint: &str, stepping: Option<Stepping>) -> El {
    let p = pal();
    let (name, unit) = match title.split_once(" · ") {
        Some((name, unit)) => (name.to_string(), Some(unit.to_string())),
        None => (title.to_string(), None),
    };
    let mut input = text_input(&s.properties.fields[idx.index()], ty::FIELD)
        .key(format!("value-{idx}"))
        .label(match &unit {
            Some(u) => t!("layer.field.in_unit", name = name, unit = u),
            None => name.clone(),
        })
        .single_line()
        .grow(1.)
        .min_w(0.)
        .color(p.ink)
        .placeholder(hint, p.ink3)
        .caret(p.accent, p.accent.alpha(0.24))
        .on_edit(move |s: &mut Studio| &mut s.properties.fields[idx.index()])
        .on_input_change(move |s: &mut Studio, _| s.edit(idx));
    let steps = stepping.map(|st| {
        let current = s.properties.fields[idx.index()]
            .text
            .trim()
            .parse::<f32>()
            .ok();
        let can = |dir: f32| current.is_none_or(|v| if dir < 0. { v > st.min } else { v < st.max });
        crate::ui_widgets::step_buttons(
            p,
            Some(st.key),
            &name,
            (
                can(-1.),
                Rc::new(move |s: &mut Studio| s.step_field(idx, -1., st)),
            ),
            (
                can(1.),
                Rc::new(move |s: &mut Studio| s.step_field(idx, 1., st)),
            ),
        )
    });
    input = match stepping {
        Some(st) => input.on_input_key(move |s: &mut Studio, e, _| {
            if s.history_key(e) {
                return true;
            }
            let dir = match e.key {
                rune::Key::Up => 1.,
                rune::Key::Down => -1.,
                _ => return false,
            };
            let times = if e.mods.shift { 10. } else { 1. };
            s.step_field(idx, dir * times, st);
            true
        }),
        None => input.on_input_key(|s: &mut Studio, e, _| s.history_key(e)),
    };
    let boxed = crate::ui_widgets::field_box(p, "box", false, false, input, unit.as_deref(), steps)
        .w_full()
        .cursor(Cursor::Text);
    col()
        .key(format!("field-{idx}"))
        .w_full()
        .min_w(0.)
        .gap(6.)
        .child(text(name).font(ty::SMALL).color(p.ink2).a11y_hidden())
        .child(boxed)
}

/// The field for a shape's measure `m`, with − and + steps.
pub(crate) fn measure_field(s: &Studio, m: Measure, title: &str) -> El {
    field_with(
        s,
        Field::Shape(m),
        title,
        "",
        Some(Stepping {
            key: m.key(),
            step: m.step(),
            min: f32::MIN,
            max: f32::MAX,
        }),
    )
}

impl Studio {
    /// Moves stepped field `idx` by `dir` steps and applies it as if typed.
    fn step_field(&mut self, idx: Field, dir: f32, st: Stepping) {
        let Ok(current) = self.properties.fields[idx.index()]
            .text
            .trim()
            .parse::<f32>()
        else {
            return;
        };
        let next = (current + dir * st.step).clamp(st.min, st.max);
        let shown = format!("{next:.3}");
        let shown = shown.trim_end_matches('0').trim_end_matches('.');
        self.properties.fields[idx.index()] = TextEdit::new(shown);
        self.edit(idx);
        if self.properties.input_error.is_none() {
            self.sync_layer_fields();
        }
    }
}
/// The layer's name as the inspector's heading, edited in place: it reads as a title until
/// pointed at or focused, then shows the field it is.
fn name_heading(s: &Studio) -> El {
    let p = pal();
    row()
        .key("layer-title")
        .w_full()
        .min_w(0.)
        .h(40.)
        .mx(-8.)
        .px(8.)
        .center_y()
        .radius(theme::R_CONTROL)
        .cursor(Cursor::Text)
        .hover(p.hover)
        .focus_within_ring(1.5, 0., p.accent)
        .child(
            text_input(&s.properties.fields[Name.index()], ty::PAGE_TITLE)
                .key(format!("value-{Name}"))
                .label(t!("layer.name.label"))
                .single_line()
                .grow(1.)
                .min_w(0.)
                .color(p.ink)
                .caret(p.accent, p.accent.alpha(0.24))
                .on_edit(|s: &mut Studio| &mut s.properties.fields[Name.index()])
                .on_input_key(|s: &mut Studio, e, _| s.history_key(e))
                .on_input_change(|s: &mut Studio, _| s.edit(Name)),
        )
        .child(
            icon(&theme::icons::PENCIL, 16.)
                .key("edit")
                .color(p.ink3)
                .a11y_hidden(),
        )
}

/// Two fields side by side, sharing the width.
pub(crate) fn pair(a: El, b: El) -> El {
    row()
        .w_full()
        .gap(8.)
        .child(col().grow(1.).min_w(0.).child(a))
        .child(col().grow(1.).min_w(0.).child(b))
}
/// One choice of a segmented control.
struct Choice {
    key: String,
    label: String,
    selected: bool,
    on: Box<dyn Fn(&mut Studio)>,
}

/// A segmented control in the main window's look: a tinted track with the chosen segment
/// lifted onto a sheet.
fn choices(key: &str, label: &str, items: Vec<Choice>) -> El {
    let p = pal();
    let mut r = row()
        .key(key)
        .role("radiogroup")
        .label(label)
        .w_full()
        .h(theme::CONTROL_H)
        .padding(3.)
        .gap(2.)
        .radius(theme::R_CONTROL + 2.)
        .fill(p.tint)
        .focus_group()
        .focus_follows();
    for Choice {
        key,
        label,
        selected,
        on,
    } in items
    {
        let mut item = row()
            .key(key)
            .role("radio")
            .label(label.clone())
            .checked(selected)
            .focus_selected(selected)
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .grow(1.)
            .min_w(0.)
            .h_full()
            .px(4.)
            .center()
            .radius(theme::R_CONTROL - 1.)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Studio| on(s))
            .child(
                text(label)
                    .font(ty::BUTTON)
                    .color(if selected { p.ink } else { p.ink2 })
                    .truncate()
                    .a11y_hidden(),
            );
        item = if selected {
            item.fill(p.segment).raised()
        } else {
            item.hover(p.hover).press(p.press)
        };
        r = r.child(item);
    }
    r
}

/// How a fit mode reads as a choice.
fn wrap_name(mode: Wrap) -> &'static str {
    match mode {
        Wrap::Shrink => t!("layer.wrap.shrink"),
        Wrap::Wrap => t!("layer.wrap.wrap"),
        Wrap::Fit => t!("layer.wrap.fit"),
    }
}

/// The text itself: several lines, with `{name}` and `{detail}` filled in per variant.
fn text_area(s: &Studio) -> El {
    let p = pal();
    col()
        .key("field-text")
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
                .min_h(78.)
                .padding(10.)
                .radius(theme::R_CONTROL)
                .fill(p.field)
                .border(1., p.field_line)
                .cursor(Cursor::Text)
                .focus_within_ring(1.5, 0., p.accent)
                .child(
                    text_input(&s.properties.fields[Value.index()], ty::FIELD)
                        .key(format!("value-{Value}"))
                        .label(t!("layer.text.input_label"))
                        .w_full()
                        .min_w(0.)
                        .color(p.ink)
                        .caret(p.accent, p.accent.alpha(0.24))
                        .on_edit(|s: &mut Studio| &mut s.properties.fields[Value.index()])
                        .on_input_key(|s: &mut Studio, e, _| {
                            s.history_key(e) || span_edit::shortcut(s, e)
                        })
                        .on_input_change(|s: &mut Studio, _| s.edit(Value)),
                ),
        )
        .child(fields::controls(s))
}

fn toggle(key: &str, title: &str, on: bool, flip: fn(&mut LayerKind)) -> El {
    crate::ui_widgets::toggle_button(pal(), key, title, on, true, move |s, _| s.restyle(flip))
        .grow(1.)
}

fn ink_controls(s: &Studio, kind: &LayerKind) -> El {
    let LayerKind::Text {
        underline,
        strikethrough,
        outline_dots,
        hollow,
        ..
    } = kind
    else {
        return col();
    };
    let mut ink = col()
        .w_full()
        .gap(8.)
        .child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("layer.effects.title"),
        ))
        .child(
            row()
                .w_full()
                .gap(8.)
                .child(toggle(
                    "underline",
                    t!("layer.effects.underline"),
                    *underline,
                    |k| {
                        if let LayerKind::Text { underline, .. } = k {
                            *underline = !*underline
                        }
                    },
                ))
                .child(toggle(
                    "strike",
                    t!("layer.effects.strike"),
                    *strikethrough,
                    |k| {
                        if let LayerKind::Text { strikethrough, .. } = k {
                            *strikethrough = !*strikethrough
                        }
                    },
                )),
        )
        .child(field_with(
            s,
            Outline,
            t!("layer.effects.outline"),
            "",
            Some(Stepping {
                key: "outline",
                step: 1.,
                min: 0.,
                max: f32::from(layer_limits::MAX_OUTLINE),
            }),
        ));
    if *outline_dots > 0 {
        ink = ink.child(toggle("hollow", t!("layer.effects.hollow"), *hollow, |k| {
            if let LayerKind::Text { hollow, .. } = k {
                *hollow = !*hollow
            }
        }));
    }
    ink
}

fn language_controls(s: &Studio, kind: &LayerKind) -> El {
    let LayerKind::Text { multilingual, .. } = kind else {
        return col();
    };
    let mut section = col().w_full().gap(8.).child(toggle(
        "multilingual",
        t!("layer.language.multilingual"),
        *multilingual,
        |k| {
            if let LayerKind::Text { multilingual, .. } = k {
                *multilingual = !*multilingual
            }
        },
    ));
    if let Some(warning) =
        s.project.variants.get(s.selected).and_then(|v| {
            kind.glyph_warning(&s.project.master, v, &peelwell::fields::Context::now(v))
        })
    {
        section = section.child(text(warning).font(ty::SMALL).color(pal().warn).wrap());
    }
    section
}

fn arc_controls(s: &Studio, path: Option<peelwell::TextArc>) -> El {
    let mut section = col()
        .w_full()
        .gap(12.)
        .child(crate::ui_widgets::toggle_button(
            pal(),
            "arc-toggle",
            t!("layer.arc.curve"),
            path.is_some(),
            true,
            |s, _| {
                let Some(i) = s.layer_index() else { return };
                let layer = &s.project.master.layers[i];
                let radius = (layer.width.min(layer.height) * 0.32).max(0.5);
                s.restyle(|k| {
                    if let LayerKind::Text { arc, .. } = k {
                        *arc = if arc.is_some() {
                            None
                        } else {
                            Some(peelwell::TextArc {
                                radius,
                                start_angle: -45.,
                                counterclockwise: false,
                                inside: false,
                            })
                        };
                    }
                });
                s.sync_layer_fields();
            },
        ));
    if let Some(path) = path {
        section = section
            .child(pair(
                field(
                    s,
                    ArcRadius,
                    &t!("layer.arc.radius", unit = crate::ui::unit()),
                ),
                field(s, ArcStart, t!("layer.arc.start")),
            ))
            .child(
                row()
                    .w_full()
                    .gap(8.)
                    .child(toggle(
                        "arc-direction",
                        t!("layer.arc.anticlockwise"),
                        path.counterclockwise,
                        |k| {
                            if let LayerKind::Text {
                                arc: Some(path), ..
                            } = k
                            {
                                path.counterclockwise = !path.counterclockwise;
                            }
                        },
                    ))
                    .child(toggle(
                        "arc-inside",
                        t!("layer.arc.inside"),
                        path.inside,
                        |k| {
                            if let LayerKind::Text {
                                arc: Some(path), ..
                            } = k
                            {
                                path.inside = !path.inside;
                            }
                        },
                    )),
            );
    }
    section
}

/// The text layer's type: family, weight and slant, size and spacing, how it fills its box,
/// alignment, and case.
fn typography(s: &Studio, kind: &LayerKind) -> El {
    let LayerKind::Text {
        arc,
        font,
        bold,
        weight,
        italic,
        align,
        valign,
        invert,
        wrap,
        uniform_size,
        uppercase,
        stacked,
        kerning,
        ..
    } = kind
    else {
        return col();
    };
    let p = pal();
    let family = fonts::info(font);
    let weights = family
        .as_ref()
        .map(|f| f.weights.clone())
        .unwrap_or_else(|| vec![400, 700]);
    let drawn = fonts::nearest(&weights, peelwell::text_weight(*bold, *weight));
    let named = weights.len() <= 3;
    let weight_choices = weights
        .iter()
        .map(|&w| Choice {
            key: format!("weight-{w}"),
            label: if named {
                weight_name(w).to_string()
            } else {
                w.to_string()
            },
            selected: drawn == Some(w),
            on: Box::new(move |s: &mut Studio| s.set_weight(w)),
        })
        .collect();
    let has_italic = family.as_ref().is_none_or(|f| f.italic);
    let slant = if has_italic {
        toggle("italic", t!("layer.type.italic"), *italic, |k| {
            if let LayerKind::Text { italic, .. } = k {
                *italic = !*italic;
            }
        })
    } else {
        unavailable(
            "italic",
            t!("layer.type.italic"),
            t!("layer.type.no_italic"),
        )
        .grow(1.)
    };
    let aligns = [
        ("left", t!("layer.align.left")),
        ("center", t!("layer.align.centre")),
        ("right", t!("layer.align.right")),
        ("justify", t!("layer.align.justify")),
    ]
    .into_iter()
    .map(|(value, label)| Choice {
        key: format!("align-{value}"),
        label: label.into(),
        selected: align == value,
        on: Box::new(move |s: &mut Studio| {
            s.restyle(|k| {
                if let LayerKind::Text { align, .. } = k {
                    *align = value.into();
                }
            })
        }),
    })
    .collect();
    let valigns = [
        ("top", t!("layer.valign.top")),
        ("middle", t!("layer.valign.middle")),
        ("bottom", t!("layer.valign.bottom")),
    ]
    .into_iter()
    .map(|(value, label)| Choice {
        key: format!("valign-{value}"),
        label: label.into(),
        selected: valign == value,
        on: Box::new(move |s: &mut Studio| {
            s.restyle(|k| {
                if let LayerKind::Text { valign, .. } = k {
                    *valign = value.into();
                }
            })
        }),
    })
    .collect();
    let modes = Wrap::ALL
        .into_iter()
        .map(|mode| Choice {
            key: format!("wrap-{}", mode.name()),
            label: wrap_name(mode).into(),
            selected: *wrap == mode,
            on: Box::new(move |s: &mut Studio| {
                s.restyle(|k| {
                    if let LayerKind::Text { wrap, .. } = k {
                        *wrap = mode;
                    }
                })
            }),
        })
        .collect();
    let mode_hint = match wrap {
        Wrap::Shrink => t!("layer.wrap.shrink_hint"),
        Wrap::Wrap => t!("layer.wrap.wrap_hint"),
        Wrap::Fit => t!("layer.wrap.fit_hint"),
    };
    let type_section = col()
        .key("type-section")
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
            font,
            |s: &mut Studio, tx: &mut Tx| {
                s.properties.fonts.show();
                tx.focus("font-search", true);
            },
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "weight-group",
            t!("layer.type.weight"),
            choices("weight", t!("layer.type.weight"), weight_choices),
        ))
        .child(
            row()
                .key("style-toggles")
                .w_full()
                .gap(8.)
                .child(slant)
                .child(toggle(
                    "uppercase",
                    t!("layer.type.capitals"),
                    *uppercase,
                    |k| {
                        if let LayerKind::Text { uppercase, .. } = k {
                            *uppercase = !*uppercase;
                        }
                    },
                ))
                .child(toggle("kerning", t!("layer.type.kerning"), *kerning, |k| {
                    if let LayerKind::Text { kerning, .. } = k {
                        *kerning = !*kerning;
                    }
                })),
        )
        .child(pair(
            field(s, Font, t!("layer.type.size")),
            field(
                s,
                Letter,
                &t!("layer.type.spacing", unit = crate::ui::unit()),
            ),
        ))
        .child(field_hint(
            s,
            Line,
            t!("layer.type.line_height"),
            t!("layer.type.line_height_auto"),
        ));
    let box_section = col()
        .key("box-section")
        .w_full()
        .gap(12.)
        .child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("layer.box.title"),
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "wrap-group",
            t!("layer.box.fit"),
            col()
                .w_full()
                .gap(8.)
                .child(choices("wrap", t!("layer.box.fit_label"), modes))
                .child(text(mode_hint).font(ty::SMALL).color(p.ink3).wrap()),
        ))
        .child(toggle(
            "uniform-size",
            t!("refine.uniform"),
            *uniform_size,
            |kind| {
                if let LayerKind::Text { uniform_size, .. } = kind {
                    *uniform_size = !*uniform_size;
                }
            },
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "align-group",
            t!("layer.box.align"),
            choices("align", t!("layer.box.align_label"), aligns),
        ))
        .child(crate::ui_widgets::labelled(
            pal(),
            "valign-group",
            t!("layer.box.vertical"),
            choices("valign", t!("layer.box.vertical_label"), valigns),
        ))
        .child(
            row()
                .key("box-toggles")
                .w_full()
                .gap(8.)
                .child(toggle("stacked", t!("layer.box.stacked"), *stacked, |k| {
                    if let LayerKind::Text { stacked, .. } = k {
                        *stacked = !*stacked;
                    }
                }))
                .child(toggle("invert", t!("layer.box.invert"), *invert, |k| {
                    if let LayerKind::Text { invert, .. } = k {
                        *invert = !*invert;
                    }
                })),
        );
    let mut typography = col().key("typography").w_full().gap(24.);
    if let LayerKind::Text {
        invert: true,
        knockout_spread,
        ..
    } = kind
    {
        typography = typography.child(spread::controls(s, *knockout_spread));
    }
    typography
        .child(text_area(s))
        .child(span_edit::controls(s))
        .child(ink_controls(s, kind))
        .child(language_controls(s, kind))
        .child(type_section)
        .child(box_section)
        .child(arc_controls(s, *arc))
}
pub fn inspector(s: &Studio) -> El {
    let mut pane = col().w_full().gap(16.);
    if let Some(error) = &s.properties.input_error {
        pane = pane.child(text(error.clone()).font(ty::SMALL).color(pal().bad).wrap());
    }
    if let Some(i) = s.layer_index() {
        let layer = &s.project.master.layers[i];
        if layer.locked {
            pane = pane.child(
                text(layer.name.clone())
                    .key("layer-title")
                    .role("heading")
                    .font(ty::PAGE_TITLE)
                    .color(pal().ink)
                    .truncate(),
            );
        } else {
            pane = pane.child(name_heading(s));
            match &layer.kind {
                LayerKind::Text { .. } => pane = pane.child(typography(s, &layer.kind)),
                LayerKind::Code { .. } => pane = elements::code_controls(s, layer, pane),
                LayerKind::Shape { .. } => pane = pane.child(crate::shape_view::properties(s, i)),
                LayerKind::Table { table } => pane = pane.child(table::controls(s, table)),
                LayerKind::Svg { artwork } => {
                    pane = pane
                        .child(crate::ui_widgets::overline(
                            pal(),
                            "label",
                            t!("layer.svg.orientation"),
                        ))
                        .child(pair(
                            toggle(
                                "svg-flip-horizontal",
                                t!("layer.svg.flip_horizontal"),
                                artwork.flip_horizontal,
                                |k| {
                                    if let LayerKind::Svg { artwork } = k {
                                        artwork.flip_horizontal = !artwork.flip_horizontal
                                    }
                                },
                            ),
                            toggle(
                                "svg-flip-vertical",
                                t!("layer.svg.flip_vertical"),
                                artwork.flip_vertical,
                                |k| {
                                    if let LayerKind::Svg { artwork } = k {
                                        artwork.flip_vertical = !artwork.flip_vertical
                                    }
                                },
                            ),
                        ));
                }
                LayerKind::Image { binding, .. } => {
                    if binding.is_none() {
                        pane = elements::image_controls(s, layer, pane);
                    }
                    pane = pane
                        .child(field(s, Value, t!("layer.image.variant_filename")))
                        .child(action(
                            "match-images",
                            t!("layer.image.match"),
                            false,
                            move |s, tx| {
                                let generation = s.generation;
                                let pattern = s.properties.fields[Value.index()].text.clone();
                                tx.open_folder(
                                    rune::FileDialogOptions {
                                        title: t!("layer.image.match_dialog").into(),
                                        ..Default::default()
                                    },
                                    move |s: &mut Studio, result, _| {
                                        if s.generation != generation
                                            || s.layer_index() != Some(i)
                                            || s.project.master.layers[i].locked
                                        {
                                            return;
                                        }
                                        match result {
                                            Ok(Some(dir)) => {
                                                match peelwell::fields::ImageBinding::load(
                                                    &dir,
                                                    &pattern,
                                                    &s.project.variants,
                                                ) {
                                                    Ok(new) => {
                                                        if let LayerKind::Image {
                                                            binding, ..
                                                        } = &mut s.project.master.layers[i].kind
                                                        {
                                                            *binding = Some(new);
                                                        }
                                                        s.touch();
                                                        s.sync_layer_fields();
                                                    }
                                                    Err(e) => s.say(Tone::Bad, e),
                                                }
                                            }
                                            Ok(None) => (),
                                            Err(e) => s.say(Tone::Bad, e.to_string()),
                                        }
                                    },
                                );
                            },
                        ));
                    if let Some(b) = binding {
                        pane = pane
                            .child(
                                text(tn!("layer.image.matched", b.images.len()))
                                    .font(ty::SMALL)
                                    .color(pal().ink2),
                            )
                            .child(action(
                                "clear-match",
                                t!("layer.image.use_original"),
                                false,
                                |s, _| {
                                    s.restyle(|k| {
                                        if let LayerKind::Image { binding, .. } = k {
                                            *binding = None
                                        }
                                    })
                                },
                            ));
                    }
                }
            }
            let unit = crate::ui::unit();
            pane = pane
                .child(crate::ui_widgets::overline(
                    pal(),
                    "label",
                    t!("layer.position.title"),
                ))
                .child(pair(
                    field(s, X, &t!("layer.position.x", unit = unit)),
                    field(s, Y, &t!("layer.position.y", unit = unit)),
                ))
                .child(pair(
                    field(s, Width, &t!("layer.position.width", unit = unit)),
                    field(s, Height, &t!("layer.position.height", unit = unit)),
                ))
                .child(field(s, Rotation, t!("layer.position.rotation")));
        }
    } else {
        pane = pane.child(
            text(tn!("count.layers", s.canvas.selected.len()))
                .font(ty::PAGE_TITLE)
                .color(pal().ink),
        );
    }
    pane.child(arrangement(s))
}

fn arrangement(s: &Studio) -> El {
    use peelwell::arrange::{self, Operation::*};
    let count = arrange::object_count(&s.project.master.layers, &s.canvas.selected);
    use arrange::Target;
    let target = match (count, s.properties.arrange_target) {
        (1, Target::Selection) => Target::Label,
        (_, target) => target,
    };
    let optical = s.properties.optical;
    let mut controls = col().gap(8.).child(crate::ui_widgets::overline(
        pal(),
        "label",
        t!("layer.arrange.title"),
    ));
    for pair_targets in [
        [
            (
                Target::Selection,
                "align-selection",
                t!("layer.arrange.selection"),
            ),
            (Target::Label, "align-label", t!("layer.arrange.label")),
        ],
        [
            (Target::Frame, "align-frame", t!("refine.frame")),
            (Target::Printable, "align-printable", t!("refine.printable")),
        ],
    ] {
        let mut lane = row().w_full().gap(4.);
        for (dest, key, label) in pair_targets {
            let item = if dest == Target::Selection && count < 2 {
                unavailable(key, label, t!("layer.arrange.selection"))
            } else {
                action(key, label, target == dest, move |s, _| {
                    s.properties.arrange_target = dest
                })
            };
            lane = lane.child(item.grow(1.).min_w(0.));
        }
        controls = controls.child(lane);
    }
    controls = controls.child(action(
        "optical-align",
        t!("refine.optical"),
        optical,
        |s, _| s.properties.optical = !s.properties.optical,
    ));
    for group in [
        [
            ("Left", t!("layer.arrange.left"), Left),
            ("Centre", t!("layer.arrange.centre"), Center),
            ("Right", t!("layer.arrange.right"), Right),
        ],
        [
            ("Top", t!("layer.arrange.top"), Top),
            ("Middle", t!("layer.arrange.middle"), Middle),
            ("Bottom", t!("layer.arrange.bottom"), Bottom),
        ],
    ] {
        let mut buttons = row().w_full().gap(4.);
        for (name, title, op) in group {
            buttons = buttons.child(
                action(&format!("arrange-{name}"), title, false, move |s, _| {
                    let result = arrange::arrange_project(
                        &mut s.project,
                        &s.canvas.selected,
                        op,
                        target,
                        optical,
                        s.selected,
                    );
                    s.arranged(result);
                })
                .grow(1.)
                .min_w(0.),
            );
        }
        controls = controls.child(buttons);
    }
    if count >= 3 {
        controls = controls.child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("layer.distribute.title"),
        ));
        for (name, title, op) in [
            (
                "Horizontally",
                t!("layer.distribute.horizontally"),
                Horizontal,
            ),
            ("Vertically", t!("layer.distribute.vertically"), Vertical),
        ] {
            controls = controls.child(action(name, title, false, move |s, _| {
                let result = arrange::arrange_project(
                    &mut s.project,
                    &s.canvas.selected,
                    op,
                    target,
                    optical,
                    s.selected,
                );
                s.arranged(result);
            }));
        }
    }
    for (op, key, label) in [
        (MatchSize, "match-size", t!("refine.match_size")),
        (MatchWidth, "match-width", t!("refine.match_width")),
        (MatchHeight, "match-height", t!("refine.match_height")),
        (SnapDots, "snap-dots", t!("refine.snap")),
    ] {
        if count > 1 || op == SnapDots {
            controls = controls.child(action(key, label, false, move |s, _| {
                let result = arrange::arrange_project(
                    &mut s.project,
                    &s.canvas.selected,
                    op,
                    target,
                    false,
                    s.selected,
                );
                s.arranged(result);
            }));
        }
    }
    if count > 1 {
        controls = controls.child(action(
            "group-layers",
            t!("layer.arrange.group"),
            false,
            |s, _| {
                let result = arrange::group(&mut s.project.master.layers, &s.canvas.selected);
                s.arranged(result);
            },
        ));
    }
    if s.canvas.selected.iter().any(|i| {
        s.project
            .master
            .layers
            .get(*i)
            .is_some_and(|l| l.group.is_some())
    }) {
        controls = controls.child(action(
            "ungroup",
            t!("layer.arrange.ungroup"),
            false,
            |s, _| {
                let result = arrange::ungroup(&mut s.project.master.layers, &s.canvas.selected);
                s.arranged(result);
            },
        ));
    }
    controls
}

impl Studio {
    fn arranged(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.finish_canvas_edit(),
            Err(e) => self.say(Tone::Warn, e),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct LayerCopy {
    #[serde(default)]
    dpi: Option<u16>,
    #[serde(with = "peelwell::arrange::stack")]
    layers: Vec<Layer>,
}
const CLIP_PREFIX: &str = "Peelwell artwork v1\n";

impl Studio {
    fn copied_layers(&self) -> Vec<Layer> {
        self.project
            .master
            .layers
            .iter()
            .enumerate()
            .filter(|(i, _)| self.canvas.selected.contains(i))
            .map(|(_, l)| l.clone())
            .collect()
    }
    fn insert_layers(&mut self, layers: Vec<Layer>, offset: f32) -> Result<(), String> {
        let added =
            peelwell::arrange::paste_layers(&mut self.project.master.layers, layers, offset)?;
        if added.is_empty() {
            return Ok(());
        }
        self.canvas.inline = None;
        self.canvas.selected = added.collect();
        self.layer_panel = true;
        self.master_inspector = true;
        self.finish_canvas_edit();
        Ok(())
    }
    pub(crate) fn paste_image(&mut self, content: &rune::ClipboardContent) -> bool {
        let result = if let Some(image) = content.image() {
            ImageSource::decode(image.png())
                .and_then(|source| self.insert_image_layer(source, "Pasted image".into()))
        } else if let Some(path) = content.files().iter().find(|path| Self::image_path(path)) {
            self.add_image(path.clone())
        } else {
            return false;
        };
        if let Err(e) = result {
            self.say(Tone::Bad, e);
        }
        true
    }
    pub(crate) fn image_path(path: &std::path::Path) -> bool {
        path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            peelwell::image_prep::EXTENSIONS
                .iter()
                .any(|ext| ext.eq_ignore_ascii_case(e))
        })
    }
    pub fn paste_layers(&mut self, content: &rune::ClipboardContent) {
        if self.paste_image(content) {
            return;
        }
        let result = if let Some(data) = content.text().strip_prefix(CLIP_PREFIX) {
            serde_json::from_str::<LayerCopy>(data)
                .map_err(|e| t!("layer.error.invalid_copy", error = e))
                .and_then(|mut copy| {
                    if let Some(dpi) = copy.dpi {
                        for layer in &mut copy.layers {
                            layer.rescale(dpi, self.project.master.dpi)?;
                        }
                    }
                    self.insert_layers(copy.layers, 4.)
                })
        } else if !content.text().is_empty() {
            let (w, h) = match self.project.master.size_dots() {
                Ok(size) => size,
                Err(e) => return self.say(Tone::Bad, e),
            };
            let layer = Layer {
                name: "Pasted text".into(),
                x: w as f32 * 0.1,
                y: h as f32 * 0.3,
                width: w as f32 * 0.8,
                height: h as f32 * 0.4,
                rotation: 0.,
                locked: false,
                hidden: false,
                group: None,
                kind: LayerKind::text(
                    content.text(),
                    (h as f32 * 0.14).clamp(1., *layer_limits::EDITABLE_FONT_SIZE.end()),
                    false,
                    "left",
                ),
            };
            self.insert_layers(vec![layer], 0.)
        } else {
            return;
        };
        if let Err(e) = result {
            self.say(Tone::Bad, e);
        }
    }

    fn delete_selection(&mut self) {
        self.canvas.inline = None;
        peelwell::arrange::remove_layers(&mut self.project.master.layers, &self.canvas.selected);
        self.canvas.selected.clear();
        self.finish_canvas_edit();
    }

    /// Changes every selected, unlocked layer with `f` as one edit, keeping only the layers
    /// the model still accepts afterwards.
    fn reshape_selected(&mut self, f: impl Fn(&mut Layer)) {
        let mut changed = false;
        for &i in &self.canvas.selected {
            let Some(layer) = self.project.master.layers.get_mut(i) else {
                continue;
            };
            if layer.locked {
                continue;
            }
            let mut candidate = layer.clone();
            f(&mut candidate);
            if peelwell::image_prep::refresh_layer(&mut candidate)
                .and_then(|()| candidate.validate())
                .is_ok()
            {
                *layer = candidate;
                changed = true;
            }
        }
        if changed {
            self.finish_canvas_edit();
        }
    }

    pub fn layer_key(&mut self, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
        use rune::Key;
        if self.menu.is_some()
            || self.properties.fonts.open
            || self.label_fonts.open
            || self.job.is_some()
        {
            return false;
        }
        if self.canvas.selected.is_empty() {
            return false;
        }
        if ev.is_command('c') || ev.is_command('x') {
            let copy = LayerCopy {
                dpi: Some(self.project.master.dpi),
                layers: self.copied_layers(),
            };
            if ev.is_command('x') && copy.layers.iter().any(|l| l.locked) {
                return false;
            }
            match serde_json::to_string(&copy) {
                Ok(data) => {
                    let encoded = format!("{CLIP_PREFIX}{data}");
                    tx.copy(encoded.clone());
                    self.copied_artwork = Some(encoded);
                    if ev.is_command('x') {
                        self.delete_selection();
                    }
                }
                Err(e) => self.say(Tone::Bad, e.to_string()),
            }
        } else if ev.is_command('d') {
            if let Err(e) = self.insert_layers(self.copied_layers(), 4.) {
                self.say(Tone::Bad, e);
            }
        } else if ev.key == Key::Delete {
            self.delete_selection();
        } else if ev.mods.alt && matches!(ev.key, Key::Up | Key::Down) {
            self.order_selected(ev.key == Key::Up, false, tx);
        } else if (ev.mods.cmd || ev.mods.ctrl)
            && matches!(ev.key, Key::Left | Key::Right | Key::Up | Key::Down)
        {
            // Ctrl+arrows resize from the top-left corner: a dot, or a millimetre with Shift.
            let step = if ev.mods.shift {
                peelwell::units::dots_per_mm(self.project.master.dpi)
            } else {
                1.
            };
            let (dw, dh) = match ev.key {
                Key::Left => (-step, 0.),
                Key::Right => (step, 0.),
                Key::Up => (0., -step),
                _ => (0., step),
            };
            self.reshape_selected(|l| {
                l.width += dw;
                l.height += dh;
            });
        } else if let Key::Text(t) = &ev.key
            && !ev.mods.alt
            && !ev.mods.cmd
            && matches!(t.as_str(), "[" | "]" | "{" | "}")
        {
            // [ and ] turn the selection 15°; with Shift, 90°. Codes always turn 90°.
            let back = matches!(t.as_str(), "[" | "{");
            let big = ev.mods.shift || matches!(t.as_str(), "{" | "}");
            self.reshape_selected(|l| {
                let step = if big || matches!(l.kind, LayerKind::Code { .. }) {
                    90.
                } else {
                    15.
                };
                let turned = l.rotation + if back { -step } else { step };
                l.rotation = if turned > 180. {
                    turned - 360.
                } else if turned <= -180. {
                    turned + 360.
                } else {
                    turned
                };
            });
        } else if ev.mods.alt || ev.mods.cmd {
            return false;
        } else {
            let (dx, dy) = match ev.key {
                Key::Left => (-1., 0.),
                Key::Right => (1., 0.),
                Key::Up => (0., -1.),
                Key::Down => (0., 1.),
                _ => return false,
            };
            let step = if ev.mods.shift {
                peelwell::units::dots_per_mm(self.project.master.dpi)
            } else {
                1.
            };
            let layers = &mut self.project.master.layers;
            if self.canvas.selected.iter().all(|&i| {
                !layers[i].locked
                    && layer_limits::POSITION.contains(&(layers[i].x + dx * step))
                    && layer_limits::POSITION.contains(&(layers[i].y + dy * step))
            }) {
                for &i in &self.canvas.selected {
                    layers[i].x += dx * step;
                    layers[i].y += dy * step;
                }
                self.finish_canvas_edit();
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    fn expected_weight(weight: u16) -> &'static str {
        match weight {
            0..=149 => "Thin",
            150..=249 => "ExtraLight",
            250..=349 => "Light",
            350..=449 => "Regular",
            450..=549 => "Medium",
            550..=649 => "SemiBold",
            650..=749 => "Bold",
            750..=849 => "ExtraBold",
            _ => "Black",
        }
    }

    /// In English the weight choices follow the CSS weight bands.
    #[test]
    fn english_weight_names_are_the_library_s() {
        for weight in (0..=1000).step_by(50) {
            assert_eq!(super::weight_name(weight), expected_weight(weight));
        }
    }
}
