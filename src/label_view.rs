//! The open design's printer and label: which printer model it is laid out for, its size from
//! the label library, and the media it prints on.
use rune::{El, col, row, text};

use crate::i18n::names;
use crate::library_view::{picker_row, scroll_list};
use crate::ui::{Numeric, Prompt, Studio, fmt_mm, unit};
use crate::ui_theme::{Pal, ty};
use crate::ui_widgets::search_box;
use crate::ui_widgets::{FieldSpec, Kind, Segment, button, field, scoped_section, segmented};
use peelwell::Media;
use peelwell::labels;
use peelwell::printers::{self, Model, Tier};

fn roll_description(roll: &labels::RollStock) -> String {
    let surface = match roll.surface {
        labels::Surface::DieCut => t!("label_size.stock.die_cut"),
        labels::Surface::Transparent => t!("label_size.stock.transparent"),
    };
    if roll.tail_mm > 0.0 {
        t!(
            "label_size.stock.cable",
            surface = surface,
            tail = roll.tail_mm,
            family = roll.family
        )
    } else {
        t!(
            "label_size.stock.regular",
            surface = surface,
            family = roll.family
        )
    }
}

fn head_words(m: &Model) -> String {
    if !m.has_geometry() {
        return names::tier(m).into();
    }
    if m.direction.sideways() {
        t!(
            "label_size.head_sideways",
            dpi = m.dpi,
            width = fmt_mm(m.head_mm()),
            unit = unit()
        )
    } else {
        t!(
            "label_size.head_top_first",
            dpi = m.dpi,
            width = fmt_mm(m.head_mm()),
            unit = unit()
        )
    }
}

fn badge(m: &Model) -> &'static str {
    match m.tier {
        Tier::Supported => t!("label_size.badge.supported"),
        Tier::Experimental => t!("label_size.badge.experimental"),
        Tier::Unsupported | Tier::Ambiguous => t!("label_size.badge.unsupported"),
    }
}

/// The inspector section: printer, label size and media for every variant.
pub fn section(s: &Studio, p: Pal) -> El {
    let m = &s.project.master;
    let busy = s.job.is_some();
    let model = m.printer_model();
    let printer = row()
        .key("printer")
        .w_full()
        .gap(10.0)
        .center_y()
        .child(
            col()
                .key("words")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(match &model {
                        Some(model) => peelwell::printers::display_name(model.name).to_string(),
                        None => t!(
                            "label_size.printer.unknown_model",
                            printer = m.printer_name()
                        ),
                    })
                    .key("name")
                    .font(ty::BODY_BOLD)
                    .color(p.ink)
                    .truncate(),
                )
                .child(
                    text(model.as_ref().map_or_else(
                        || t!("label_size.printer.unknown_limits").to_string(),
                        |model| {
                            t!(
                                "label_size.printer.detail",
                                head = head_words(model),
                                support = badge(model)
                            )
                        },
                    ))
                    .key("detail")
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .wrap(),
                ),
        )
        .child(
            button(
                p,
                "change-printer",
                t!("label_size.printer.change"),
                Kind::Secondary,
                !busy,
                |s, _| {
                    s.f.model_query = rune::TextEdit::new("");
                    s.prompt = Some(Prompt::ChooseModel);
                },
            )
            .label(t!("label_size.printer.change_label"))
            .help(t!("label_size.printer.change_help")),
        );
    // The unit goes in the labels so two fields fit side by side in the inspector.
    let (width_label, height_label) = (t!("label_size.width"), t!("label_size.height"));
    let size = row().key("size").w_full().gap(8.0).center_y().child(
        row()
            .key("fields")
            .grow(1.0)
            .min_w(0.0)
            .gap(10.0)
            .child(
                field(
                    p,
                    &s.f.width,
                    FieldSpec::text(
                        "width",
                        width_label,
                        |s| &mut s.f.width,
                        Studio::apply_width,
                    )
                    .document()
                    .number(Numeric::Width, Some(unit()))
                    .error(s.errors.width.as_ref()),
                )
                .grow(1.0)
                .min_w(0.0),
            )
            .child(
                field(
                    p,
                    &s.f.height,
                    FieldSpec::text(
                        "height",
                        height_label,
                        |s| &mut s.f.height,
                        Studio::apply_height,
                    )
                    .document()
                    .number(Numeric::Height, Some(unit()))
                    .error(s.errors.height.as_ref()),
                )
                .grow(1.0)
                .min_w(0.0),
            ),
    );
    let sizes = col()
        .key("size-actions")
        .w_full()
        .gap(8.0)
        .child(
            text(match &model {
                Some(model) => {
                    let (across, along) = labels::roll_size(model, m.width_mm, m.height_mm);
                    t!(
                        "label_size.roll",
                        across = fmt_mm(across),
                        along = fmt_mm(along),
                        unit = unit()
                    )
                }
                None => String::new(),
            })
            .key("roll")
            .font(ty::SMALL)
            .color(p.ink2)
            .w_full()
            .wrap(),
        )
        .child(
            row().key("size-buttons").child(
                button(
                    p,
                    "label-sizes",
                    t!("label_size.sizes_button"),
                    Kind::Secondary,
                    !busy,
                    |s, _| {
                        s.prompt = Some(Prompt::ChooseLabel);
                    },
                )
                .help(t!("label_size.sizes_help")),
            ),
        );
    let offered = model
        .as_ref()
        .map_or_else(|| vec![Media::Gap], |m| m.media());
    let unsupported = !offered.contains(&m.media());
    let media = if s.experimental() && offered.len() > 1 {
        let segments = offered
            .into_iter()
            .map(|media| Segment {
                key: match media {
                    Media::Gap => "media-gap",
                    Media::BlackMark => "media-mark",
                    Media::Continuous => "media-continuous",
                    Media::Transparent => "media-clear",
                },
                label: match media {
                    Media::Gap => t!("label_size.media.gaps"),
                    Media::BlackMark => t!("label_size.media.mark"),
                    Media::Continuous => t!("label_size.media.tape"),
                    Media::Transparent => t!("label_size.media.clear"),
                }
                .into(),
                selected: m.media() == media,
                on: Box::new(move |s: &mut Studio| s.set_media(media)),
            })
            .collect();
        col()
            .key("media")
            .w_full()
            .gap(6.0)
            .child(
                text(t!("label_size.media.title"))
                    .key("label")
                    .font(ty::LABEL)
                    .color(p.ink2),
            )
            .child(segmented(
                p,
                "media-choice",
                t!("label_size.media.choice_label"),
                "radio",
                segments,
            ))
            .child(
                text(t!(
                    "label_size.media.experimental_note",
                    media = names::media(m.media())
                ))
                .key("note")
                .font(ty::SMALL)
                .color(p.ink3)
                .wrap(),
            )
    } else {
        col()
            .key("media")
            .w_full()
            .gap(2.0)
            .child(
                text(t!("label_size.media.title"))
                    .key("label")
                    .font(ty::LABEL)
                    .color(p.ink2),
            )
            .child(
                text(names::media(m.media()))
                    .key("value")
                    .font(ty::BODY)
                    .color(p.ink),
            )
            .child(
                text(match &model {
                    Some(model) if unsupported && offered.is_empty() => {
                        t!("label_size.media.not_taken_none", printer = model.name)
                    }
                    Some(model) if unsupported => t!(
                        "label_size.media.not_taken",
                        printer = model.name,
                        media = offered
                            .iter()
                            .map(|&x| names::media_short(x))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    Some(model) if m.media() != Media::Gap && !offered.contains(&Media::Gap) => t!(
                        "label_size.media.only",
                        printer = model.name,
                        media = names::media_short(m.media())
                    ),
                    Some(_) if m.media() != Media::Gap => t!(
                        "label_size.media.experimental_off",
                        media = names::media_short(m.media())
                    ),
                    Some(model) if offered.len() > 1 => t!(
                        "label_size.media.also_takes",
                        printer = model.name,
                        media = offered
                            .iter()
                            .filter(|&&x| x != Media::Gap)
                            .map(|&x| names::media_short(x))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    _ => String::new(),
                })
                .key("note")
                .font(ty::SMALL)
                .color(if unsupported || m.media() != Media::Gap {
                    p.warn
                } else {
                    p.ink3
                })
                .wrap(),
            )
            .child(
                if m.media() != Media::Gap && offered.contains(&Media::Gap) {
                    button(
                        p,
                        "media-to-gap",
                        t!("label_size.media.use_gap"),
                        Kind::Secondary,
                        true,
                        |s, _| s.set_media(Media::Gap),
                    )
                } else {
                    rune::el().key("media-to-gap")
                },
            )
    };
    scoped_section(
        p,
        "sec-printer",
        t!("label_size.section.title"),
        t!("label_size.section.subtitle"),
        None,
        {
            let mut rows = vec![printer, size, sizes];
            if let Some(action) = tagged_roll_action(s, p) {
                rows.push(action);
            }
            rows.push(media);
            rows
        },
    )
}

/// Choose the model the design is laid out for, with search.
pub fn model_dialog(s: &Studio, p: Pal) -> (String, Vec<El>, Vec<El>) {
    let current = s.project.master.printer_name().to_string();
    let q = s.f.model_query.text.trim().to_lowercase();
    let experimental = s.experimental();
    let all = printers::all();
    let matches: Vec<&Model> = all
        .iter()
        .filter(|m| {
            peelwell::printers::display_name(m.name)
                .to_lowercase()
                .replace('_', " ")
                .contains(&q.replace('_', " "))
        })
        .collect();
    let mut list = col()
        .key("choices")
        .role("radiogroup")
        .label(t!("label_size.model_dialog.list_label"))
        .w_full()
        .gap(2.0)
        .focus_group()
        .focus_follows();
    let mut shown = 0;
    // The design's own model leads the list, marked, so the choice starts from where it is.
    let mut printable: Vec<&&Model> = matches
        .iter()
        .filter(|m| m.printable(experimental))
        .collect();
    printable.sort_by_key(|m| m.name != current);
    for m in printable {
        let name = m.name;
        let detail = format!("{} · {}", head_words(m), badge(m));
        list = list.child(
            picker_row(
                p,
                format!("model-{}", m.name.to_lowercase()),
                &peelwell::printers::display_name(m.name),
                &detail,
                current == m.name,
                format!("{}, {detail}", peelwell::printers::display_name(m.name)),
            )
            .on_press(move |s: &mut Studio| s.set_printer_model(name)),
        );
        shown += 1;
    }
    let hidden: Vec<&&Model> = matches
        .iter()
        .filter(|m| !m.printable(experimental))
        .collect();
    if shown == 0 {
        list = list.child(
            text(if q.is_empty() {
                t!("label_size.model_dialog.none_available")
            } else {
                t!("label_size.model_dialog.no_match")
            })
            .key("no-match")
            .px(10.0)
            .py(8.0)
            .font(ty::SMALL)
            .color(p.ink2),
        );
    }
    let experimental_hidden = hidden
        .iter()
        .filter(|m| m.tier == Tier::Experimental)
        .count();
    let mut body = vec![
        text(t!("label_size.model_dialog.intro"))
            .key("intro")
            .font(ty::SMALL)
            .color(p.ink2)
            .wrap(),
        search_box(
            p,
            "model-query",
            &s.f.model_query,
            t!("label_size.model_dialog.search_label"),
            t!("label_size.model_dialog.search_placeholder"),
            |s| &mut s.f.model_query,
        ),
        scroll_list("choices-scroll", 300.0, list),
    ];
    let mut notes = Vec::new();
    if experimental_hidden > 0 {
        notes.push(tn!(
            "label_size.model_dialog.more_experimental",
            experimental_hidden
        ));
    }
    let unsupported = hidden.len() - experimental_hidden;
    if unsupported > 0 {
        notes.push(tn!("label_size.model_dialog.unprintable", unsupported));
    }
    if !notes.is_empty() {
        notes.push(t!("label_size.model_dialog.see_settings").into());
        body.push(
            text(notes.join(" "))
                .key("note")
                .font(ty::SMALL)
                .color(p.ink2)
                .wrap(),
        );
    }
    (
        t!("label_size.model_dialog.title").into(),
        body,
        vec![
            rune::spacer(),
            button(
                p,
                "cancel",
                t!("common.close"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            ),
        ],
    )
}

/// The label library for the design's printer: built-in sizes, then the user's own.
pub fn label_dialog(s: &Studio, p: Pal) -> (String, Vec<El>, Vec<El>) {
    let m = &s.project.master;
    let Some(model) = m.printer_model() else {
        return (
            t!("label_size.dialog.title").into(),
            vec![
                text(t!("label_size.dialog.choose_model_first"))
                    .key("body")
                    .font(ty::BODY)
                    .color(p.ink2),
            ],
            vec![
                rune::spacer(),
                button(
                    p,
                    "cancel",
                    t!("common.close"),
                    Kind::Secondary,
                    true,
                    |s, _| s.prompt = None,
                ),
            ],
        );
    };
    let (cur_across, cur_along) = labels::roll_size(&model, m.width_mm, m.height_mm);
    let same = |a: f32, b: f32| (a - cur_across).abs() < 0.05 && (b - cur_along).abs() < 0.05;
    let head = format!("{} {}", fmt_mm(model.head_mm()), unit());
    let mut list = col()
        .key("choices")
        .role("radiogroup")
        .label(t!("label_size.dialog.title"))
        .w_full()
        .gap(2.0)
        .focus_group()
        .focus_follows();
    let mut fits = 0;
    let mut too_wide = 0;
    let mut presets = labels::presets(&model, m.media());
    // The design's own size first, then the best use of the printhead: the widest rolls it
    // takes, then the shortest labels.
    presets.sort_by(|a, b| {
        let current = |p: &labels::Preset| !same(p.across_mm, p.along_mm);
        current(a)
            .cmp(&current(b))
            .then(b.across_mm.total_cmp(&a.across_mm))
            .then(a.along_mm.total_cmp(&b.along_mm))
    });
    let listed = presets.iter().any(|preset| {
        same(preset.across_mm, preset.along_mm)
            && labels::fits(&model, preset.across_mm)
            && labels::feeds(&model, preset.along_mm)
    }) || s
        .prefs
        .settings
        .labels
        .iter()
        .any(|c| same(c.across_mm, c.along_mm));
    if !listed {
        let title = labels::describe(cur_across, cur_along);
        list = list.child(picker_row(
            p,
            "preset-current".into(),
            &title,
            t!("label_size.dialog.this_design"),
            true,
            t!("label_size.dialog.current_label", size = title),
        ));
    }
    for (i, preset) in presets.iter().enumerate() {
        if !labels::fits(&model, preset.across_mm) || !labels::feeds(&model, preset.along_mm) {
            too_wide += 1;
            continue;
        }
        fits += 1;
        let (across, along) = (preset.across_mm, preset.along_mm);
        let variants: Vec<_> = labels::catalogue(&model)
            .filter(|r| {
                r.size == *preset
                    && (r.surface == labels::Surface::Transparent)
                        == (m.media() == Media::Transparent)
            })
            .map(roll_description)
            .collect();
        let detail = if variants.is_empty() {
            t!("label_size.dialog.common_roll").to_string()
        } else {
            variants.join("  /  ")
        };
        let title = labels::describe(across, along);
        list = list.child(
            picker_row(
                p,
                format!("preset-{i}"),
                &title,
                &detail,
                same(across, along),
                format!("{title}, {detail}"),
            )
            .help(&detail)
            .on_press(move |s: &mut Studio| s.apply_label_size(across, along)),
        );
    }
    let saved = &s.prefs.settings.labels;
    for (i, c) in saved.iter().enumerate() {
        let (across, along) = (c.across_mm, c.along_mm);
        let size = labels::describe(across, along);
        if !labels::fits(&model, across) || !labels::feeds(&model, along) {
            too_wide += 1;
            continue;
        }
        let detail = t!("label_size.dialog.saved", size = size);
        list = list.child(
            picker_row(
                p,
                format!("saved-{i}"),
                &c.name,
                &detail,
                same(across, along),
                format!("{}, {detail}", c.name),
            )
            .on_press(move |s: &mut Studio| s.apply_label_size(across, along)),
        );
    }
    let mut special = labels::localized_special_stock(&model).peekable();
    if special.peek().is_some() {
        list = list
            .child(
                text(t!("label_size.dialog.other_formats"))
                    .key("other-stock")
                    .font(ty::BODY_BOLD)
                    .color(p.ink)
                    .pt(16.),
            )
            .child(
                text(t!("label_size.dialog.other_formats_help"))
                    .key("other-help")
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .wrap(),
            );
        for (i, description) in special.enumerate() {
            list = list.child(
                text(description)
                    .key(format!("special-{i}"))
                    .font(ty::META)
                    .color(p.ink2)
                    .py(4.),
            );
        }
    }
    if fits == 0 && saved.is_empty() {
        list = list.child(
            text(t!("label_size.dialog.none_fits", head = head))
                .key("none")
                .px(10.0)
                .py(8.0)
                .font(ty::SMALL)
                .color(p.ink2)
                .wrap(),
        );
    }
    let mut body = vec![
        text(if too_wide > 0 {
            tn!(
                "label_size.dialog.intro_hidden",
                too_wide,
                printer = peelwell::printers::display_name(model.name),
                head = head
            )
        } else {
            t!(
                "label_size.dialog.intro",
                printer = peelwell::printers::display_name(model.name),
                head = head
            )
        })
        .key("intro")
        .font(ty::SMALL)
        .color(p.ink2)
        .wrap(),
        scroll_list("choices-scroll", 280.0, list),
    ];
    body.push(
        row()
            .key("save")
            .w_full()
            .gap(8.0)
            .items_end()
            .child(
                field(
                    p,
                    &s.f.preset_name,
                    FieldSpec::text(
                        "preset-name",
                        t!("label_size.dialog.save_as"),
                        |s| &mut s.f.preset_name,
                        |_, _| {},
                    )
                    .placeholder(t!("label_size.dialog.save_placeholder")),
                )
                .grow(1.0)
                .min_w(0.0),
            )
            .child(button(
                p,
                "save-size",
                t!("label_size.dialog.save_button"),
                Kind::Secondary,
                true,
                |s, _| s.save_label_size(),
            )),
    );
    (
        t!("label_size.dialog.title").into(),
        body,
        vec![
            rune::spacer(),
            button(
                p,
                "cancel",
                t!("common.close"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            ),
        ],
    )
}

pub fn tagged_roll_action(s: &Studio, p: Pal) -> Option<El> {
    let crate::ui::Link::Verified {
        info: Some(info), ..
    } = &s.link
    else {
        return None;
    };
    let model = s.project.master.printer_model()?;
    if info.model != model.name || info.roll_tag.is_none() {
        return None;
    }
    let roll = labels::tagged_stock(&model, info.stock_code.as_deref()?)?;
    let size = roll.size;
    let (w, h) = labels::design_size(&model, size.across_mm, size.along_mm);
    if (w, h) == (s.project.master.width_mm, s.project.master.height_mm) {
        return None;
    }
    Some(
        button(
            p,
            "use-roll-size",
            t!("label_size.roll_size.button"),
            Kind::Secondary,
            s.job.is_none(),
            move |s, _| s.apply_label_size(size.across_mm, size.along_mm),
        )
        .help(t!(
            "label_size.roll_size.help",
            size = labels::describe(w, h)
        )),
    )
}
