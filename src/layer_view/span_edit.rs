//! Rune tracks the three inline marks through typing, paste and selection. Size and numeric
//! weight live in the label format and follow the same character edits.
use super::*;
use peelwell::rich_text;
use rune::{Mark, MarkRange};

pub(crate) fn editor(kind: &LayerKind) -> TextEdit {
    let LayerKind::Text {
        value,
        spans,
        bold,
        weight,
        italic,
        underline,
        ..
    } = kind
    else {
        return TextEdit::default();
    };
    let styles = rich_text::styles(value.chars().count(), spans);
    let mut marks = Vec::new();
    for ((start, c), s) in value.char_indices().zip(styles) {
        for (on, mark) in [
            (
                peelwell::is_bold(s.weight.unwrap_or(peelwell::text_weight(*bold, *weight))),
                Mark::Bold,
            ),
            (s.italic.unwrap_or(*italic), Mark::Italic),
            (s.underline.unwrap_or(*underline), Mark::Underline),
        ] {
            if on {
                marks.push(MarkRange::new(start..start + c.len_utf8(), mark));
            }
        }
    }
    TextEdit::from_parts(value, marks, Vec::new())
        .allow_marks([Mark::Bold, Mark::Italic, Mark::Underline])
        .allow_blocks([])
}

pub(crate) fn save(kind: &mut LayerKind, edit: &TextEdit) {
    let LayerKind::Text {
        value,
        spans,
        bold,
        weight,
        italic,
        underline,
        ..
    } = kind
    else {
        return;
    };
    let caret = edit.text[..edit.focus].chars().count();
    let mut styles = rich_text::rebase(value, &edit.text, spans, Some(caret));
    let mut marks = vec![[false; 3]; styles.len()];
    let bytes: Vec<_> = edit
        .text
        .char_indices()
        .map(|(i, _)| i)
        .chain([edit.text.len()])
        .collect();
    for range in edit.marks() {
        let index = match range.mark {
            Mark::Bold => 0,
            Mark::Italic => 1,
            Mark::Underline => 2,
            _ => continue,
        };
        let start = bytes.partition_point(|b| *b < range.start);
        let end = bytes.partition_point(|b| *b < range.end);
        for m in &mut marks[start..end] {
            m[index] = true;
        }
    }
    let base = peelwell::text_weight(*bold, *weight);
    for (s, [b, i, u]) in styles.iter_mut().zip(marks) {
        if b != (peelwell::is_bold(s.weight.unwrap_or(base))) {
            s.weight = (b != (peelwell::is_bold(base))).then_some(if b { 700 } else { 400 });
        }
        if i != s.italic.unwrap_or(*italic) {
            s.italic = (i != *italic).then_some(i);
        }
        if u != s.underline.unwrap_or(*underline) {
            s.underline = (u != *underline).then_some(u);
        }
    }
    *spans = rich_text::compact(&styles);
    value.clone_from(&edit.text);
}

fn inline_source(s: &Studio) -> bool {
    s.canvas.inline.is_some() && !s.properties.fields[Value.index()].focused
}
fn source(s: &Studio) -> &TextEdit {
    if inline_source(s) {
        &s.canvas.text
    } else {
        &s.properties.fields[Value.index()]
    }
}
pub(crate) fn shortcut(s: &mut Studio, e: &rune::KeyEvent) -> bool {
    for (key, mark) in [
        ('b', Mark::Bold),
        ('i', Mark::Italic),
        ('u', Mark::Underline),
    ] {
        if e.is_command(key) {
            apply_mark(s, mark);
            return true;
        }
    }
    false
}

fn apply_mark(s: &mut Studio, mark: Mark) {
    let inline = inline_source(s);
    if let Some(i) = s.layer_index() {
        let layer = &mut s.project.master.layers[i];
        if layer.locked {
            return;
        }
        let edit = if inline {
            &mut s.canvas.text
        } else {
            &mut s.properties.fields[Value.index()]
        };
        if edit.text.chars().count() > layer_limits::MAX_TEXT_CHARS {
            return;
        }
        edit.toggle_mark(mark);
        save(&mut layer.kind, edit);
        if inline {
            s.sync_layer_fields();
        } else {
            s.canvas.inline = None;
        }
        s.touch();
    }
}

fn resize(s: &mut Studio, steps: f32) {
    let Some(i) = s.layer_index() else {
        return;
    };
    let edit = source(s);
    let (a, b) = edit.range();
    let selection = edit.text[..a].chars().count()..edit.text[..b].chars().count();
    let layer = &mut s.project.master.layers[i];
    if layer.locked {
        return;
    }
    let LayerKind::Text {
        value,
        spans,
        font_size,
        ..
    } = &mut layer.kind
    else {
        return;
    };
    let mut styles = rich_text::styles(value.chars().count(), spans);
    let Some(selected) = styles.get_mut(selection) else {
        return;
    };
    for style in selected {
        let size = (style.font_size.unwrap_or(*font_size)
            + peelwell::units::points_to_dots(steps, f32::from(s.project.master.dpi)))
        .clamp(
            *layer_limits::EDITABLE_FONT_SIZE.start(),
            *layer_limits::EDITABLE_FONT_SIZE.end(),
        );
        style.font_size = ((size - *font_size).abs() > 0.001).then_some(size);
    }
    *spans = rich_text::compact(&styles);
    s.touch();
}

pub(super) fn controls(s: &Studio) -> El {
    let edit = source(s);
    let (a, b) = edit.range();
    if a == b {
        return text(t!("span.hint"))
            .font(ty::SMALL)
            .color(pal().ink3)
            .wrap();
    }
    let mut marks = row().gap(8.).w_full();
    for (key, title, mark) in [
        ("span-bold", t!("span.bold"), Mark::Bold),
        ("span-italic", t!("span.italic"), Mark::Italic),
        ("span-underline", t!("span.underline"), Mark::Underline),
    ] {
        let on = edit
            .marks()
            .iter()
            .any(|r| r.start <= a && r.end >= b && r.mark == mark);
        marks = marks.child(
            crate::ui_widgets::toggle_button(pal(), key, title, on, true, move |s, _| {
                apply_mark(s, mark.clone())
            })
            .preserve_focus_on_press(true)
            .grow(1.),
        );
    }
    col()
        .key("span-controls")
        .w_full()
        .gap(8.)
        .child(crate::ui_widgets::overline(
            pal(),
            "label",
            t!("span.selected_text"),
        ))
        .child(marks)
        .child(pair(
            action("span-smaller", t!("span.smaller"), false, |s, _| {
                resize(s, -1.)
            })
            .preserve_focus_on_press(true),
            action("span-larger", t!("span.larger"), false, |s, _| {
                resize(s, 1.)
            })
            .preserve_focus_on_press(true),
        ))
}
