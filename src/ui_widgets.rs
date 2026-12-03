//! The handful of controls Peelwell is built from: buttons, labelled native text fields
//! (with arrow-key and stepper nudges for numbers), segmented choices and material chips.
//! Every size, radius and colour comes from `ui_theme`.

use std::rc::Rc;

use rune::{
    Color, Cursor, El, Icon, Key, KeyEvent, TextCase, TextEdit, Tx, col, el, icon, row, spacer,
    text, text_input,
};

use crate::ui::{Numeric, Studio, Tone};
use crate::ui_theme::{CONTROL_H, Elevation, FIELD_H, Pal, R_CONTROL, ty};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A solid ink button: the one committing action on a surface.
    Primary,
    Secondary,
    Quiet,
    Danger,
}

struct Look {
    fill: Color,
    ink: Color,
    line: Color,
    hover: Color,
    press: Color,
}

fn look(p: Pal, kind: Kind, enabled: bool) -> Look {
    let l = match kind {
        Kind::Primary => Look {
            fill: p.action,
            ink: p.action_ink,
            line: Color::TRANSPARENT,
            hover: p.action_hover,
            press: p.action_press,
        },
        Kind::Secondary => Look {
            fill: p.tint,
            ink: p.ink,
            line: Color::TRANSPARENT,
            hover: p.hover,
            press: p.press,
        },
        Kind::Quiet => Look {
            fill: Color::TRANSPARENT,
            ink: p.ink,
            line: Color::TRANSPARENT,
            hover: p.hover,
            press: p.press,
        },
        Kind::Danger => Look {
            fill: Color::TRANSPARENT,
            ink: p.bad,
            line: p.bad.alpha(0.45),
            hover: p.bad.alpha(0.10),
            press: p.bad.alpha(0.16),
        },
    };
    if enabled {
        return l;
    }
    // Disabled controls keep their shape in muted ink, so they read as unavailable on dark
    // without fading the label past legibility.
    let filled = matches!(kind, Kind::Primary | Kind::Secondary);
    Look {
        fill: if filled { p.tint } else { Color::TRANSPARENT },
        ink: p.ink_off,
        line: if kind == Kind::Danger {
            p.rule
        } else {
            Color::TRANSPARENT
        },
        ..l
    }
}

/// Pointer and keyboard feedback shared by pressable rows.
pub(crate) fn pressable(b: El, p: Pal) -> El {
    b.focusable(true)
        .focus_ring(2., 0., p.accent)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press(p.press)
}

fn wire(b: El, p: Pal, l: &Look, enabled: bool, f: impl Fn(&mut Studio, &mut Tx) + 'static) -> El {
    if enabled {
        b.focusable(true)
            .focus_ring(2.0, 2.0, p.accent)
            .hover(l.hover)
            .press(l.press)
            .cursor(Cursor::Pointer)
            .on_press_tx(f)
    } else {
        b.disabled(true).focusable(false)
    }
}

pub fn button(
    p: Pal,
    key: &str,
    label: &str,
    kind: Kind,
    enabled: bool,
    f: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    icon_text_button(p, key, None, label, kind, enabled, f)
}

/// A button with a leading 16-point icon.
pub fn icon_text_button(
    p: Pal,
    key: &str,
    glyph: Option<&'static Icon>,
    label: &str,
    kind: Kind,
    enabled: bool,
    f: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    let l = look(p, kind, enabled);
    let compact = kind == Kind::Quiet;
    let font = match kind {
        Kind::Primary => ty::BUTTON_STRONG,
        _ => ty::BUTTON,
    };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label)
        .h(CONTROL_H)
        .pl(match (glyph, compact) {
            (Some(_), _) => 10.0,
            (None, true) => 10.0,
            (None, false) => 14.0,
        })
        .pr(if compact { 10.0 } else { 14.0 })
        .gap(8.0)
        .center()
        .radius(R_CONTROL)
        .fill(l.fill)
        .border(1.0, l.line);
    if let Some(g) = glyph {
        b = b.child(icon(g, 16.0).key("icon").color(l.ink).a11y_hidden());
    }
    b = b.child(
        text(label)
            .key("text")
            .font(font)
            .color(l.ink)
            .a11y_hidden(),
    );
    wire(b, p, &l, enabled, f)
}

/// Compact checkable control for properties that stay on until switched off.
pub fn toggle_button(
    p: Pal,
    key: &str,
    label: &str,
    checked: bool,
    enabled: bool,
    change: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    let look = look(p, Kind::Secondary, enabled);
    let mut mark = el()
        .key("mark")
        .size(14., 14.)
        .center()
        .radius(4.)
        .border(1., if checked { p.ink } else { p.ink2 })
        .a11y_hidden();
    if checked {
        mark = mark.fill(p.ink).child(
            icon(&crate::ui_theme::icons::CHECK, 12.)
                .key("tick")
                .color(p.panel),
        );
    }
    let control = row()
        .key(key)
        .role("checkbox")
        .label(label)
        .checked(checked)
        .h(CONTROL_H)
        .px(8.)
        .gap(4.)
        .center()
        .min_w(0.)
        .radius(R_CONTROL)
        .fill(if checked { p.select } else { p.tint })
        .child(mark)
        .child(
            text(label)
                .font(ty::BUTTON)
                .color(look.ink)
                .min_w(0.)
                .truncate()
                .a11y_hidden(),
        );
    wire(control, p, &look, enabled, change)
}

/// A square icon-only button. `label` names it for screen readers; pair it with `.help(..)`.
pub fn icon_button(
    p: Pal,
    key: &str,
    glyph: &'static Icon,
    label: &str,
    enabled: bool,
    f: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> El {
    let l = look(p, Kind::Quiet, enabled);
    let b = row()
        .key(key)
        .role("button")
        .label(label)
        .size(CONTROL_H, CONTROL_H)
        .center()
        .radius(R_CONTROL)
        .child(icon(glyph, 16.0).key("icon").color(l.ink).a11y_hidden());
    wire(b, p, &l, enabled, f)
}

/// One step of a stepped value: what it does, and whether it can go that way now.
pub type Step = (bool, Rc<dyn Fn(&mut Studio)>);

/// A small square − or + inside a field's box. Pointer only: the field's arrow keys do the
/// same from the keyboard.
fn step_button(p: Pal, key: &str, glyph: &'static Icon, label: &str, step: Step) -> El {
    let (enabled, f) = step;
    let b = row()
        .key(key)
        .role("button")
        .label(label)
        .size(26.0, 26.0)
        .center()
        .radius(6.0)
        .tab_index(-1)
        .child(
            icon(glyph, 16.0)
                .key("glyph")
                .color(if enabled { p.ink2 } else { p.ink_off })
                .a11y_hidden(),
        );
    if enabled {
        b.hover(p.hover)
            .press(p.press)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Studio| f(s))
    } else {
        b.disabled(true)
    }
}

/// The − and + pair for a value named `label`, keyed `less` and `more`, or `{key}-less` and
/// `{key}-more` when `key` is given.
pub fn step_buttons(p: Pal, key: Option<&str>, label: &str, less: Step, more: Step) -> [El; 2] {
    let keyed = |end: &str| key.map_or_else(|| end.to_string(), |k| format!("{k}-{end}"));
    // "Decrease print density", whatever the case of the field's own label. Languages that
    // keep a noun's capital inside a sentence (German) or have no case say so in the catalogue.
    let lowercase = t!("widgets.step.lowercase_label") == "yes";
    let mut words = label.chars();
    let named = match words.next() {
        Some(first) if lowercase && !label.chars().nth(1).is_some_and(char::is_uppercase) => {
            first.to_lowercase().chain(words).collect()
        }
        _ => label.to_string(),
    };
    [
        step_button(
            p,
            &keyed("less"),
            &crate::ui_theme::icons::MINUS,
            &t!("widgets.step.decrease", name = named),
            less,
        ),
        step_button(
            p,
            &keyed("more"),
            &crate::ui_theme::icons::PLUS,
            &t!("widgets.step.increase", name = named),
            more,
        ),
    ]
}

/// The box every value sits in, typed or stepped: `FIELD_H` tall (`CONTROL_H` on an inline
/// line), the field fill and edge, the value, then its unit and any − and + steppers.
pub fn field_box(
    p: Pal,
    key: &str,
    inline: bool,
    invalid: bool,
    value: El,
    suffix: Option<&str>,
    steps: Option<[El; 2]>,
) -> El {
    let mut boxed = row()
        .key(key)
        .h(if inline { CONTROL_H } else { FIELD_H })
        .pl(12.0)
        .pr(if steps.is_some() { 5.0 } else { 12.0 })
        .gap(4.0)
        .center_y()
        .fill(p.field)
        .border(1.0, if invalid { p.bad } else { p.field_line })
        .radius(R_CONTROL)
        .hover(p.hover)
        .focus_within_ring(1.5, 0.0, p.accent)
        .child(value);
    if let Some(suffix) = suffix {
        boxed = boxed.child(
            text(suffix)
                .key("suffix")
                .font(ty::SMALL)
                .color(p.ink3)
                .a11y_hidden(),
        );
    }
    if let Some([less, more]) = steps {
        boxed = boxed.child(less).child(more);
    }
    boxed
}

/// A small label over a control, as every field has. The label is for sight; the control
/// carries its own accessible name.
pub fn labelled(p: Pal, key: &str, label: &str, control: El) -> El {
    col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(
            text(label)
                .key("label")
                .font(ty::SMALL)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(control)
}

/// A value set with − and + or the arrow keys rather than typed, in the same box as a field:
/// print density. `value` is shown in mono, with `suffix` after it.
pub fn stepper_value(
    p: Pal,
    key: &str,
    label: &str,
    value: String,
    suffix: Option<&str>,
    less: Step,
    more: Step,
) -> El {
    let (down, up) = (less.clone(), more.clone());
    let enabled = less.0 || more.0;
    let shown = match suffix {
        Some(s) => format!("{value} {s}"),
        None => value.clone(),
    };
    let reading = text(value)
        .key("value")
        .font(ty::MONO)
        .color(if enabled { p.ink } else { p.ink2 })
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden();
    let steps = step_buttons(p, None, label, less, more);
    field_box(p, "box", false, false, reading, suffix, Some(steps))
        .key(key)
        .role("spinbutton")
        .label(label)
        .a11y_value(shown)
        .focusable(enabled)
        .on_key(move |s: &mut Studio, ev: &KeyEvent, _: &mut Tx| {
            let step = match ev.key {
                Key::Up | Key::Right => &up,
                Key::Down | Key::Left => &down,
                _ => return false,
            };
            if step.0 {
                (step.1)(s);
            }
            true
        })
}

pub struct FieldSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub access: fn(&mut Studio) -> &mut TextEdit,
    pub change: fn(&mut Studio, &mut Tx),
    pub error: Option<String>,
    pub numeric: Option<Numeric>,
    pub suffix: Option<&'static str>,
    pub placeholder: &'static str,
    /// Drawn on one control line with no label above it; the caller shows any error.
    pub inline: bool,
    document_field: bool,
}

impl FieldSpec {
    pub fn text(
        key: &'static str,
        label: &'static str,
        access: fn(&mut Studio) -> &mut TextEdit,
        change: fn(&mut Studio, &mut Tx),
    ) -> Self {
        FieldSpec {
            key,
            label,
            access,
            change,
            error: None,
            numeric: None,
            suffix: None,
            placeholder: "",
            inline: false,
            document_field: false,
        }
    }
    /// One control-height line with no visible label, for a row of actions. The label still
    /// names the field for screen readers.
    pub fn inline(mut self) -> Self {
        self.inline = true;
        self
    }
    pub fn document(mut self) -> Self {
        self.document_field = true;
        self
    }
    pub fn number(mut self, which: Numeric, suffix: Option<&'static str>) -> Self {
        self.numeric = Some(which);
        self.suffix = suffix;
        self
    }
    pub fn error(mut self, error: Option<&String>) -> Self {
        self.error = error.cloned();
        self
    }
    /// A unit shown inside the field without arrow-key stepping.
    pub fn suffix(mut self, suffix: &'static str) -> Self {
        self.suffix = Some(suffix);
        self
    }
    pub fn placeholder(mut self, placeholder: &'static str) -> Self {
        self.placeholder = placeholder;
        self
    }
}

/// A labelled, single-line native text field bound to `edit` in state.
pub fn field(p: Pal, edit: &TextEdit, spec: FieldSpec) -> El {
    let FieldSpec {
        key,
        label,
        access,
        change,
        error,
        numeric,
        suffix,
        placeholder,
        inline,
        document_field,
    } = spec;
    let mut input = text_input(edit, ty::FIELD)
        .key(format!("field-{key}"))
        .label(label)
        .single_line()
        .on_edit(access)
        .on_input_change(change)
        .caret(p.accent, p.accent.alpha(0.24))
        .color(p.ink)
        .placeholder(placeholder, p.ink3)
        .grow(1.0)
        .min_w(0.0);
    if document_field {
        input = input.on_input_key(|s: &mut Studio, e, _| s.history_key(e));
    }
    if let Some(which) = numeric {
        input = input.on_input_key(move |s: &mut Studio, ev: &KeyEvent, _: &mut Tx| {
            if document_field && s.history_key(ev) {
                return true;
            }
            let step = if ev.mods.shift { 10 } else { 1 };
            match ev.key {
                Key::Up => {
                    s.nudge(which, step);
                    true
                }
                Key::Down => {
                    s.nudge(which, -step);
                    true
                }
                _ => false,
            }
        });
    }
    let steps = numeric.map(|which| {
        step_buttons(
            p,
            None,
            label,
            (true, Rc::new(move |s: &mut Studio| s.nudge(which, -1))),
            (true, Rc::new(move |s: &mut Studio| s.nudge(which, 1))),
        )
    });
    let boxed = field_box(
        p,
        &format!("{key}-box"),
        inline,
        error.is_some(),
        input,
        suffix,
        steps,
    )
    .cursor(Cursor::Text);
    if inline {
        return col().key(key).child(boxed);
    }
    let mut c = col()
        .key(key)
        .gap(6.0)
        .w_full()
        .child(
            text(label)
                .key("label")
                .font(ty::SMALL)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(boxed);
    if let Some(e) = error {
        c = c.child(text(e).key("error").font(ty::SMALL).color(p.bad).wrap());
    }
    c
}

/// One choice of a segmented control.
pub struct Segment {
    pub key: &'static str,
    pub label: String,
    pub selected: bool,
    pub on: Box<dyn Fn(&mut Studio)>,
}

/// A segmented control: a tinted track with the chosen segment lifted onto a sheet. The
/// selection is the raised fill and full-strength ink; keyboard focus adds an ink ring.
pub fn segmented(p: Pal, key: &str, label: &str, role: &'static str, segments: Vec<Segment>) -> El {
    segmented_sized(p, key, label, role, segments, FIELD_H)
}

/// A segmented control `height` points tall.
pub fn segmented_sized(
    p: Pal,
    key: &str,
    label: &str,
    role: &'static str,
    segments: Vec<Segment>,
    height: f32,
) -> El {
    let mut r = row()
        .key(key)
        .role(if role == "tab" {
            "tablist"
        } else {
            "radiogroup"
        })
        .label(label)
        .h(height)
        .padding(3.0)
        .gap(2.0)
        .radius(R_CONTROL + 2.0)
        .fill(p.tint)
        .focus_group()
        .focus_follows();
    for seg in segments {
        let Segment {
            key,
            label,
            selected,
            on,
        } = seg;
        let mut item = row()
            .key(key)
            .role(role)
            .label(label.clone())
            .checked(selected)
            .focus_selected(selected)
            .focusable(true)
            .focus_ring(2.0, 1.0, p.accent)
            .grow(1.0)
            .h_full()
            .px(14.0)
            .gap(6.0)
            .center()
            .radius(R_CONTROL - 1.0)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Studio| on(s))
            .child(
                text(label)
                    .key("text")
                    .font(ty::BUTTON)
                    .color(if selected { p.ink } else { p.ink2 })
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

/// Filter tabs over a hairline: quiet names, the chosen one in full ink, bolder and underlined.
/// `trailing` sits at the right end of the line.
pub fn underline_tabs(
    p: Pal,
    key: &str,
    label: &str,
    tabs: Vec<Segment>,
    trailing: Option<El>,
) -> El {
    let mut list = row()
        .key("tabs")
        .role("tablist")
        .label(label)
        .gap(22.0)
        .focus_group()
        .focus_follows();
    for tab in tabs {
        let Segment {
            key,
            label,
            selected,
            on,
        } = tab;
        let mut item = row()
            .key(key)
            .role("tab")
            .label(label.clone())
            .checked(selected)
            .focus_selected(selected)
            .focusable(true)
            .focus_ring(2.0, 3.0, p.accent)
            .pt(10.0)
            .pb(12.0)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Studio| on(s))
            .child(
                text(label)
                    .key("text")
                    .font(if selected { ty::TAB_ON } else { ty::TAB })
                    .color(if selected { p.ink } else { p.ink2 })
                    .group_color(p.ink)
                    .a11y_hidden(),
            )
            .hover_group();
        if selected {
            item = item.border_sides([0.0, 0.0, 2.0, 0.0], p.ink);
        }
        list = list.child(item);
    }
    let mut line = row()
        .key(key)
        .w_full()
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], p.rule)
        .child(list)
        .child(spacer());
    if let Some(t) = trailing {
        line = line.child(t);
    }
    line
}

/// A page's head: its title in big Barlow with a quiet count or note beside it, and the
/// page's actions at the right, all on one baseline. Narrow pages stack the actions under it.
pub fn page_head(p: Pal, compact: bool, title: El, note: Option<String>, actions: Vec<El>) -> El {
    page_head_with(p, compact, false, title, note, actions)
}

/// [`page_head`] for a title that may run long, such as a project's name: the title wraps to
/// two lines and the note sits under it, whole, rather than both being cut short.
pub fn page_head_with(
    p: Pal,
    compact: bool,
    stacked: bool,
    title: El,
    note: Option<String>,
    actions: Vec<El>,
) -> El {
    let mut buttons = row().key("actions").gap(8.0).center_y().pb(2.0);
    for a in actions {
        buttons = buttons.child(a);
    }
    if stacked {
        let mut titles = col()
            .key("titles")
            .grow(1.0)
            .min_w(0.0)
            .gap(8.0)
            .child(title.wrap().max_lines(2));
        if let Some(n) = note {
            titles = titles.child(text(n).key("count").font(ty::LEDE).color(p.ink2).wrap());
        }
        return if compact {
            col()
                .key("compact-header")
                .w_full()
                .gap(12.0)
                .child(titles)
                .child(buttons)
        } else {
            row()
                .key("header")
                .w_full()
                .items_start()
                .gap(24.0)
                .child(titles)
                .child(buttons.pt(10.0))
        };
    }
    let mut titles = row()
        .key("titles")
        .grow(1.0)
        .min_w(0.0)
        .gap(16.0)
        .items_end()
        .child(title);
    if let Some(n) = note {
        titles = titles.child(
            text(n)
                .key("count")
                .font(ty::LEDE)
                .color(p.ink2)
                .pb(if compact { 2.0 } else { 7.0 })
                .shrink()
                .min_w(0.0)
                // A long translation takes a second line before it's cut short.
                .wrap()
                .max_lines(2),
        );
    }
    if compact {
        col()
            .key("compact-header")
            .w_full()
            .gap(12.0)
            .child(titles)
            .child(buttons)
    } else {
        // When a translated title and its actions can't share a line, the actions move under
        // the title rather than cutting it short.
        row()
            .key("header")
            .w_full()
            .items_end()
            .flex_wrap()
            .gap(16.0)
            .child(titles)
            .child(buttons)
    }
}

/// Roughly how wide `words` set at `em` (a Latin letter's average advance, in points) run, with
/// CJK characters a full em each. For choosing a layout before text is measured, such as
/// whether a page head's actions fit beside a translated title.
pub fn rough_width(words: &str, em: f32) -> f32 {
    words
        .chars()
        .map(|c| if c.len_utf8() >= 3 { 2.0 * em } else { em })
        .sum()
}

/// A page title: the big Barlow heading, or a smaller one on narrow pages. The interface's own
/// titles are short in every language, so they are never cut short; a page head moves its
/// note and actions instead.
pub fn page_title(p: Pal, words: &str, compact: bool) -> El {
    text(words)
        .key("title")
        .role("heading")
        // A narrow page still leads with a clear title, a step under the hero size.
        .font(if compact { ty::PAGE_TITLE } else { ty::HERO })
        .color(p.ink)
}

/// [`page_title`] for a name someone typed, such as a project's, which may be long: it gives
/// way to the page's actions, cut short with an ellipsis.
pub fn name_title(p: Pal, words: &str, compact: bool) -> El {
    page_title(p, words, compact).shrink().min_w(0.0).truncate()
}

/// A material chip: a round swatch of the stock or ribbon colour beside its name. The chosen
/// chip gets a full-ink outline and full-ink, medium-weight text.
pub fn swatch(
    p: Pal,
    key: &str,
    name: &str,
    chip: Color,
    selected: bool,
    on: impl Fn(&mut Studio) + 'static,
) -> El {
    let c = row()
        .key(key)
        .role("radio")
        .label(name)
        .checked(selected)
        .focus_selected(selected)
        .focusable(true)
        .focus_ring(2.0, 2.0, p.accent)
        .h(34.0)
        .pl(8.0)
        .pr(12.0)
        .gap(8.0)
        .center_y()
        .radius(17.0)
        .cursor(Cursor::Pointer)
        .on_press(on)
        .child(
            el().key("chip")
                .size(18.0, 18.0)
                .radius(9.0)
                .fill(chip)
                .border(1.0, p.chip_line)
                .a11y_hidden(),
        )
        .child(
            text(name)
                .key("name")
                .font(if selected { ty::BUTTON } else { ty::CHOICE })
                .color(if selected { p.ink } else { p.ink2 })
                .a11y_hidden(),
        );
    if selected {
        c.border(1.5, p.ink)
    } else {
        c.border(1.0, p.rule).hover(p.hover).press(p.press)
    }
}

pub fn stock_swatches(
    p: Pal,
    variant: &peelwell::Variant,
    key: impl Fn(peelwell::Stock) -> String,
) -> Vec<El> {
    peelwell::Stock::ALL
        .into_iter()
        .map(|stock| {
            swatch(
                p,
                &key(stock),
                crate::ui::stock_name(stock),
                crate::ui_theme::stock_chip(stock),
                variant.stock_product.is_none() && variant.stock == stock,
                move |s| s.set_stock(stock),
            )
        })
        .collect()
}

pub fn ribbon_swatches(
    p: Pal,
    variant: &peelwell::Variant,
    key: impl Fn(peelwell::Ribbon) -> String,
) -> Vec<El> {
    peelwell::Ribbon::ALL
        .into_iter()
        .filter(|r| r.classic())
        .map(|ribbon| {
            swatch(
                p,
                &key(ribbon),
                crate::ui::ribbon_name(ribbon),
                crate::ui_theme::ribbon_chip(ribbon),
                variant.ribbon == ribbon,
                move |s| s.set_ribbon(ribbon),
            )
        })
        .collect()
}

pub fn swatch_row(key: &str, label: &str, swatches: Vec<El>) -> El {
    let mut r = row()
        .key(key)
        .role("radiogroup")
        .label(label)
        .gap(8.0)
        .flex_wrap()
        .focus_group()
        .focus_follows();
    for s in swatches {
        r = r.child(s);
    }
    r
}

/// A group whose edits land somewhere specific: a small-caps title, then one line naming
/// what the fields change ("Every variant", "Fig only"), with an optional trailing action.
pub fn scoped_section(
    p: Pal,
    key: &str,
    title: &str,
    scope: &str,
    trailing: Option<El>,
    body: Vec<El>,
) -> El {
    let mut head = row().key("head").w_full().gap(8.0).center_y().child(
        col()
            .key("titles")
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(overline(p, "title", title).truncate())
            .child(
                text(scope)
                    .key("scope")
                    .font(ty::SMALL)
                    .color(p.ink3)
                    .truncate(),
            ),
    );
    if let Some(t) = trailing {
        head = head.child(t);
    }
    let mut c = col()
        .key(key)
        .role("group")
        .label(t!("widgets.section.label", title = title, scope = scope))
        .w_full()
        .gap(14.0)
        .child(head);
    for b in body {
        c = c.child(b);
    }
    c
}

pub fn hairline(p: Pal, key: &str) -> El {
    el().key(key).w_full().h(1.0).fill(p.rule).a11y_hidden()
}

/// A small-caps label: Barlow, tracked, in capitals. Screen readers get the authored text.
pub fn overline(p: Pal, key: &str, label: &str) -> El {
    text(label)
        .key(key)
        .font(ty::OVERLINE)
        .text_case(TextCase::Uppercase)
        .color(p.ink2)
}

/// A floating sheet on the desk.
pub(crate) fn sheet(key: &str, p: Pal) -> El {
    col()
        .key(key)
        .fill(p.panel)
        .radius(crate::ui_theme::R_PANEL)
        .float()
}

pub(crate) fn search_box(
    p: Pal,
    key: &str,
    edit: &TextEdit,
    label: &str,
    placeholder: &str,
    access: fn(&mut Studio) -> &mut TextEdit,
) -> El {
    row()
        .key(format!("{key}-box"))
        .w_full()
        .h(FIELD_H)
        .px(12.0)
        .center_y()
        .gap(8.0)
        .fill(p.field)
        .border(1.0, p.field_line)
        .radius(R_CONTROL)
        .cursor(Cursor::Text)
        .focus_within_ring(1.5, 0.0, p.accent)
        .child(
            icon(&crate::ui_theme::icons::SEARCH, 16.0)
                .key("icon")
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(
            text_input(edit, ty::FIELD)
                .key(key)
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .label(label)
                .placeholder(placeholder, p.ink3)
                .color(p.ink)
                .caret(p.accent, p.accent.alpha(0.24))
                .on_edit(access),
        )
}

pub(crate) fn progress_bar(p: Pal, key: &str, done: u64, total: u64) -> El {
    let share = if total == 0 {
        0.0
    } else {
        (done as f32 / total as f32).clamp(0.0, 1.0)
    };
    let mut bar = row()
        .key(key)
        .w_full()
        .h(3.0)
        .radius(2.0)
        .fill(p.rule)
        .a11y_hidden();
    if share > 0.0 {
        bar = bar.child(
            el().key("done")
                .w_frac(share)
                .h_full()
                .radius(2.0)
                .fill(p.ok),
        );
    }
    bar
}

pub(crate) fn tone_colors(p: Pal, tone: Tone) -> (Color, Color) {
    match tone {
        Tone::Good => (p.ok, p.ok_wash),
        Tone::Warn => (p.warn, p.warn_wash),
        Tone::Bad => (p.bad, p.bad_wash),
        Tone::Info => (p.ink2, p.tint),
    }
}

pub(crate) fn caption(p: Pal, key: &str, value: impl Into<String>) -> El {
    text(value).key(key).font(ty::META).color(p.ink2).wrap()
}
