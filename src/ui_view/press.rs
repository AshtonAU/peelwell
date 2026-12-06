//! Press: the approved proofs ready to print in a floating panel on the left, and the selected
//! proof's run in the main column: what to load, its ledger and the two print steps. The
//! printer itself sits behind the printer chip in the top bar.
use super::*;
use crate::ui::RollSize;
use crate::ui::media::{Blocker, Fix};
use crate::ui::roll_change::Stage;
use crate::ui_theme::FIELD_H;
use crate::ui_widgets::page_title;
use peelwell::stock::supplies::{Remedy, Reported, RibbonEstimate, RibbonFix, RollFix, Source};
use peelwell::{Approval, Mask, printers::Model, profiles::Offset};
use rune::Pixels;
use std::cell::RefCell;

const PANEL_HEAD_H: f32 = 48.0;

struct ProofPixels {
    mask: Mask,
    stock: [u8; 3],
    ribbon: Ribbon,
    plain: bool,
    calibration: (Offset, Model),
    shifted: bool,
    pixels: Pixels,
}

thread_local! {
    // Rune retains the pixel handle across frames. Compare content so switching between
    // documents with the same approval number cannot display the previous order's artwork.
    static PREVIEW: RefCell<Option<ProofPixels>> = const { RefCell::new(None) };
    // The small proofs in the ready-to-print list.
    static NUMBERED: RefCell<Option<NumberPreview>> = const { RefCell::new(None) };
    static SMALL: RefCell<SmallProofs> = RefCell::new(SmallProofs::default());
}

/// The ready-to-print list's small proofs, downsampled once per approval. An approval's artwork
/// is frozen, so within one open document its number always names the same proof. The cache
/// holds the approvals of one document in one view mode, every row the list shows, and starts
/// again when either changes: it never grows past one document's approvals, and a rebuild
/// finds every row it needs.
#[derive(Default)]
struct SmallProofs {
    /// The document generation and plain-view flag the proofs were drawn for.
    doc: Option<(u64, bool)>,
    items: std::collections::HashMap<u64, Pixels>,
}

impl SmallProofs {
    /// Approval `id`'s small proof in document `doc`, drawn by `make` the first time it's asked.
    fn get(&mut self, doc: (u64, bool), id: u64, make: impl FnOnce() -> Pixels) -> Pixels {
        if self.doc != Some(doc) {
            self.items.clear();
            self.doc = Some(doc);
        }
        self.items.entry(id).or_insert_with(make).clone()
    }
}

/// The small proof's stored size across, enough for a 2× display of a 58-point slot.
const SMALL_PX: u32 = 128;

/// Approval `proof`'s artwork reduced to at most `SMALL_PX` across.
fn small_pixels(proof: &Approval, plain: bool) -> Pixels {
    let (w, h, rgba) = crate::ui::shrink(
        &proof.mask,
        &proof_rgba(&proof.mask, proof, plain),
        SMALL_PX,
    );
    let pixels = Pixels::new();
    pixels.set(w, h, rgba);
    pixels
}

fn proof_rgba(mask: &Mask, proof: &Approval, plain: bool) -> Vec<u8> {
    if plain {
        mask.colourize([255, 255, 255], [0, 0, 0])
    } else {
        mask.colourize(proof.paper_rgb(), proof.ribbon.rgb())
    }
}

fn matches(c: &ProofPixels, proof: &Approval, plain: bool, calibration: (Offset, Model)) -> bool {
    c.calibration == calibration
        && c.stock == proof.paper_rgb()
        && c.ribbon == proof.ribbon
        && c.plain == plain
        && c.mask == proof.mask
}

fn fresh(proof: &Approval, plain: bool, calibration: (Offset, Model)) -> ProofPixels {
    let pixels = Pixels::new();
    let (offset, model) = calibration;
    let shifted = model
        .effective_offset(offset)
        .and_then(|o| o.shifted(&proof.mask, model.direction));
    // When preflight refuses the offset, show the original proof with its warning below.
    let mask = shifted.as_deref().unwrap_or(&proof.mask);
    pixels.set(mask.width, mask.height, proof_rgba(mask, proof, plain));
    ProofPixels {
        calibration,
        shifted: offset != Offset::default() && shifted.is_ok(),
        mask: proof.mask.clone(),
        stock: proof.paper_rgb(),
        ribbon: proof.ribbon,
        plain,
        pixels,
    }
}

/// The approved proof, lifted like a real label, at most `max_w` by `max_h` points.
fn preview(s: &Studio, p: Pal, proof: &Approval, max_w: f32, max_h: f32, plain: bool) -> El {
    let scale =
        (max_w / proof.mask.width.max(1) as f32).min(max_h / proof.mask.height.max(1) as f32);
    let model = s.job_model();
    let calibration = (s.offset_for(&model), model);
    PREVIEW.with_borrow_mut(|cache| {
        if !cache
            .as_ref()
            .is_some_and(|c| matches(c, proof, plain, calibration))
        {
            *cache = Some(fresh(proof, plain, calibration));
        }
        let cached = cache.as_ref().expect("created above");
        let label = el()
            .key("mask")
            .role("img")
            .label(if cached.shifted {
                let offset = calibration.0;
                t!(
                    "press.preview.calibrated_label",
                    name = proof.name,
                    x = format!("{:+}", offset.x),
                    y = format!("{:+}", offset.y)
                )
            } else {
                t!("press.preview.approved_label", name = proof.name)
            })
            .size(
                (proof.mask.width as f32 * scale).max(1.0),
                (proof.mask.height as f32 * scale).max(1.0),
            )
            .radius(3.0)
            .label_lift()
            .pixels(&cached.pixels);
        let offset = calibration.0;
        if offset == Offset::default() {
            return label;
        }
        let caption = if cached.shifted {
            t!(
                "press.preview.offset_caption",
                x = format!("{:+}", offset.x),
                y = format!("{:+}", offset.y)
            )
        } else {
            t!("press.preview.offset_too_far").to_owned()
        };
        col()
            .key("calibrated-proof")
            .gap(8.0)
            .center()
            .child(label)
            .child(crate::ui_widgets::caption(p, "offset-caption", caption))
    })
}

struct NumberPreview {
    key: (u64, u64, u64),
    proof: Result<Approval, String>,
}

/// The production preview shows the next serial. The sidebar retains the approved exemplar.
fn run_preview(s: &Studio, p: Pal, a: &Approval, w: f32, h: f32, plain: bool) -> El {
    let Some(template) = &a.numbered else {
        return preview(s, p, a, w, h, plain);
    };
    let range = match peelwell::device::ready(
        &s.project,
        a,
        s.status_of(a.id) == ApprovalStatus::Current,
        1,
    ) {
        Ok(Some(range)) => range,
        Err(peelwell::device::Readiness::Numbering(e)) => {
            return crate::ui_widgets::caption(p, "range-error", e);
        }
        _ => return preview(s, p, a, w, h, plain),
    };
    NUMBERED.with_borrow_mut(|cache| {
        let key = (s.generation(), a.id, range.first);
        if cache.as_ref().is_none_or(|v| v.key != key) {
            *cache = Some(NumberPreview {
                key,
                proof: template
                    .mask(range.first)
                    .map(|mask| Approval { mask, ..a.clone() }),
            });
        }
        match &cache.as_ref().expect("numbered preview").proof {
            Ok(proof) => preview(s, p, proof, w, h, plain),
            Err(error) => crate::ui_widgets::caption(p, "serial-error", error.clone()),
        }
    })
}

/// A small proof for the ready-to-print list, fitted in `w` by `h` points.
fn small_proof(s: &Studio, proof: &Approval, w: f32, h: f32, plain: bool) -> El {
    let scale = (w / proof.mask.width.max(1) as f32).min(h / proof.mask.height.max(1) as f32);
    let pixels = SMALL.with_borrow_mut(|cache| {
        cache.get((s.generation(), plain), proof.id, || {
            small_pixels(proof, plain)
        })
    });
    col().key("thumb").size(w, h).center().a11y_hidden().child(
        el().key("art")
            .size(
                (proof.mask.width as f32 * scale).max(1.0),
                (proof.mask.height as f32 * scale).max(1.0),
            )
            .radius(2.0)
            .pixels(&pixels)
            .raised(),
    )
}

/// The word for where an approval stands and its ink, and whether it's simply approved and
/// ready (the list shows the word only when it isn't).
fn proof_state(s: &Studio, p: Pal, proof: &Approval) -> (&'static str, Color, bool) {
    let id = proof.id;
    let pending = proof.unconfirmed();
    if pending > 0 && s.job.as_ref().is_none_or(|job| job.approval != id) {
        return (t!("press.state.count_needed"), p.warn, false);
    }
    match s.status_of(id) {
        ApprovalStatus::Superseded => (t!("press.state.superseded"), p.warn, false),
        ApprovalStatus::Missing => (t!("press.state.removed"), p.bad, false),
        ApprovalStatus::Current if s.job.as_ref().is_some_and(|job| job.approval == id) => {
            (t!("press.state.printing"), p.ink, false)
        }
        ApprovalStatus::Current if proof.confirmed == proof.quantity => {
            (t!("press.state.complete"), p.ok, false)
        }
        ApprovalStatus::Current => (t!("press.state.approved"), p.ok, true),
    }
}

pub(super) mod print_queue;
mod roll_change;
fn displayed_printed(s: &Studio, proof: &Approval, observed: u32) -> u32 {
    if s.job.as_ref().is_some_and(|job| job.approval == proof.id) {
        let prior = proof.confirmed - proof.segments.last().map_or(0, |s| s.confirmed);
        proof.confirmed.max((prior + observed).min(proof.sent))
    } else {
        proof.confirmed
    }
}

/// The left panel: every approved proof, newest first, with how far its run has got.
fn ready_panel(s: &Studio, p: Pal, w: f32, observed: u32) -> El {
    if s.queue.visible {
        return print_queue::panel(s, p, w);
    }
    let plain = !s.features().finishes;
    let mut list = col()
        .key("proofs")
        .w_full()
        .gap(2.0)
        .px(8.0)
        .role("listbox")
        .label(t!("press.ready.label"))
        .focus_group()
        .focus_follows();
    for proof in s.project.approvals.iter().rev() {
        let id = proof.id;
        let selected = s.selected_approval == Some(id);
        let (status, ink, plain_approved) = proof_state(s, p, proof);
        let printed_count = displayed_printed(s, proof, observed);
        let printed = crate::ui::approval::printed_of(proof, printed_count);
        let mut line = row()
            .key("quantity-row")
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                text(printed.clone())
                    .key("quantity")
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .shrink()
                    .min_w(0.0)
                    .truncate(),
            );
        if !plain_approved {
            line = line.child(
                text(format!("· {status}"))
                    .key("status")
                    .font(ty::LABEL)
                    .color(ink),
            );
        }
        let mut words = col()
            .key("words")
            .grow(1.0)
            .min_w(0.0)
            .gap(4.0)
            .a11y_hidden()
            .child(
                row()
                    .key("name-row")
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(proof.name.clone())
                            .key("name")
                            .font(ty::ROW_TITLE)
                            .color(p.ink)
                            .shrink()
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(format!("#{id}"))
                            .key("number")
                            .font(ty::MONO)
                            .color(p.accent),
                    ),
            )
            .child(line);
        if let Some(stamp) = crate::i18n::names::approval_stamp(proof) {
            words = words.child(
                text(stamp)
                    .key("approval-stamp")
                    .font(ty::META)
                    .color(p.ink2)
                    .wrap(),
            );
        }
        if !s.features().finishes {
            words = words.child(
                text(peelwell::printers::display_name(proof.printer_name()))
                    .key("printer")
                    .font(ty::SMALL)
                    .color(p.ink3),
            );
        }
        words = words.child(row().key("bar").w_full().pt(4.0).child(
            crate::ui_widgets::progress_bar(
                p,
                "progress",
                u64::from(printed_count),
                u64::from(proof.quantity),
            ),
        ));
        list = list.child(
            row()
                .key(format!("proof-{id}"))
                .role("option")
                .label(t!(
                    "press.ready.proof_label",
                    id = id,
                    name = proof.name,
                    status = status,
                    confirmed = printed_count,
                    total = proof.quantity
                ))
                .checked(selected)
                .focus_selected(selected)
                .focusable(true)
                .focus_ring(2.0, 0.0, p.accent)
                .cursor(Cursor::Pointer)
                .w_full()
                .px(10.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .radius(R_ROW)
                .fill(if selected {
                    p.select
                } else {
                    Color::TRANSPARENT
                })
                .hover(p.hover)
                .press(p.press)
                .on_press(move |s: &mut Studio| s.select_approval(id))
                .child(small_proof(s, proof, 58.0, 34.0, plain))
                .child(words),
        );
    }
    if s.project.approvals.is_empty() {
        list = list.child(
            crate::ui_widgets::caption(p, "no-proofs", t!("press.ready.empty"))
                .px(10.0)
                .py(6.0),
        );
    }
    let awaiting = s.awaiting_count();
    let mut head = row()
        .key("head")
        .w_full()
        .h(52.0)
        .px(18.0)
        .gap(8.0)
        .center_y()
        .child(overline(p, "title", t!("press.ready.heading")))
        .child(
            text(crate::i18n::count(s.ready_count()))
                .key("count")
                .font(ty::COUNT)
                .color(p.ink2),
        );
    // Interrupted runs wait for a count before they can print again.
    if awaiting > 0 {
        head = head.child(spacer()).child(
            text(tn!("press.ready.awaiting", awaiting))
                .key("awaiting")
                .font(ty::LABEL)
                .color(p.warn),
        );
    }
    let panel = sheet("queue", p).w(w).h_full().pb(12.0).child(head).child(
        col()
            .key("queue-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(list),
    );
    let panel = if s.job.is_some() {
        panel
    } else {
        let mut actions = col().key("bulk").w_full().px(8.0).gap(4.0);
        if !s.has_invalid_fields() {
            actions = actions.child(
                crate::order_view::approve_order_button(s, p, Kind::Quiet)
                    .w_full()
                    .justify_start(),
            );
        }
        if !s.queue.loading
            && s.queue.pending_segment.is_none()
            && s.project.approvals.iter().any(|a| {
                a.original_id() == a.id
                    && s.status_of(a.id) == ApprovalStatus::Current
                    && a.remaining() > 0
                    && a.unconfirmed() == 0
            })
        {
            actions = actions.child(
                crate::order_view::queue_order_button(s, p, Kind::Quiet)
                    .w_full()
                    .justify_start(),
            );
        }
        panel.child(actions)
    };
    panel.child(queue_row(s, p))
}

/// The quiet row that opens the print queue, with how many jobs wait in it.
fn queue_row(s: &Studio, p: Pal) -> El {
    let jobs = s.queue.entries.len();
    col().key("sheet-actions").w_full().px(8.0).pt(8.0).child(
        row()
            .key("show-queue")
            .role("button")
            .label(tn!("press.queue_row.label", jobs))
            .w_full()
            .h(FIELD_H)
            .pl(10.0)
            .pr(8.0)
            .gap(10.0)
            .center_y()
            .radius(R_ROW)
            .focusable(true)
            .focus_ring(2.0, 0.0, p.accent)
            .hover(p.hover)
            .press(p.press)
            .cursor(Cursor::Pointer)
            .on_press_tx(|s: &mut Studio, tx| {
                s.show_queue();
                tx.focus("back-to-proofs", true);
            })
            .child(
                icon(&icons::LIST, 16.0)
                    .key("icon")
                    .color(p.ink2)
                    .a11y_hidden(),
            )
            .child(
                text(t!("press.queue.title"))
                    .key("text")
                    .font(ty::BUTTON)
                    .color(p.ink)
                    .grow(1.0)
                    .a11y_hidden(),
            )
            .child(
                text(if jobs == 0 {
                    String::new()
                } else {
                    crate::i18n::count(jobs)
                })
                .key("count")
                .font(ty::COUNT)
                .color(p.ink2)
                .a11y_hidden(),
            )
            .child(
                icon(&icons::CHEVRON, 16.0)
                    .key("go")
                    .color(p.ink2)
                    .a11y_hidden(),
            ),
    )
}

/// Whether the density can step down and up now.
fn density_steps(s: &Studio) -> (bool, bool) {
    let busy = s.job.is_some() || s.chart_density().is_some();
    let model = s.job_model();
    let density = s.density_for(&model);
    (
        !busy && density > model.density_min,
        !busy && density < model.density_max,
    )
}

/// Where focus starts when the printer panel opens: the first printer found to choose, else
/// the adapter's Refresh; or the density field for `density`, when it can change; otherwise
/// the panel's Close button, which always can.
pub(super) fn printer_panel_focus(s: &Studio, density: bool) -> String {
    if !density {
        // The first printer found that can be chosen comes before the adapter's Refresh.
        if s.job.is_none()
            && let Some(pr) = s
                .printers
                .iter()
                .find(|pr| s.printer.as_deref() != Some(pr.id.as_str()))
        {
            return format!("printer-{}", pr.id);
        }
        return if s.usb_target()
            || s.serial_selected()
            || s.adapter == crate::ui::AdapterView::Checking
        {
            "printer-close".into()
        } else {
            "adapter-refresh".into()
        };
    }
    match density_steps(s) {
        (false, false) => "printer-close".into(),
        _ => "density-value".into(),
    }
}

/// The density control: a stepped field reading "n of max", for the model the selected proof
/// prints on.
pub(super) fn density_control(s: &Studio, p: Pal) -> El {
    let model = s.job_model();
    let density = s.density_for(&model);
    if model.density_min == model.density_max {
        return text(if model.vendor == peelwell::printers::Vendor::Phomemo {
            t!("press.density.fixed", density = density)
        } else {
            t!("press.density.by_printer").into()
        })
        .key("density")
        .font(ty::SMALL)
        .color(p.ink2);
    }
    let high = model.density_max;
    let (down, up) = density_steps(s);
    let of = t!("press.density.of_max", max = high);
    crate::ui_widgets::labelled(
        p,
        "density",
        &t!("press.density.label_model", model = model.name),
        crate::ui_widgets::stepper_value(
            p,
            "density-value",
            t!("press.density.label"),
            density.to_string(),
            Some(&of),
            (
                down,
                std::rc::Rc::new(move |s: &mut Studio| s.set_density(density.saturating_sub(1))),
            ),
            (
                up,
                std::rc::Rc::new(move |s: &mut Studio| s.set_density(density + 1)),
            ),
        )
        .w_full(),
    )
}

/// Quality or Speed for the selected proof, offered once the verified printer lists high speed
/// and experimental printing is on. Choosing the other mode asks to approve the remaining
/// labels again; the current proof keeps its own mode and counts.
fn print_mode_control(s: &Studio, p: Pal) -> Option<El> {
    let id = s.selected_approval?;
    let proof = &s.project.approvals[s.approval_ix(id)?];
    if !s.verified_speed(proof.printer_name()) {
        return None;
    }
    let changeable = s.can_change_mode(proof);
    let options = [
        ("mode-quality", peelwell::PrintMode::Quality),
        ("mode-speed", peelwell::PrintMode::Speed),
    ]
    .into_iter()
    .map(|(key, mode)| Segment {
        key,
        label: crate::i18n::names::print_mode(mode).into(),
        selected: proof.print_mode == mode,
        on: Box::new(move |s: &mut Studio| {
            if let Some(ix) = s.approval_ix(id)
                && s.can_change_mode(&s.project.approvals[ix])
                && s.project.approvals[ix].print_mode != mode
            {
                s.menu = None;
                s.prompt = Some(Prompt::ApprovePrintMode { approval: id, mode });
            }
        }),
    })
    .collect();
    Some(
        col()
            .key("print-mode")
            .w_full()
            .gap(4.0)
            .child(
                row()
                    .key("choice")
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        text(t!("press.mode.label"))
                            .key("label")
                            .grow(1.0)
                            .min_w(0.0)
                            .font(ty::BODY_BOLD)
                            .color(p.ink),
                    )
                    .child(
                        segmented_sized(
                            p,
                            "mode",
                            t!("press.mode.label"),
                            "radio",
                            options,
                            CONTROL_H,
                        )
                        .disabled(!changeable),
                    ),
            )
            .child(
                text(if changeable {
                    t!("press.mode.help")
                } else if proof.sent > proof.confirmed {
                    t!("press.mode.count_first")
                } else if proof.sent >= proof.quantity {
                    t!("press.mode.complete")
                } else {
                    t!("press.mode.save_first")
                })
                .key("help")
                .font(ty::META)
                .color(p.ink2)
                .wrap(),
            ),
    )
}

/// The printer chip's panel: the printer's state and next step, the adapter, scan results
/// with the virtual printer, Forget printer and print density. Escape or a click outside
/// closes it.
pub(super) fn printer_panel(s: &Studio, p: Pal, height: f32) -> [El; 2] {
    let busy = s.job.is_some();
    let mut body = col()
        .key("printer-body")
        .w_full()
        .gap(16.0)
        .child(crate::printer_view::status(s, p, "printer-status"))
        .child(crate::printer_view::adapter_line(s, p))
        .child(crate::printer_view::found(s, p));
    if s.printer.is_some() {
        body = body.child(
            row()
                .key("printer-actions")
                .w_full()
                .justify_end()
                .child(button(
                    p,
                    "press-forget",
                    t!("press.printer.forget"),
                    Kind::Quiet,
                    !busy && s.link != crate::ui::Link::Checking,
                    |s, _| s.forget_printer(),
                )),
        );
    }
    body = body
        .child(hairline(p, "density-rule"))
        .child(density_control(s, p));
    if let Some(mode) = print_mode_control(s, p) {
        body = body.child(mode);
    }
    body = body.child(button(
        p,
        "open-calibration",
        t!("press.printer.calibration"),
        Kind::Secondary,
        !busy,
        |s, tx| {
            s.open_calibration();
            tx.focus("quality-compare", true);
        },
    ));
    let calibration = s.menu == Some(Menu::Calibration);
    if calibration {
        body = super::calibration::body(s, p);
    }
    let panel = col()
        .key("printer-panel")
        .role("dialog")
        .label(if calibration {
            t!("press.printer.calibration")
        } else {
            t!("press.printer.title")
        })
        .anchored("printer-chip", Side::Bottom, Align::End, 8.0)
        .w(380.0)
        .radius(R_PANEL)
        .fill(p.panel)
        .border(1.0, p.rule)
        .float()
        .focus_group()
        .on_key(move |s: &mut Studio, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                s.menu = None;
                tx.focus("printer-chip", true);
                true
            } else {
                false
            }
        })
        .child(
            row()
                .key("head")
                .w_full()
                .h(PANEL_HEAD_H)
                .pl(18.0)
                .pr(8.0)
                .center_y()
                .child(
                    overline(
                        p,
                        "title",
                        if calibration {
                            t!("press.printer.calibration_title")
                        } else {
                            t!("press.printer.title")
                        },
                    )
                    .grow(1.0),
                )
                .child(icon_button(
                    p,
                    "printer-close",
                    &icons::CLOSE,
                    t!("press.printer.close"),
                    true,
                    |s, tx| {
                        s.menu = None;
                        tx.focus("printer-chip", true);
                    },
                )),
        )
        .child(
            col()
                .key("printer-scroll")
                .w_full()
                .max_h((height - MAST_H - PANEL_HEAD_H - 32.0).max(200.0))
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body.px(18.0).pb(18.0)),
        );
    let scrim = super::menus::menu_scrim(|s| s.menu = None);
    [scrim, panel]
}

fn with_inventory(s: &Studio, p: Pal, mut recipe: El, proof: &Approval, tight: bool) -> El {
    let Some(printer) = s.selected_printer().filter(|printer| !printer.is_virtual()) else {
        return recipe;
    };
    let printer_id = printer.id.clone();
    let change = button(
        p,
        "change-roll",
        t!("press.inventory.change"),
        Kind::Quiet,
        s.job.is_none(),
        move |s, tx| {
            s.open_stock_picker(printer_id.clone());
            tx.focus("stock-add", true);
        },
    );
    let loaded = s.loaded_stock();
    if let Some((product, roll)) = loaded {
        let estimate = s.roll_estimate();
        let left = estimate.map_or(roll.remaining, |e| e.left);
        let full = estimate.map_or(roll.full(product), |e| e.full);
        let source = estimate.map_or(Source::Stock, |e| e.source);
        let near_end = estimate.is_some_and(|e| e.near_end());
        let mut detail = crate::ui::fmt_size(product.across_mm, product.along_mm);
        if proof.target_model().is_ok_and(|m| m.uses_ribbon()) {
            detail.push_str(" · ");
            detail.push_str(&t!("press.load.ribbon", ribbon = ribbon_name(proof.ribbon)));
        }
        if proof.print_mode == peelwell::PrintMode::Speed {
            detail.push_str(" · ");
            detail.push_str(crate::i18n::names::print_mode(proof.print_mode));
        }
        let identity = col()
            .key("roll-product")
            .grow(1.)
            .min_w(0.)
            .gap(4.)
            .child(
                text(&product.name)
                    .key("name")
                    .font(ty::ROW_TITLE)
                    .color(p.ink)
                    .wrap(),
            )
            .child(crate::ui_widgets::caption(p, "detail", detail));
        let (left_words, full_words) = (crate::i18n::count(left), crate::i18n::count(full));
        let balance = col()
            .key("inventory-balance")
            .w(BALANCE_W)
            .gap(4.)
            .child(
                text(if source == Source::Stock {
                    t!(
                        "press.inventory.balance",
                        left = left_words,
                        full = full_words
                    )
                } else {
                    t!(
                        "press.inventory.about_balance",
                        left = left_words,
                        full = full_words
                    )
                })
                .key("value")
                .font(ty::META_STRONG)
                .color(if near_end { p.warn } else { p.ink }),
            )
            .child(
                crate::ui_widgets::progress_bar(p, "bar", u64::from(left), u64::from(full)).w(96.),
            )
            .child(crate::ui_widgets::caption(
                p,
                "source",
                match source {
                    Source::Tag => t!("press.inventory.tag"),
                    Source::Counted => t!("press.inventory.counted"),
                    Source::Stock => t!("press.inventory.book"),
                },
            ));
        recipe = recipe.child(supply_row("loaded-roll", identity, balance, change));
    } else {
        recipe = recipe.child(row().key("roll-actions").w_full().child(change));
    }
    if s.job.is_some() {
        recipe = recipe.child(crate::ui_widgets::caption(
            p,
            "roll-change-reason",
            t!("press.inventory.change_after_printing"),
        ));
    }
    // The ribbon follows the recorded roll. The smallest windows keep it to one line beside
    // the order's coverage, so the print steps stay in view.
    let ribbon = loaded
        .is_some()
        .then(|| s.ribbon_estimate())
        .flatten()
        .filter(|_| proof.target_model().is_ok_and(|m| m.uses_ribbon()));
    if loaded.is_some() && !tight && proof.target_model().is_ok_and(|m| m.uses_ribbon()) {
        if let Some(ribbon) = ribbon {
            recipe = recipe.child(ribbon_row(s, p, proof, ribbon));
        } else if let Some(fix) = s.approved_ribbon() {
            recipe = recipe.child(missing_ribbon(s, p, proof, &fix));
        }
    }
    let ribbon_line = ribbon.filter(|_| tight).map(|r| {
        text(tn!("press.ribbon.summary", r.labels))
            .key("ribbon-summary")
            .font(ty::META)
            .color(if r.low() { p.warn } else { p.ink2 })
    });
    // Stock is tracked for this run: the approval names a product, or stock holds rolls.
    let tracked = proof.stock_product.is_some()
        || s.stock_ui
            .inventory
            .as_ref()
            .is_some_and(|s| !s.rolls.is_empty());
    // A blocked run offers the printer's roll under its button; otherwise it's offered here.
    let offered_below = [s.sample_blocker(), s.batch_blocker()]
        .into_iter()
        .any(|b| {
            matches!(
                b.and_then(|b| b.fix),
                Some(Fix::Stock(Remedy::UseReported(_)))
            )
        });
    if let Some(reported) = s.reported_roll().filter(|_| tracked && !offered_below) {
        recipe = recipe.child(
            col()
                .key("inventory-suggestion")
                .w_full()
                .child(reported_offer(s, p, &reported)),
        );
    } else if let Some(product) = s.tag_suggestion()
        && s.loaded_stock()
            .is_none_or(|(loaded, _)| loaded.id != product.id)
    {
        recipe = recipe.child(crate::ui_widgets::caption(
            p,
            "inventory-suggestion",
            t!("press.inventory.suggest", name = product.name.as_str()),
        ));
    }
    let mut coverage = None;
    if tracked
        && let Ok(model) = proof.target_model()
        && let Some(product) = s.product_for_stock(
            &model,
            proof.media(),
            proof.stock,
            proof.stock_product.as_ref(),
            peelwell::labels::mask_size(&model, &proof.mask),
        )
    {
        let needed = proof.quantity.saturating_sub(proof.sent);
        let line = if loaded.is_some_and(|(p, _)| p.id == product.id) {
            s.stock_on_hand(product).map(|(_, left)| {
                let short = u64::from(needed).saturating_sub(left);
                if short == 0 {
                    t!("press.inventory.covered", left = tn!("count.labels", left))
                } else {
                    t!(
                        "press.inventory.short",
                        left = tn!("count.labels", left),
                        short = crate::i18n::count(short)
                    )
                }
            })
        } else {
            s.coverage(product, needed)
        };
        if let Some(line) = line {
            coverage = Some(
                crate::ui_widgets::caption(p, "inventory-coverage", line)
                    .shrink()
                    .min_w(0.),
            );
        }
    }
    if coverage.is_some() || ribbon_line.is_some() {
        recipe = recipe.child(
            row()
                .key("supply-summary")
                .w_full()
                .gap(12.)
                .children(coverage)
                .children(ribbon_line),
        );
    }
    recipe
}

/// The widths of the balance and action lanes beside the loaded roll and ribbon, so their
/// counts and actions line up.
const BALANCE_W: f32 = 176.;
const ACTION_W: f32 = 128.;

/// The ribbon recorded as loaded: about how many of this proof's labels it has left, warned
/// in amber at about a fifth, with its estimated length and a way to correct it.
fn ribbon_row(s: &Studio, p: Pal, proof: &Approval, ribbon: RibbonEstimate) -> El {
    let low = ribbon.low();
    let id = ribbon.id;
    let identity = col()
        .key("ribbon-identity")
        .grow(1.)
        .min_w(0.)
        .gap(4.)
        .child(
            text(t!("press.load.ribbon", ribbon = ribbon_name(proof.ribbon)))
                .key("name")
                .font(ty::ROW_TITLE)
                .color(p.ink)
                .wrap(),
        )
        .child(crate::ui_widgets::caption(
            p,
            "length",
            t!(
                "press.ribbon.length",
                left = crate::stock_view::metres(ribbon.left_mm),
                full = crate::stock_view::metres(ribbon.full_mm)
            ),
        ));
    let balance = col()
        .key("ribbon-balance")
        .w(BALANCE_W)
        .gap(4.)
        .child(
            text(tn!("press.ribbon.labels_left", ribbon.labels))
                .key("value")
                .font(ty::META_STRONG)
                .color(if low { p.warn } else { p.ink })
                .wrap(),
        )
        .child(
            crate::ui_widgets::progress_bar(
                p,
                "bar",
                u64::from(ribbon.left_mm),
                u64::from(ribbon.full_mm),
            )
            .w(96.),
        )
        .child(
            text(if low {
                t!("press.ribbon.low")
            } else {
                t!("press.ribbon.estimated")
            })
            .key("source")
            .font(ty::META)
            .color(if low { p.warn } else { p.ink2 })
            .wrap(),
        );
    supply_row(
        "loaded-ribbon",
        identity,
        balance,
        button(
            p,
            "ribbon-correct",
            t!("press.ribbon.correct"),
            Kind::Quiet,
            s.job.is_none(),
            move |s, tx| {
                s.correct_ribbon_length(id, "ribbon-correct");
                tx.focus("field-stock-amount", true);
            },
        ),
    )
}

/// One loaded supply: what it is, what's left, and its action, in lanes that line up from the
/// roll to the ribbon.
fn supply_row(key: &str, identity: El, balance: El, action: El) -> El {
    row()
        .key(key)
        .w_full()
        .gap(12.)
        .center_y()
        .child(identity)
        .child(balance)
        .child(
            row()
                .key("action-slot")
                .w(ACTION_W)
                .justify_end()
                .child(action),
        )
}

/// No ribbon is recorded for a ribbon printer: say what that costs, and offer to record the
/// approved one.
fn missing_ribbon(s: &Studio, p: Pal, proof: &Approval, fix: &RibbonFix) -> El {
    let ribbon = crate::ui::ribbon_in_sentence(proof.ribbon);
    col()
        .key("ribbon-missing")
        .w_full()
        .gap(4.)
        .child(crate::ui_widgets::caption(
            p,
            "why",
            t!("press.ribbon.none"),
        ))
        .child(row().key("actions").child(button(
            p,
            "record-ribbon",
            &match fix {
                RibbonFix::Load(_) => t!("press.ribbon.load", ribbon = ribbon),
                RibbonFix::Add { .. } => t!("press.ribbon.add", ribbon = ribbon),
            },
            Kind::Quiet,
            s.job.is_none(),
            |s, _| s.use_approved_ribbon(),
        )))
}

/// What to load in the printer, taken from the approved proof, which can't change.
fn load_recipe(s: &Studio, p: Pal, proof: &Approval, tight: bool) -> El {
    let connected = s.selected_printer().is_some_and(|pr| {
        pr.is_virtual()
            || (pr.supported(s.experimental())
                && pr.model().is_some_and(|m| m.name == proof.printer_name()))
    });
    let selected = proof.stock_product.as_ref();
    let stock_title = selected.map_or_else(|| stock_name(proof.stock), |p| p.name.as_str());
    let finishes = s.features().finishes || selected.is_some();
    // Direct thermal printers load no ribbon, so there's none to name.
    let ribbon = finishes && proof.target_model().is_ok_and(|m| m.uses_ribbon());
    let size = crate::ui::fmt_size(proof.width_mm, proof.height_mm);
    let line = |key: &str, swatch: Option<Color>, name: String, detail: Option<String>| {
        let mut words = col()
            .key("words")
            .gap(2.0)
            .min_w(0.0)
            .shrink()
            .child(text(name).key("name").font(ty::LEDE).color(p.ink).wrap());
        if let Some(d) = detail {
            words = words.child(text(d).key("detail").font(ty::META).color(p.ink2).wrap());
        }
        let mut r = row().key(key.to_string()).gap(12.0).center_y();
        if let Some(c) = swatch {
            r = r.child(
                el().key("swatch")
                    .size(22.0, 22.0)
                    .radius(11.0)
                    .fill(c)
                    .border(1.0, p.chip_line)
                    .a11y_hidden(),
            );
        }
        r.child(words)
    };
    let mut media = t!(
        "press.load.media",
        media = crate::i18n::names::media(proof.media()),
        printer = peelwell::printers::display_name(proof.printer_name()),
        size = size
    );
    if proof.print_mode == peelwell::PrintMode::Speed {
        media = format!(
            "{media} · {}",
            crate::i18n::names::print_mode(proof.print_mode)
        );
    }
    let stocked = s.loaded_stock().is_some();
    let mut recipe = if stocked {
        col().key("load").min_w(0.).grow(1.).gap(8.).child(overline(
            p,
            "over",
            t!("press.load.title"),
        ))
    } else if tight {
        let mut recipe = col().key("load").min_w(0.).shrink().gap(4.).child(overline(
            p,
            "over",
            t!("press.load.title"),
        ));
        if finishes {
            recipe = recipe.child(
                text(if ribbon {
                    t!(
                        "press.load.finish",
                        stock = stock_title,
                        ribbon = ribbon_name(proof.ribbon)
                    )
                } else {
                    t!("press.load.stock", stock = stock_title)
                })
                .key("finish")
                .font(ty::BODY_BOLD)
                .color(p.ink)
                .wrap(),
            );
        }
        recipe.child(crate::ui_widgets::caption(p, "media", media))
    } else {
        let mut recipe = col()
            .key("load")
            .min_w(220.0)
            .shrink()
            .gap(14.0)
            .role("group")
            .label(if ribbon {
                t!(
                    "press.load.finish_label",
                    stock = selected.map_or_else(
                        || crate::ui::stock_in_sentence(proof.stock),
                        |p| p.name.as_str()
                    ),
                    ribbon = crate::ui::ribbon_in_sentence(proof.ribbon)
                )
            } else if finishes {
                t!(
                    "press.load.stock_label",
                    stock = selected.map_or_else(
                        || crate::ui::stock_in_sentence(proof.stock),
                        |p| p.name.as_str()
                    )
                )
            } else {
                crate::i18n::names::load_media(proof.media()).to_string()
            })
            .child(
                text(t!("press.load.title"))
                    .key("over")
                    .font(ty::OVERLINE)
                    .text_case(rune::TextCase::Uppercase)
                    .color(if connected { p.accent } else { p.ink2 }),
            );
        if finishes {
            recipe = recipe.child(line(
                "stock",
                Some(crate::ui_theme::paper_chip(proof.paper_rgb())),
                t!("press.load.stock", stock = stock_title),
                Some(media),
            ));
            if ribbon {
                recipe = recipe.child(line(
                    "ribbon",
                    Some(ribbon_chip(proof.ribbon)),
                    t!("press.load.ribbon", ribbon = ribbon_name(proof.ribbon)),
                    None,
                ));
            }
        } else {
            recipe = recipe.child(line(
                "media",
                None,
                crate::i18n::names::media(proof.media()).to_string(),
                Some(format!(
                    "{} · {size}",
                    peelwell::printers::display_name(proof.printer_name())
                )),
            ));
        }
        recipe
    };
    if !tight && !stocked {
        recipe = recipe.child(crate::ui_widgets::caption(
            p,
            "fixed",
            t!("press.load.fixed", id = proof.id),
        ));
    }
    recipe = with_inventory(s, p, recipe, proof, tight);
    if let Some(date) = &proof.date
        && !date.stale()
    {
        recipe = recipe.child(crate::ui_widgets::caption(
            p,
            "approval-date",
            crate::i18n::names::frozen_date(date),
        ));
    }
    if let Some(r) = proof.reprint {
        recipe = recipe.child(crate::ui_widgets::caption(
            p,
            "reprint-of",
            t!("press.load.reprint_of", serial = r.number, id = r.proof),
        ));
    }
    if let Some(index) = s.project.variant_of(proof)
        && proof.numbered.is_some()
        && s.project.numbering_choice_required(index) == Ok(true)
    {
        let id = proof.id;
        recipe = recipe.child(button(
            p,
            "start-series",
            t!("press.load.new_series"),
            Kind::Secondary,
            s.job.is_none(),
            move |s, _| {
                s.edit_approved_variant(id);
                s.open_series_choice();
            },
        ));
    }
    if proof.numbered.is_some()
        && let Some(copies) = s.copies()
        && let Ok(Some(r)) = peelwell::device::ready(
            &s.project,
            proof,
            s.status_of(proof.id) == ApprovalStatus::Current,
            copies,
        )
        && let Ok(end) = r.at(copies - 1)
    {
        recipe = recipe.child(crate::ui_widgets::caption(
            p,
            "next-serials",
            t!(
                "press.load.next_serials",
                first = r.first,
                last = end,
                step = r.step
            ),
        ));
    }
    if proof.numbered.is_some()
        && s.project
            .approvals
            .iter()
            .any(|a| (a.id == proof.id || a.extra_of == Some(proof.id)) && !a.segments.is_empty())
        && proof.date_blocker().is_none()
        && s.status_of(proof.id) == ApprovalStatus::Current
        && proof.extra_of.is_none()
        && proof.sent == proof.confirmed
    {
        let id = proof.id;
        recipe = recipe.child(
            row()
                .key("reprint-controls")
                .flex_wrap()
                .center_y()
                .gap(8.0)
                .child(
                    field(
                        p,
                        &s.f.reprint_number,
                        FieldSpec::text(
                            "reprint-number",
                            t!("press.load.reprint_field"),
                            |s| &mut s.f.reprint_number,
                            |_, _| {},
                        ),
                    )
                    .w(160.0),
                )
                .child(button(
                    p,
                    "numbered-reprint",
                    t!("press.load.prepare_reprint"),
                    Kind::Secondary,
                    !s.dirty() && s.job.is_none(),
                    move |s, _| s.prepare_numbered_reprint(id),
                )),
        );
    }
    recipe
}

fn count_cell(p: Pal, key: &str, title: &str, n: u32, lead: bool) -> El {
    let mut c = col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .py(16.0)
        .gap(2.0)
        .child(
            text(crate::i18n::count(n))
                .key("n")
                .font(ty::LEDGER)
                .color(if lead { p.action } else { p.ink }),
        )
        .child(
            text(title)
                .key("title")
                .font(ty::META)
                .color(p.ink2)
                .truncate(),
        );
    // The figures stand apart in space; no rules between or around them.
    if !lead {
        c = c.pl(24.0);
    }
    c
}

/// A step card: its small-caps number, a title, a sentence, and its actions at the foot.
fn step(p: Pal, key: &str, over: &str, title: &str, why: &str, actions: El) -> El {
    sheet(key, p)
        .grow(1.0)
        .min_w(0.0)
        .px(16.0)
        .py(16.0)
        .gap(4.0)
        .child(
            text(over)
                .key("over")
                .font(ty::OVERLINE)
                .text_case(rune::TextCase::Uppercase)
                .color(p.accent),
        )
        .child(text(title).key("title").font(ty::CARD_TITLE).color(p.ink))
        .child(crate::ui_widgets::caption(p, "why", why))
        .child(el().key("space").grow(1.0).min_h(8.0))
        .child(actions)
}

fn no_proof(s: &Studio, p: Pal) -> El {
    let (title, desc) = if s.project.approvals.is_empty() {
        (
            t!("press.empty.no_proofs_title"),
            t!("press.empty.no_proofs_detail"),
        )
    } else {
        (
            t!("press.empty.select_title"),
            t!("press.empty.select_detail"),
        )
    };
    col()
        .key("run")
        .w_full()
        .gap(18.0)
        .child(page_title(p, t!("press.title"), false))
        .child(banner(
            p,
            "empty",
            Tone::Info,
            title,
            desc,
            Some(button(
                p,
                "artwork",
                t!("press.empty.open_design"),
                Kind::Secondary,
                true,
                |s, _| s.open_tab(Tab::Artwork),
            )),
        ))
}

fn extra_button(s: &Studio, p: Pal, proof: &Approval) -> El {
    let id = proof.id;
    button(
        p,
        "print-extra",
        t!("press.extra.action"),
        Kind::Secondary,
        proof.original_id() == id && s.status_of(id) == ApprovalStatus::Current && !s.dirty(),
        move |s, _| s.ask_extra(id),
    )
}

/// The queue stopped at a run that needs a different roll or ribbon. First: load these and say so.
/// Then: print a test label first, or the whole run through the queue's confirmation.
fn supply_inspection(s: &Studio, p: Pal) -> Option<El> {
    let view = s.supply_change()?;
    let actions = row().key("swap-actions").gap(8.0).center_y().flex_wrap();
    if view.loaded {
        let resume = view.copies.clamp(1, *peelwell::units::COPIES.end());
        return Some(banner(
            p,
            "swap",
            Tone::Info,
            &t!("press.swap.ready_title", name = view.name),
            t!("press.swap.ready_detail"),
            Some(
                actions
                    .child(button(
                        p,
                        "swap-test",
                        t!("press.steps.print_test"),
                        Kind::Primary,
                        s.print_blocker_for(Some(1)).is_none(),
                        |s, _| s.print_after_swap(true),
                    ))
                    .children(lineup_button(
                        s,
                        p,
                        "swap-lineup",
                        s.print_blocker_for(Some(1)).is_none(),
                    ))
                    .child(button(
                        p,
                        "swap-print",
                        &tn!("press.test.print_rest", view.copies),
                        Kind::Secondary,
                        s.print_blocker_for(Some(resume)).is_none(),
                        |s, _| s.print_after_swap(false),
                    )),
            ),
        ));
    }
    let swap = &view.swap;
    let mut lines = Vec::new();
    if let Some(roll) = &swap.roll {
        lines.push(t!(
            "press.swap.roll",
            name = roll.name.as_str(),
            size = crate::ui::fmt_size(roll.size.across_mm, roll.size.along_mm),
            id = roll.id
        ));
    }
    if let Some(name) = &swap.missing_roll {
        lines.push(t!("press.swap.no_roll", name = name.as_str()));
    }
    if let Some((_, colour)) = swap.ribbon {
        lines.push(t!(
            "press.swap.ribbon",
            colour = crate::ui::ribbon_name(colour).to_lowercase()
        ));
    }
    if let Some(colour) = swap.missing_ribbon {
        lines.push(t!(
            "press.swap.no_ribbon",
            colour = crate::ui::ribbon_name(colour).to_lowercase()
        ));
    }
    Some(banner(
        p,
        "swap",
        Tone::Warn,
        &t!("press.swap.title", name = view.name),
        &lines.join(" "),
        Some(
            actions
                .child(button(
                    p,
                    "swap-loaded",
                    t!("press.swap.loaded"),
                    Kind::Primary,
                    swap.ready(),
                    |s, _| s.confirm_supplies_loaded(),
                ))
                .child(button(
                    p,
                    "swap-cancel",
                    t!("press.swap.cancel"),
                    Kind::Secondary,
                    true,
                    |s, _| s.cancel_supply_change(),
                )),
        ),
    ))
}

/// A test label printed outside a roll change: did it print straight? Yes prints every label
/// the run still has; no prints another test label, which doesn't count either.
///
/// After a line-up label, no prints another line-up label, and a test label of the job stays
/// on offer beside it.
fn test_inspection(s: &Studio, p: Pal) -> Option<El> {
    let remaining = s.test_check()?;
    let resume = remaining.clamp(1, *peelwell::units::COPIES.end());
    let lineup = s.lineup_check();
    let one = s.print_blocker_for(Some(1)).is_none();
    let mut actions = row()
        .key("check-test")
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(button(
            p,
            "test-straight",
            &tn!("press.test.print_rest", remaining),
            Kind::Primary,
            s.print_blocker_for(Some(resume)).is_none(),
            |s, _| s.print_after_test(),
        ));
    if lineup {
        actions = actions.child(button(
            p,
            "lineup-again",
            t!("press.lineup.again"),
            Kind::Secondary,
            one && s.lineup_design().is_some(),
            |s, _| s.ask_lineup_label(),
        ));
    }
    actions = actions.child(button(
        p,
        "test-again",
        if lineup {
            t!("press.steps.print_test")
        } else {
            t!("press.roll_change.straight_no")
        },
        Kind::Secondary,
        one,
        |s, _| s.ask_sample(),
    ));
    Some(banner(
        p,
        "test-check",
        Tone::Info,
        t!("press.roll_change.straight_title"),
        &if lineup {
            tn!("press.lineup.straight_detail", remaining)
        } else {
            tn!("press.roll_change.straight_detail", remaining)
        },
        Some(actions),
    ))
}

/// "Print a line-up label…" beside a test label, when a line-up design in Settings matches
/// the selected proof's printer and label size.
fn lineup_button(s: &Studio, p: Pal, key: &str, enabled: bool) -> Option<El> {
    let design = s.lineup_design()?;
    Some(
        button(
            p,
            key,
            t!("press.steps.print_lineup"),
            Kind::Secondary,
            enabled,
            |s, _| s.ask_lineup_label(),
        )
        .help(t!("press.steps.print_lineup_help", name = design.name)),
    )
}

fn sample_inspection(s: &Studio, p: Pal) -> Option<El> {
    if s.sample_check() != Some(crate::settings::SampleCheck::Printed) {
        return None;
    }
    let mut actions = row()
        .key("inspect-sample")
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(button(
            p,
            "accept-sample",
            t!("press.sample.accept"),
            Kind::Primary,
            true,
            |s, _| s.accept_sample(),
        ));
    if s.print_blocker_for(Some(1)).is_none() {
        let test = s.selected_approval.is_some_and(|id| s.tests_with_label(id));
        actions = actions.child(button(
            p,
            "print-sample",
            if test {
                t!("press.steps.print_test")
            } else {
                t!("press.steps.print_sample")
            },
            Kind::Secondary,
            true,
            |s, _| s.ask_sample(),
        ));
    }
    Some(banner(
        p,
        "sample-check",
        Tone::Info,
        t!("press.sample.check_title"),
        t!("press.sample.check_detail"),
        Some(actions),
    ))
}

fn run_setup(s: &Studio, p: Pal, content_w: f32, tight: bool, observed: u32) -> El {
    let Some(proof) = s
        .selected_approval
        .and_then(|id| s.approval_ix(id))
        .map(|ix| &s.project.approvals[ix])
    else {
        return no_proof(s, p);
    };
    let header = proof_title(p, proof, tight);
    let artwork = proof_and_load(s, p, proof, content_w, tight).mt(if tight { 16.0 } else { 24.0 });
    let ledger = run_ledger(s, p, proof, tight, observed);
    // A run that stopped because the labels ran out keeps the next step in view.
    if let Some(change) = roll_change::panel(s, p, proof, content_w) {
        return header.child(change.mt(24.0)).child(ledger).child(artwork);
    }
    if let Some(dispatch) = dispatch_banner(s, p, proof, content_w, observed) {
        return header.child(ledger).child(dispatch.mt(16.0)).child(artwork);
    }
    let mut panel = header.child(artwork).child(ledger);
    let replacements = roll_change::replacements(s, p, proof);
    let (finished, replacements) = if proof.remaining() == 0 {
        (replacements, None)
    } else {
        (None, replacements)
    };
    match supply_inspection(s, p)
        .or_else(|| sample_inspection(s, p))
        .or_else(|| test_inspection(s, p))
        .or(finished)
        .or_else(|| approval_banner(s, p, proof))
        .or_else(|| preflight_banner(s, p, proof))
    {
        Some(status) => panel.child(status.mt(24.0)),
        None => {
            if let Some(offer) = replacements {
                panel = panel.child(offer.mt(24.0));
            }
            print_steps(s, p, content_w, tight, panel, proof)
        }
    }
}

fn proof_and_load(s: &Studio, p: Pal, proof: &Approval, content_w: f32, tight: bool) -> El {
    let side_by_side = content_w >= 620.0;
    let proof_w = if side_by_side {
        if s.loaded_stock().is_some() {
            (content_w * 0.34).min(320.)
        } else {
            (content_w * 0.52).min(420.0)
        }
    } else {
        content_w.min(420.0)
    };
    if side_by_side {
        row().key("proof-and-load").w_full().gap(40.0).center_y()
    } else {
        col().key("proof-and-load").w_full().gap(24.0)
    }
    .child(
        col()
            .key("proof-col")
            .w(proof_w)
            .center()
            .child(run_preview(
                s,
                p,
                proof,
                proof_w,
                if tight { 104.0 } else { 208.0 },
                !s.features().finishes,
            )),
    )
    .child(load_recipe(s, p, proof, tight))
}

fn proof_heading(p: Pal, proof: &Approval) -> El {
    let heading = row()
        .key("kicker")
        .gap(12.0)
        .center_y()
        .child(
            row()
                .key("approved")
                .gap(6.0)
                .center_y()
                .child(
                    icon(&icons::APPROVED, 16.0)
                        .key("icon")
                        .color(p.ok)
                        .a11y_hidden(),
                )
                .child(
                    text(t!("press.run.approved_proof", id = proof.id))
                        .key("text")
                        .font(ty::META_STRONG)
                        .color(p.ok),
                ),
        )
        .child(
            text(t!(
                "press.run.dimensions",
                size = crate::ui::fmt_size(proof.width_mm, proof.height_mm),
                dpi = proof.dpi
            ))
            .key("dimensions")
            .font(ty::META)
            .color(p.ink2),
        );
    match crate::i18n::names::approval_stamp(proof) {
        Some(stamp) => heading.child(text(stamp).key("approved-at").font(ty::META).color(p.ink2)),
        None => heading,
    }
}

fn run_ledger(s: &Studio, p: Pal, proof: &Approval, tight: bool, observed: u32) -> El {
    let printed = displayed_printed(s, proof, observed);
    let counts = row()
        .key("ledger")
        .w_full()
        .mt(if tight { 8.0 } else { 16.0 })
        .child(count_cell(
            p,
            "unsent",
            t!("press.ledger.unsent"),
            proof.remaining(),
            true,
        ))
        .child(count_cell(
            p,
            "unconfirmed",
            if s.job.as_ref().is_some_and(|j| j.approval == proof.id) {
                t!("press.ledger.awaiting_printer")
            } else {
                t!("press.ledger.awaiting_count")
            },
            proof.sent.saturating_sub(printed),
            false,
        ))
        .child(count_cell(
            p,
            "confirmed",
            t!("press.ledger.confirmed"),
            printed,
            false,
        ));
    // Misprints stay in the confirmed count; they're a figure of their own.
    let counts = match proof.misprinted() {
        0 => counts,
        misprints => counts.child(count_cell(
            p,
            "misprints",
            t!("press.ledger.misprints"),
            misprints,
            false,
        )),
    };
    let Some(segment) = proof.segments.last() else {
        return counts;
    };
    let stamp = segment
        .settled_at
        .map(|t| t!("press.ledger.counted_at", time = crate::i18n::local_time(t)))
        .or_else(|| {
            segment
                .started_at
                .map(|t| t!("press.ledger.started_at", time = crate::i18n::local_time(t)))
        });
    match stamp {
        Some(stamp) => col()
            .key("run-counts")
            .w_full()
            .gap(8.0)
            .child(counts)
            .child(text(stamp).key("run-stamp").font(ty::META).color(p.ink2)),
        None => counts,
    }
}

fn proof_title(p: Pal, proof: &Approval, tight: bool) -> El {
    col()
        .key("run")
        .w_full()
        .gap(0.0)
        .child(proof_heading(p, proof))
        .child(
            text(proof.name.clone())
                .key("name")
                .role("heading")
                .font(if tight { ty::PAGE_TITLE } else { ty::HERO })
                .color(p.ink)
                .mt(8.0)
                .truncate(),
        )
        .child(
            // The usable labels the run is for; replacements for misprints aren't more of them.
            text(tn!("count.labels", proof.wanted()))
                .key("lede")
                .font(ty::LEDE)
                .color(p.ink2)
                .mt(6.0),
        )
}

fn dispatch_banner(s: &Studio, p: Pal, proof: &Approval, content_w: f32, count: u32) -> Option<El> {
    let id = proof.id;
    if let Some(job) = &s.job {
        if let Some(control) = &job.control {
            let elapsed = job.started.elapsed().as_secs();
            let detail = if count > 0 && elapsed >= 2 && count < job.copies {
                t!(
                    "press.live.eta",
                    seconds = elapsed * u64::from(job.copies - count) / u64::from(count)
                )
            } else {
                job.printer.clone()
            };
            let status = banner(
                p,
                "active",
                Tone::Info,
                &t!("press.live.count", printed = count, total = job.copies),
                &detail,
                Some(button(
                    p,
                    "stop",
                    if control.stopping() {
                        t!("press.live.stopping")
                    } else if control.stops_after_label() {
                        t!("press.live.stop")
                    } else {
                        t!("press.live.stop_printing")
                    },
                    Kind::Secondary,
                    !control.stopping(),
                    |s, _| {
                        if let Some(c) = s.job.as_ref().and_then(|j| j.control.as_ref()) {
                            c.request_stop();
                        }
                    },
                )),
            );
            return Some(
                col().key("live-job").w_full().gap(8.0).child(status).child(
                    crate::ui_widgets::progress_bar(
                        p,
                        "progress",
                        u64::from(count),
                        u64::from(job.copies),
                    )
                    .h(8.0),
                ),
            );
        }
        return Some(banner(
            p,
            "active",
            Tone::Info,
            &t!("press.run.printing_title", id = job.approval),
            &tn!(
                "press.run.printing_detail",
                job.copies,
                printer = job.printer
            ),
            None,
        ));
    }
    if proof.unconfirmed() > 0 {
        return Some(banner(
            p,
            "open",
            Tone::Warn,
            t!("press.run.count_title"),
            t!("press.run.count_detail"),
            Some(
                (if content_w >= 640.0 { row() } else { col() })
                    .key("count-actions")
                    .gap(4.0)
                    .child(button(
                        p,
                        "reconcile",
                        t!("press.run.record_count"),
                        Kind::Secondary,
                        !s.dirty(),
                        move |s, _| s.ask_reconcile(id),
                    ))
                    .child(button(
                        p,
                        "open-last-print-log",
                        t!("press.run.open_log"),
                        Kind::Quiet,
                        true,
                        |s, _| crate::desktop::open_last_print_log(s),
                    )),
            ),
        ));
    }
    None
}

fn approval_banner(s: &Studio, p: Pal, proof: &Approval) -> Option<El> {
    let id = proof.id;
    if let Some(date) = &proof.date
        && date.stale()
    {
        return Some(banner(
            p,
            "approval-date",
            Tone::Warn,
            t!("press.run.stale_date_title"),
            &crate::i18n::names::frozen_date(date),
            Some(button(
                p,
                "renew-date",
                t!("press.run.renew_date"),
                Kind::Primary,
                !s.dirty() && s.project.variant_of(proof).is_some(),
                move |s, _| {
                    s.edit_approved_variant(id);
                    s.refresh_proof();
                },
            )),
        ));
    }
    if proof.remaining() == 0 {
        return Some(banner(
            p,
            "complete",
            Tone::Good,
            t!("press.run.complete_title"),
            &tn!("press.run.complete_detail", proof.quantity, id = id),
            Some(extra_button(s, p, proof)),
        ));
    }
    match s.status_of(id) {
        ApprovalStatus::Missing => {
            return Some(banner(
                p,
                "missing",
                Tone::Warn,
                t!("press.run.missing_title"),
                t!("press.run.missing_detail"),
                None,
            ));
        }
        ApprovalStatus::Superseded => {
            return Some(banner(
                p,
                "superseded",
                Tone::Warn,
                t!("press.run.superseded_title"),
                t!("press.run.superseded_detail"),
                Some(button(
                    p,
                    "rework",
                    t!("press.run.open_variant"),
                    Kind::Secondary,
                    true,
                    move |s, _| s.edit_approved_variant(id),
                )),
            ));
        }
        ApprovalStatus::Current => {}
    }
    None
}

fn preflight_banner(s: &Studio, p: Pal, proof: &Approval) -> Option<El> {
    let id = proof.id;
    if s.needs_speed_printer(proof) {
        let (title, body) = if s.experimental() {
            (
                t!("press.run.needs_speed_title"),
                t!("press.run.needs_speed_detail"),
            )
        } else {
            (
                t!("press.run.speed_off_title"),
                t!("press.run.speed_off_detail"),
            )
        };
        return Some(banner(
            p,
            "speed-unavailable",
            Tone::Warn,
            title,
            body,
            Some(button(
                p,
                "approve-quality",
                t!("press.run.approve_quality"),
                Kind::Secondary,
                s.can_change_mode(proof),
                move |s, _| {
                    s.prompt = Some(Prompt::ApprovePrintMode {
                        approval: id,
                        mode: peelwell::PrintMode::Quality,
                    });
                },
            )),
        ));
    }
    let preflight = s.job_for(proof, 1).and_then(|job| {
        peelwell::device::validate_proof_job(&job).map_err(crate::ui::print::job_issue_text)
    });
    if let Err(error) = preflight {
        let model = s.job_model();
        let action = if model
            .effective_offset(s.offset_for(&model))
            .and_then(|o| o.check_mask(&proof.mask, model.direction))
            .is_err()
        {
            button(
                p,
                "adjust-offset",
                t!("press.run.open_calibration"),
                Kind::Secondary,
                true,
                |s, _| s.open_calibration(),
            )
        } else {
            button(
                p,
                "edit",
                t!("press.run.open_variant"),
                Kind::Secondary,
                true,
                move |s, _| s.edit_approved_variant(id),
            )
        };
        return Some(banner(
            p,
            "preflight",
            Tone::Warn,
            t!("press.run.preflight_title"),
            &error,
            Some(action),
        ));
    }
    None
}

fn density_link(s: &Studio, p: Pal) -> El {
    let model = s.job_model();
    let density = s.density_for(&model);
    // Density lives with the printer; this opens it there.
    row()
        .key("density-link")
        .role("button")
        .label(if model.density_min == model.density_max {
            if model.vendor == peelwell::printers::Vendor::Phomemo {
                t!("press.density_link.fixed", density = density)
            } else {
                t!("press.density_link.by_printer").into()
            }
        } else {
            t!(
                "press.density_link.label",
                density = density,
                max = model.density_max
            )
        })
        .help(t!("press.density_link.help"))
        .h(CONTROL_H)
        .pl(12.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .radius(R_CONTROL)
        .fill(p.tint)
        .focusable(true)
        .focus_ring(2.0, 2.0, p.accent)
        .hover(p.hover)
        .press(p.press)
        .cursor(Cursor::Pointer)
        .on_press_tx(|s: &mut Studio, tx| {
            s.menu = Some(Menu::Printer);
            tx.focus(printer_panel_focus(s, true), true);
        })
        .child(
            text(t!("press.density_link.title"))
                .key("label")
                .font(ty::BUTTON)
                .color(p.ink2)
                .a11y_hidden(),
        )
        .child(
            text(if model.density_min == model.density_max {
                t!("press.density_link.auto").to_string()
            } else {
                t!(
                    "press.density.value",
                    density = density,
                    max = model.density_max
                )
            })
            .key("value")
            .font(ty::BUTTON)
            .color(p.ink)
            .a11y_hidden(),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, 16.0)
                .key("open")
                .color(p.ink2)
                .a11y_hidden(),
        )
}

/// A print button's actions with why it can't print under them, and the fix beside that.
fn with_blocker(s: &Studio, p: Pal, key: &str, actions: El, blocker: &Blocker, fix: bool) -> El {
    col()
        .key(key)
        .w_full()
        .gap(8.0)
        .child(actions)
        .child(crate::ui_widgets::caption(p, "blocker", &blocker.why))
        .children(
            blocker
                .fix
                .as_ref()
                .filter(|_| fix)
                .and_then(|f| fix_control(s, p, f)),
        )
}

/// The one fix for a blocked run. Each is secondary: the print button stays the primary
/// action, and changes nothing until it's pressed.
fn fix_control(s: &Studio, p: Pal, fix: &Fix) -> Option<El> {
    let idle = s.job.is_none();
    let picker = |key: &str, label: &str| {
        let printer = s.printer.clone();
        button(
            p,
            key,
            label,
            Kind::Secondary,
            idle && printer.is_some(),
            move |s, tx| {
                if let Some(id) = printer.clone() {
                    s.open_stock_picker(id);
                    tx.focus("stock-add", true);
                }
            },
        )
    };
    let control = match fix {
        Fix::Verify => button(
            p,
            "fix-verify",
            t!("printers.status.verify"),
            Kind::Secondary,
            idle && s.link != crate::ui::Link::Checking,
            |s, _| s.verify_printer(),
        ),
        Fix::ChoosePrinter => button(
            p,
            "fix-printer",
            t!("press.printer.open"),
            Kind::Secondary,
            true,
            |s, tx| {
                s.menu = Some(Menu::Printer);
                tx.focus(printer_panel_focus(s, false), true);
            },
        ),
        Fix::Stock(Remedy::UseReported(reported)) => return Some(reported_offer(s, p, reported)),
        Fix::Stock(Remedy::ChooseRoll) => picker("fix-choose-roll", t!("press.fix.choose_roll")),
        Fix::Stock(Remedy::ChooseRibbon) => {
            picker("fix-choose-ribbon", t!("press.fix.choose_ribbon"))
        }
        Fix::Stock(Remedy::CorrectRibbon(id)) => {
            let id = *id;
            button(
                p,
                "correct-ribbon",
                t!("press.fix.correct_ribbon"),
                Kind::Secondary,
                idle,
                move |s, tx| {
                    s.correct_ribbon_length(id, "correct-ribbon");
                    tx.focus("field-stock-amount", true);
                },
            )
        }
        // The roll banner above says the same words and holds this fix, in view at any size.
        Fix::Stock(Remedy::CorrectRoll(_)) => return None,
        Fix::Stock(Remedy::Settle) => button(
            p,
            "fix-settle",
            t!("press.fix.settle"),
            Kind::Secondary,
            idle,
            |s, tx| {
                s.open_stock();
                tx.focus("stock-add", true);
            },
        ),
    };
    Some(row().key("fix").child(control))
}

/// The offer to record the roll the printer reports as loaded: what it is, and the one button.
fn reported_offer(s: &Studio, p: Pal, reported: &Reported) -> El {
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
        .key("fix")
        .w_full()
        .gap(8.0)
        .child(
            text(detail)
                .key("detail")
                .font(ty::META)
                .color(p.ink2)
                .wrap(),
        )
        .child(row().key("actions").child(button(
            p,
            "use-reported-roll",
            if new {
                t!("press.fix.add_roll")
            } else {
                t!("press.fix.use_roll")
            },
            Kind::Secondary,
            s.job.is_none(),
            |s, _| s.use_reported_roll(),
        )))
}

fn print_steps(
    s: &Studio,
    p: Pal,
    content_w: f32,
    tight: bool,
    mut panel: El,
    proof: &Approval,
) -> El {
    let blocker = s.batch_blocker();
    let ready = blocker.is_none();
    let check = s.sample_check();
    let first_sample = check == Some(crate::settings::SampleCheck::Needed);
    let optional_sample = check == Some(crate::settings::SampleCheck::Accepted);
    let sample_step = first_sample || s.features().sample_step;
    // Outside a numbered run, the one label is a test label that doesn't count toward the run.
    let test_label = s.tests_with_label(proof.id);
    let sample_blocker = if sample_step {
        s.sample_blocker()
    } else {
        None
    };
    let density_link = density_link(s, p);
    let copies = field(
        p,
        &s.f.copies,
        FieldSpec::text(
            "copies",
            t!("press.run.copies"),
            |s| &mut s.f.copies,
            Studio::apply_copies,
        )
        .number(Numeric::Copies, Some(t!("press.run.copies_unit")))
        .error(s.errors.copies.as_ref())
        .inline(),
    )
    .w(176.0);
    let batch_actions = row()
        .key("batch-actions")
        .w_full()
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .child(copies)
        .child(
            button(
                p,
                "review-run",
                t!("press.run.print_batch"),
                if sample_step && !optional_sample {
                    Kind::Secondary
                } else {
                    Kind::Primary
                },
                ready,
                |s, _| s.ask_print(),
            )
            .help(t!("press.run.print_batch_help")),
        );
    // Why the batch can't print sits in its own card, under the button it explains, so it
    // stays in view at the smallest window. A fix the sample card already offers isn't
    // repeated.
    let batch_actions = match &blocker {
        Some(b) => {
            let repeated = sample_blocker
                .as_ref()
                .is_some_and(|sample| sample.fix == b.fix && !first_sample);
            with_blocker(s, p, "batch-body", batch_actions, b, !repeated)
        }
        None => batch_actions,
    };
    let mut steps = if content_w >= 640.0 {
        row().key("steps").w_full().gap(16.0).items_stretch()
    } else {
        col().key("steps").w_full().gap(16.0)
    };
    if sample_step {
        steps = steps.child(step(
            p,
            "sample",
            t!("press.steps.sample_over"),
            if test_label {
                t!("press.steps.test_title")
            } else {
                t!("press.steps.sample_title")
            },
            if first_sample {
                t!("press.sample.first_detail")
            } else if test_label {
                t!("press.steps.test_detail")
            } else {
                t!("press.steps.sample_detail")
            },
            {
                let actions = row()
                    .key("sample-actions")
                    .w_full()
                    .gap(10.0)
                    .center_y()
                    .flex_wrap()
                    .child(
                        button(
                            p,
                            "print-sample",
                            if test_label {
                                t!("press.steps.print_test")
                            } else {
                                t!("press.steps.print_sample")
                            },
                            if optional_sample {
                                Kind::Secondary
                            } else {
                                Kind::Primary
                            },
                            sample_blocker.is_none(),
                            |s, _| s.ask_sample(),
                        )
                        .help(if test_label {
                            t!("press.steps.print_test_help")
                        } else {
                            t!("press.steps.print_sample_help")
                        }),
                    )
                    .children(lineup_button(
                        s,
                        p,
                        "print-lineup",
                        sample_blocker.is_none(),
                    ))
                    .child(spacer())
                    .child(density_link);
                match &sample_blocker {
                    Some(b) => with_blocker(s, p, "sample-body", actions, b, true),
                    None => actions,
                }
            },
        ));
        if !first_sample {
            steps = steps.child(step(
                p,
                "batch",
                t!("press.steps.batch_over"),
                t!("press.steps.batch_title"),
                t!("press.steps.batch_detail"),
                batch_actions,
            ));
        }
    } else {
        steps = steps.child(step(
            p,
            "batch",
            t!("press.steps.run_over"),
            t!("press.steps.run_title"),
            t!("press.steps.run_detail"),
            row()
                .key("print-row")
                .w_full()
                .gap(10.0)
                .center_y()
                .flex_wrap()
                .child(batch_actions.grow(1.0))
                .child(density_link),
        ));
    }
    panel = panel.child(steps.mt(if tight { 12.0 } else { 24.0 }));
    if proof.original_id() == proof.id {
        panel = panel.child(
            row()
                .key("extra-run")
                .mt(16.0)
                .child(extra_button(s, p, proof)),
        );
    }
    if let Some(e) = &s.errors.copies {
        panel = panel.child(
            text(e.clone())
                .key("copies-error")
                .role("alert")
                .font(ty::META)
                .color(p.bad)
                .mt(10.0)
                .wrap(),
        );
    }
    panel
}

fn scrolling(key: &str, child: El) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(child)
}

/// The owner's count of the roll in the printer, in the roll banner: the count, Save and
/// Cancel. Enter saves and Escape cancels.
fn roll_count_editor(p: Pal, s: &Studio) -> El {
    let input = rune::text_input(&s.stock_ui.count, ty::FIELD)
        .key("field-roll-count")
        .label(t!("press.roll.count_label"))
        .single_line()
        .on_edit(|s: &mut Studio| &mut s.stock_ui.count)
        .caret(p.accent, p.accent.alpha(0.24))
        .color(p.ink)
        .grow(1.)
        .min_w(0.)
        .on_input_key(|s: &mut Studio, ev: &KeyEvent, tx: &mut Tx| match ev.key {
            Key::Enter => {
                if s.save_roll_count() {
                    tx.focus("correct-roll-count", true);
                }
                true
            }
            Key::Escape => {
                s.close_roll_count();
                tx.focus("correct-roll-count", true);
                true
            }
            _ => false,
        });
    row()
        .key("roll-count")
        .gap(8.)
        .center_y()
        .child(
            crate::ui_widgets::field_box(
                p,
                "roll-count-box",
                true,
                s.stock_ui.count_error.is_some(),
                input,
                None,
                None,
            )
            .cursor(Cursor::Text)
            .w(96.),
        )
        .child(button(
            p,
            "save-roll-count",
            t!("common.save"),
            Kind::Secondary,
            s.job.is_none(),
            |s, tx| {
                if s.save_roll_count() {
                    tx.focus("correct-roll-count", true);
                }
            },
        ))
        .child(button(
            p,
            "cancel-roll-count",
            t!("common.cancel"),
            Kind::Quiet,
            true,
            |s, tx| {
                s.close_roll_count();
                tx.focus("correct-roll-count", true);
            },
        ))
}

/// Banners above the run: unsaved changes, and a printer that needs attention.
fn notices(s: &Studio, p: Pal) -> Vec<El> {
    let mut out = Vec::new();
    let size = s.roll_size();
    // Until a new roll is in, the run-out panel speaks for the roll and the printer check.
    let roll_change = s.roll_change().map(|v| v.stage);
    let changing_roll = matches!(
        roll_change,
        Some(Stage::RanOut | Stage::SameRoll | Stage::RecordRoll(_))
    );
    let verify_roll = |s: &Studio| {
        button(
            p,
            "verify-roll",
            t!("press.roll.verify"),
            Kind::Secondary,
            s.job.is_none(),
            |s, _| s.verify_printer(),
        )
    };
    let size_words =
        |size: peelwell::labels::Preset| crate::ui::fmt_size(size.across_mm, size.along_mm);
    if let Some(RollSize::Differs { roll, label }) = size {
        // The one roll problem that matters before any other: the wrong labels are loaded.
        out.push(banner(
            p,
            "roll-size",
            Tone::Warn,
            &t!("press.roll.mismatch_title", label = size_words(label)),
            &t!(
                "press.roll.mismatch_detail",
                roll = size_words(roll),
                label = size_words(label)
            ),
            Some(
                row()
                    .key("roll-actions")
                    .gap(8.)
                    .center_y()
                    .child(button(
                        p,
                        "roll-open-design",
                        t!("press.roll.open_design"),
                        Kind::Quiet,
                        s.job.is_none(),
                        |s, _| s.open_tab(Tab::Artwork),
                    ))
                    .child(verify_roll(s)),
            ),
        ));
    } else if let Some((product, _)) = s.loaded_stock()
        && let Some(proof) = s
            .selected_approval
            .and_then(|id| s.project.approvals.iter().find(|a| a.id == id))
        && let Ok(model) = proof.target_model()
        && !product.matches_proof(
            &model,
            proof.media(),
            proof.stock_product.as_ref(),
            peelwell::labels::mask_size(&model, &proof.mask),
        )
        && let Some(printer) = s.printer.clone()
    {
        let target = proof
            .stock_product
            .as_ref()
            .map_or_else(|| stock_name(proof.stock), |p| p.name.as_str());
        out.push(banner(
            p,
            "inventory-mismatch",
            Tone::Warn,
            t!("press.inventory.mismatch"),
            &format!(
                "{} · {}",
                target,
                crate::ui::fmt_size(proof.width_mm, proof.height_mm)
            ),
            Some(button(
                p,
                "choose-matching-roll",
                t!("press.inventory.change"),
                Kind::Secondary,
                s.job.is_none(),
                move |s, tx| {
                    s.open_stock_picker(printer.clone());
                    tx.focus("stock-add", true);
                },
            )),
        ));
    } else if !changing_roll && let Some(estimate) = s.roll_estimate() {
        let left = estimate.left;
        let copies = s.copies();
        let split = s
            .selected_approval
            .and_then(|id| s.approval_ix(id))
            .is_some_and(|ix| {
                copies.is_some_and(|copies| {
                    s.queue_ready(&s.project.approvals[ix], copies)
                        .is_ok_and(|segment| {
                            segment < copies && s.print_blocker_for(Some(segment)).is_none()
                        })
                })
            });
        let (tone, detail, action) = if left == 0 && s.roll_status().is_none() {
            (Tone::Warn, t!("press.inventory.load").to_string(), None)
        } else if left == 0 {
            (
                Tone::Warn,
                t!("press.roll.empty_detail").to_string(),
                Some(verify_roll(s)),
            )
        } else if split {
            (
                Tone::Warn,
                t!(
                    "press.inventory.split",
                    needed = copies.unwrap_or(left),
                    left = left
                ),
                Some(button(
                    p,
                    "split-roll",
                    &tn!("press.roll.review_copies", left),
                    Kind::Secondary,
                    s.job.is_none(),
                    |s, _| s.review_roll_segment(),
                )),
            )
        } else if let Some(copies) = copies.filter(|&n| estimate.short_for(n)) {
            // Within the printer's own count, but past the owner's count or the stock count.
            (Tone::Warn, tn!("press.roll.run_past_end", copies), None)
        } else if estimate.near_end() {
            (Tone::Warn, t!("press.roll.near_end").to_string(), None)
        } else {
            match (size, estimate.source) {
                (_, Source::Counted) => (
                    Tone::Info,
                    t!("press.roll.counted_detail").to_string(),
                    None,
                ),
                (Some(RollSize::Matches(roll)), _) => (
                    Tone::Good,
                    t!("press.roll.matches_detail", size = size_words(roll)),
                    None,
                ),
                (Some(RollSize::Unchecked { label, .. }), _) => (
                    Tone::Info,
                    t!("press.roll.size_unknown_detail", size = size_words(label)),
                    None,
                ),
                (_, Source::Tag) => (Tone::Info, t!("press.roll.from_tag").to_string(), None),
                _ => (Tone::Info, t!("press.inventory.book").to_string(), None),
            }
        };
        // A stock count too low for the run: the fix sits under the print button.
        let short = s.stock_count_short().is_some();
        let detail = if short {
            tn!("press.inventory.stock_short", left)
        } else {
            detail
        };
        let counting = s.stock_ui.counting && left > 0;
        let (detail, action) = if counting {
            (
                s.stock_ui
                    .count_error
                    .clone()
                    .unwrap_or_else(|| t!("press.roll.count_help").into()),
                Some(roll_count_editor(p, s)),
            )
        } else if let Some(roll) = s.stock_count_short() {
            (
                detail,
                Some(
                    row()
                        .key("roll-actions")
                        .gap(8.)
                        .child(button(
                            p,
                            "adjust-stock-count",
                            t!("press.inventory.adjust_count"),
                            Kind::Secondary,
                            s.job.is_none(),
                            move |s, tx| {
                                s.adjust_stock_count(roll);
                                tx.focus("field-stock-amount", true);
                            },
                        ))
                        .children(action),
                ),
            )
        } else if left == 0 && estimate.source == Source::Stock {
            (detail, action)
        } else {
            let correct = button(
                p,
                "correct-roll-count",
                t!("press.roll.correct"),
                Kind::Quiet,
                s.job.is_none(),
                move |s, tx| match (s.roll_status(), s.loaded_stock()) {
                    (None, Some((_, roll))) => {
                        let roll = roll.id;
                        s.adjust_stock_count(roll);
                        tx.focus("field-stock-amount", true);
                    }
                    _ => {
                        s.open_roll_count();
                        tx.focus("field-roll-count", true);
                    }
                },
            );
            (
                detail,
                Some(
                    row()
                        .key("roll-actions")
                        .gap(8.)
                        .center_y()
                        .children(action)
                        .child(correct),
                ),
            )
        };
        let tone = if counting && s.stock_ui.count_error.is_some() {
            Tone::Warn
        } else {
            tone
        };
        out.push(banner(
            p,
            "roll-balance",
            tone,
            &if estimate.source == Source::Stock {
                tn!("press.roll.left", left)
            } else {
                tn!("press.roll.about_left", left)
            },
            &detail,
            action,
        ));
    } else {
        match size {
            Some(RollSize::Matches(roll)) => out.push(banner(
                p,
                "identified-roll",
                Tone::Good,
                t!("press.roll.loaded_title"),
                &t!("press.roll.matches_detail", size = size_words(roll)),
                None,
            )),
            Some(RollSize::Unchecked { tagged, label }) => out.push(banner(
                p,
                "roll-unchecked",
                Tone::Info,
                t!("press.roll.unchecked_title"),
                &if tagged {
                    t!("press.roll.size_unknown_detail", size = size_words(label))
                } else {
                    t!("press.roll.no_tag_detail", size = size_words(label))
                },
                None,
            )),
            _ => {}
        }
    }
    if s.dirty() || s.path.is_none() {
        out.push(banner(
            p,
            "unsaved",
            Tone::Warn,
            t!("press.unsaved.title"),
            t!("press.unsaved.detail"),
            Some(button(
                p,
                "save-order",
                t!("common.save"),
                Kind::Secondary,
                s.job.is_none(),
                |s, tx| s.save(tx, AfterSave::Nothing),
            )),
        ));
    }
    let summary = s.printer_summary();
    // The run that ran out, or the printer left unchecked after counting it: the panel's
    // own check is the next step. A failed check still shows here.
    let checked_by_panel = roll_change.is_some()
        && matches!(
            &s.link,
            crate::ui::Link::Unchecked
                | crate::ui::Link::Failed {
                    interrupted_proof: Some(_),
                    ..
                }
        );
    if summary.tone != Tone::Good && !checked_by_panel {
        // With the printer panel open, the panel says it in full; the banner keeps its title.
        let detail = if s.menu == Some(Menu::Printer) {
            ""
        } else {
            summary.detail.as_str()
        };
        let open = button(
            p,
            "printer-open",
            t!("press.printer.open"),
            Kind::Secondary,
            true,
            |s, tx| {
                s.menu = Some(Menu::Printer);
                tx.focus(printer_panel_focus(s, false), true);
            },
        )
        .help(t!("press.printer.open_help"));
        let action = if s.menu != Some(Menu::Printer) && s.printer.is_none() && !s.scanning {
            row()
                .key("actions")
                .gap(8.0)
                .child(crate::printer_view::try_virtual(s, p))
                .child(open)
        } else {
            open
        };
        out.push(banner(
            p,
            "printer-attention",
            summary.tone,
            &summary.title,
            detail,
            Some(action),
        ));
    }
    out
}

fn main_pad(width: f32) -> f32 {
    if width >= 1280.0 { 40.0 } else { 28.0 }
}

/// Where the run column starts in a window `width` points wide, for the toast.
pub(super) fn page_left(width: f32) -> f32 {
    if width >= 1060.0 {
        FLOAT_GAP + panel_widths(width).0 + main_pad(width)
    } else {
        FLOAT_GAP
    }
}

pub(super) fn workspace(s: &Studio, p: Pal, size: [f32; 2]) -> El {
    let width = size[0];
    let (queue_w, _) = panel_widths(width);
    let wide = width >= 1060.0;
    let pad = main_pad(width);
    let content_w = if wide {
        width - FLOAT_GAP * 2.0 - queue_w - pad * 2.0
    } else {
        width - pad * 2.0
    };
    let mut main = col()
        .key("controls")
        .w_full()
        .gap(18.0)
        .px(pad)
        .pt(24.0)
        .pb(80.0);
    for n in notices(s, p) {
        main = main.child(n);
    }
    // Read the driver once per frame so both panels and the live banner show the same count.
    let observed = s.job.as_ref().map_or(0, |job| {
        job.observed
            .load(std::sync::atomic::Ordering::Acquire)
            .min(job.copies)
    });
    main = main.child(run_setup(s, p, content_w, size[1] < 820.0, observed));
    if wide {
        row()
            .key("press-columns")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .pl(FLOAT_GAP)
            .pt(8.0)
            .pb(FLOAT_GAP)
            .child(ready_panel(s, p, queue_w, observed))
            .child(scrolling("run-scroll", main))
    } else {
        scrolling(
            "press-scroll",
            col()
                .key("press-stack")
                .w_full()
                .px(FLOAT_GAP)
                .pt(8.0)
                .gap(16.0)
                .child(ready_panel(s, p, width - FLOAT_GAP * 2.0, observed).h(320.0))
                .child(main),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_proofs_draw_each_approval_once_however_many_there_are() {
        let mut cache = SmallProofs::default();
        let drawn = std::cell::Cell::new(0);
        let draw = || {
            drawn.set(drawn.get() + 1);
            Pixels::new()
        };
        // More rows than the old 48-entry cache held, over several view rebuilds.
        for _ in 0..3 {
            for id in 1..=120 {
                cache.get((1, false), id, draw);
            }
        }
        assert_eq!(drawn.get(), 120, "every proof is drawn once");

        cache.get((2, false), 1, draw);
        assert_eq!(drawn.get(), 121, "another document starts again");
        assert_eq!(cache.items.len(), 1, "and drops the last one's proofs");
        cache.get((2, true), 1, draw);
        assert_eq!(drawn.get(), 122, "so does the plain view");
    }
}
