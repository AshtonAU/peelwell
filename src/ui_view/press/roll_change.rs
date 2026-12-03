//! A run carried across a roll change, in Press: how far it got when the labels ran out, with
//! any label held for checking, and the one next step: change the roll, record the new one,
//! print a test label, resume the rest, or replace misprints.
use super::*;
use crate::ui::roll_change::View;

/// The run-out panel for the selected proof, in place of the print steps.
pub(super) fn panel(s: &Studio, p: Pal, proof: &Approval, content_w: f32) -> Option<El> {
    let view = s.roll_change()?;
    let cards = if content_w >= 640.0 {
        row().key("roll-change").w_full().gap(16.0).items_stretch()
    } else {
        col().key("roll-change").w_full().gap(16.0)
    };
    let cards = cards.child(story(s, p, proof, &view));
    Some(match next(s, p, &view) {
        Some(next) => cards.child(next),
        None => cards,
    })
}

/// What happened: the usable labels printed of those the run is for, and anything to check.
fn story(s: &Studio, p: Pal, proof: &Approval, view: &View) -> El {
    let id = proof.id;
    let resumed = view.stage == Stage::Resumed;
    let mut foot = col().key("foot").w_full().gap(12.0);
    if view.held > 0 {
        foot = foot.child(
            col()
                .key("held")
                .w_full()
                .gap(8.0)
                .child(
                    text(tn!("press.roll_change.held", view.held))
                        .key("text")
                        .font(ty::META)
                        .color(p.warn)
                        .wrap(),
                )
                .child(row().key("actions").child(button(
                    p,
                    "reconcile",
                    t!("press.run.record_count"),
                    Kind::Secondary,
                    !s.dirty(),
                    move |s, _| s.ask_reconcile(id),
                ))),
        );
    }
    if view.unreplaced > 0 && !resumed {
        foot = foot.child(
            col()
                .key("unreplaced")
                .w_full()
                .gap(8.0)
                .child(crate::ui_widgets::caption(
                    p,
                    "text",
                    tn!("press.roll_change.unreplaced", view.unreplaced),
                ))
                .child(row().key("actions").child(button(
                    p,
                    "add-replacements",
                    &tn!("press.roll_change.add_replacements", view.unreplaced),
                    Kind::Secondary,
                    !s.dirty(),
                    |s, _| s.print_replacements(),
                ))),
        );
    }
    let mut actions = row()
        .key("story-actions")
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap();
    if !view.numbered && view.printed > 0 {
        actions = actions.child(button(
            p,
            "crooked",
            t!("press.roll_change.crooked"),
            if resumed && view.unreplaced == 0 {
                Kind::Secondary
            } else {
                Kind::Quiet
            },
            !s.dirty(),
            move |s, _| s.ask_misprints(id),
        ));
    }
    if resumed {
        actions = actions.child(button(
            p,
            "roll-change-done",
            t!("press.roll_change.done"),
            Kind::Quiet,
            true,
            |s, _| s.close_roll_change(),
        ));
    }
    step(
        p,
        if resumed { "resumed" } else { "ran-out" },
        if resumed {
            t!("press.roll_change.resumed_over")
        } else {
            t!("press.roll_change.over")
        },
        &t!(
            "press.roll_change.printed",
            printed = crate::i18n::count(view.printed),
            wanted = crate::i18n::count(view.wanted)
        ),
        &if resumed {
            t!("press.roll_change.resumed_detail").to_string()
        } else {
            tn!("press.roll_change.left", view.remaining)
        },
        foot.child(actions),
    )
}

/// The one next step, with its primary action and whatever stops it.
fn next(s: &Studio, p: Pal, view: &View) -> Option<El> {
    let idle = s.job.is_none();
    let over = t!("press.roll_change.next");
    let remaining = view.remaining;
    let can_print = |count: u32| idle && s.print_blocker_for(Some(count)).is_none();
    let resume_count = remaining.clamp(1, *peelwell::units::COPIES.end());
    let check = |key: &str, label: &str| {
        let checking = s.link == crate::ui::Link::Checking;
        row().key("next-actions").child(button(
            p,
            key,
            if checking {
                t!("workflow.print.blocker.checking")
            } else {
                label
            },
            Kind::Primary,
            idle && !checking && s.printer.is_some(),
            |s, _| s.verify_printer(),
        ))
    };
    let blocked = |actions: El| match &view.blocker {
        Some(blocker) => with_blocker(s, p, "next-body", actions, blocker, true),
        None => actions,
    };
    let actions_row = || {
        row()
            .key("next-actions")
            .w_full()
            .gap(8.0)
            .center_y()
            .flex_wrap()
    };
    let (title, why, actions) = match &view.stage {
        Stage::RanOut => (
            t!("press.roll_change.change_title").to_string(),
            t!("press.roll_change.change_detail").to_string(),
            check("check-roll", t!("press.roll_change.check")),
        ),
        Stage::SameRoll => (
            t!("press.roll_change.same_title").to_string(),
            t!("press.roll_change.same_detail").to_string(),
            check("check-roll", t!("press.roll_change.check_again")),
        ),
        Stage::RecordRoll(reported) => (
            t!("press.roll_change.record_title").to_string(),
            t!("press.roll_change.record_detail").to_string(),
            record_roll(s, p, reported),
        ),
        Stage::OfferTest => (
            t!("press.roll_change.test_title").to_string(),
            tn!("press.roll_change.test_detail", remaining),
            blocked(
                actions_row()
                    .child(button(
                        p,
                        "print-test-label",
                        t!("press.roll_change.print_test"),
                        Kind::Primary,
                        can_print(1),
                        |s, _| s.ask_test_label(),
                    ))
                    .child(button(
                        p,
                        "resume-without",
                        t!("press.roll_change.resume_without"),
                        Kind::Secondary,
                        can_print(resume_count),
                        |s, _| s.resume_run(),
                    )),
            ),
        ),
        Stage::CheckTest => (
            t!("press.roll_change.straight_title").to_string(),
            tn!("press.roll_change.straight_detail", remaining),
            blocked(
                actions_row()
                    .child(button(
                        p,
                        "straight-yes",
                        &tn!("press.roll_change.straight_yes", remaining),
                        Kind::Primary,
                        can_print(resume_count),
                        |s, _| s.resume_run(),
                    ))
                    .child(button(
                        p,
                        "straight-no",
                        t!("press.roll_change.straight_no"),
                        Kind::Secondary,
                        can_print(1),
                        |s, _| s.ask_test_label(),
                    )),
            ),
        ),
        Stage::Resume => (
            tn!("press.roll_change.resume", remaining),
            t!("press.roll_change.resume_detail").to_string(),
            blocked(actions_row().child(button(
                p,
                "resume-run",
                &tn!("press.roll_change.resume", remaining),
                Kind::Primary,
                can_print(resume_count),
                |s, _| s.resume_run(),
            ))),
        ),
        Stage::Resumed if view.unreplaced > 0 => (
            tn!("press.roll_change.replace", view.unreplaced),
            t!("press.roll_change.replace_detail").to_string(),
            actions_row().child(button(
                p,
                "print-replacements",
                &tn!("press.roll_change.replace", view.unreplaced),
                Kind::Primary,
                idle && !s.dirty(),
                |s, _| s.print_replacements(),
            )),
        ),
        Stage::Resumed => return None,
    };
    Some(step(p, "next", over, &title, &why, actions))
}

/// The roll the printer reports, and the one button that records it as loaded.
fn record_roll(s: &Studio, p: Pal, reported: &Reported) -> El {
    let new = matches!(reported.fix, RollFix::AddProduct(_));
    let size = crate::ui::fmt_size(reported.size.across_mm, reported.size.along_mm);
    let name = reported.name.as_str();
    let detail = if new {
        tn!(
            "press.fix.new_roll_detail",
            reported.left,
            name = name,
            size = size
        )
    } else {
        tn!(
            "press.fix.roll_detail",
            reported.left,
            name = name,
            size = size
        )
    };
    col()
        .key("record-roll")
        .w_full()
        .gap(12.0)
        .child(crate::ui_widgets::caption(p, "detail", detail))
        .child(row().key("next-actions").child(button(
            p,
            "use-reported-roll",
            if new {
                t!("press.fix.add_roll")
            } else {
                t!("press.fix.use_roll")
            },
            Kind::Primary,
            s.job.is_none(),
            |s, _| s.use_reported_roll(),
        )))
}

/// The offer to replace recorded misprints, when no roll change is under way.
pub(super) fn replacements(s: &Studio, p: Pal, proof: &Approval) -> Option<El> {
    let count = proof.unreplaced();
    if s.job.is_some() || count == 0 || proof.unconfirmed() > 0 || proof.reserves_numbers() {
        return None;
    }
    Some(banner(
        p,
        "replacements",
        Tone::Info,
        &tn!("press.misprints.title", count),
        t!("press.roll_change.replace_detail"),
        Some(button(
            p,
            "print-replacements",
            &tn!("press.roll_change.replace", count),
            Kind::Primary,
            !s.dirty() && s.status_of(proof.id) == ApprovalStatus::Current,
            |s, _| s.print_replacements(),
        )),
    ))
}
