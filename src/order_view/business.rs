//! Order editing sheets. Each applies one undoable edit to the open document.
use super::*;
use peelwell::order::{BulkEdit, JobCard, JobStatus};
use rune::TextEdit;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Business {
    current: std::cell::RefCell<Option<CurrentProofs>>,
    reference: TextEdit,
    due: TextEdit,
    notes: TextEdit,
    posted: TextEdit,
    tracking: TextEdit,
    quantity: TextEdit,
    find: TextEdit,
    replacement: TextEdit,
    rows: BTreeSet<usize>,
    stock: Option<Stock>,
    product: Option<peelwell::stock::Product>,
    ribbon: Option<Ribbon>,
    error: Option<String>,
    revision: u64,
}

struct CurrentProofs {
    revision: u64,
    proofs: usize,
    ids: Vec<Option<u64>>,
    dated: Vec<usize>,
}

pub fn status_name(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Designed => t!("job.designed"),
        JobStatus::Approved => t!("job.approved"),
        JobStatus::Printing => t!("job.printing"),
        JobStatus::Printed => t!("job.printed"),
        JobStatus::Posted => t!("job.posted"),
    }
}

fn open_card(s: &mut Studio, _: &mut Tx) {
    let c = s.project.job_card.clone().unwrap_or_default();
    s.business = Business {
        reference: TextEdit::new(&c.reference),
        due: TextEdit::new(&c.due),
        notes: TextEdit::new(&c.notes),
        posted: TextEdit::new(&c.posted),
        tracking: TextEdit::new(&c.tracking),
        revision: s.rev,
        ..Default::default()
    };
    s.prompt = Some(Prompt::JobCard);
}

pub fn toolbar(s: &Studio, p: Pal) -> El {
    let enabled = s.job.is_none();
    let mut cache = s.business.current.borrow_mut();
    if cache
        .as_ref()
        .is_some_and(|c| c.revision != s.rev || c.proofs != s.project.approvals.len())
    {
        *cache = None;
    }
    let current = cache.get_or_insert_with(|| {
        let ids = s.project.current_approvals();
        let approved: BTreeSet<_> = ids.iter().flatten().copied().collect();
        let dated = s
            .project
            .approvals
            .iter()
            .enumerate()
            .filter(|(_, a)| a.date.is_some() && approved.contains(&a.id))
            .map(|(index, _)| index)
            .collect();
        CurrentProofs {
            revision: s.rev,
            proofs: s.project.approvals.len(),
            ids,
            dated,
        }
    });
    let ids = &current.ids;
    // A date can expire at midnight while this window stays open.
    let expired = current
        .dated
        .iter()
        .filter(|&&i| {
            s.project.approvals[i]
                .date
                .as_ref()
                .is_some_and(|date| date.stale())
        })
        .count();
    let ready = ids.iter().flatten().count() - expired;
    let mut bar = row().key("order-production").w_full().center_y().gap(8.0);
    if ready > 0 && ready == ids.len() {
        bar = bar.child(queue_order_button(s, p, Kind::Primary));
    } else {
        bar = bar.child(approve_order_button(s, p, Kind::Primary));
        if ready > 0 {
            bar = bar.child(queue_order_button(s, p, Kind::Quiet));
        }
    }
    let actions = bar
        .child(button(
            p,
            "job-card",
            t!("job.card"),
            Kind::Quiet,
            enabled,
            open_card,
        ))
        .child(button(
            p,
            "bulk-edit",
            t!("job.bulk"),
            Kind::Quiet,
            enabled,
            |s, _| {
                s.business = Business {
                    rows: BTreeSet::from([s.selected]),
                    revision: s.rev,
                    ..Default::default()
                };
                s.prompt = Some(Prompt::BulkEdit);
            },
        ));
    if let Some(card) = &s.project.job_card {
        let status = s.project.job_status_for(ids);
        let meta = [&card.reference, status_name(status), &card.due]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        col()
            .key("order-work")
            .w_full()
            .gap(8.0)
            .child(actions)
            .child(
                text(meta)
                    .key("job-meta")
                    .min_w(0.)
                    .font(ty::META)
                    .color(p.ink2)
                    .truncate(),
            )
    } else {
        actions
    }
}

macro_rules! entry {
    ($s:expr,$p:expr,$name:ident,$key:literal,$label:literal) => {
        field(
            $p,
            &$s.business.$name,
            FieldSpec::text(
                $key,
                t!($label),
                |s| &mut s.business.$name,
                |s, _| s.business.error = None,
            ),
        )
    };
}

fn actions(p: Pal, enabled: bool, apply: fn(&mut Studio, &mut Tx)) -> Vec<El> {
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
        button(p, "apply", t!("common.save"), Kind::Primary, enabled, apply),
    ]
}

fn save_card(s: &mut Studio, _: &mut Tx) {
    if s.job.is_some() || s.business.revision != s.rev {
        return;
    }
    let b = &s.business;
    let card = JobCard {
        reference: b.reference.text.trim().into(),
        due: b.due.text.trim().into(),
        notes: b.notes.text.clone(),
        posted: b.posted.text.trim().into(),
        tracking: b.tracking.text.trim().into(),
    };
    if let Err(error) = card.validate() {
        s.business.error = Some(error);
        return;
    }
    s.project.job_card = (card != JobCard::default()).then_some(card);
    s.touch();
    s.prompt = None;
}

fn show_error(body: &mut Vec<El>, p: Pal, error: &Option<String>) {
    if let Some(error) = error {
        body.push(
            text(error)
                .key("problem")
                .font(ty::META)
                .color(p.bad)
                .wrap(),
        );
    }
}

pub fn card_dialog(s: &Studio, p: Pal) -> (String, Vec<El>, Vec<El>) {
    let mut body = vec![
        entry!(s, p, reference, "job-reference", "job.reference"),
        entry!(s, p, due, "job-due", "job.due"),
        entry!(s, p, notes, "job-notes", "job.notes"),
        entry!(s, p, posted, "job-posted", "job.posted_date"),
        entry!(s, p, tracking, "job-tracking", "job.tracking"),
    ];
    show_error(&mut body, p, &s.business.error);
    (
        t!("job.card").into(),
        body,
        actions(
            p,
            s.job.is_none() && s.rev == s.business.revision,
            save_card,
        ),
    )
}

fn apply_bulk(s: &mut Studio, _: &mut Tx) {
    let b = &s.business;
    if s.job.is_some() || b.revision != s.rev {
        return;
    }
    let quantity = if b.quantity.text.trim().is_empty() {
        None
    } else {
        let Some(n) = b
            .quantity
            .text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| peelwell::units::QUANTITY.contains(n))
        else {
            s.business.error = Some(t!("validation.quantity").into());
            return;
        };
        Some(n)
    };
    let edit = BulkEdit {
        quantity,
        stock: b.stock,
        product: b.product.clone(),
        ribbon: b.ribbon,
        replace: (!b.find.text.is_empty())
            .then(|| [b.find.text.clone(), b.replacement.text.clone()]),
    };
    if let Err(error) = s.project.edit_order_rows(&b.rows, &edit) {
        s.business.error = Some(error);
        return;
    }
    s.load_fields();
    s.touch();
    s.refresh_statuses();
    s.prompt = None;
}

pub fn bulk_dialog(s: &Studio, p: Pal) -> (String, Vec<El>, Vec<El>) {
    let b = &s.business;
    let mut choices = col()
        .key("bulk-choices")
        .w_full()
        .h(120.)
        .gap(4.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (i, v) in s.project.variants.iter().enumerate() {
        choices = choices.child(
            crate::ui_widgets::toggle_button(
                p,
                &format!("bulk-row-{i}"),
                &v.name,
                b.rows.contains(&i),
                true,
                move |s, _| {
                    if !s.business.rows.remove(&i) {
                        s.business.rows.insert(i);
                    }
                },
            )
            .justify_start()
            .w_full(),
        );
    }
    let stock = b
        .product
        .as_ref()
        .map(|p| p.name.as_str())
        .or_else(|| b.stock.map(stock_name))
        .unwrap_or(t!("job.keep"));
    let ribbon = b.ribbon.map(ribbon_name).unwrap_or(t!("job.keep"));
    let mut body = vec![
        row()
            .key("selection")
            .center_y()
            .gap(12.)
            .child(
                text(tn!("count.variants", b.rows.len()))
                    .font(ty::BODY_BOLD)
                    .color(p.ink),
            )
            .child(button(
                p,
                "bulk-all",
                t!("system.select_all"),
                Kind::Secondary,
                b.rows.len() < s.project.variants.len(),
                |s, _| s.business.rows = (0..s.project.variants.len()).collect(),
            )),
        choices,
        entry!(s, p, quantity, "bulk-quantity", "order.field.quantity"),
        row()
            .key("materials")
            .gap(8.)
            .child(button(
                p,
                "bulk-stock",
                &format!("{} · {stock}", t!("order.field.stock")),
                Kind::Secondary,
                true,
                |s, _| {
                    s.prompt = Some(Prompt::BulkStock);
                },
            ))
            .child(button(
                p,
                "bulk-ribbon",
                &format!("{} · {ribbon}", t!("order.field.ribbon")),
                Kind::Secondary,
                true,
                |s, _| {
                    s.prompt = Some(Prompt::BulkRibbon);
                },
            )),
        entry!(s, p, find, "bulk-find", "job.find"),
        entry!(s, p, replacement, "bulk-replace", "job.replace"),
    ];
    show_error(&mut body, p, &b.error);
    let enabled = s.job.is_none()
        && s.rev == b.revision
        && !b.rows.is_empty()
        && (!b.quantity.text.is_empty()
            || b.ribbon.is_some()
            || b.stock.is_some()
            || b.product.is_some()
            || !b.find.text.is_empty());
    (t!("job.bulk").into(), body, actions(p, enabled, apply_bulk))
}

pub fn material_dialog(
    s: &Studio,
    p: Pal,
    supply: crate::stock_view::Supply,
) -> (String, Vec<El>, Vec<El>) {
    let mut list = col()
        .key("bulk-materials")
        .w_full()
        .max_h(320.)
        .gap(4.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(button(
            p,
            "keep",
            t!("job.keep"),
            Kind::Secondary,
            true,
            move |s, _| {
                if supply == crate::stock_view::Supply::Roll {
                    s.business.stock = None;
                    s.business.product = None;
                } else {
                    s.business.ribbon = None;
                }
                s.prompt = Some(Prompt::BulkEdit);
            },
        ));
    if supply == crate::stock_view::Supply::Roll {
        for colour in Stock::ALL {
            list = list.child(button(
                p,
                &format!("bulk-stock-{colour:?}"),
                stock_name(colour),
                Kind::Secondary,
                true,
                move |s, _| {
                    s.business.stock = Some(colour);
                    s.business.product = None;
                    s.prompt = Some(Prompt::BulkEdit);
                },
            ));
        }
        if let Some(inventory) = &s.stock_ui.inventory {
            for product in inventory
                .products
                .iter()
                .filter(|p| p.fits_design(&s.project.master))
            {
                let choice = product.clone();
                list = list.child(button(
                    p,
                    &format!("bulk-product-{}", product.id),
                    &product.name,
                    Kind::Secondary,
                    true,
                    move |s, _| {
                        s.business.stock = None;
                        s.business.product = Some(choice.clone());
                        s.prompt = Some(Prompt::BulkEdit);
                    },
                ));
            }
        }
    } else {
        for ribbon in Ribbon::ALL {
            list = list.child(button(
                p,
                &format!("bulk-ribbon-{ribbon:?}"),
                ribbon_name(ribbon),
                Kind::Secondary,
                true,
                move |s, _| {
                    s.business.ribbon = Some(ribbon);
                    s.prompt = Some(Prompt::BulkEdit);
                },
            ));
        }
    }
    let title = if supply == crate::stock_view::Supply::Roll {
        t!("order.field.stock")
    } else {
        t!("order.field.ribbon")
    };
    (
        title.into(),
        vec![list],
        vec![
            spacer(),
            button(
                p,
                "cancel",
                t!("common.cancel"),
                Kind::Secondary,
                true,
                |s, _| s.prompt = Some(Prompt::BulkEdit),
            ),
        ],
    )
}
