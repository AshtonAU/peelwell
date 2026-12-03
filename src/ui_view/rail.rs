//! The variants panel: every variant with a small proof, its detail, quantity and approval,
//! then the run's total.

use super::*;

/// The thumbnail slot, in points. Every row keeps it so names line up.
const THUMB: [f32; 2] = [58.0, 32.0];
/// The quantity column: one mono digit, and the narrowest it gets.
const DIGIT_W: f32 = 7.3;
const QTY_MIN_W: f32 = 24.0;
/// The approved-check column.
const MARK_W: f32 = 16.0;

/// Whether a current (not superseded) approval covers variant `v`.
pub(super) fn variant_approved(s: &Studio, index: usize) -> bool {
    s.project.approvals.iter().any(|a| {
        s.project.variant_of(a) == Some(index) && s.status_of(a.id) == ApprovalStatus::Current
    })
}

/// A variant's small proof, or its stock and ribbon as a tiny label until the proof is ready.
fn thumbnail(s: &Studio, p: Pal, i: usize, v: &peelwell::Variant) -> El {
    let slot = el()
        .key("thumb")
        .size(THUMB[0], THUMB[1])
        .center()
        .a11y_hidden();
    let ready = s.thumbs.get(i, v).filter(|t| t.size.0 > 0 && t.size.1 > 0);
    if let Some(t) = ready {
        let (w, h) = (t.size.0 as f32, t.size.1 as f32);
        let k = (THUMB[0] / w).min(THUMB[1] / h);
        return slot.child(
            el().key("proof")
                .size(w * k, h * k)
                .radius(3.0)
                .pixels(&t.pixels)
                .box_shadow(p.shadows.thumb),
        );
    }
    let (paper, ink) = if s.plain_proof() {
        (Color::WHITE, Color::BLACK)
    } else {
        (
            crate::ui_theme::paper_chip(v.paper_rgb()),
            ribbon_chip(v.ribbon),
        )
    };
    slot.child(
        col()
            .key("swatch")
            .size(THUMB[0], THUMB[1])
            .radius(3.0)
            .fill(paper)
            .border(1.0, p.chip_line)
            .box_shadow(p.shadows.thumb)
            .child(el().key("band").w_full().h(9.0).fill(ink))
            .child(
                el().key("line")
                    .w(30.0)
                    .h(3.0)
                    .ml(5.0)
                    .mt(6.0)
                    .radius(1.0)
                    .fill(ink.alpha(0.8)),
            ),
    )
}

pub(super) fn variant_rail(s: &Studio, p: Pal, width: f32) -> El {
    let count = s.project.variants.len();
    let total: u64 = s
        .project
        .variants
        .iter()
        .map(|v| u64::from(v.quantity))
        .sum();
    let busy = s.job.is_some();
    let finishes = s.features().finishes;
    // One width for every row's quantity, fitted to the longest, so the numbers line up.
    let longest = s
        .project
        .variants
        .iter()
        .map(|v| crate::i18n::count(v.quantity).chars().count())
        .max()
        .unwrap_or(1);
    let qty_w = (longest as f32 * DIGIT_W).max(QTY_MIN_W);
    let mut list = col()
        .key("variant-list")
        .role("listbox")
        .label(t!("rail.title"))
        .w_full()
        .gap(2.0)
        .px(8.0)
        .pb(8.0)
        .focus_group()
        .focus_follows();
    for (i, v) in s.project.variants.iter().enumerate() {
        let selected = i == s.selected;
        let approved = variant_approved(s, i);
        let detail = if !v.detail.trim().is_empty() {
            v.detail.clone()
        } else if finishes {
            t!(
                "rail.variant.finish",
                ribbon = ribbon_name(v.ribbon),
                stock = stock_name(v.stock)
            )
        } else {
            tn!("count.labels", v.quantity)
        };
        let mut item = row()
            .key(format!("variant-{i}"))
            .role("option")
            .label({
                let labels = tn!("count.labels", v.quantity);
                if finishes {
                    let name = if v.detail.trim().is_empty() {
                        v.name.clone()
                    } else {
                        format!("{} · {}", v.name, v.detail)
                    };
                    let (ribbon, stock) = (ribbon_name(v.ribbon), stock_name(v.stock));
                    if approved {
                        t!(
                            "rail.variant.label_finish_approved",
                            name = name,
                            labels = labels,
                            ribbon = ribbon,
                            stock = stock
                        )
                    } else {
                        t!(
                            "rail.variant.label_finish",
                            name = name,
                            labels = labels,
                            ribbon = ribbon,
                            stock = stock
                        )
                    }
                } else if approved {
                    t!(
                        "rail.variant.label_approved",
                        name = v.name,
                        labels = labels
                    )
                } else {
                    t!("rail.variant.label", name = v.name, labels = labels)
                }
            })
            .checked(selected)
            .focus_selected(selected)
            .focusable(true)
            .focus_ring(2.0, 0.0, p.accent)
            .w_full()
            // With the list's 2-point gap, the row pitch thumbnails count by (`ui::thumbs`).
            .h(crate::ui::RAIL_PITCH - 2.)
            .px(10.0)
            .gap(12.0)
            .center_y()
            .radius(R_ROW)
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Studio| s.select_variant(i));
        if width >= 264.0 {
            item = item.child(thumbnail(s, p, i, v));
        }
        item = item
            .child(
                col()
                    .key("text")
                    .grow(1.0)
                    .min_w(0.0)
                    .a11y_hidden()
                    .child(
                        text(v.name.clone())
                            .key("name")
                            .font(ty::ROW_TITLE)
                            .color(p.ink)
                            .truncate(),
                    )
                    .child(
                        text(detail)
                            .key("finish")
                            .font(ty::SMALL)
                            .color(p.ink2)
                            .truncate(),
                    ),
            )
            .child(
                text(crate::i18n::count(v.quantity))
                    .key("qty")
                    .font(ty::COUNT)
                    .color(p.ink)
                    .w(qty_w)
                    .align(Align::End)
                    .a11y_hidden(),
            )
            .child(if approved {
                icon(&icons::CHECK, MARK_W)
                    .key("ok")
                    .color(p.ok)
                    .a11y_hidden()
            } else {
                el().key("ok").size(MARK_W, MARK_W).a11y_hidden()
            });
        item = if selected {
            item.fill(p.select)
        } else {
            item.hover(p.hover).press(p.press)
        };
        list = list.child(item);
    }

    // The import button sits beside the total, or under it when a translation is too long to
    // share the rail's width.
    let import_words = crate::ui_widgets::rough_width(t!("rail.import_csv"), 6.7);
    let total_words = crate::ui_widgets::rough_width(t!("rail.total.caption"), 6.2);
    let stacked = s.features().order && total_words + import_words + 90.0 > width;
    let mut foot = if stacked {
        col().items_start()
    } else {
        row().center_y()
    }
    .key("rail-foot")
    .w_full()
    .pl(18.0)
    .pr(12.0)
    .py(14.0)
    .gap(12.0)
    .border_sides([1.0, 0.0, 0.0, 0.0], p.rule)
    .child(
        col()
            .key("run-total")
            .role("group")
            .label(tn!("rail.total.label", total))
            .grow(if stacked { 0.0 } else { 1.0 })
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(crate::i18n::count(total))
                    .key("value")
                    .font(ty::NUMERAL)
                    .color(p.ink)
                    .a11y_hidden(),
            )
            .child(
                text(t!("rail.total.caption"))
                    .key("label")
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .a11y_hidden(),
            ),
    );
    if s.features().order {
        foot = foot.child(
            button(
                p,
                "import-csv",
                t!("rail.import_csv"),
                Kind::Secondary,
                !busy,
                |s: &mut Studio, tx| s.import_csv_dialog(tx),
            )
            .label(t!("rail.import_csv_label"))
            .help(t!("rail.import_csv_help")),
        );
    }

    // Thumbnails render the rows on screen first; this tells them where the rail is scrolled
    // without re-running the view.
    let scrolled = s.thumbs.rail.clone();
    sheet("rail", p)
        .w(width)
        .h_full()
        .min_h(0.0)
        .child(crate::layer_view::scope_switch(s))
        .child(
            row()
                .key("rail-head")
                .w_full()
                .h(52.0)
                .pl(18.0)
                .pr(10.0)
                .gap(8.0)
                .center_y()
                .child(overline(p, "rail-title", t!("rail.title")))
                .child(
                    text(crate::i18n::count(count))
                        .key("rail-count")
                        .font(ty::COUNT)
                        .color(p.ink2)
                        .a11y_hidden(),
                )
                .child(spacer())
                .child(
                    icon_button(
                        p,
                        "add-variant",
                        &icons::PLUS,
                        t!("rail.add_variant"),
                        !busy,
                        |s: &mut Studio, tx| s.add_variant(tx),
                    )
                    .help(t!("rail.add_variant_help")),
                ),
        )
        .child(
            col()
                .key("rail-scroll")
                .scroll_edge_fade(24.0)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(move |at| {
                    scrolled.set([at.offset[1], at.viewport[1]]);
                })
                .child(list),
        )
        .child(foot)
}
