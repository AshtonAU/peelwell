//! Dialogs over the workspace: unsaved changes, removing a variant, confirming a print,
//! reconciling counts and the dialogs other screens provide.

use super::*;

pub(super) fn kv(p: Pal, key: &str, k: &str, v: String) -> El {
    row()
        .key(key.to_string())
        .w_full()
        .py(9.0)
        .gap(12.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.rule)
        .child(text(k).key("k").font(ty::META).color(p.ink2).w(92.0))
        .child(
            text(v)
                .key("v")
                .font(ty::BODY_BOLD)
                .color(p.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

/// For a printer that can't report its stock: why, and a tick that the approved stock is
/// loaded. Printing stays unavailable until it's ticked, for every job.
fn stock_acknowledgement(p: Pal, proof: &peelwell::Approval, checked: bool) -> El {
    let label = t!(
        "dialog.stock.loaded",
        size = crate::ui::fmt_size(proof.width_mm, proof.height_mm),
        media = crate::i18n::names::media_in_sentence(proof.media()),
    );
    col()
        .key("stock-check")
        .w_full()
        .gap(8.0)
        .child(
            text(t!(
                "dialog.stock.unknown",
                printer = peelwell::printers::display_name(proof.printer_name())
            ))
            .key("why")
            .font(ty::META)
            .color(p.ink2)
            .wrap(),
        )
        .child(crate::ui_widgets::toggle_button(
            p,
            "stock-loaded",
            &label,
            checked,
            true,
            |s: &mut Studio, _| s.toggle_stock_check(),
        ))
}

fn close(s: &mut Studio, _: &mut rune::Tx) {
    s.prompt = None;
}

pub(super) fn dialog(s: &Studio, p: Pal, prompt: &Prompt) -> El {
    let (title, body, actions): (String, Vec<El>, Vec<El>) = match prompt {
        Prompt::ExportPages(options) => super::export::options_dialog(s, p, *options),
        Prompt::RestoreArtwork { name, when } => (
            name.clone(),
            vec![
                text(t!("recovery.detail", when = when))
                    .key("body")
                    .font(ty::BODY)
                    .color(p.ink2)
                    .wrap(),
            ],
            vec![
                button(
                    p,
                    "discard",
                    t!("recovery.discard"),
                    Kind::Danger,
                    true,
                    |s: &mut Studio, _| s.discard_offered_artwork(),
                ),
                spacer(),
                button(
                    p,
                    "restore",
                    t!("recovery.restore"),
                    Kind::Primary,
                    true,
                    |s: &mut Studio, _| s.restore_artwork(),
                )
                .default_button(),
            ],
        ),
        Prompt::Unsaved(action) => unsaved_dialog(s, p, *action),
        Prompt::ChooseSeries { error } => series_dialog(s, p, error.as_ref()),
        Prompt::ApproveOrder(sheet) => {
            let mut list = col().key("order-proofs").w_full().gap(8.0);
            for (i, r) in sheet.rows().iter().enumerate() {
                let scale = (72.0 / r.size.0 as f32).min(40.0 / r.size.1 as f32);
                list = list.child(
                    row()
                        .key(format!("review-{i}"))
                        .w_full()
                        .gap(12.0)
                        .center_y()
                        .h(48.0)
                        .child(
                            el().key("slot").size(72.0, 40.0).center().child(
                                el().key("proof")
                                    .size(r.size.0 as f32 * scale, r.size.1 as f32 * scale)
                                    .pixels(&r.pixels),
                            ),
                        )
                        .child(
                            col()
                                .key("description")
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(4.0)
                                .child(
                                    text(&r.name)
                                        .key("name")
                                        .font(ty::BODY_BOLD)
                                        .color(p.ink)
                                        .truncate(),
                                )
                                .child(
                                    text(super::dot_check::counts(&r.dots))
                                        .key("dots")
                                        .font(ty::SMALL)
                                        .color(p.ink2),
                                ),
                        )
                        .child(
                            text(tn!("count.labels", r.quantity))
                                .key("quantity")
                                .font(ty::META)
                                .color(p.ink2),
                        ),
                );
            }
            let mut body = vec![
                col()
                    .key("scroll")
                    .h((sheet.rows().len() as f32 * 56.0).min(360.0))
                    .w_full()
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(list),
            ];
            if s.project.master.layers.iter().any(|l| l.hidden) {
                body.push(
                    text(t!("dialog.hidden_artwork.body"))
                        .key("hidden")
                        .font(ty::META)
                        .color(p.warn)
                        .wrap(),
                );
            }
            (
                t!("order.review_title").into(),
                body,
                vec![
                    spacer(),
                    button(
                        p,
                        "cancel",
                        t!("common.cancel"),
                        Kind::Secondary,
                        true,
                        close,
                    )
                    .default_button(),
                    button(
                        p,
                        "confirm",
                        t!("order.approve_action"),
                        Kind::Primary,
                        true,
                        |s: &mut Studio, _| s.accept_order(),
                    ),
                ],
            )
        }
        Prompt::HiddenArtwork => (
            t!("dialog.hidden_artwork.title").into(),
            vec![
                text(t!("dialog.hidden_artwork.body"))
                    .key("body")
                    .font(ty::BODY)
                    .color(p.ink2)
                    .wrap(),
            ],
            vec![
                spacer(),
                button(
                    p,
                    "cancel",
                    t!("common.cancel"),
                    Kind::Secondary,
                    true,
                    close,
                )
                .default_button(),
                button(
                    p,
                    "confirm",
                    t!("dialog.hidden_artwork.confirm"),
                    Kind::Primary,
                    true,
                    |s: &mut Studio, tx| {
                        s.prompt = None;
                        s.approve_visible(tx);
                    },
                ),
            ],
        ),
        Prompt::UpgradeRenderer => (
            t!("dialog.upgrade_type.title").into(),
            [
                ("counts", t!("dialog.upgrade_type.counts")),
                ("file", t!("dialog.upgrade_type.file")),
            ]
            .into_iter()
            .map(|(key, message)| text(message).key(key).font(ty::BODY).color(p.ink2).wrap())
            .collect(),
            vec![
                spacer(),
                button(
                    p,
                    "cancel",
                    t!("common.cancel"),
                    Kind::Secondary,
                    true,
                    close,
                )
                .default_button(),
                button(
                    p,
                    "confirm",
                    t!("inspector.design.upgrade_renderer"),
                    Kind::Danger,
                    s.job.is_none(),
                    |s: &mut Studio, _| {
                        s.prompt = None;
                        s.project.master.renderer = peelwell::RendererRevision::Crisp;
                        s.touch();
                        s.refresh_statuses();
                    },
                ),
            ],
        ),
        Prompt::RemoveVariant(index) => remove_variant_dialog(s, p, *index),
        Prompt::ApprovePrintMode { approval, mode } => mode_dialog(s, p, *approval, *mode),
        Prompt::ConfirmPrint { approval, copies } => confirm_print_dialog(s, p, *approval, *copies),
        Prompt::Reconcile { approval } => reconcile_dialog(s, p, *approval),
        Prompt::Misprints { approval } => misprints_dialog(s, p, *approval),
        Prompt::ExtraRun(id) => {
            let id = *id;
            (
                t!("press.extra.title", id = id),
                vec![field(
                    p,
                    &s.f.reconcile,
                    FieldSpec::text(
                        "extra-copies",
                        t!("press.run.copies"),
                        |s| &mut s.f.reconcile,
                        Studio::apply_reconcile,
                    )
                    .error(s.errors.reconcile.as_ref()),
                )],
                vec![
                    spacer(),
                    button(
                        p,
                        "cancel",
                        t!("common.cancel"),
                        Kind::Secondary,
                        true,
                        close,
                    ),
                    button(
                        p,
                        "review-extra",
                        t!("press.extra.review"),
                        Kind::Primary,
                        true,
                        move |s: &mut Studio, _| s.review_extra(id),
                    )
                    .default_button(),
                ],
            )
        }
        Prompt::QuitWhilePrinting => (
            t!("dialog.quit_printing.title").to_string(),
            vec![
                text(t!("dialog.quit_printing.body"))
                    .key("body")
                    .font(ty::BODY)
                    .color(p.ink2)
                    .wrap(),
            ],
            vec![
                button(
                    p,
                    "discard",
                    t!("dialog.quit_printing.quit"),
                    Kind::Danger,
                    true,
                    |s: &mut Studio, tx| {
                        if s.dirty() {
                            s.prompt = Some(Prompt::Unsaved(Action::Quit));
                        } else {
                            tx.quit();
                        }
                    },
                ),
                spacer(),
                button(
                    p,
                    "confirm",
                    t!("dialog.quit_printing.keep_working"),
                    Kind::Primary,
                    true,
                    close,
                )
                .default_button(),
            ],
        ),
        Prompt::FileDesign(target) => crate::library_view::file_dialog(s, p, target),
        Prompt::AddDesigns(group) => crate::library_view::add_designs_dialog(s, p, group),
        Prompt::Welcome(step) => crate::settings_view::welcome(s, p, *step),
        Prompt::WritingBackup => (t!("backup.working").into(), vec![], vec![]),
        Prompt::RestoringBackup => (t!("backup.restoring").into(), vec![], vec![]),
        Prompt::RestoreBackup(path) => crate::settings_view::restore_dialog(s, p, path),
        Prompt::ResetSettings => crate::settings_view::reset_dialog(s, p),
        Prompt::RenameDesign(id) => crate::library_view::rename_design_dialog(s, p, id),
        Prompt::RemoveDesign(id) => crate::library_view::remove_design_dialog(s, p, id),
        Prompt::DeleteGroup(group) => crate::library_view::delete_dialog(s, p, group),
        Prompt::IdentityConflict { id, original } => {
            crate::library_view::conflict_dialog(s, p, id, original)
        }
        Prompt::JobCard => crate::order_view::business::card_dialog(s, p),
        Prompt::BulkStock => {
            crate::order_view::business::material_dialog(s, p, crate::stock_view::Supply::Roll)
        }
        Prompt::BulkRibbon => {
            crate::order_view::business::material_dialog(s, p, crate::stock_view::Supply::Ribbon)
        }
        Prompt::BulkEdit => crate::order_view::business::bulk_dialog(s, p),
        Prompt::ChooseRibbon => crate::order_view::ribbon_dialog(s, p),
        Prompt::ChooseModel => crate::label_view::model_dialog(s, p),
        Prompt::ChooseLabel => crate::label_view::label_dialog(s, p),
        Prompt::DeleteAsset(id) => crate::asset_view::delete_dialog(s, p, id),
    };
    let mut card = col()
        .key("dialog")
        .role("dialog")
        .label(title.clone())
        .w(
            if matches!(
                prompt,
                Prompt::FileDesign(_)
                    | Prompt::AddDesigns(_)
                    | Prompt::ChooseModel
                    | Prompt::ChooseLabel
            ) {
                540.0
            } else {
                480.0
            },
        )
        .max_h(760.0)
        .px(28.0)
        .pt(26.0)
        .pb(22.0)
        .gap(16.0)
        .fill(p.panel)
        .border(1.0, p.rule)
        .radius(crate::ui_theme::R_PANEL)
        .float()
        .modal(true, |s: &mut Studio| {
            if matches!(
                s.prompt,
                Some(Prompt::WritingBackup | Prompt::RestoringBackup)
            ) {
                return;
            }
            s.prompt = match s.prompt {
                Some(Prompt::BulkStock | Prompt::BulkRibbon) => Some(Prompt::BulkEdit),
                _ => None,
            };
        })
        .child(
            text(title)
                .key("title")
                .role("heading")
                .font(ty::PAGE_TITLE)
                .color(p.ink)
                .wrap(),
        );
    for b in body {
        card = card.child(b);
    }
    let mut row_ = row().key("actions").w_full().gap(8.0).pt(10.0).center_y();
    for a in actions {
        row_ = row_.child(a);
    }
    card = card.child(row_);
    col()
        .key("scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(p.scrim)
        .center()
        .child(card)
}

fn unsaved_dialog(s: &Studio, p: Pal, action: Action) -> (String, Vec<El>, Vec<El>) {
    (
        t!("dialog.unsaved.title", name = s.project.title),
        vec![
            text(unsaved_body(action))
                .key("body")
                .font(ty::BODY)
                .color(p.ink2)
                .wrap(),
        ],
        vec![
            button(
                p,
                "discard",
                t!("dialog.unsaved.discard"),
                Kind::Danger,
                true,
                move |s: &mut Studio, tx| s.run(action, tx),
            ),
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                close,
            ),
            button(
                p,
                "confirm",
                t!("common.save"),
                Kind::Primary,
                true,
                move |s: &mut Studio, tx| {
                    s.prompt = None;
                    s.save(tx, AfterSave::Run(action));
                },
            )
            .default_button(),
        ],
    )
}

fn remove_variant_dialog(s: &Studio, p: Pal, index: usize) -> (String, Vec<El>, Vec<El>) {
    let name = s
        .project
        .variants
        .get(index)
        .map_or_else(String::new, |v| v.name.clone());
    (
        t!("dialog.remove_variant.title", name = name),
        vec![
            text(t!("dialog.remove_variant.body"))
                .key("body")
                .font(ty::BODY)
                .color(p.ink2)
                .wrap(),
        ],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                close,
            )
            .default_button(),
            button(
                p,
                "confirm",
                t!("dialog.remove_variant.confirm"),
                Kind::Danger,
                true,
                move |s: &mut Studio, _| {
                    s.prompt = None;
                    s.remove_variant(index);
                },
            ),
        ],
    )
}

fn mode_dialog(
    s: &Studio,
    p: Pal,
    id: u64,
    mode: peelwell::PrintMode,
) -> (String, Vec<El>, Vec<El>) {
    let body = s
        .approval_ix(id)
        .map(|ix| &s.project.approvals[ix])
        .map_or_else(String::new, |a| {
            let mut sentences = vec![tn!(
                "dialog.print_mode.body",
                a.quantity.saturating_sub(a.confirmed),
                name = a.name,
                mode = crate::i18n::names::print_mode(mode)
            )];
            if a.confirmed > 0 {
                sentences.push(tn!("dialog.print_mode.keeps_count", a.confirmed, id = id));
            }
            if mode == peelwell::PrintMode::Speed {
                sentences.push(t!("dialog.print_mode.speed_note").into());
            }
            sentences.join(" ")
        });
    (
        t!(
            "dialog.print_mode.title",
            mode = crate::i18n::names::print_mode(mode)
        ),
        vec![text(body).key("body").font(ty::BODY).color(p.ink2).wrap()],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                close,
            )
            .default_button(),
            button(
                p,
                "confirm-mode",
                t!("dialog.print_mode.confirm"),
                Kind::Primary,
                true,
                move |s: &mut Studio, _| s.confirm_mode(id, mode),
            ),
        ],
    )
}

fn confirm_print_dialog(
    s: &Studio,
    p: Pal,
    approval: u64,
    copies: u32,
) -> (String, Vec<El>, Vec<El>) {
    let (name, material) = s.approval_ix(approval).map_or_else(
        || (String::new(), String::new()),
        |i| {
            let a = &s.project.approvals[i];
            let media = t!(
                "dialog.print.media",
                media = crate::i18n::names::media(a.media()),
                printer = peelwell::printers::display_name(a.printer_name())
            );
            let name = if let Some(reprint) = a.reprint {
                t!(
                    "dialog.print.reprint_serial",
                    name = a.name,
                    serial = reprint.number
                )
            } else if let Ok(Some(range)) = s.project.next_range(a, copies)
                && let Ok(end) = range.at(copies - 1)
            {
                if copies == 1 {
                    t!("dialog.print.serial", name = a.name, serial = range.first)
                } else {
                    t!(
                        "dialog.print.serials",
                        name = a.name,
                        first = range.first,
                        last = end,
                        step = range.step
                    )
                }
            } else {
                a.name.clone()
            };
            (
                name,
                if !s.features().finishes && a.stock_product.is_none() {
                    media
                } else if a.target_model().is_ok_and(|m| m.uses_ribbon()) {
                    t!(
                        "dialog.print.material_finish",
                        stock = a
                            .stock_product
                            .as_ref()
                            .map_or_else(|| stock_name(a.stock), |p| p.name.as_str()),
                        ribbon = ribbon_name(a.ribbon),
                        media = media
                    )
                } else {
                    format!(
                        "{} · {media}",
                        t!(
                            "press.load.stock",
                            stock = a
                                .stock_product
                                .as_ref()
                                .map_or_else(|| stock_name(a.stock), |p| p.name.as_str())
                        )
                    )
                },
            )
        },
    );
    let printer = s
        .selected_printer()
        .map_or_else(|| "—".to_string(), |pr| pr.name.clone());
    let stock = s.stock_check();
    let stock_checked = stock.is_none_or(|(_, checked)| checked);
    (
        if let Some(title) = s.queue.review_title() {
            title
        } else if s.test_label_pending() {
            t!("press.roll_change.test_dialog").to_string()
        } else if s.lineup_label_pending() {
            t!("press.lineup.dialog_title").to_string()
        } else if copies == 1 {
            t!("dialog.print.sample_title").to_string()
        } else {
            tn!("dialog.print.title", copies)
        },
        vec![
            col()
                .key("summary")
                .w_full()
                .child(kv(
                    p,
                    "kv-proof",
                    t!("dialog.print.proof"),
                    format!("#{approval} · {name}"),
                ))
                .child(kv(p, "kv-material", t!("dialog.print.material"), material))
                .child(kv(p, "kv-printer", t!("dialog.print.printer"), printer))
                .child(kv(p, "kv-settings", t!("dialog.print.settings"), {
                    let applied = s.applied_profile();
                    let mut settings = t!(
                        "dialog.print.settings_value",
                        density = applied.density,
                        max = s.job_model().density_max
                    );
                    // A calibration offset only when there is one.
                    if applied.offset.x != 0 || applied.offset.y != 0 {
                        settings.push_str(&format!(
                            " · {}",
                            t!(
                                "dialog.print.offset_value",
                                x = format!("{:+}", applied.offset.x),
                                y = format!("{:+}", applied.offset.y)
                            )
                        ));
                    }
                    // Name the mode wherever there's a choice of one.
                    if let Some(a) = s.approval_ix(approval).map(|i| &s.project.approvals[i])
                        && (a.print_mode == peelwell::PrintMode::Speed
                            || s.verified_speed(a.printer_name()))
                    {
                        settings.push_str(&format!(
                            " · {}",
                            crate::i18n::names::print_mode(a.print_mode)
                        ));
                    }
                    settings
                }))
                // A virtual print uses no roll.
                .child(
                    if s.printer.as_deref() == Some(crate::ui::VIRTUAL_PRINTER) {
                        el().key("kv-roll")
                    } else {
                        kv(
                            p,
                            "kv-roll",
                            t!("dialog.print.roll"),
                            s.roll_left_words()
                                .unwrap_or_else(|| t!("dialog.print.roll_not_read").into()),
                        )
                    },
                ),
            text(
                if s.printer.as_deref() == Some(crate::ui::VIRTUAL_PRINTER) {
                    t!("dialog.print.virtual_note")
                } else {
                    t!("dialog.print.note")
                },
            )
            .key("note")
            .font(ty::META)
            .color(p.ink2)
            .wrap(),
        ]
        .into_iter()
        .chain(stock.map(|(proof, checked)| stock_acknowledgement(p, proof, checked)))
        .collect(),
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s: &mut Studio, _| {
                    s.prompt = None;
                    // A sample borrows the copies field; give the batch its count back.
                    s.reset_copies();
                },
            ),
            button(
                p,
                "confirm",
                &tn!("dialog.print.confirm", copies),
                Kind::Primary,
                stock_checked,
                move |s: &mut Studio, _| s.confirm_print(approval, copies),
            )
            .default_button(),
        ],
    )
}

/// How many printed labels came out crooked or unusable: recorded as misprints, with the
/// replacements offered next.
fn misprints_dialog(s: &Studio, p: Pal, approval: u64) -> (String, Vec<El>, Vec<El>) {
    (
        t!("dialog.misprints.title", id = approval),
        vec![
            text(t!("dialog.misprints.body"))
                .key("body")
                .font(ty::BODY)
                .color(p.ink2)
                .wrap(),
            field(
                p,
                &s.f.reconcile,
                FieldSpec::text(
                    "misprints",
                    t!("dialog.misprints.field"),
                    |s| &mut s.f.reconcile,
                    Studio::apply_reconcile,
                )
                .error(s.errors.reconcile.as_ref()),
            ),
        ],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                close,
            ),
            button(
                p,
                "confirm-misprints",
                t!("dialog.misprints.confirm"),
                Kind::Primary,
                true,
                move |s: &mut Studio, _| s.confirm_misprints(approval),
            )
            .default_button(),
        ],
    )
}

fn reconcile_dialog(s: &Studio, p: Pal, approval: u64) -> (String, Vec<El>, Vec<El>) {
    let open = s.unconfirmed_of(approval);
    let confirmed = s
        .approval_ix(approval)
        .and_then(|ix| s.project.approvals[ix].segments.last())
        .map_or(0, |seg| seg.confirmed);
    let body = if confirmed > 0 {
        t!("press.live.reconcile", printed = confirmed, pending = open)
    } else {
        tn!("dialog.reconcile.body", open)
    };
    (
        t!("dialog.reconcile.title", id = approval),
        vec![
            text(body).key("body").font(ty::BODY).color(p.ink2).wrap(),
            field(
                p,
                &s.f.reconcile,
                FieldSpec::text(
                    "reconcile",
                    t!("dialog.reconcile.field"),
                    |s| &mut s.f.reconcile,
                    Studio::apply_reconcile,
                )
                .error(s.errors.reconcile.as_ref()),
            ),
        ],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                close,
            ),
            button(
                p,
                "confirm",
                t!("dialog.reconcile.confirm"),
                Kind::Primary,
                true,
                move |s: &mut Studio, _| s.confirm_reconcile(approval),
            )
            .default_button(),
        ],
    )
}

fn series_dialog(s: &Studio, p: Pal, error: Option<&String>) -> (String, Vec<El>, Vec<El>) {
    let forked = s.project.numbering_choice_required(s.selected) == Ok(true);
    let mut body = Vec::new();
    let help = if forked {
        t!("dialog.series.forked_help")
    } else {
        t!("dialog.series.help")
    };
    body.push(text(help).font(ty::BODY).color(p.ink2).wrap());
    if let Some(n) = s.project.counter_high(s.selected) {
        body.push(kv(
            p,
            "series-high",
            t!("dialog.series.last_reserved"),
            n.to_string(),
        ));
    }
    let prefix = field(
        p,
        &s.f.series_prefix,
        FieldSpec::text(
            "series-prefix",
            t!("dialog.series.prefix"),
            |s| &mut s.f.series_prefix,
            |_, _| {},
        ),
    );
    let suffix = field(
        p,
        &s.f.series_suffix,
        FieldSpec::text(
            "series-suffix",
            t!("dialog.series.suffix"),
            |s| &mut s.f.series_suffix,
            |_, _| {},
        ),
    );
    body.push(
        row()
            .w_full()
            .gap(12.)
            .child(prefix.grow(1.).min_w(0.))
            .child(suffix.grow(1.).min_w(0.)),
    );
    body.push(field(
        p,
        &s.f.series_start,
        FieldSpec::text(
            "series-start",
            t!("dialog.series.first_number"),
            |s| &mut s.f.series_start,
            |_, _| {},
        ),
    ));
    if let Some(error) = error {
        body.push(
            text(error.as_str())
                .key("series-error")
                .font(ty::BODY)
                .color(p.bad)
                .wrap(),
        );
    }
    let has_affix =
        !s.f.series_prefix.text.trim().is_empty() || !s.f.series_suffix.text.trim().is_empty();
    let confirm = button(
        p,
        "confirm-series",
        t!("dialog.series.confirm"),
        Kind::Primary,
        !s.f.series_start.text.trim().is_empty() && has_affix,
        |s, _| s.confirm_series_choice(),
    )
    .default_button();
    (
        if forked {
            t!("dialog.series.forked_title")
        } else {
            t!("dialog.series.title")
        }
        .into(),
        body,
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = None,
            ),
            confirm,
        ],
    )
}

/// What leaving without saving loses, as one sentence for each way of leaving.
fn unsaved_body(action: Action) -> &'static str {
    match action {
        Action::New | Action::StartGallery => t!("dialog.unsaved.body_new"),
        Action::Import => t!("dialog.unsaved.body_import"),
        Action::Open | Action::OpenRecent => t!("dialog.unsaved.body_open"),
        Action::Sample | Action::SampleVariant(_) => t!("dialog.unsaved.body_sample"),
        Action::VersionCopy(_) => t!("dialog.unsaved.body_version_copy"),
        Action::Duplicate => t!("dialog.unsaved.body_duplicate"),
        Action::Template => t!("dialog.unsaved.body_template"),
        Action::Quit => t!("dialog.unsaved.body_quit"),
        Action::Restart => t!("dialog.unsaved.body_restart"),
    }
}
