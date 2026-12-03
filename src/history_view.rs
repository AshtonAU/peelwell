//! Saved artwork and production records for the open project.
use rune::{El, ScrollSpec, col, row, spacer, text};

use crate::ui::{Action, AfterSave, ApprovalStatus, Studio, Tab, ribbon_name, stock_name};
use crate::ui_theme::{Elevation, Pal, R_PANEL, icons, ty};
use crate::ui_widgets::{
    Kind, button, hairline, icon_text_button, overline, page_head, page_title,
};

/// A floating sheet holding rows separated by hairlines.
fn rows_sheet(p: Pal, key: &str, rows: Vec<El>) -> El {
    let mut sheet = col()
        .key(key)
        .w_full()
        .px(20.0)
        .py(4.0)
        .radius(R_PANEL)
        .fill(p.panel)
        .float();
    let last = rows.len().saturating_sub(1);
    for (i, r) in rows.into_iter().enumerate() {
        sheet = sheet.child(r);
        if i < last {
            sheet = sheet.child(hairline(p, &format!("rule-{i}")));
        }
    }
    sheet
}

fn empty(p: Pal, key: &str, words: &str) -> El {
    col()
        .key(key)
        .w_full()
        .px(24.0)
        .py(22.0)
        .radius(R_PANEL)
        .fill(p.tint)
        .child(text(words).font(ty::BODY).color(p.ink2).wrap())
}

pub fn view(s: &Studio, p: Pal, width: f32) -> El {
    let busy = s.job.is_some();
    let mut versions = Vec::new();
    for (i, v) in s.project.versions.iter().enumerate().rev() {
        versions.push(
            row()
                .key(format!("version-{i}"))
                .w_full()
                .min_h(60.0)
                .center_y()
                .gap(16.0)
                .child(
                    text(t!("history.version.number", number = i + 1))
                        .font(ty::MONO)
                        .color(p.accent)
                        .w(40.0),
                )
                .child(
                    col()
                        .key("words")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(&v.title).font(ty::BODY_BOLD).color(p.ink).truncate())
                        .child(
                            text(tn!("count.variants", v.variants.len()))
                                .font(ty::META)
                                .color(p.ink2),
                        ),
                )
                .child(button(
                    p,
                    "copy",
                    t!("history.version.edit_copy"),
                    Kind::Secondary,
                    !busy,
                    move |s: &mut Studio, tx| s.request(Action::VersionCopy(i), tx),
                )),
        );
    }
    let versions = if versions.is_empty() {
        empty(p, "versions", t!("history.version.empty"))
    } else {
        rows_sheet(p, "versions", versions)
    };
    let mut runs = Vec::new();
    for a in s.project.approvals.iter().rev() {
        let id = a.id;
        let repeat = a.confirmed == a.quantity
            && !s.dirty()
            && !busy
            && s.status_of(id) == ApprovalStatus::Current;
        let mut line = row()
            .key(format!("proof-{id}"))
            .w_full()
            .min_h(60.0)
            .center_y()
            .gap(16.0)
            .child(
                // A fixed column keeps names aligned as proof numbers grow.
                text(format!("#{id}"))
                    .font(ty::MONO)
                    .color(p.accent)
                    .w(40.0),
            )
            .child(
                col()
                    .key("words")
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(&a.name).font(ty::BODY_BOLD).color(p.ink).truncate())
                    .child(
                        text(t!(
                            "history.proof.finish",
                            ribbon = ribbon_name(a.ribbon),
                            stock = stock_name(a.stock)
                        ))
                        .font(ty::META)
                        .color(p.ink2),
                    ),
            )
            .child(
                text(tn!(
                    "history.proof.confirmed",
                    a.quantity,
                    confirmed = crate::i18n::count(a.confirmed)
                ))
                .font(ty::MONO_SMALL)
                .color(p.ink2),
            );
        if a.extras() > 0 {
            line = line.child(
                text(t!(
                    "history.proof.extra",
                    ordered = crate::i18n::count(a.ordered()),
                    extra = crate::i18n::count(a.extras())
                ))
                .key("extras")
                .font(ty::META)
                .color(p.ink2),
            );
        }
        if let Some(stamp) = crate::i18n::names::approval_stamp(a) {
            line = line.child(
                text(stamp)
                    .key("approval-stamp")
                    .font(ty::META)
                    .color(p.ink2)
                    .wrap(),
            );
        }
        if repeat {
            line = line.child(button(
                p,
                "repeat",
                t!("history.proof.prepare_repeat"),
                Kind::Secondary,
                true,
                move |s: &mut Studio, _| s.prepare_repeat(id),
            ));
        }
        runs.push(line.child(button(
            p,
            "press",
            t!("history.proof.view_in_press"),
            Kind::Quiet,
            true,
            move |s: &mut Studio, _| {
                s.open_tab(Tab::Press);
                s.select_approval(id);
            },
        )));
        for (i, segment) in a.segments.iter().enumerate().rev() {
            let roll = segment.roll.map_or_else(
                || t!("history.segment.untagged_roll").to_string(),
                |r| {
                    tn!(
                        "history.segment.roll",
                        r.left(),
                        tag = format!(
                            "{:02X}{:02X}{:02X}{:02X}",
                            r.tag[4], r.tag[5], r.tag[6], r.tag[7]
                        )
                    )
                },
            );
            // Independent facts, set apart with the separator.
            let mut facts = vec![
                tn!("history.segment.reserved", segment.reserved),
                tn!("history.segment.confirmed", segment.confirmed),
                tn!("history.segment.released", segment.released),
            ];
            if let Some(printer) = &segment.printer {
                facts.push(printer.clone());
            }
            if let Some(start) = segment.started_at {
                let start = crate::i18n::local_time(start);
                facts.push(match segment.settled_at {
                    Some(end) => format!("{start} → {}", crate::i18n::local_time(end)),
                    None => start,
                });
            }
            if let Some(r) = segment.serials
                && let Ok(last) = r.at(segment.reserved - 1)
            {
                facts.push(t!(
                    "history.segment.serials",
                    first = r.first,
                    last = last,
                    step = r.step
                ));
            }
            if let Some(id) = a.extra_of {
                facts.push(t!("press.extra.origin", id = id));
            }
            if let Some(r) = a.reprint {
                facts.push(t!(
                    "history.segment.reprinted",
                    serial = r.number,
                    id = r.proof
                ));
            }
            if segment.pending() > 0 {
                facts.push(tn!("history.segment.to_count", segment.pending()));
            }
            if !segment.settings.is_default() {
                let settings = &segment.settings;
                facts.push(t!("history.segment.density", density = settings.density));
                facts.push(t!(
                    "history.segment.offset",
                    x = settings.offset.x,
                    y = settings.offset.y
                ));
            }
            let body = facts.join(" · ");
            runs.push(
                col()
                    .key(format!("segment-{id}-{i}"))
                    .w_full()
                    .py(10.0)
                    .gap(4.0)
                    .child(
                        text(t!("history.segment.job", number = i + 1, roll = roll))
                            .font(ty::BODY_BOLD)
                            .color(p.ink),
                    )
                    .child(text(body).font(ty::META).color(p.ink2).wrap()),
            );
        }
    }
    let runs = if runs.is_empty() {
        empty(p, "proofs", t!("history.proof.empty"))
    } else {
        rows_sheet(p, "proofs", runs)
    };
    let compact = width < 1100.0;
    col()
        .key("history")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .key("history-content")
                .w_full()
                .px(if width >= 1280.0 { 40.0 } else { 28.0 })
                .pt(24.0)
                .pb(80.0)
                .gap(16.0)
                .child(page_head(
                    p,
                    compact,
                    page_title(p, t!("history.title"), compact),
                    Some(format!(
                        "{}, {}",
                        tn!("count.versions", s.project.versions.len()),
                        tn!("count.approved_proofs", s.project.approvals.len())
                    )),
                    vec![icon_text_button(
                        p,
                        "save-version",
                        Some(&icons::PLUS),
                        t!("history.version.save"),
                        Kind::Primary,
                        !busy,
                        |s: &mut Studio, tx| s.save(tx, AfterSave::Version),
                    )],
                ))
                .child(overline(p, "versions-title", t!("history.version.section")).mt(12.0))
                .child(versions)
                .child(overline(p, "runs-title", t!("history.proof.section")).mt(16.0))
                .child(runs)
                .child(spacer().h(0.0)),
        )
}
