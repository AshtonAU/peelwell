//! Printers and connections: the adapter, the chosen printer, run defaults and the
//! compatibility report.

use super::*;

pub(super) fn printing_page(s: &Studio, p: Pal) -> Vec<El> {
    let st = &s.prefs.settings;
    let model = default_model(s);
    let (low, high) = (model.density_min, model.density_max);
    let density = st.density.clamp(low, high);
    let density_detail = if s.density_model != model.name || s.density == density {
        t!("settings.printing.density.detail").to_string()
    } else {
        t!(
            "settings.printing.density.detail_session",
            density = s.density,
            max = high
        )
    };
    let busy = s.job.is_some() || s.link == crate::ui::Link::Checking;
    // A chosen printer in the list below is already marked there; only a remembered one that
    // hasn't been found this session needs its own card.
    let listed = s
        .printer
        .as_deref()
        .is_some_and(|id| s.printers.iter().any(|pr| pr.id == id));
    // A remembered USB printer that's unplugged isn't chosen, but it's still remembered.
    let chosen = match (s.printer.as_ref(), s.selected_name()) {
        (Some(_), Some(_)) if listed => el().key("chosen"),
        (Some(id), Some(name)) => chosen_card(
            p,
            name,
            if st.remember_printer && st.last_printer.as_ref() == Some(id) {
                t!("settings.printing.chosen.remembered")
            } else {
                t!("settings.printing.chosen.this_session")
            },
            busy,
        ),
        _ => match s.disconnected_usb() {
            Some(name) => chosen_card(p, name, t!("settings.printing.chosen.reconnects"), busy),
            None => el().key("chosen"),
        },
    };
    vec![
        group(
            p,
            "connection",
            t!("settings.printing.connection.title"),
            vec![
                crate::printer_view::adapter_line(s, p),
                crate::printer_view::status(s, p, "settings-printer-status"),
                chosen,
            ],
        ),
        group(p, "nearby", t!("settings.printing.nearby.title"), {
            let mut nearby = vec![crate::printer_view::found(s, p)];
            if listed {
                nearby.push(
                    row()
                        .key("nearby-actions")
                        .w_full()
                        .justify_end()
                        .child(button(
                            p,
                            "forget-printer",
                            t!("settings.printing.nearby.forget"),
                            Kind::Quiet,
                            !busy,
                            |s, _| s.forget_printer(),
                        )),
                );
            }
            nearby
        }),
        toggle(
            p,
            "remember-printer",
            t!("settings.printing.remember.title"),
            t!("settings.printing.remember.detail"),
            st.remember_printer,
            |s, v| {
                s.remember_printer = v;
                if !v {
                    s.verified_usb_ids = None;
                    s.last_usb_printer = None;
                    s.last_printer = None;
                    s.last_printer_name = None;
                    s.last_verified = None;
                }
            },
        ),
        toggle(
            p,
            "virtual-printer",
            t!("settings.printing.virtual.title"),
            t!("settings.printing.virtual.detail"),
            st.virtual_printer,
            |s, v| s.virtual_printer = v,
        ),
        compatibility_actions(s, p),
        toggle(
            p,
            "scan-on-press",
            t!("settings.printing.scan_on_press.title"),
            t!("settings.printing.scan_on_press.detail"),
            st.scan_on_press,
            |s, v| s.scan_on_press = v,
        ),
        group(
            p,
            "run-defaults",
            t!("settings.printing.run_defaults.title"),
            vec![
                setting(
                    p,
                    "density",
                    &t!("settings.printing.density.title", printer = model.name),
                    &density_detail,
                    crate::ui_widgets::stepper_value(
                        p,
                        "density-stepper",
                        t!("settings.printing.density.label"),
                        density.to_string(),
                        Some(&t!("settings.printing.density.of_max", max = high)),
                        (
                            density > low,
                            std::rc::Rc::new(move |s: &mut Studio| {
                                s.change_settings(|p| {
                                    p.density = density.saturating_sub(1).max(low)
                                })
                            }),
                        ),
                        (
                            density < high,
                            std::rc::Rc::new(move |s: &mut Studio| {
                                s.change_settings(|p| p.density = (density + 1).min(high))
                            }),
                        ),
                    )
                    .w(160.0),
                ),
                setting(
                    p,
                    "copies",
                    t!("settings.printing.copies.title"),
                    t!("settings.printing.copies.detail"),
                    choice(
                        p,
                        "copies-choice",
                        t!("settings.printing.copies.label"),
                        st.run_copies,
                        vec![
                            (
                                "copies-remaining",
                                t!("settings.printing.copies.remaining").into(),
                                RunCopies::Remaining,
                            ),
                            (
                                "copies-one",
                                t!("settings.printing.copies.one_to_check").into(),
                                RunCopies::One,
                            ),
                        ],
                        |s, v| s.run_copies = v,
                    ),
                ),
            ],
        ),
        tall_setting(
            p,
            "lineup",
            t!("settings.printing.lineup.title"),
            t!("settings.printing.lineup.detail"),
            lineup_designs(s, p),
        ),
        group(
            p,
            "printers",
            t!("settings.printing.support.title"),
            vec![
                row()
                    .key("new-designs")
                    .w_full()
                    .gap(16.0)
                    .py(6.0)
                    .center_y()
                    .border_sides([0.0, 0.0, 1.0, 0.0], p.rule)
                    .child(
                        text(t!("settings.printing.support.new_designs"))
                            .key("k")
                            .font(ty::LABEL)
                            .color(p.ink3)
                            .w(150.0),
                    )
                    .child(
                        text(format!(
                            "{} · {}",
                            peelwell::printers::display_name(model.name),
                            model_words(&model)
                        ))
                        .key("v")
                        .font(ty::SMALL)
                        .color(p.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                    )
                    .child(button(
                        p,
                        "open-models",
                        t!("settings.printing.support.open_models"),
                        Kind::Secondary,
                        true,
                        |s, _| {
                            s.settings_page = Page::Models;
                        },
                    )),
                fact(
                    p,
                    "link",
                    t!("settings.printing.support.connection"),
                    t!("settings.printing.support.connection_detail").into(),
                ),
                fact(
                    p,
                    "done",
                    t!("settings.printing.support.before_job"),
                    t!("settings.printing.support.before_job_detail").into(),
                ),
                fact(
                    p,
                    "open",
                    t!("settings.printing.support.unverified"),
                    tn!(
                        "settings.printing.support.unverified_detail",
                        printers::printable(false).len()
                    ),
                ),
                fact(
                    p,
                    "media",
                    t!("settings.printing.support.media"),
                    if st.experimental {
                        t!("settings.printing.support.media_experimental").into()
                    } else {
                        t!("settings.printing.support.media_gap_only").into()
                    },
                ),
            ],
        ),
    ]
}

/// The line-up designs, each with Remove, and Add design… to choose another file.
fn lineup_designs(s: &Studio, p: Pal) -> El {
    let designs = &s.prefs.settings.lineup_designs;
    let mut list = col().key("lineup-designs").w_full().gap(8.0);
    if designs.is_empty() {
        list = list.child(
            text(t!("settings.printing.lineup.empty"))
                .key("lineup-empty")
                .font(ty::META)
                .color(p.ink2)
                .wrap(),
        );
    }
    for (index, path) in designs.iter().enumerate() {
        let name = path.file_stem().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into(),
        );
        let place = if path.is_file() {
            path.parent()
                .map_or_else(String::new, |dir| dir.display().to_string())
        } else {
            t!("settings.printing.lineup.missing").into()
        };
        list = list.child(
            row()
                .key(format!("lineup-{index}"))
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    col()
                        .key("words")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(name).key("name").font(ty::BODY).color(p.ink).wrap())
                        .child(text(place).key("place").font(ty::META).color(p.ink2).wrap()),
                )
                .child(button(
                    p,
                    &format!("lineup-remove-{index}"),
                    t!("common.remove"),
                    Kind::Quiet,
                    true,
                    move |s, _| s.remove_lineup_design(index),
                )),
        );
    }
    list.child(
        row()
            .key("lineup-actions")
            .w_full()
            .justify_end()
            .child(button(
                p,
                "lineup-add",
                t!("settings.printing.lineup.add"),
                Kind::Secondary,
                designs.len() < peelwell::units::MAX_LINEUP_DESIGNS,
                |s: &mut Studio, tx| {
                    let options = rune::FileDialogOptions {
                        title: t!("settings.printing.lineup.dialog_title").into(),
                        directory: s.dialog_folder(),
                        ..Default::default()
                    }
                    .filter(
                        t!("workflow.documents.project_filter"),
                        &[crate::ui::PROJECT_EXT],
                    );
                    tx.open_file(options, |s: &mut Studio, result, _| match result {
                        Ok(Some(path)) => s.add_lineup_design(path),
                        Ok(None) => {}
                        Err(e) => s.say(
                            Tone::Bad,
                            t!(
                                "workflow.documents.file_dialog_failed",
                                error = e.to_string()
                            ),
                        ),
                    });
                },
            )),
    )
}

/// The chosen or remembered printer that isn't in the list below, with Forget.
fn chosen_card(p: Pal, name: String, source: &str, busy: bool) -> El {
    row()
        .key("chosen")
        .w_full()
        .gap(12.0)
        .padding(12.0)
        .radius(crate::ui_theme::R_ROW)
        .fill(p.tint)
        .center_y()
        .child(
            col()
                .key("who")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(t!("settings.printing.chosen.over"))
                        .key("over")
                        .font(ty::LABEL)
                        .color(p.ink3),
                )
                .child(
                    text(name)
                        .key("name")
                        .font(ty::BODY_BOLD)
                        .color(p.ink)
                        .truncate(),
                )
                .child(
                    text(source)
                        .key("source")
                        .font(ty::SMALL)
                        .color(p.ink3)
                        .truncate(),
                ),
        )
        .child(button(
            p,
            "forget-printer",
            t!("settings.printing.chosen.forget"),
            Kind::Quiet,
            !busy,
            |s, _| s.forget_printer(),
        ))
}

pub(super) fn compatibility_actions(s: &Studio, p: Pal) -> El {
    let verified = matches!(
        s.link,
        crate::ui::Link::Verified { info: Some(_), .. } | crate::ui::Link::Failed { .. }
    );
    setting(
        p,
        "compat-report",
        t!("settings.printing.compat.title"),
        if verified {
            t!("settings.printing.compat.detail_ready")
        } else {
            t!("settings.printing.compat.detail_unverified")
        },
        button(
            p,
            "copy-compat-report",
            t!("settings.printing.compat.copy"),
            Kind::Secondary,
            true,
            move |s, tx| {
                if let Some(text) = s.compatibility_report() {
                    tx.copy(text);
                    s.say(Tone::Good, t!("settings.printing.compat.copied"));
                } else {
                    s.say(Tone::Info, t!("settings.about.no_log"));
                }
            },
        ),
    )
}
