use super::*;
use crate::ui::CalibrationPage;
use peelwell::KnockoutSpread;

pub(super) fn body(s: &Studio, p: Pal) -> El {
    let tab = s.calibration_page;
    let pages = [
        (
            "quality-compare",
            t!("quality.compare"),
            CalibrationPage::Compare,
        ),
        (
            "quality-record",
            t!("quality.record"),
            CalibrationPage::Record,
        ),
        (
            "quality-profile",
            t!("quality.profile"),
            CalibrationPage::Profile,
        ),
    ];
    let tabs = segmented(
        p,
        "calibration-pages",
        t!("press.printer.calibration"),
        "tab",
        pages
            .into_iter()
            .map(|(key, label, page)| Segment {
                key,
                label: label.into(),
                selected: tab == page,
                on: Box::new(move |s| {
                    s.calibration_page = page;
                    s.profile_feedback.clear();
                }),
            })
            .collect(),
    );
    let (model, stock, ribbon) = if tab == CalibrationPage::Compare {
        let v = &s.project.variants[s.selected];
        (s.project.master.printer_name(), v.stock, v.ribbon)
    } else {
        let (stock, ribbon) = s.material();
        (s.job_model().name, stock, ribbon)
    };
    let mut panel = col()
        .key("quality-panel")
        .w_full()
        .gap(16.0)
        .child(
            text(t!(
                "calibration.heading",
                model = model,
                stock = stock_name(stock),
                ribbon = crate::ui::ribbon_in_sentence(ribbon)
            ))
            .font(ty::BODY_BOLD)
            .color(p.ink)
            .wrap(),
        )
        .child(tabs)
        .child(match tab {
            CalibrationPage::Profile => profile_form(s, p),
            CalibrationPage::Record => record(s, p),
            CalibrationPage::Compare => comparison(s, p),
        });
    if !s.profile_feedback.is_empty() {
        panel = panel.child(
            text(s.profile_feedback.clone())
                .key("profile-result")
                .role("status")
                .font(ty::SMALL)
                .color(p.ink)
                .wrap(),
        );
    }
    panel
}

fn comparison(s: &Studio, p: Pal) -> El {
    let ready = s.path.is_some() && !s.dirty() && s.job.is_none();
    let Some(model) = s.project.master.printer_model() else {
        return text(t!("refine.no_printer")).color(p.warn).wrap();
    };
    let hint = |s| text(s).font(ty::SMALL).color(p.ink2).wrap();
    let mut section = col()
        .key("quality-comparison")
        .gap(12.0)
        .w_full()
        .child(
            text(t!(
                "quality.series",
                min = model.density_min,
                max = model.density_max
            ))
            .font(ty::BODY_BOLD)
            .color(p.ink)
            .wrap(),
        )
        .child(hint(t!("quality.compare_hint")))
        .child(
            text(t!("quality.read_key"))
                .font(ty::BODY_BOLD)
                .color(p.ink),
        )
        .child(hint(t!("quality.inspect")))
        .child(hint(t!("quality.choose")))
        .child(button(
            p,
            "density-chart",
            t!("quality.create"),
            Kind::Primary,
            ready,
            |s, _| s.open_density_chart(),
        ));
    if !ready {
        section = section.child(hint(t!("workflow.calibration.save_before_chart")));
    }
    section
}

fn record(s: &Studio, p: Pal) -> El {
    let hint = |s| text(s).font(ty::SMALL).color(p.ink2).wrap();
    let text_field = |edit, key, label, access| {
        field(p, edit, FieldSpec::text(key, label, access, |_, _| {}))
            .grow(1.0)
            .min_w(0.0)
    };
    let widths = |i, key, label, access| text_field(&s.f.quality_widths[i], key, label, access);
    let spread = [
        ("reading-none", "0", KnockoutSpread::None),
        ("reading-x", "X", KnockoutSpread::X),
        ("reading-y", "Y", KnockoutSpread::Y),
        ("reading-xy", "XY", KnockoutSpread::Xy),
    ];
    let mut form = col()
        .key("quality-reading")
        .w_full()
        .gap(12.0)
        .child(hint(t!("quality.read_hint")))
        .child(text_field(
            &s.f.quality_density,
            "reading-density",
            t!("quality.best_density"),
            |s| &mut s.f.quality_density,
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(widths(0, "reading-x-ink", t!("quality.x_ink"), |s| {
                    &mut s.f.quality_widths[0]
                }))
                .child(widths(1, "reading-x-gap", t!("quality.x_gap"), |s| {
                    &mut s.f.quality_widths[1]
                })),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(widths(2, "reading-y-ink", t!("quality.y_ink"), |s| {
                    &mut s.f.quality_widths[2]
                }))
                .child(widths(3, "reading-y-gap", t!("quality.y_gap"), |s| {
                    &mut s.f.quality_widths[3]
                })),
        )
        .child(
            col()
                .gap(4.0)
                .child(hint(t!("quality.best_spread")))
                .child(segmented(
                    p,
                    "reading-spread",
                    t!("quality.best_spread"),
                    "radio",
                    spread
                        .into_iter()
                        .map(|(key, label, value)| Segment {
                            key,
                            label: label.into(),
                            selected: s.quality_spread == Some(value),
                            on: Box::new(move |s| s.quality_spread = Some(value)),
                        })
                        .collect(),
                )),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(text_field(
                    &s.f.quality_stock,
                    "reading-stock",
                    t!("quality.stock"),
                    |s| &mut s.f.quality_stock,
                ))
                .child(text_field(
                    &s.f.quality_ribbon,
                    "reading-ribbon",
                    t!("quality.ribbon"),
                    |s| &mut s.f.quality_ribbon,
                )),
        )
        .child(button(
            p,
            "save-reading",
            t!("quality.save"),
            Kind::Primary,
            true,
            |s, _| s.save_media_profile(),
        ));
    if let Some(m) = s
        .saved_profile
        .as_ref()
        .and_then(|p| p.measurement.as_ref())
    {
        form = form.child(
            text(t!(
                "quality.last_read",
                date = m.date,
                mode = crate::i18n::names::print_mode(m.mode)
            ))
            .font(ty::SMALL)
            .color(p.ink2),
        );
    }
    form
}

fn profile_form(s: &Studio, p: Pal) -> El {
    let x = FieldSpec::text(
        "offset-x",
        t!("calibration.offset_x"),
        |s| &mut s.f.offset_x,
        |_, _| {},
    )
    .suffix(t!("calibration.dots"));
    let y = FieldSpec::text(
        "offset-y",
        t!("calibration.offset_y"),
        |s| &mut s.f.offset_y,
        |_, _| {},
    )
    .suffix(t!("calibration.dots"));
    let note = FieldSpec::text(
        "profile-note",
        t!("calibration.note"),
        |s| &mut s.f.profile_note,
        |_, _| {},
    );
    let photo = swatch_photo(s, p);
    let axes = row()
        .w_full()
        .gap(8.0)
        .child(field(p, &s.f.offset_x, x).grow(1.0).min_w(0.0))
        .child(field(p, &s.f.offset_y, y).grow(1.0).min_w(0.0));
    let save = button(
        p,
        "save-profile",
        t!("calibration.save_profile"),
        Kind::Primary,
        true,
        |s, _| s.save_media_profile(),
    );
    let select = button(
        p,
        "use-profile",
        t!("calibration.use_profile"),
        Kind::Secondary,
        s.saved_profile.is_some(),
        |s, _| s.use_media_profile(),
    );
    let apply = button(
        p,
        "save-offset",
        t!("calibration.apply_offset"),
        Kind::Secondary,
        true,
        |s, _| s.apply_offset(),
    );
    let hint = |words| text(words).font(ty::SMALL).color(p.ink2).wrap();
    let form = col()
        .key("calibration-body")
        .w_full()
        .gap(12.0)
        .child(hint(t!("calibration.offset_hint")))
        .child(axes)
        .child(apply)
        .child(super::press::density_control(s, p))
        .child(field(p, &s.f.profile_note, note))
        .child(photo)
        .child(
            row()
                .key("profile-actions")
                .w_full()
                .gap(8.0)
                .child(save)
                .child(select),
        );
    let chart = button(
        p,
        "alignment-chart",
        t!("calibration.alignment_chart"),
        Kind::Secondary,
        s.path.is_some() && !s.dirty(),
        |s, _| s.alignment_chart(),
    );
    form.child(hairline(p, "chart-rule"))
        .child(chart)
        .child(hint(t!("calibration.alignment_chart_hint")))
}

/// An optional photo of the stock and ribbon, chosen with the file picker rather than typed
/// as a path: its file name and a way to clear it, or a button to choose one.
fn swatch_photo(s: &Studio, p: Pal) -> El {
    let path = s.f.profile_photo.text.trim().to_string();
    let choose = |label: &str| {
        button(p, "choose-photo", label, Kind::Secondary, true, |_, tx| {
            let options = rune::FileDialogOptions {
                title: t!("calibration.photo_dialog_title").into(),
                ..Default::default()
            }
            .filter(
                t!("calibration.photo_filter"),
                &peelwell::image_prep::EXTENSIONS,
            );
            tx.open_file(options, |s: &mut Studio, result, _| match result {
                Ok(Some(path)) => {
                    s.f.profile_photo = rune::TextEdit::new(path.to_string_lossy());
                }
                Ok(None) => {}
                Err(e) => s.say(Tone::Bad, t!("calibration.picker_failed", error = e)),
            });
        })
    };
    let mut line = row().key("photo-row").w_full().gap(8.0).center_y();
    if path.is_empty() {
        line = line.child(choose(t!("calibration.choose_photo")));
    } else {
        let name = std::path::Path::new(&path)
            .file_name()
            .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        line = line
            .child(
                text(name)
                    .key("photo-name")
                    .font(ty::BODY)
                    .color(p.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate()
                    .help(path.clone()),
            )
            .child(choose(t!("calibration.replace_photo")))
            .child(button(
                p,
                "clear-photo",
                t!("common.remove"),
                Kind::Quiet,
                true,
                |s, _| {
                    s.f.profile_photo = rune::TextEdit::new("");
                },
            ));
    }
    col()
        .key("profile-photo")
        .w_full()
        .gap(6.0)
        .child(
            text(t!("calibration.photo"))
                .key("label")
                .font(ty::SMALL)
                .color(p.ink2),
        )
        .child(line)
}
