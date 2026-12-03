//! Code and image controls for the Design inspector: symbology, readable text, check
//! digits, QR error correction and content helpers, and how a picture becomes dots, with a
//! preview of the dots that print.
use super::theme::{self, Elevation, pal, ty};
use super::{Studio, Value, field, pair};
use crate::i18n::names;
use peelwell::image_prep::{self, BRIGHTNESS, CONTRAST, Dither, ImageSource, THRESHOLD};
use peelwell::{
    CodeKind, ImageAdjust, Layer, LayerKind, Logo, QR_HELPERS, QrContent, QrEcc, WifiSecurity,
};
use rune::{Cursor, El, FileDialogOptions, Pixels, TextEdit, Tx, col, el, row, text, text_input};
use std::cell::{Cell, RefCell};
use std::path::Path;

/// The image fields, in order.
const THRESH: usize = 0;
const BRIGHT: usize = 1;
const CONTR: usize = 2;
const GAMMA: usize = 7;
const MASK: usize = 8;
const CROP: usize = 3; // Four fields: left, top, right, bottom.
/// The inspector's own state for code and image layers.
pub struct Elements {
    /// The symbology list is open.
    pub(super) picking: bool,
    qr_fields: [TextEdit; 4],
    qr_measure: RefCell<Option<QrMeasure>>,
    image_fields: [TextEdit; 9],
    preview: Pixels,
    preview_key: Cell<u64>,
}

struct QrMeasure {
    payload: String,
    ecc: QrEcc,
    dots: Option<u32>,
}

impl Elements {
    pub fn new() -> Elements {
        Elements {
            picking: false,
            qr_measure: RefCell::default(),
            qr_fields: std::array::from_fn(|_| TextEdit::new("")),
            image_fields: std::array::from_fn(|_| TextEdit::new("")),
            preview: Pixels::new(),
            preview_key: Cell::new(0),
        }
    }
}

/// Loads the selected layer's code and image values into the inspector's fields.
pub fn sync(s: &mut Studio) {
    let layer = s.layer_index().and_then(|i| s.project.master.layers.get(i));
    let mut qr: [String; 4] = Default::default();
    let mut image: [String; 9] = Default::default();
    match layer.map(|l| &l.kind) {
        Some(LayerKind::Code {
            qr: Some(content), ..
        }) => {
            for (slot, (_, _, value)) in qr.iter_mut().zip(content.fields()) {
                *slot = value.to_string();
            }
        }
        Some(LayerKind::Image { source, .. }) => {
            let a = source.as_ref().map(|s| s.adjust).unwrap_or_default();
            image[GAMMA] = a.gamma_percent.to_string();
            image[MASK] = a.mask_threshold.to_string();
            image[THRESH] = a.threshold.to_string();
            image[BRIGHT] = a.brightness.to_string();
            image[CONTR] = a.contrast.to_string();
            for (i, v) in a.crop.iter().enumerate() {
                image[CROP + i] = v.to_string();
            }
        }
        _ => {}
    }
    for (edit, value) in s.properties.elements.qr_fields.iter_mut().zip(qr) {
        *edit = TextEdit::new(value);
    }
    for (edit, value) in s.properties.elements.image_fields.iter_mut().zip(image) {
        *edit = TextEdit::new(value);
    }
    s.properties.elements.picking = false;
}

fn selected(s: &Studio) -> Option<&Layer> {
    s.layer_index().and_then(|i| s.project.master.layers.get(i))
}

/// Runs `apply` on the selected layer as one undo step, then redraws. A change the layer
/// can't hold is undone and its reason shown.
fn change(s: &mut Studio, apply: impl FnOnce(&mut Layer) -> Result<(), String>) {
    let Some(i) = s.layer_index() else { return };
    let layer = &s.project.master.layers[i];
    if layer.locked {
        return;
    }
    let mut next = layer.clone();
    s.properties.input_error = None;
    if let Err(error) = apply(&mut next).and_then(|()| next.validate()) {
        s.properties.input_error = Some(error);
        return;
    }
    if let (
        LayerKind::Code { qr: before, .. },
        LayerKind::Code {
            qr: Some(after), ..
        },
    ) = (&layer.kind, &next.kind)
        && before.as_ref() != Some(after)
    {
        s.project.master.dynamic_fields |= after
            .fields()
            .iter()
            .any(|(_, _, v)| peelwell::fields::uses_dynamic(v));
    }
    s.project.master.layers[i] = next;
    s.touch();
}

// ---- Shared controls ------------------------------------------------------------------------

/// An error caption in the error colour.
fn problem(words: impl Into<String>) -> El {
    text(words.into())
        .role("alert")
        .font(ty::META)
        .color(pal().bad)
        .wrap()
}

/// A group: a quiet heading with its controls 8 apart.
fn group(title: &str) -> El {
    col()
        .w_full()
        .gap(8.)
        .child(crate::ui_widgets::overline(pal(), "label", title))
}

type Act = Box<dyn Fn(&mut Studio, &mut Tx)>;

/// One choice in a grid of choices.
struct Choice {
    key: String,
    label: String,
    selected: bool,
    on: Act,
}

fn choice(
    key: impl Into<String>,
    label: impl Into<String>,
    selected: bool,
    on: impl Fn(&mut Studio, &mut Tx) + 'static,
) -> Choice {
    Choice {
        key: key.into(),
        label: label.into(),
        selected,
        on: Box::new(on),
    }
}

/// A segmented choice laid out `columns` across, in the main window's segmented look: a tinted
/// track with the chosen cell lifted onto a sheet. Short rows keep empty slots, so cells line
/// up in columns.
fn choices(key: &str, label: &str, columns: usize, items: Vec<Choice>) -> El {
    let mut track = col()
        .key(key.to_string())
        .role("radiogroup")
        .label(label.to_string())
        .w_full()
        .padding(3.)
        .gap(2.)
        .radius(theme::R_CONTROL + 2.)
        .fill(pal().tint)
        .focus_group()
        .focus_follows();
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        let mut line = row().w_full().h(theme::CONTROL_H - 4.).gap(2.);
        for _ in 0..columns {
            line = match items.next() {
                Some(Choice {
                    key,
                    label,
                    selected,
                    on,
                }) => {
                    let cell = row()
                        .key(key)
                        .role("radio")
                        .label(label.clone())
                        .checked(selected)
                        .focus_selected(selected)
                        .focusable(true)
                        .focus_ring(2., 1., pal().accent)
                        .grow(1.)
                        .min_w(0.)
                        .h_full()
                        .px(2.)
                        .center()
                        .radius(theme::R_CONTROL - 1.)
                        .cursor(Cursor::Pointer)
                        .on_press_tx(move |s: &mut Studio, tx| on(s, tx))
                        .child(
                            text(label)
                                .font(if selected {
                                    ty::BUTTON_STRONG
                                } else {
                                    ty::BUTTON
                                })
                                .color(if selected { pal().ink } else { pal().ink2 })
                                .truncate()
                                .a11y_hidden(),
                        );
                    line.child(if selected {
                        cell.fill(pal().segment).raised()
                    } else {
                        cell.hover(pal().hover).press(pal().press)
                    })
                }
                None => line.child(el().grow(1.)),
            };
        }
        track = track.child(line);
    }
    track
}

/// An on/off switch in the studio's chip look.
fn toggle(key: &str, title: &str, on: bool, act: impl Fn(&mut Studio, &mut Tx) + 'static) -> El {
    crate::ui_widgets::toggle_button(pal(), key, title, on, true, act)
}

/// A labelled text field bound to one of this module's edits, in the inspector's field look.
fn edit_field(
    key: String,
    title: &str,
    unit: Option<&str>,
    edit: &TextEdit,
    bind: impl Fn(&mut Studio) -> &mut TextEdit + 'static,
    commit: impl Fn(&mut Studio) + 'static,
) -> El {
    let mut boxed = row()
        .key("box")
        .w_full()
        .h(theme::FIELD_H)
        .pl(12.)
        .pr(12.)
        .gap(4.)
        .center_y()
        .radius(theme::R_CONTROL)
        .fill(pal().field)
        .border(1., pal().field_line)
        .cursor(Cursor::Text)
        .focus_within_ring(1.5, 0., pal().accent)
        .child(
            text_input(edit, ty::FIELD)
                .key(format!("{key}-input"))
                .label(match unit {
                    Some(u) => t!("layer.field.in_unit", name = title, unit = u),
                    None => title.to_string(),
                })
                .single_line()
                .grow(1.)
                .min_w(0.)
                .color(pal().ink)
                .caret(pal().accent, pal().accent.alpha(0.22))
                .on_edit(bind)
                .on_input_key(|s: &mut Studio, event, _| s.history_key(event))
                .on_input_change(move |s: &mut Studio, _| commit(s)),
        );
    if let Some(u) = unit {
        boxed = boxed.child(text(u.to_string()).font(ty::SMALL).color(pal().ink3));
    }
    col()
        .key(key)
        .w_full()
        .min_w(0.)
        .gap(8.)
        .child(text(title.to_string()).font(ty::SMALL).color(pal().ink2))
        .child(boxed)
}

// ---- Codes ----------------------------------------------------------------------------------

/// Whether a symbology's natural box is square.
fn square(kind: CodeKind) -> bool {
    matches!(
        kind,
        CodeKind::Qr | CodeKind::DataMatrix | CodeKind::Aztec | CodeKind::Gs1DataMatrix
    )
}

/// The default box for a code on this label, as the palette's inserts use.
pub fn code_box(kind: CodeKind, label_w: f32, label_h: f32) -> (f32, f32) {
    match kind {
        CodeKind::Qr | CodeKind::DataMatrix | CodeKind::Aztec | CodeKind::Gs1DataMatrix => {
            let side = label_w.min(label_h).min(116.);
            (side, side)
        }
        CodeKind::Pdf417 => ((label_w * 0.85).min(300.), (label_h * 0.4).min(100.)),
        _ => ((label_w * 0.85).min(300.), (label_h * 0.35).min(80.)),
    }
}

/// Switches the selected code to another symbology. A value the new symbology can't hold is
/// swapped for a sample, and the box takes the new symbology's shape when that changes.
fn set_symbology(s: &mut Studio, kind: CodeKind) {
    let Some(layer) = selected(s) else { return };
    let LayerKind::Code { code, .. } = &layer.kind else {
        return;
    };
    let from = *code;
    if from == kind {
        s.properties.elements.picking = false;
        return;
    }
    let (lw, lh) = s
        .project
        .master
        .size_dots()
        .map(|(w, h)| (w as f32, h as f32))
        .unwrap_or((400., 240.));
    let variant = s.project.variants[s.selected].clone();
    let context = s
        .proof_context
        .unwrap_or_else(|| peelwell::fields::Context::now(&variant));
    let dynamic_fields = s.project.master.dynamic_fields;
    let mut replaced = false;
    change(s, |l| {
        if square(from) != square(kind) || from == CodeKind::Pdf417 || kind == CodeKind::Pdf417 {
            let (w, h) = code_box(kind, lw, lh);
            l.x = (l.x + (l.width - w) / 2.).round();
            l.y = (l.y + (l.height - h) / 2.).round();
            l.width = w;
            l.height = h;
        }
        if let LayerKind::Code {
            code,
            readable,
            check,
            qr,
            ..
        } = &mut l.kind
        {
            *code = kind;
            if kind != CodeKind::Qr {
                *qr = None;
            }
            if !kind.optional_check() {
                *check = false;
            }
            if !kind.supports_caption() {
                *readable = false;
            } else if !from.supports_caption() || kind.application_identifiers() {
                *readable = true;
            }
        }
        let payload = peelwell::layer_payload_at(&l.kind, &variant, dynamic_fields, &context)?;
        let check = matches!(l.kind, LayerKind::Code { check: true, .. });
        if peelwell::check_value(kind, &payload, check).is_err()
            && let LayerKind::Code { value, qr, .. } = &mut l.kind
        {
            *value = kind.sample().to_string();
            *qr = None;
            replaced = true;
        }
        Ok(())
    });
    s.properties.elements.picking = false;
    s.sync_layer_fields();
    if replaced {
        s.say(
            crate::ui::Tone::Warn,
            t!(
                "element.code.sample_replaced",
                code = names::code_kind(kind)
            ),
        );
    }
}

fn set_code_option(s: &mut Studio, apply: impl FnOnce(&mut bool, &mut bool, &mut QrEcc)) {
    change(s, |l| {
        if let LayerKind::Code {
            readable,
            check,
            ecc,
            ..
        } = &mut l.kind
        {
            apply(readable, check, ecc);
        }
        Ok(())
    });
}

/// Switches the QR content helper; `None` edits the payload directly.
fn set_helper(s: &mut Studio, kind: Option<&'static str>) {
    change(s, |l| {
        if let LayerKind::Code { value, qr, .. } = &mut l.kind {
            match kind {
                None => *qr = None,
                Some(k) if qr.as_ref().is_some_and(|c| c.kind() == k) => {}
                Some(k) => {
                    let mut content = QrContent::blank(k).expect("known helper");
                    // Carry the current text into helpers that hold it as it is.
                    match (&mut content, value.as_str()) {
                        (QrContent::Url { url }, v) if v.contains("://") => *url = v.to_string(),
                        (QrContent::Text { text }, v) => *text = v.to_string(),
                        _ => {}
                    }
                    if let Ok(payload) = content.payload() {
                        *value = payload;
                    }
                    *qr = Some(content);
                }
            }
        }
        Ok(())
    });
    s.sync_layer_fields();
}

fn edit_helper_field(s: &mut Studio, index: usize) {
    let text = s.properties.elements.qr_fields[index].text.clone();
    change(s, |l| {
        if let LayerKind::Code {
            value,
            qr: Some(content),
            ..
        } = &mut l.kind
        {
            let Some((key, _, _)) = content.fields().get(index).copied() else {
                return Ok(());
            };
            content.set(key, &text);
            // Keep the last complete payload readable while fields are being filled in.
            if let Ok(payload) = content.payload() {
                *value = payload;
            }
        }
        Ok(())
    });
}

fn set_wifi(s: &mut Studio, apply: impl FnOnce(&mut WifiSecurity, &mut bool)) {
    change(s, |l| {
        if let LayerKind::Code {
            value,
            qr: Some(content),
            ..
        } = &mut l.kind
        {
            if let QrContent::Wifi {
                security, hidden, ..
            } = content
            {
                apply(security, hidden);
            }
            if let Ok(payload) = content.payload() {
                *value = payload;
            }
        }
        Ok(())
    });
}

fn symbology_picker(current: CodeKind) -> El {
    let items = CodeKind::ALL
        .into_iter()
        .map(|kind| {
            choice(
                format!("code-{}", kind.key()),
                short_title(kind),
                kind == current,
                move |s, tx| {
                    set_symbology(s, kind);
                    tx.focus_when_shown("symbology-toggle", true);
                },
            )
        })
        .collect();
    choices("symbology", t!("element.code.symbology"), 3, items).on_key(
        |s: &mut Studio, event, tx| {
            if event.key != rune::Key::Escape {
                return false;
            }
            s.properties.elements.picking = false;
            tx.focus_when_shown("symbology-toggle", true);
            true
        },
    )
}

/// What a symbology takes, under its value.
fn input_hint(kind: CodeKind) -> &'static str {
    match kind {
        CodeKind::Qr | CodeKind::DataMatrix | CodeKind::Pdf417 | CodeKind::Aztec => {
            t!("element.input_hint.any_text")
        }
        CodeKind::Gs1_128 | CodeKind::Gs1DataMatrix => t!("element.input_hint.gs1"),
        CodeKind::Code128 => t!("element.input_hint.code128"),
        CodeKind::Ean13 => t!("element.input_hint.ean13"),
        CodeKind::Ean8 => t!("element.input_hint.ean8"),
        CodeKind::UpcA => t!("element.input_hint.upc_a"),
        CodeKind::UpcE => t!("element.input_hint.upc_e"),
        CodeKind::Code39 | CodeKind::Code93 => t!("element.input_hint.code39"),
        CodeKind::Itf14 => t!("element.input_hint.itf14"),
        CodeKind::Itf => t!("element.input_hint.itf"),
        CodeKind::Codabar => t!("element.input_hint.codabar"),
    }
}

/// Titles short enough for a third of the inspector.
fn short_title(kind: CodeKind) -> &'static str {
    match kind {
        CodeKind::Qr => "QR",
        CodeKind::DataMatrix => "DataMatrix",
        CodeKind::Gs1DataMatrix => "GS1 DM",
        CodeKind::Itf => "ITF",
        other => other.title(),
    }
}

/// The inspector's controls for a code layer.
pub fn code_controls(s: &Studio, l: &Layer, pane: El) -> El {
    let LayerKind::Code {
        code,
        readable,
        check,
        ecc,
        qr,
        ..
    } = &l.kind
    else {
        return pane;
    };
    let code = *code;
    let variant = &s.project.variants[s.selected];
    let context = s
        .proof_context
        .unwrap_or_else(|| peelwell::fields::Context::now(variant));
    let dynamic_fields = s.project.master.dynamic_fields;
    let trouble = s
        .proof_error
        .as_ref()
        .and_then(|_| peelwell::check_code_layer_at(l, variant, dynamic_fields, &context).err());

    // Symbology: the current one, and the list behind a quiet toggle.
    let mut kind_group = group(t!("element.code.symbology")).child(
        row()
            .w_full()
            .gap(8.)
            .center_y()
            .child(
                text(names::code_kind(code))
                    .font(ty::BODY_BOLD)
                    .color(pal().ink)
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
            )
            .child(super::action(
                "symbology-toggle",
                if s.properties.elements.picking {
                    t!("common.done")
                } else {
                    t!("element.code.change")
                },
                false,
                move |s, tx| {
                    s.properties.elements.picking = !s.properties.elements.picking;
                    if s.properties.elements.picking {
                        tx.focus_when_shown(format!("code-{}", code.key()), true);
                    }
                },
            )),
    );
    if s.properties.elements.picking {
        kind_group = kind_group.child(symbology_picker(code));
    }
    let mut pane = pane.child(kind_group);

    // Content: a QR helper's fields, or the value itself.
    let mut content = group(t!("element.content.title"));
    if code == CodeKind::Qr {
        let current = qr.as_ref().map(QrContent::kind);
        let mut items = vec![choice(
            "qr-custom",
            t!("names.qr.custom"),
            current.is_none(),
            |s, _| set_helper(s, None),
        )];
        for kind in QR_HELPERS {
            items.push(choice(
                format!("qr-{kind}"),
                names::qr_kind(kind),
                current == Some(kind),
                move |s, _| set_helper(s, Some(kind)),
            ));
        }
        content = content.child(choices("qr-helper", t!("element.qr.content"), 3, items));
    }
    match qr {
        Some(helper) => {
            for (i, (key, _, _)) in helper.fields().into_iter().enumerate() {
                content = content.child(edit_field(
                    format!("qr-field-{key}"),
                    names::qr_field(helper.kind(), key),
                    None,
                    &s.properties.elements.qr_fields[i],
                    move |s| &mut s.properties.elements.qr_fields[i],
                    move |s| edit_helper_field(s, i),
                ));
            }
            if let QrContent::Wifi {
                security, hidden, ..
            } = helper
            {
                let items = WifiSecurity::ALL
                    .into_iter()
                    .map(|sec| {
                        choice(
                            format!("wifi-{}", sec.title()),
                            names::wifi_security(sec),
                            *security == sec,
                            move |s, _| set_wifi(s, |v, _| *v = sec),
                        )
                    })
                    .collect();
                content = content
                    .child(
                        text(t!("element.wifi.security"))
                            .font(ty::SMALL)
                            .color(pal().ink2),
                    )
                    .child(choices(
                        "wifi-security",
                        t!("element.wifi.security_label"),
                        3,
                        items,
                    ))
                    .child(row().child(toggle(
                        "wifi-hidden",
                        t!("element.wifi.hidden"),
                        *hidden,
                        |s, _| set_wifi(s, |_, h| *h = !*h),
                    )));
            }
            content = content.child(crate::ui_widgets::caption(
                pal(),
                "hint",
                t!("element.qr.fields_hint"),
            ));
        }
        None => {
            content = content
                .child(field(
                    s,
                    Value,
                    if code.application_identifiers() {
                        t!("element.code.application_identifiers")
                    } else {
                        t!("element.code.value")
                    },
                ))
                .child(super::fields::controls(s))
                .child(crate::ui_widgets::caption(pal(), "hint", input_hint(code)));
        }
    }
    if dynamic_fields
        && code.is_linear()
        && peelwell::fields::templates(&l.kind)
            .into_iter()
            .any(peelwell::fields::uses_serial)
    {
        content = content.child(crate::ui_widgets::caption(
            pal(),
            "hint",
            t!("element.code.serial_hint"),
        ));
    }
    if code == CodeKind::Qr
        && let Ok(value) = peelwell::layer_payload_at(&l.kind, variant, dynamic_fields, &context)
    {
        let bytes = value.len();
        let mut measure = s.properties.elements.qr_measure.borrow_mut();
        if measure
            .as_ref()
            .is_none_or(|m| m.payload != value || m.ecc != *ecc)
        {
            let dots = peelwell::qr_minimum_dots(&value, *ecc).ok();
            *measure = Some(QrMeasure {
                payload: value,
                ecc: *ecc,
                dots,
            });
        }
        if let Some(side) = measure.as_ref().and_then(|m| m.dots) {
            content = content.child(crate::ui_widgets::caption(
                pal(),
                "hint",
                tn!("element.qr.size", bytes, side = side),
            ));
        }
    }
    if let Some(e) = &trouble {
        content = content.child(problem(e.clone()));
    }
    pane = pane.child(content);

    // Options that apply to this symbology.
    let mut options = group(t!("element.options.title"));
    let mut any = false;
    if code.supports_caption() || code.optional_check() {
        let mut line = row().gap(8.);
        if code.supports_caption() {
            line = line.child(toggle(
                "readable",
                t!("element.options.readable"),
                *readable,
                |s, _| set_code_option(s, |r, _, _| *r = !*r),
            ));
        }
        if code.optional_check() {
            line = line.child(toggle(
                "check",
                t!("element.options.check"),
                *check,
                |s, _| set_code_option(s, |_, c, _| *c = !*c),
            ));
        }
        options = options.child(line);
        any = true;
    }
    if code == CodeKind::Qr {
        let items = QrEcc::ALL
            .into_iter()
            .map(|level| {
                choice(
                    format!("ecc-{}", level.letter()),
                    t!(
                        "element.options.ecc_level",
                        letter = level.letter(),
                        percent = match level {
                            QrEcc::Low => 7,
                            QrEcc::Medium => 15,
                            QrEcc::Quartile => 25,
                            QrEcc::High => 30,
                        }
                    ),
                    *ecc == level,
                    move |s, _| set_code_option(s, |_, _, e| *e = level),
                )
            })
            .collect();
        options = options
            .child(
                text(t!("element.options.ecc"))
                    .font(ty::SMALL)
                    .color(pal().ink2),
            )
            .child(choices("ecc", t!("element.options.ecc"), 4, items));
        any = true;
    }
    if code.gs1() {
        options = options.child(crate::ui_widgets::caption(
            pal(),
            "hint",
            t!("element.options.gs1_hint"),
        ));
        any = true;
    }
    if any {
        pane = pane.child(options);
    }
    pane
}

// ---- Images ---------------------------------------------------------------------------------

/// Makes the selected image's dots again after its adjustments change. An image from before
/// sources were kept gains one made from its dots.
pub(super) fn adjust(s: &mut Studio, apply: impl FnOnce(&mut Layer, &mut ImageSource)) {
    change(s, |l| {
        let LayerKind::Image { logo, source, .. } = &mut l.kind else {
            return Ok(());
        };
        let mut next = match source.take() {
            Some(src) => src,
            None => ImageSource::from_logo(logo)?,
        };
        let mut shape = l.clone();
        apply(&mut shape, &mut next);
        next.validate()?;
        l.x = shape.x;
        l.y = shape.y;
        l.width = shape.width;
        l.height = shape.height;
        if let LayerKind::Image { source, .. } = &mut l.kind {
            *source = Some(next);
        }
        image_prep::refresh_layer(l)
    });
}

fn edit_number(s: &mut Studio, index: usize) {
    let raw = s.properties.elements.image_fields[index]
        .text
        .trim()
        .replace('−', "-");
    let Ok(n) = raw.parse::<i32>() else {
        s.properties.input_error = Some(t!("element.image.whole_number").into());
        return;
    };
    let range: std::ops::RangeInclusive<i32> = match index {
        GAMMA => {
            i32::from(*image_prep::GAMMA_PERCENT.start())
                ..=i32::from(*image_prep::GAMMA_PERCENT.end())
        }
        MASK => 1..=254,
        THRESH => i32::from(*THRESHOLD.start())..=i32::from(*THRESHOLD.end()),
        BRIGHT => i32::from(*BRIGHTNESS.start())..=i32::from(*BRIGHTNESS.end()),
        CONTR => i32::from(*CONTRAST.start())..=i32::from(*CONTRAST.end()),
        _ => 0..=4096,
    };
    if !range.contains(&n) {
        let (min, max) = (range.start(), range.end());
        s.properties.input_error = Some(match index {
            GAMMA => t!("element.range.gamma", min = min, max = max),
            MASK => t!("element.range.foreground", min = min, max = max),
            THRESH => t!("element.range.threshold", min = min, max = max),
            BRIGHT => t!("element.range.brightness", min = min, max = max),
            CONTR => t!("element.range.contrast", min = min, max = max),
            _ => t!("element.range.crop", min = min, max = max),
        });
        return;
    }
    adjust(s, |l, src| {
        let a = &mut src.adjust;
        match index {
            GAMMA => a.gamma_percent = n as u16,
            MASK => a.mask_threshold = n as u8,
            THRESH => a.threshold = n as u8,
            BRIGHT => a.brightness = n as i8,
            CONTR => a.contrast = n as i8,
            side => {
                a.crop[side - CROP] = n as u32;
                // Keep the box in the cropped picture's proportions, at the same width.
                let (w, h) = src.oriented_size();
                l.height = (l.width * h as f32 / w as f32).round().max(1.);
            }
        }
    });
}

fn open_dialog(s: &Studio, title: &str) -> FileDialogOptions {
    FileDialogOptions {
        title: title.into(),
        directory: s.path.as_deref().and_then(Path::parent).map(Path::to_owned),
        ..Default::default()
    }
    .filter(t!("element.image.filter"), &image_prep::EXTENSIONS)
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(80)
        .collect()
}

/// The part of the dots the preview shows, `[x, y, width, height]`, and its zoom: the whole
/// picture at a whole-number zoom when it fits, otherwise its centre at twice actual size, so
/// every printer dot is a crisp square either way.
fn preview_window(logo: &Logo) -> ([u32; 4], u32) {
    const W: u32 = 236;
    const H: u32 = 160;
    let fit = (W / logo.width).min(H / logo.height);
    if fit >= 1 {
        return ([0, 0, logo.width, logo.height], fit.min(4));
    }
    let (w, h) = ((W / 2).min(logo.width), (H / 2).min(logo.height));
    ([(logo.width - w) / 2, (logo.height - h) / 2, w, h], 2)
}

/// The window's dots in the current material, or black on white for print dots.
fn preview_rgba(s: &Studio, logo: &Logo, [x0, y0, w, h]: [u32; 4]) -> Vec<u8> {
    let v = &s.project.variants[s.selected];
    let (paper, ink) = if s.plain_proof() {
        ([255; 3], [0; 3])
    } else {
        (v.paper_rgb(), v.ribbon.rgb())
    };
    let mut out = Vec::with_capacity((w * h * 4) as usize);

    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let on = logo.ink(x, y);
            out.extend(if on { ink } else { paper });
            out.push(255);
        }
    }
    out
}

fn preview(s: &Studio, logo: &Logo) -> El {
    use std::hash::{Hash, Hasher};
    let (window, zoom) = preview_window(logo);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let variant = &s.project.variants[s.selected];
    (
        logo.width,
        logo.height,
        &logo.bits,
        s.plain_proof(),
        variant.paper_rgb(),
        variant.ribbon.rgb(),
    )
        .hash(&mut h);
    let key = h.finish();
    if s.properties.elements.preview_key.get() != key {
        let rgba = preview_rgba(s, logo, window);
        let pixels = if zoom == 1 {
            rgba
        } else {
            crate::ui::upscale(&rgba, window[2], window[3], zoom)
        };
        s.properties
            .elements
            .preview
            .set(window[2] * zoom, window[3] * zoom, pixels);
        s.properties.elements.preview_key.set(key);
    }
    let whole = window[2] == logo.width && window[3] == logo.height;
    col()
        .w_full()
        .gap(4.)
        .child(
            col()
                .key("image-preview")
                .w_full()
                .h((window[3] * zoom) as f32 + 16.)
                .center()
                .radius(theme::R_CONTROL)
                .fill(pal().tint)
                .child(
                    el().label(if whole {
                        t!("element.preview.whole_label", zoom = zoom)
                    } else {
                        t!("element.preview.centre_label").to_string()
                    })
                    .size((window[2] * zoom) as f32, (window[3] * zoom) as f32)
                    .pixels(&s.properties.elements.preview),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.)
                .child(
                    text(t!(
                        "element.preview.size",
                        width = logo.width,
                        height = logo.height
                    ))
                    .font(ty::MONO_SMALL)
                    .color(pal().ink2)
                    .grow(1.),
                )
                .child(
                    text(if whole {
                        format!("{zoom}×")
                    } else {
                        t!("element.preview.centre").to_string()
                    })
                    .font(ty::SMALL)
                    .color(pal().ink3),
                ),
        )
}

/// The inspector's controls for an image layer.
pub fn image_controls(s: &Studio, l: &Layer, pane: El) -> El {
    let LayerKind::Image { logo, source, .. } = &l.kind else {
        return pane;
    };
    let a = source.as_ref().map(|s| s.adjust).unwrap_or_default();
    let mut dots = group(t!("element.image.print_dots")).child(preview(s, logo));
    dots = match source {
        Some(src) => dots.child(crate::ui_widgets::caption(
            pal(),
            "hint",
            t!(
                "element.image.source_size",
                width = src.width,
                height = src.height
            ),
        )),
        None => dots.child(crate::ui_widgets::caption(
            pal(),
            "hint",
            t!("element.image.fixed_dots"),
        )),
    };
    let mut pane = pane.child(dots);

    let items = Dither::ALL
        .into_iter()
        .map(|d| {
            choice(
                format!("dither-{}", d.key()),
                names::dither(d),
                a.dither == d,
                move |s, _| adjust(s, |_, src| src.adjust.dither = d),
            )
        })
        .collect();
    let numbers = |i: usize, title: &str| {
        edit_field(
            format!("image-field-{i}"),
            title,
            None,
            &s.properties.elements.image_fields[i],
            move |s| &mut s.properties.elements.image_fields[i],
            move |s| edit_number(s, i),
        )
    };
    let invert = toggle(
        "image-invert",
        t!("element.image.invert"),
        a.invert,
        |s, _| adjust(s, |_, src| src.adjust.invert = !src.adjust.invert),
    );
    let conversion = if source.is_none() {
        // Fixed dots have no grey to dither or tone; only swapping ink and paper applies.
        group(t!("element.image.conversion")).child(row().child(invert))
    } else {
        group(t!("element.image.conversion"))
            .child(choices("dither", t!("element.image.dithering"), 2, items))
            .child(pair(
                numbers(BRIGHT, t!("element.image.brightness")),
                numbers(CONTR, t!("element.image.contrast")),
            ))
            .child(pair(
                numbers(THRESH, t!("element.image.threshold")),
                numbers(GAMMA, t!("element.image.gamma")),
            ))
            .child(
                col()
                    .w_full()
                    .gap(8.)
                    .child(
                        text(t!("element.image.ink"))
                            .font(ty::SMALL)
                            .color(pal().ink2),
                    )
                    .child(invert.w_full().h(theme::FIELD_H)),
            )
            .child(crate::ui_widgets::caption(
                pal(),
                "hint",
                match a.dither {
                    Dither::Threshold => t!("element.dither.threshold_hint"),
                    Dither::BlueNoise => t!("element.dither.blue_noise_hint"),
                    Dither::Bayer4 | Dither::Bayer8 => t!("element.dither.bayer_hint"),
                    _ => t!("element.dither.diffusion_hint"),
                },
            ))
    };
    if let Some(source) = source {
        let mut background = group(t!("element.image.background"));
        #[cfg(feature = "background-removal")]
        {
            background = background.child(crate::background_view::controls(
                s,
                crate::background_view::Panel::Inspector,
            ));
        }
        if !source.mask_png.is_empty() {
            background = background
                .child(numbers(MASK, t!("element.image.foreground_threshold")))
                .child(super::action(
                    "clear-foreground",
                    t!("element.image.restore_background"),
                    false,
                    |s, _| adjust(s, |_, src| src.restore_background()),
                ));
        }
        if cfg!(feature = "background-removal") || !source.mask_png.is_empty() {
            pane = pane.child(background);
        }
    }
    pane = pane.child(conversion);

    let orientation = group(t!("element.image.orientation"))
        .child(
            row()
                .gap(8.)
                .child(super::action(
                    "image-turn",
                    t!("element.image.rotate"),
                    false,
                    |s, _| {
                        adjust(s, |l, src| {
                            src.adjust.turns = (src.adjust.turns + 1) % 4;
                            // Swap the box about its centre so the turned picture fills it.
                            let (w, h) = (l.width, l.height);
                            l.x = (l.x + (w - h) / 2.).round();
                            l.y = (l.y + (h - w) / 2.).round();
                            l.width = h;
                            l.height = w;
                        });
                        if s.properties.input_error.is_none() {
                            s.sync_layer_fields();
                        }
                    },
                ))
                .child(toggle(
                    "image-flip-x",
                    t!("element.image.flip_x"),
                    a.flip_x,
                    |s, _| adjust(s, |_, src| src.adjust.flip_x = !src.adjust.flip_x),
                ))
                .child(toggle(
                    "image-flip-y",
                    t!("element.image.flip_y"),
                    a.flip_y,
                    |s, _| adjust(s, |_, src| src.adjust.flip_y = !src.adjust.flip_y),
                )),
        )
        .child(
            text(t!("element.crop.title"))
                .font(ty::SMALL)
                .color(pal().ink2),
        )
        .child(pair(
            numbers(CROP, t!("element.crop.left")),
            numbers(CROP + 2, t!("element.crop.right")),
        ))
        .child(pair(
            numbers(CROP + 1, t!("element.crop.top")),
            numbers(CROP + 3, t!("element.crop.bottom")),
        ));
    pane = pane.child(orientation);

    pane.child(
        row()
            .gap(8.)
            .child(super::action(
                "image-replace",
                t!("element.image.replace"),
                false,
                |s, tx| {
                    let options = open_dialog(s, t!("element.image.replace_dialog"));
                    let target = (s.generation, s.rev, s.layer_index());
                    tx.open_file(options, move |s: &mut Studio, result, _| match result {
                        Ok(Some(_)) if (s.generation, s.rev, s.layer_index()) != target => {
                            s.say(crate::ui::Tone::Warn, t!("element.image.selection_changed"))
                        }
                        Ok(Some(path)) => {
                            match ImageSource::open(&path) {
                                Ok(mut fresh) => {
                                    adjust(s, |l, src| {
                                        // Keep the conversion; the crop belonged to the old picture.
                                        fresh.adjust = ImageAdjust {
                                            crop: [0; 4],
                                            mask_threshold: 128,
                                            ..src.adjust
                                        };
                                        *src = fresh;
                                        let (w, h) = src.oriented_size();
                                        l.height = (l.width * h as f32 / w as f32).round().max(1.);
                                    });
                                    if s.properties.input_error.is_none() {
                                        s.sync_layer_fields();
                                    }
                                }
                                Err(e) => s.say(
                                    crate::ui::Tone::Bad,
                                    t!("element.image.not_used", name = stem(&path), error = e),
                                ),
                            }
                        }
                        Ok(None) => {}
                        Err(e) => s.say(crate::ui::Tone::Bad, e.to_string()),
                    });
                },
            ))
            .child(super::action(
                "image-reset",
                t!("common.reset"),
                false,
                |s, _| {
                    adjust(s, |_, src| src.adjust = ImageAdjust::default());
                    sync(s);
                },
            )),
    )
}

pub(crate) fn logo_dither(s: &Studio, mut group: El) -> El {
    let master = &s.project.master;
    if master.logo.is_none() {
        return group;
    }
    let Some(source) = master.logo_source.as_ref() else {
        return group.child(crate::ui_widgets::caption(
            pal(),
            "hint",
            t!("element.logo.fixed_dots"),
        ));
    };
    let items = Dither::ALL
        .into_iter()
        .map(|d| {
            choice(
                format!("logo-dither-{}", d.key()),
                names::dither(d),
                source.adjust.dither == d,
                move |s, _| {
                    if let Some(mut source) = s.project.master.logo_source.clone() {
                        source.adjust.dither = d;
                        match s.project.master.set_logo_source(source) {
                            Ok(()) => s.touch(),
                            Err(e) => s.say(crate::ui::Tone::Bad, e),
                        }
                    }
                },
            )
        })
        .collect();
    group = group.child(
        text(t!("element.image.dithering"))
            .font(ty::SMALL)
            .color(pal().ink2),
    );
    group.child(choices(
        "logo-dither",
        t!("element.logo.dithering"),
        2,
        items,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In English each symbology's hint reads as the library words it.
    #[test]
    fn english_input_hints_are_the_library_s() {
        for kind in CodeKind::ALL {
            assert_eq!(input_hint(kind), kind.input_hint(), "{}", kind.title());
        }
    }
}
