//! Insert variant values at the selection in a text or code layer.
use super::*;
use peelwell::fields::{Context, Counter, list_fields, resolve};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    Fields,
    NewField,
    Date,
    Serial,
}

fn open(s: &mut Studio, tx: &mut Tx) {
    let Some(v) = s.project.variants.get(s.selected) else {
        return;
    };
    let c = &v.counter;
    for (id, value) in [
        (Start, c.start.to_string()),
        (Step, c.step.to_string()),
        (Padding, c.padding.to_string()),
        (Prefix, c.prefix.clone()),
        (Suffix, c.suffix.clone()),
        (DatePattern, "%d %b %Y".to_owned()),
        (DateOffset, String::new()),
    ] {
        s.properties.fields[id.index()] = TextEdit::new(value);
    }
    s.properties.field_menu = Some(Section::Fields);
    tx.focus_when_shown("insert-field-0", true);
}

fn insert(s: &mut Studio, tx: &mut Tx, token: &str) -> bool {
    let previous = s.properties.fields[Value.index()].clone();
    s.properties.fields[Value.index()].insert(token);
    s.edit(Value);
    if s.properties.input_error.is_some() {
        s.properties.fields[Value.index()] = previous;
        return false;
    }
    s.properties.field_menu = None;
    tx.focus_when_shown(format!("value-{Value}"), true);
    true
}

fn token_button(key: &str, label: &str, token: String) -> El {
    action(key, label, false, move |s, tx| {
        insert(s, tx, &token);
    })
}

fn new_field(s: &Studio) -> El {
    let name = &s.properties.fields[NewFieldName.index()].text;
    let value = &s.properties.fields[NewFieldValue.index()].text;
    let current = &s.project.variants[s.selected].name;
    let mut form = col()
        .key("new-field-form")
        .w_full()
        .gap(8.)
        .child(field_hint(
            s,
            NewFieldName,
            t!("fields.new.name"),
            t!("fields.new.name_hint"),
        ))
        .child(field_hint(
            s,
            NewFieldValue,
            &t!("fields.new.value", variant = current),
            t!("fields.new.value_hint"),
        ));
    if name.is_empty() {
        return form.child(unavailable(
            "create-field",
            t!("fields.new.create"),
            t!("fields.new.name_required"),
        ));
    }
    let field = std::collections::BTreeMap::from([(name.clone(), value.clone())]);
    let error = peelwell::fields::validate_fields(&field).err().or_else(|| {
        s.project
            .variants
            .iter()
            .any(|v| v.fields.contains_key(name))
            .then(|| t!("fields.new.exists", name = name))
    });
    if let Some(error) = error {
        return form
            .child(text(error.clone()).font(ty::SMALL).color(pal().bad).wrap())
            .child(unavailable("create-field", t!("fields.new.create"), &error));
    }
    let name = name.clone();
    let value = value.clone();
    form = form.child(action(
        "create-field",
        t!("fields.new.create"),
        false,
        move |s, tx| {
            for (i, v) in s.project.variants.iter_mut().enumerate() {
                v.fields.insert(
                    name.clone(),
                    if i == s.selected {
                        value.clone()
                    } else {
                        String::new()
                    },
                );
            }
            if insert(s, tx, &format!("{{{name}}}")) {
                s.order_field_edits
                    .insert(name.clone(), TextEdit::new(value.clone()));
            } else {
                for v in &mut s.project.variants {
                    v.fields.remove(&name);
                }
            }
        },
    ));
    form
}

fn pending_counter(s: &Studio) -> Result<Counter, String> {
    let f = &s.properties.fields;
    let counter = Counter {
        id: s.project.variants[s.selected].counter.id.clone(),
        start: f[Start.index()]
            .text
            .trim()
            .parse()
            .map_err(|_| t!("fields.serial.start_invalid"))?,
        step: f[Step.index()]
            .text
            .trim()
            .parse()
            .map_err(|_| t!("fields.serial.step_invalid"))?,
        padding: f[Padding.index()]
            .text
            .trim()
            .parse()
            .map_err(|_| t!("fields.serial.padding_invalid"))?,
        prefix: f[Prefix.index()].text.clone(),
        suffix: f[Suffix.index()].text.clone(),
    };
    counter.validate()?;
    Ok(counter)
}

fn counter_button(s: &Studio) -> El {
    let already = peelwell::fields::uses_serial(&s.properties.fields[Value.index()].text);
    action(
        "insert-counter",
        if already {
            t!("fields.serial.apply")
        } else {
            t!("fields.serial.insert")
        },
        false,
        move |s, tx| {
            let c = match pending_counter(s) {
                Ok(c) => c,
                Err(e) => {
                    s.properties.input_error = Some(e);
                    return;
                }
            };
            let previous = std::mem::replace(&mut s.project.variants[s.selected].counter, c);
            if already {
                s.project.master.dynamic_fields = true;
                s.properties.field_menu = None;
                s.properties.input_error = None;
                s.touch();
                tx.focus_when_shown("field-menu", true);
            } else if !insert(s, tx, "{serial}") {
                s.project.variants[s.selected].counter = previous;
            }
        },
    )
}

pub(super) fn controls(s: &Studio) -> El {
    let p = pal();
    let Some(v) = s.project.variants.get(s.selected) else {
        return col();
    };
    let context = s.proof_context.unwrap_or_else(|| Context::now(v));
    let value = &s.properties.fields[Value.index()].text;
    let mut group = col().key("field-insertion").w_full().gap(8.).child(action(
        "field-menu",
        t!("fields.menu.insert"),
        s.properties.field_menu.is_some(),
        |s, tx| {
            if s.properties.field_menu.is_some() {
                s.properties.field_menu = None;
            } else {
                open(s, tx);
            }
        },
    ));
    if let Some(section) = s.properties.field_menu {
        // Which kind of field: one choice of three, not three buttons.
        let tabs = super::choices(
            "field-sections",
            t!("fields.menu.kind"),
            [
                ("fields-tab", t!("fields.menu.fields"), Section::Fields),
                ("date-tab", t!("fields.menu.date"), Section::Date),
                ("serial-tab", t!("fields.menu.serial"), Section::Serial),
            ]
            .into_iter()
            .map(|(id, label, dest)| super::Choice {
                key: id.into(),
                label: label.into(),
                selected: dest == section
                    || (dest == Section::Fields && section == Section::NewField),
                on: Box::new(move |s: &mut Studio| s.properties.field_menu = Some(dest)),
            })
            .collect(),
        );
        let mut panel = col()
            .key("field-choices")
            .w_full()
            .gap(8.)
            .on_key(|s: &mut Studio, e, tx| {
                if e.key == rune::Key::Escape {
                    s.properties.field_menu = None;
                    tx.focus("field-menu", true);
                    true
                } else {
                    false
                }
            })
            .child(tabs);
        match section {
            Section::NewField => panel = panel.child(new_field(s)),
            Section::Fields => {
                panel = panel.child(action(
                    "new-field",
                    t!("fields.menu.new"),
                    false,
                    |s, tx| {
                        s.properties.fields[NewFieldName.index()] = TextEdit::new("");
                        s.properties.fields[NewFieldValue.index()] = TextEdit::new("");
                        s.properties.field_menu = Some(Section::NewField);
                        tx.focus_when_shown(format!("value-{NewFieldName}"), true);
                    },
                ));
                for (i, name) in list_fields(&s.project.variants).into_iter().enumerate() {
                    panel = panel.child(token_button(
                        &format!("insert-field-{i}"),
                        &name,
                        format!("{{{name}}}"),
                    ));
                }
                if let Some(index) = s.layer_index()
                    && let LayerKind::Text { font_size, .. } = &s.project.master.layers[index].kind
                {
                    let size = *font_size;
                    panel = panel.child(crate::ui_widgets::overline(
                        pal(),
                        "label",
                        t!("refine.compose"),
                    ));
                    for (i, field) in list_fields(&s.project.variants)
                        .into_iter()
                        .filter(|f| f != "name")
                        .enumerate()
                    {
                        panel = panel.child(action(
                            &format!("compose-field-{i}"),
                            &format!("{{name}} / {{{field}}}"),
                            false,
                            move |s, tx| {
                                use peelwell::rich_text::{LinePart, compose_line};
                                let parts = [
                                    LinePart {
                                        field: "name".into(),
                                        font_size: size,
                                    },
                                    LinePart {
                                        field: field.clone(),
                                        font_size: (size * 0.75).max(1.),
                                    },
                                ];
                                match compose_line(&parts, "/") {
                                    Ok(composed) => {
                                        s.restyle(|kind| {
                                            if let (
                                                LayerKind::Text {
                                                    value,
                                                    spans,
                                                    align,
                                                    uniform_size,
                                                    arc,
                                                    stacked,
                                                    wrap,
                                                    ..
                                                },
                                                LayerKind::Text {
                                                    value: v,
                                                    spans: runs,
                                                    align: a,
                                                    uniform_size: u,
                                                    ..
                                                },
                                            ) = (kind, composed)
                                            {
                                                *value = v;
                                                *spans = runs;
                                                *align = a;
                                                *uniform_size = u;
                                                *arc = None;
                                                *stacked = false;
                                                *wrap = Wrap::Shrink;
                                            }
                                        });
                                        s.properties.field_menu = None;
                                        tx.focus_when_shown("field-menu", true);
                                    }
                                    Err(error) => s.properties.input_error = Some(error),
                                }
                            },
                        ));
                    }
                }
            }
            Section::Date => {
                let custom = format!(
                    "{{date{}:{}}}",
                    s.properties.fields[DateOffset.index()].text.trim(),
                    s.properties.fields[DatePattern.index()].text.trim()
                );
                panel = panel
                    .child(pair(
                        token_button("date-today", t!("fields.date.today"), "{date}".into()),
                        token_button("time-now", t!("fields.date.now"), "{time}".into()),
                    ))
                    .child(token_button(
                        "date-month",
                        t!("fields.date.day_month_year"),
                        "{date:%d %b %Y}".into(),
                    ))
                    .child(field_hint(
                        s,
                        DatePattern,
                        t!("fields.date.custom"),
                        t!("fields.date.custom_hint"),
                    ))
                    .child(field_hint(
                        s,
                        DateOffset,
                        t!("fields.date.offset"),
                        t!("fields.date.offset_hint"),
                    ));
                match resolve(&custom, v, &context) {
                    Ok(example)
                        if example != custom
                            && !s.properties.fields[DatePattern.index()]
                                .text
                                .trim()
                                .is_empty() =>
                    {
                        panel = panel.child(token_button(
                            "date-custom",
                            &t!("fields.date.insert", example = example),
                            custom,
                        ));
                    }
                    Err(e) => panel = panel.child(text(e).font(ty::SMALL).color(p.bad).wrap()),
                    _ => {
                        panel = panel.child(
                            text(t!("fields.date.enter_format"))
                                .font(ty::SMALL)
                                .color(p.ink2),
                        )
                    }
                }
            }
            Section::Serial => {
                let high = s.project.counter_high(s.selected);
                panel = panel
                    .child(
                        text(match high {
                            Some(n) => t!("fields.serial.last_reserved", number = n),
                            None => t!("fields.serial.counter_for", name = v.name),
                        })
                        .key("counter-note")
                        .wrap()
                        .font(ty::SMALL)
                        .color(p.ink2),
                    )
                    .child(pair(
                        field(s, Start, t!("fields.serial.start")),
                        field(s, Step, t!("fields.serial.step")),
                    ))
                    .child(field(s, Padding, t!("fields.serial.digits")))
                    .child(pair(
                        field(s, Prefix, t!("fields.serial.prefix")),
                        field(s, Suffix, t!("fields.serial.suffix")),
                    ))
                    .child(counter_button(s));
                if high.is_some() {
                    panel = panel.child(action(
                        "counter-new-series",
                        t!("fields.serial.new_series"),
                        false,
                        |s, _| s.open_series_choice(),
                    ));
                }
            }
        }
        group = group.child(panel);
    }
    if value.contains('{') {
        match peelwell::fields::resolve_layer(value, v, &context, &s.project.master) {
            Ok(resolved) => {
                group = group.child(
                    col()
                        .w_full()
                        .gap(4.)
                        .child(
                            text(t!("fields.preview", name = v.name))
                                .truncate()
                                .font(ty::SMALL)
                                .color(p.ink2),
                        )
                        .child(
                            text(resolved)
                                .key("resolved-value")
                                .font(ty::FIELD)
                                .color(p.ink)
                                .wrap(),
                        ),
                )
            }
            Err(e) => group = group.child(text(e).font(ty::SMALL).color(p.bad).wrap()),
        }
    }
    group
}
