//! The print queue: approved proofs from one or more saved designs, printed one job after
//! another. It replaces the ready-to-print list in Press's left panel while it's open.
use super::*;
use crate::ui_view::menus::{Item, Popup, first_enabled, popup};

const PICK_MENU: &str = "queue-pick-menu";

/// Why the selected proof can't be added now, in a few plain words.
fn add_blocker(s: &Studio) -> Option<String> {
    if s.queue.loading {
        Some(t!("press.queue.wait_for_design").into())
    } else if s.project.approvals.is_empty() {
        Some(t!("press.queue.approve_first").into())
    } else if s.selected_approval.is_none() {
        Some(t!("press.queue.choose_proof").into())
    } else if s.dirty() || s.has_invalid_fields() {
        Some(t!("press.queue.save_first").into())
    } else if s.copies().is_none() {
        Some(t!("press.queue.copies_invalid").into())
    } else if s
        .job
        .as_ref()
        .is_some_and(|job| s.selected_approval == Some(job.approval))
    {
        Some(t!("press.queue.printing_this").into())
    } else {
        let a = &s.project.approvals[s.approval_ix(s.selected_approval?)?];
        let status = s.status_of(a.id);
        s.queue_ready(a, s.copies()?)
            .err()
            .map(|why| crate::ui::print::readiness_text(why, a, status))
    }
}

/// Why the next job can't be reviewed now.
fn review_blocker(s: &Studio) -> Option<&'static str> {
    if s.queue.entries.is_empty() {
        Some(t!("press.queue.empty_hint"))
    } else if s.job.is_some() {
        Some(t!("press.queue.wait_for_job"))
    } else if s.queue.loading {
        Some(t!("press.queue.opening"))
    } else {
        None
    }
}

fn heading(s: &Studio, p: Pal) -> El {
    let labels: u32 = s.queue.entries.iter().map(|e| e.row.copies).sum();
    row()
        .key("head")
        .w_full()
        .h(52.0)
        .pl(8.0)
        .pr(18.0)
        .gap(8.0)
        .center_y()
        .child(
            icon_button(
                p,
                "back-to-proofs",
                &icons::BACK,
                t!("press.queue.back"),
                true,
                |s, tx| {
                    s.queue.visible = false;
                    tx.focus("show-queue", true);
                },
            )
            .help(t!("press.queue.back")),
        )
        .child(
            text(t!("press.queue.title"))
                .key("title")
                .role("heading")
                .font(ty::ROW_TITLE)
                .color(p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            text(if s.queue.entries.is_empty() {
                String::new()
            } else {
                tn!("count.labels", labels)
            })
            .key("count")
            .font(ty::COUNT)
            .color(p.ink2),
        )
}

/// One add action for the selected proof, with any other proof of this design a click away.
fn add_action(s: &Studio, p: Pal) -> El {
    let busy = s.queue.loading;
    let selected = s
        .selected_approval
        .and_then(|id| s.project.approvals.iter().find(|a| a.id == id));
    let add_label = match selected {
        Some(a) => t!("press.queue.add_proof", name = a.name, id = a.id),
        None => t!("press.queue.add_any").to_string(),
    };
    let blocker = add_blocker(s);
    let mut add = col().key("add").w_full().gap(6.0).child(
        row()
            .key("add-row")
            .w_full()
            .gap(4.0)
            .child(
                icon_text_button(
                    p,
                    "queue-selected",
                    Some(&icons::PLUS),
                    &add_label,
                    Kind::Secondary,
                    blocker.is_none(),
                    |s, _| s.enqueue_selected(),
                )
                .grow(1.0)
                .min_w(0.0),
            )
            .child(
                icon_button(
                    p,
                    "queue-pick",
                    &icons::CHEVRON_DOWN,
                    t!("press.queue.pick"),
                    !busy && !s.project.approvals.is_empty(),
                    |s, tx| {
                        s.menu = Some(Menu::QueueAdd);
                        tx.focus_when_shown(first_enabled(&pick_items(s), PICK_MENU), true);
                    },
                )
                .expanded(s.menu == Some(Menu::QueueAdd))
                .fill(p.tint)
                .help(t!("press.queue.pick")),
            ),
    );
    if let Some(why) = blocker {
        add = add.child(crate::ui_widgets::caption(p, "add-reason", &why));
    } else if s.job.is_some() {
        add = add.child(crate::ui_widgets::caption(
            p,
            "add-reason",
            t!("press.queue.adds_after_job"),
        ));
    }
    add
}

/// Group copies or one of each, as a choice rather than a button naming its state.
fn order(s: &Studio, p: Pal) -> El {
    let locked = s.job.is_some() || s.queue.loading || s.queue.pending_segment.is_some();
    let collated = s.queue.collated;
    let choose = move |one_of_each: bool| -> Box<dyn Fn(&mut Studio)> {
        Box::new(move |s: &mut Studio| {
            if !locked && let Err(e) = s.queue.set_collated(one_of_each) {
                s.say(Tone::Bad, e);
            }
        })
    };
    col()
        .key("order")
        .w_full()
        .gap(8.0)
        .child(overline(p, "order-title", t!("press.queue.order_title")))
        .child(segmented_sized(
            p,
            "queue-order",
            t!("press.queue.order_label"),
            "radio",
            vec![
                Segment {
                    key: "queue-grouped",
                    label: t!("press.queue.grouped").into(),
                    selected: !collated,
                    on: choose(false),
                },
                Segment {
                    key: "queue-collated",
                    label: t!("press.queue.collated").into(),
                    selected: collated,
                    on: choose(true),
                },
            ],
            CONTROL_H,
        ))
        .child(crate::ui_widgets::caption(
            p,
            "order-hint",
            if locked {
                t!("press.queue.order_locked")
            } else if collated {
                t!("press.queue.collated_hint")
            } else {
                t!("press.queue.grouped_hint")
            },
        ))
}

fn entries(s: &Studio, p: Pal) -> El {
    let busy = s.job.is_some() || s.queue.loading;
    let mut rows = col()
        .key("rows")
        .w_full()
        .px(8.0)
        .gap(2.0)
        .role("list")
        .label(t!("press.queue.jobs_label"));
    for (i, entry) in s.queue.entries.iter().enumerate() {
        let r = &entry.row;
        let removable = !busy && (i != 0 || s.queue.pending_segment.is_none());
        let labels = tn!("count.labels", r.copies);
        // The row a run is printing from, or whose count is still settling.
        let running = i == 0 && s.queue.pending_segment.is_some();
        rows = rows.child(
            row()
                .key(format!("entry-{i}"))
                .role("listitem")
                .label(t!(
                    "press.queue.entry_label",
                    name = r.name,
                    id = r.approval,
                    labels = labels,
                    design = r.design
                ))
                .w_full()
                .pl(10.0)
                .pr(4.0)
                .py(8.0)
                .gap(10.0)
                .center_y()
                .radius(R_ROW)
                .hover(p.hover)
                .child(
                    text(crate::i18n::count(i + 1))
                        .key("position")
                        .font(ty::COUNT)
                        .color(p.ink3)
                        .w(16.0)
                        .a11y_hidden(),
                )
                .child(
                    col()
                        .key("words")
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .a11y_hidden()
                        .child(
                            row()
                                .key("name-row")
                                .w_full()
                                .gap(6.0)
                                .center_y()
                                .child(
                                    text(&r.name)
                                        .key("name")
                                        .font(ty::ROW_TITLE)
                                        .color(p.ink)
                                        .shrink()
                                        .min_w(0.0)
                                        .truncate(),
                                )
                                .child(
                                    text(format!("#{}", r.approval))
                                        .key("number")
                                        .font(ty::MONO)
                                        .color(p.ink2),
                                ),
                        )
                        .child(
                            text(if running {
                                format!(
                                    "{} · {labels} · {}",
                                    if s.job.is_some() {
                                        t!("press.state.printing")
                                    } else {
                                        t!("press.state.count_needed")
                                    },
                                    r.design
                                )
                            } else {
                                format!("{labels} · {}", r.design)
                            })
                            .key("detail")
                            .font(ty::SMALL)
                            .color(if running { p.ink } else { p.ink2 })
                            .truncate(),
                        ),
                )
                .child(
                    icon_button(
                        p,
                        &format!("remove-queue-{i}"),
                        &icons::CLOSE,
                        &t!("press.queue.remove_label", name = r.name),
                        removable,
                        {
                            let expected = r.clone();
                            move |s, _| {
                                if let Err(e) = s.queue.remove_row(i, &expected) {
                                    s.say(Tone::Bad, e);
                                }
                            }
                        },
                    )
                    .help(t!("press.queue.remove_help")),
                ),
        );
    }
    if s.queue.entries.is_empty() {
        rows = rows.child(
            col()
                .key("empty")
                .w_full()
                .px(10.0)
                .py(4.0)
                .gap(4.0)
                .child(
                    text(t!("press.queue.empty_title"))
                        .key("empty-title")
                        .font(ty::BODY_BOLD)
                        .color(p.ink),
                )
                .child(crate::ui_widgets::caption(
                    p,
                    "empty-body",
                    t!("press.queue.empty_detail"),
                )),
        );
    }
    rows
}

pub(super) fn panel(s: &Studio, p: Pal, w: f32) -> El {
    let review_reason = review_blocker(s);
    let mut footer = col()
        .key("sheet-actions")
        .w_full()
        .px(18.0)
        .pt(12.0)
        .gap(6.0)
        .child(
            button(
                p,
                "queue-next",
                if s.queue.loading {
                    t!("press.queue.opening_button")
                } else {
                    t!("press.queue.review_next")
                },
                Kind::Primary,
                review_reason.is_none(),
                |s, _| s.review_next(),
            )
            .w_full(),
        );
    if let Some(why) = review_reason {
        footer = footer.child(crate::ui_widgets::caption(p, "review-reason", why));
    }
    sheet("print-queue", p)
        .w(w)
        .h_full()
        .pb(16.0)
        .child(heading(s, p))
        .child(
            col()
                .key("queue-tools")
                .w_full()
                .px(18.0)
                .pb(24.0)
                .gap(24.0)
                .child(add_action(s, p))
                .child(order(s, p)),
        )
        .child(
            overline(p, "jobs-title", t!("press.queue.jobs_title"))
                .px(18.0)
                .pb(8.0),
        )
        .child(scrolling("entries", entries(s, p)))
        .child(footer)
}

/// The open design's current proofs, newest first, for adding one to the queue.
fn pick_items(s: &Studio) -> Vec<Item> {
    let busy = s.queue.loading;
    s.project
        .approvals
        .iter()
        .rev()
        // A proof for another roll or ribbon can wait in the queue too; it stops there for the change.
        .filter(|a| {
            s.queue_ready(a, 1)
                .map_or_else(|why| crate::ui::supply_change::swappable(&why), |_| true)
        })
        .enumerate()
        .map(|(index, a)| {
            let id = a.id;
            Item::new(
                format!("queue-pick-{index}"),
                format!("{} #{}", a.name, a.id),
                !busy,
                Box::new(move |s, _| {
                    s.select_approval(id);
                    s.enqueue_selected();
                }),
            )
            .hint(tn!("count.labels", s.remaining_of(id)))
        })
        .collect()
}

/// The menu of this design's proofs under the add action's chevron.
pub(in crate::ui_view) fn pick_menu(s: &Studio, p: Pal) -> [El; 2] {
    popup(
        p,
        Popup {
            key: PICK_MENU,
            opener: "queue-pick".into(),
            label: t!("press.queue.pick_menu").into(),
            width: 260.0,
            close: |s| s.menu = None,
        },
        pick_items(s),
    )
}
