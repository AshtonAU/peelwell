//! The canvas: the label on the desk with its dimensions, edge guide and fit note, and the
//! floating toolbar under it.

use super::*;
use crate::canvas::{self, Grip, ProofGrid, scaled_rect};
use crate::settings::ProofView;

/// Room kept on each side of the label for the height dimension and the desk around it: an
/// eighth of the canvas, within these bounds.
const SIDE_ROOM: [f32; 2] = [56.0, 100.0];
/// The width dimension above the label, and the fit note and dot check line under it, each
/// with its gap.
const ABOVE: f32 = 16.0 + 22.0;
const BELOW: f32 = 22.0 + 20.0 + STATUS_GAP + super::dot_check::LINE_H;
/// Between the fit note and the dot check line: one status group.
const STATUS_GAP: f32 = 4.0;
/// Breathing room above and below the whole group.
const MARGIN_Y: f32 = 24.0;
/// The largest magnification: a tiny tag shouldn't fill the desk.
const MAX_SCALE: f32 = 4.0;

pub(super) fn workbench(s: &Studio, p: Pal, area: [f32; 2], cx: &Cx<Studio>) -> El {
    let device_scale = cx.env().scale;
    s.canvas.device_scale.set(device_scale);
    let percent = zoom_percent(s, area, device_scale);
    let mut grid = proof_grid(s, area, device_scale);
    let snap = |v: f32| (v * device_scale + 0.5).floor() / device_scale;
    let pan = s.canvas.pan.map(snap);
    let visible = visible_pixels(grid, area, pan);
    let layout_origin = cx
        .layout_with("proof-frame/proof", |r| [r[0], r[1]])
        .unwrap_or([0.; 2]);
    let origin = layout_origin.map(snap);
    grid.origin = [origin[0] + pan[0], origin[1] + pan[1]];
    let correction = [origin[0] - layout_origin[0], origin[1] - layout_origin[1]];
    let mut stage = col()
        .key("stage-area")
        .paint_order(1)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .clip_rounded(0.)
        .focusable(true)
        .focus_ring(1., 0., p.accent)
        .label(t!("stage.canvas_label"))
        .on_key(move |s: &mut Studio, e, _| {
            if s.canvas.zoom.is_none() {
                return false;
            }
            let direction = match e.key {
                Key::PageUp => 1.,
                Key::PageDown => -1.,
                _ => return false,
            };
            let axis = usize::from(!e.mods.shift);
            let [w, h] = proof_grid(s, area, device_scale).size;
            let limit = [w, h][axis] / 2.;
            s.canvas.pan[axis] =
                (s.canvas.pan[axis] + direction * area[axis] / 2.).clamp(-limit, limit);
            true
        })
        .on_wheel(move |s: &mut Studio, e, _| {
            if e.mods.cmd || e.mods.ctrl {
                if e.dy != 0. {
                    s.canvas.step_zoom(percent, e.dy > 0.);
                }
            } else if s.canvas.zoom.is_some() {
                let [w, h] = proof_grid(s, area, device_scale).size;
                s.canvas.pan[0] = (s.canvas.pan[0] + if e.mods.shift { e.dy } else { e.dx })
                    .clamp(-w / 2., w / 2.);
                s.canvas.pan[1] =
                    (s.canvas.pan[1] + if e.mods.shift { 0. } else { e.dy }).clamp(-h / 2., h / 2.);
            } else {
                return false;
            }
            true
        })
        .child(proof_frame(s, p, area, grid, visible, correction).offset(pan[0], pan[1]));
    if s.job.is_none() && s.prompt.is_none() && s.menu.is_none() {
        stage =
            stage
                .accepts_files(Studio::image_path)
                .on_drop_files(|s: &mut Studio, paths, _| {
                    for path in paths {
                        if let Err(error) = s.add_image(path.clone()) {
                            s.say(Tone::Bad, error);
                            break;
                        }
                    }
                });
    }
    if s.canvas.rulers
        && let Some(mask) = &s.proof_mask
        && let Some([sx, sy]) = cx.layout_with("stage-area", |r| [r[0], r[1]])
    {
        // Rune layout reads omit the visual offset used to pan the frame.
        let zero = [grid.origin[0] - sx, grid.origin[1] - sy];
        let mm = grid
            .pitch
            .map(|k| k * peelwell::units::dots_per_mm(mask.dpi));
        stage = stage.child(rulers(p, area, zero, mm));
    }
    col()
        .key("workbench")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(super::canvas_controls::precision_bar(s, p, percent))
        .child(stage)
        .child(
            row()
                .key("toolbar-lane")
                .w_full()
                .px(FLOAT_GAP)
                .justify_center()
                .child(toolbar(s, p, area[0] - 2.0 * FLOAT_GAP)),
        )
}

/// The one toolbar under the label: what the canvas shows, the edge guide, and the artwork's
/// editors.
fn toolbar(s: &Studio, p: Pal, width: f32) -> El {
    let free = s.job.is_none();
    let mut bar = row()
        .key("stage-tools")
        .role("toolbar")
        .label(t!("stage.toolbar.label"))
        .h(48.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(R_PANEL)
        .fill(p.panel)
        .float()
        .min_w(0.0);
    let view = s.proof_view();
    let finishes = s.features().finishes;
    let mut views = vec![
        Segment {
            key: "view-artwork",
            label: t!("stage.toolbar.view_artwork").into(),
            selected: view == ProofView::Artwork,
            on: Box::new(|s: &mut Studio| s.set_proof_view(ProofView::Artwork)),
        },
        Segment {
            key: "view-material",
            label: t!("stage.toolbar.view_print").into(),
            // Without finishes the print view is already black on white.
            selected: view == ProofView::Finish || (view == ProofView::Plain && !finishes),
            on: Box::new(|s: &mut Studio| s.set_proof_view(ProofView::Finish)),
        },
    ];
    if finishes {
        views.push(Segment {
            key: "view-dots",
            label: t!("stage.toolbar.view_dots").into(),
            selected: view == ProofView::Plain,
            on: Box::new(|s: &mut Studio| s.set_proof_view(ProofView::Plain)),
        });
    }
    // In a narrow translation, keep the action names and trade their icons for room.
    let view_width: f32 = views
        .iter()
        .map(|v| 30.0 + crate::ui_widgets::rough_width(&v.label, 6.7))
        .sum();
    let action_width = |label: &str| 48.0 + crate::ui_widgets::rough_width(label, 6.7);
    let mut full_width = 84.0 + view_width + action_width(t!("stage.toolbar.layers"));
    if s.features().assets {
        full_width += action_width(t!("stage.toolbar.assets"));
    }
    let show_icons = full_width <= width;
    bar = bar.child(
        segmented_sized(
            p,
            "proof-view",
            t!("stage.toolbar.view_label"),
            "radio",
            views,
            crate::ui_theme::CONTROL_H,
        )
        .help(t!("stage.toolbar.view_help", shortcut = shortcut("Y"))),
    );
    let on = s.edge_guide;
    let guide = icon_button(
        p,
        "edge-guide",
        &icons::EDGE,
        t!("stage.toolbar.edge_guide"),
        true,
        |s, _| s.edge_guide = !s.edge_guide,
    )
    .help(t!("stage.toolbar.edge_guide_help"))
    .role("switch")
    .checked(on)
    .fill(if on { p.select } else { p.panel });
    bar = bar
        .child(guide)
        .child(
            el().key("divider")
                .w(1.0)
                .h(22.0)
                .mx(6.0)
                .fill(p.rule)
                .a11y_hidden(),
        )
        .child(
            icon_text_button(
                p,
                "stage-edit-layers",
                show_icons.then_some(&icons::PENCIL),
                t!("stage.toolbar.layers"),
                Kind::Quiet,
                free,
                |s, _| s.open_layers(),
            )
            .help(t!("stage.toolbar.layers_help")),
        );
    if s.features().assets {
        bar = bar.child(
            icon_text_button(
                p,
                "stage-assets",
                show_icons.then_some(&icons::GRID),
                t!("stage.toolbar.assets"),
                Kind::Quiet,
                free,
                |s: &mut Studio, _| s.open_assets(),
            )
            .help(t!("stage.toolbar.assets_help")),
        );
    }
    bar
}

/// What the canvas says about how the current mask fits the printer.
pub(super) struct FitNote {
    pub tone: Tone,
    /// The verdict, in full ink: "Fits the M3".
    pub lead: String,
    /// The facts after it, in quiet ink.
    pub facts: String,
    /// Every caveat, for the tooltip and screen readers.
    pub full: String,
}

/// What the edge guide says about the current mask, and how urgently.
pub(super) fn fit_note(s: &Studio) -> Option<FitNote> {
    let mask = s.proof_mask.as_ref()?;
    let dots = t!(
        "stage.fit.dots",
        width = mask.width,
        height = mask.height,
        dpi = mask.dpi
    );
    let note = |tone, lead: String, facts: String, full: String| FitNote {
        tone,
        lead,
        facts,
        full,
    };
    if let Some(reason) = &s.proof_error {
        return Some(note(
            Tone::Bad,
            t!("stage.fit.approval_blocked").into(),
            reason.clone(),
            reason.clone(),
        ));
    }
    let Some(model) = s
        .project
        .master
        .printer_model()
        .filter(|m| m.dpi == mask.dpi)
    else {
        let printer = s.project.master.printer_name();
        return Some(note(
            Tone::Warn,
            t!("stage.fit.no_profile").into(),
            format!("{dots} · {}", t!("stage.fit.limits_unknown")),
            t!(
                "stage.fit.no_profile_detail",
                printer = printer,
                dpi = mask.dpi
            ),
        ));
    };
    let fit = peelwell::device::fit(&model, mask);
    let mm = |dots: u32| peelwell::units::dots_to_mm(dots, mask.dpi);
    let across = model.across(mask.width, mask.height);
    if fit.head_excess > 0 {
        let (lead, full) = if model.direction.sideways() {
            (
                t!("stage.fit.too_tall", printer = model.name),
                t!(
                    "stage.fit.over_head_tall_detail",
                    dots = across,
                    excess = fit.head_excess,
                    printer = model.name,
                    head = model.head_dots
                ),
            )
        } else {
            (
                t!("stage.fit.too_wide", printer = model.name),
                t!(
                    "stage.fit.over_head_wide_detail",
                    dots = across,
                    excess = fit.head_excess,
                    printer = model.name,
                    head = model.head_dots
                ),
            )
        };
        return Some(note(
            Tone::Bad,
            lead,
            t!(
                "stage.fit.over_head",
                dots = across,
                excess = fit.head_excess,
                head = model.head_dots
            ),
            full,
        ));
    }
    if fit.feed_excess > 0 {
        let along = model.along(mask.width, mask.height);
        let max = format!(
            "{} {}",
            crate::ui::fmt_mm(mm(model.max_feed_dots.unwrap_or_default())),
            crate::ui::unit()
        );
        return Some(note(
            Tone::Bad,
            t!("stage.fit.too_long", printer = model.name),
            t!(
                "stage.fit.over_feed",
                dots = along,
                excess = fit.feed_excess,
                max = max
            ),
            t!(
                "stage.fit.over_feed_detail",
                dots = along,
                excess = fit.feed_excess,
                printer = model.name,
                max = max
            ),
        ));
    }
    let fits = t!("stage.fit.fits", printer = model.name);
    Some(match fit.margin_dots {
        None => note(
            Tone::Warn,
            t!("stage.fit.nothing_prints").into(),
            format!("{dots} · {}", t!("stage.fit.no_inked_dots")),
            t!("stage.fit.nothing_prints_detail").into(),
        ),
        // A warning leads; the verdict and facts follow, quieter.
        Some(0) => note(
            Tone::Warn,
            t!("stage.fit.ink_touches").into(),
            format!("{fits} · {dots}"),
            t!(
                "stage.fit.ink_touches_detail",
                printer = model.name,
                head = model.head_dots
            ),
        ),
        Some(d) => {
            let gap = format!("{} {}", crate::ui::fmt_mm(mm(d)), crate::ui::unit());
            note(
                Tone::Info,
                fits,
                format!("{dots} · {}", t!("stage.fit.ink_gap", gap = gap)),
                t!(
                    "stage.fit.ink_gap_detail",
                    printer = model.name,
                    head = model.head_dots,
                    dots = across,
                    gap = gap
                ),
            )
        }
    })
}

pub(super) fn guide_box(key: &str, x: f32, y: f32, w: f32, h: f32, color: Color) -> El {
    el().key(key.to_string())
        .absolute(x, y)
        .size(w.max(1.0), h.max(1.0))
        .border(1.0, color)
        .border_dash(5.0, 3.0)
        .a11y_hidden()
}

fn dim_line(p: Pal, key: &str, vertical: bool) -> El {
    let e = el().key(key.to_string()).grow(1.0).fill(p.ink2.alpha(0.45));
    if vertical { e.w(1.0) } else { e.h(1.0) }
}

/// A length beside the label, in the unit chosen in Settings.
fn length(mm: f32) -> String {
    format!("{} {}", crate::ui::fmt_mm(mm), crate::ui::unit())
}

fn proof_dots(s: &Studio) -> (f32, f32) {
    let m = &s.project.master;
    match &s.proof_mask {
        Some(mask) => (mask.width.max(1) as f32, mask.height.max(1) as f32),
        None => {
            let dots = |mm: f32| {
                (peelwell::units::fractional_dots(mm.max(1.), f32::from(m.dpi.max(1)))).max(1.0)
            };
            (dots(m.width_mm), dots(m.height_mm))
        }
    }
}

fn points_per_dot(s: &Studio, area: [f32; 2], device_scale: f32) -> f32 {
    let (dw, dh) = proof_dots(s);
    let side = (area[0] * 0.125).clamp(SIDE_ROOM[0], SIDE_ROOM[1]);
    let avail_w = (area[0] - 2.0 * side).max(120.0);
    let avail_h = (area[1] - ABOVE - BELOW - 2.0 * MARGIN_Y).max(80.0);
    s.canvas
        .scale()
        .map(|pixels_per_dot| pixels_per_dot / device_scale)
        .unwrap_or_else(|| (avail_w / dw).min(avail_h / dh).min(MAX_SCALE))
}

/// The label's size on screen, including the room for its dimensions.
fn proof_grid(s: &Studio, area: [f32; 2], device_scale: f32) -> ProofGrid {
    let (dw, dh) = proof_dots(s);
    let k = points_per_dot(s, area, device_scale);
    ProofGrid::new([dw.round() as u32, dh.round() as u32], k, device_scale)
}

pub(super) fn zoom_percent(s: &Studio, area: [f32; 2], device_scale: f32) -> f32 {
    points_per_dot(s, area, device_scale) * device_scale * 100.
}

/// Visible destination pixels relative to the label. The dimensions and status above and
/// below the label can shift its centre vertically; include that space on both sides.
fn visible_pixels(grid: ProofGrid, area: [f32; 2], pan: [f32; 2]) -> [u32; 4] {
    let size = grid.size;
    let dpr = grid.dpr;
    let mut bounds = [0; 4];
    for axis in 0..2 {
        let start = (size[axis] - area[axis]) / 2. - pan[axis];
        let margin = if axis == 1 { ABOVE.max(BELOW) } else { 1.0 };
        let limit = grid.extent[axis];
        bounds[axis] = (((start - margin) * dpr).floor() as u32).min(limit);
        bounds[axis + 2] = (((start + area[axis] + margin) * dpr).ceil() as u32).min(limit);
    }
    bounds
}

fn proof_frame(
    s: &Studio,
    p: Pal,
    area: [f32; 2],
    grid: ProofGrid,
    visible: [u32; 4],
    correction: [f32; 2],
) -> El {
    let m = &s.project.master;
    let [w, h] = grid.size;
    let pitch = grid.pitch;
    let name = s
        .project
        .variants
        .get(s.selected)
        .map_or_else(String::new, |v| v.name.clone());
    let label = match (&s.proof_mask, &s.proof_error) {
        (Some(mask), _) => {
            let sheet = col()
                .key("proof")
                .role("img")
                .label({
                    let size = crate::ui::fmt_size(m.width_mm, m.height_mm);
                    match s.proof_view() {
                        ProofView::Artwork => {
                            t!("stage.proof.label_artwork", name = name, size = size)
                        }
                        _ if s.plain_proof() => {
                            t!("stage.proof.label_dots", name = name, size = size)
                        }
                        _ => t!("stage.proof.label_material", name = name, size = size),
                    }
                })
                .size(w, h);
            let mut canvas = el()
                .key("canvas-content")
                .absolute(correction[0], correction[1])
                .size(w, h)
                .child(
                    el().key("canvas-proof-pixels")
                        .size(w, h)
                        .radius(3.0)
                        .label_lift()
                        .child(if s.proof_view() == ProofView::Artwork {
                            s.set_artwork_viewport(grid.extent, visible);
                            s.artwork_pixels(w, h, p)
                        } else {
                            let v = &s.project.variants[s.selected];
                            s.print_pixels(
                                mask,
                                if s.plain_proof() {
                                    [[255; 3], [0; 3]]
                                } else {
                                    [v.paper_rgb(), v.ribbon.rgb()]
                                },
                                grid,
                                visible,
                            )
                        }),
                );
            if s.edge_guide {
                // The label edge just outside the dots, then the inked area from the mask.
                canvas = canvas.child(
                    guide_box("edge", -6.0, -6.0, w + 12.0, h + 12.0, p.accent.alpha(0.7))
                        .radius(8.0),
                );
                if let Some(model) = m.printer_model().filter(|model| model.dpi == mask.dpi) {
                    let fit = peelwell::device::fit(&model, mask);
                    let left = model.direction.sideways();
                    if let Some([l, t, r, b]) = fit.ink {
                        canvas = canvas.child(guide_box(
                            "ink",
                            l as f32 * pitch[0],
                            t as f32 * pitch[1],
                            (r + 1 - l) as f32 * pitch[0],
                            (b + 1 - t) as f32 * pitch[1],
                            p.ink2.alpha(0.8),
                        ));
                    }
                    // The printhead runs across the width for top-feeding printers and across
                    // the height for sideways ones; shade whatever lies beyond it.
                    if fit.head_excess > 0 {
                        let at = model.head_dots as f32 * pitch[usize::from(left)];
                        let (x, y, bw, bh, sides) = if left {
                            (0.0, at, w, h - at, [2.0, 0.0, 0.0, 0.0])
                        } else {
                            (at, 0.0, w - at, h, [0.0, 0.0, 0.0, 2.0])
                        };
                        canvas = canvas.child(
                            el().key("beyond-head")
                                .absolute(x, y)
                                .size(bw, bh)
                                .fill(p.bad.alpha(0.28))
                                .border_sides(sides, p.bad)
                                .a11y_hidden(),
                        );
                    }
                    if fit.feed_excess > 0
                        && let Some(max) = model.max_feed_dots
                    {
                        let at = max as f32 * pitch[usize::from(!left)];
                        let (x, y, bw, bh) = if left {
                            (at, 0.0, w - at, h)
                        } else {
                            (0.0, at, w, h - at)
                        };
                        canvas = canvas.child(
                            el().key("beyond-feed")
                                .absolute(x, y)
                                .size(bw, bh)
                                .fill(p.bad.alpha(0.28))
                                .a11y_hidden(),
                        );
                    }
                }
            }
            let canvas = super::dot_check::markers(s, p, canvas, pitch);
            sheet.child(edit_overlay(s, p, canvas, grid))
        }
        (None, error) => col()
            .key("proof")
            .role("status")
            .size(w, h)
            .padding(16.0)
            .gap(6.0)
            .center()
            .radius(R_ROW)
            .border(1.0, p.mat_line)
            .border_dash(6.0, 4.0)
            .child(
                text(t!("stage.proof.unavailable"))
                    .key("title")
                    .font(ty::BODY_BOLD)
                    .color(p.mat_ink),
            )
            .child(
                text(
                    error
                        .clone()
                        .unwrap_or_else(|| t!("stage.proof.render_failed").into()),
                )
                .key("why")
                .font(ty::SMALL)
                .color(p.mat_ink2)
                .wrap()
                .align(Align::Center),
            ),
    };
    // The height, standing beside the label and reading upwards.
    let height = length(m.height_mm);
    let height_w = height.chars().count() as f32 * 7.4 + 4.0;
    let label = label.child(
        col()
            .key("dim-height")
            .absolute(w + 20.0, 0.0)
            .size(16.0, h)
            .gap(8.0)
            .items_center()
            .a11y_hidden()
            .child(dim_line(p, "above", true))
            .child(
                el().key("value").size(16.0, height_w).center().child(
                    text(height)
                        .key("text")
                        .font(ty::MONO)
                        .color(p.mat_ink2)
                        .rotate(-std::f32::consts::FRAC_PI_2),
                ),
            )
            .child(dim_line(p, "below", true)),
    );
    let frame = col()
        .key("proof-frame")
        .instant_changes()
        .py(MARGIN_Y)
        .gap(22.)
        .items_center()
        .child(
            row()
                .key("dim-width")
                .role("group")
                .label(t!(
                    "stage.proof.size_label",
                    size = crate::ui::fmt_size(m.width_mm, m.height_mm)
                ))
                .w(w)
                .h(16.0)
                .gap(8.0)
                .center_y()
                .child(dim_line(p, "before", false))
                .child(
                    text(length(m.width_mm))
                        .key("size")
                        .font(ty::MONO)
                        .color(p.mat_ink2)
                        .a11y_hidden(),
                )
                .child(dim_line(p, "after", false)),
        )
        .child(label);
    let mut status = col().key("proof-status").gap(STATUS_GAP).items_center();
    if let Some(note) = fit_note(s) {
        let dot = match note.tone {
            Tone::Bad => p.bad,
            Tone::Warn => p.warn,
            _ => p.ok,
        };
        let facts = if s.proof_view() == ProofView::Artwork {
            format!("{} · {}", note.facts, t!("stage.fit.artwork_view"))
        } else if s.plain_proof() {
            format!("{} · {}", note.facts, t!("stage.fit.dark_dot"))
        } else {
            note.facts.clone()
        };
        status = status.child(
            row()
                .key("fit")
                .role("status")
                .label(note.full.clone())
                .help(note.full)
                .h(20.0)
                .max_w((area[0] - 32.0).max(120.0))
                .gap(8.0)
                .center_y()
                .child(
                    el().key("dot")
                        .size(7.0, 7.0)
                        .radius(3.5)
                        .fill(dot)
                        .a11y_hidden(),
                )
                .child(
                    text(note.lead)
                        .key("lead")
                        .font(ty::BUTTON)
                        .color(p.mat_ink)
                        .a11y_hidden(),
                )
                .child(
                    text(facts)
                        .key("facts")
                        .font(ty::CHOICE)
                        .color(p.mat_ink2)
                        .shrink()
                        .min_w(0.0)
                        .truncate()
                        .a11y_hidden(),
                ),
        );
    }
    if let Some(line) = super::dot_check::status_line(s, p) {
        status = status.child(line);
    }
    frame.child(status)
}

fn rule(key: String, pos: [f32; 2], size: [f32; 2], color: Color) -> El {
    el().key(key)
        .absolute(pos[0], pos[1])
        .size(size[0], size[1])
        .fill(color)
        .a11y_hidden()
}

/// Fixed scales at the viewport edges. The tick values follow the label's top-left
/// corner, including its pan offset, so an enlarged label can be measured anywhere.
fn rulers(p: Pal, area: [f32; 2], origin: [f32; 2], mm: [f32; 2]) -> El {
    const LEFT: f32 = 40.;
    const TOP: f32 = 24.;
    let mut scales = el()
        .key("viewport-rulers")
        .absolute(0., 0.)
        .size(area[0], area[1])
        .a11y_hidden();
    for axis in 0..2 {
        let minor = [1., 2., 5., 10., 20., 50., 100.]
            .into_iter()
            .find(|step| step * mm[axis] >= 8.)
            .unwrap_or(100.);
        let spacing = minor * mm[axis];
        let (inset, breadth) = if axis == 0 { (LEFT, TOP) } else { (TOP, LEFT) };
        let length = (area[axis] - inset).max(1.);
        let (pos, size) = if axis == 0 {
            ([inset, 0.], [length, breadth])
        } else {
            ([0., inset], [breadth, length])
        };
        let mut strip = el()
            .key(format!("ruler-{axis}"))
            .absolute(pos[0], pos[1])
            .size(size[0], size[1])
            .fill(p.panel)
            .clip_rounded(0.);
        let zero = origin[axis] - inset;
        let first = (-zero / spacing).ceil() as i32;
        let last = ((length - zero) / spacing).floor() as i32;
        for n in first..=last {
            let at = zero + n as f32 * spacing;
            let major = n % 5 == 0;
            let tick = if major { 8. } else { 4. };
            let (pos, dims, label) = if axis == 0 {
                ([at, breadth - tick], [1., tick], [at + 2., 0.])
            } else {
                ([breadth - tick, at], [tick, 1.], [4., at + 2.])
            };
            strip = strip.child(rule(format!("tick-{axis}-{n}"), pos, dims, p.ink2));
            if major {
                strip = strip.child(
                    text(format!("{:.0}", n as f32 * minor))
                        .key(format!("mm-{axis}-{n}"))
                        .absolute(label[0], label[1])
                        .font(ty::MONO_SMALL)
                        .color(p.ink2),
                );
            }
        }
        scales = scales.child(strip);
    }
    scales.child(
        el().key("ruler-unit")
            .absolute(0., 0.)
            .size(LEFT, TOP)
            .fill(p.panel)
            .center()
            .child(text("mm").font(ty::MONO_SMALL).color(p.ink2)),
    )
}

fn markings(s: &Studio, p: Pal, mut sheet: El, size: [f32; 2], pitch: [f32; 2]) -> El {
    for axis in 0..2 {
        let line = |at: f32, thickness: f32, length: f32, key: String, color: Color| {
            let (pos, dims) = if axis == 0 {
                ([at, 0.], [thickness, length])
            } else {
                ([0., at], [length, thickness])
            };
            rule(key, pos, dims, color)
        };
        let step =
            pitch[axis] * peelwell::units::dots_per_mm(s.project.master.dpi) * s.canvas.grid_mm();
        if step >= 3. {
            for n in 1..(size[axis] / step).ceil() as usize {
                sheet = sheet.child(line(
                    n as f32 * step,
                    1.,
                    size[1 - axis],
                    format!("grid-{axis}-{n}"),
                    p.mat_ink2.alpha(0.22),
                ));
            }
        }
        if let Some(at) = s.canvas.guides[axis] {
            sheet = sheet.child(
                line(
                    at * pitch[axis],
                    1.,
                    size[1 - axis],
                    format!("snap-{axis}"),
                    p.accent,
                )
                .outline(1., 0., p.panel),
            );
        }
    }
    sheet
}

fn edit_overlay(s: &Studio, p: Pal, sheet: El, grid: ProofGrid) -> El {
    let pitch = grid.pitch;
    let size = grid.size;
    let mut sheet = markings(s, p, sheet, size, pitch);
    if s.job.is_some() {
        return sheet;
    }
    sheet = sheet.child(
        grid.pointer(
            el().key("canvas-background")
                .absolute(0., 0.)
                .size(size[0], size[1]),
        ),
    );
    sheet = template_hit_boxes(s, p, sheet, grid);
    sheet = layer_hit_boxes(s, p, sheet, grid);
    sheet = selection_handles(s, p, sheet, pitch);
    sheet = selection_marquee(s, p, sheet, pitch);
    sheet = inline_editors(s, p, sheet, pitch);
    sheet
}

fn template_hit_boxes(s: &Studio, p: Pal, mut sheet: El, grid: ProofGrid) -> El {
    let pitch = grid.pitch;
    for field in peelwell::TemplateField::ALL {
        let Some(rect) = canvas::template_box(s, field) else {
            continue;
        };
        let [x, y, width, height] = scaled_rect(rect, pitch);
        let key = format!("canvas-template-{}", field.label().to_ascii_lowercase());
        let selected = s.canvas.template == Some(field) && s.canvas.selected.is_empty();
        let mut target = el()
            .key(key.clone())
            .role("button")
            .label(t!(
                "stage.template.edit",
                field = crate::i18n::names::template_field(field)
            ))
            .absolute(x, y)
            .size(width, height)
            .focusable(true)
            .focus_ring(2., 0., p.accent)
            .cursor(Cursor::Text)
            .on_key(move |s: &mut Studio, e, tx| {
                if e.key == Key::Function(2)
                    || e.key == Key::Enter
                    || matches!(&e.key, Key::Text(t) if t == " ")
                {
                    canvas::select_template(s, field, e.key == Key::Function(2), tx);
                    true
                } else {
                    false
                }
            });
        if selected {
            target = target.border(1., p.accent);
        }
        sheet = sheet.child(grid.pointer(target));
        if selected && s.canvas.edit_template {
            use peelwell::TemplateField::*;
            let edit = match field {
                Brand => &s.f.brand,
                Name => &s.f.name,
                Detail => &s.f.detail,
                Footer => &s.f.footer,
            };
            let (style, line_height) = if height >= 64. {
                (ty::PAGE_TITLE, 36.)
            } else if height >= 40. {
                (ty::HEADLINE, 24.)
            } else {
                (ty::FIELD, 20.)
            };
            sheet = sheet.child(
                rune::text_input(edit, style)
                    .key("canvas-template-input")
                    .label(t!(
                        "stage.template.edit",
                        field = crate::i18n::names::template_field(field)
                    ))
                    .single_line()
                    .absolute(x, y)
                    .size(width.max(40.), height.max(24.))
                    .px(4.)
                    .pt(((height - line_height) / 2.).max(0.))
                    .fill(p.field)
                    .border(1., p.accent)
                    .color(p.ink)
                    .caret(p.accent, p.select)
                    .on_edit(move |s: &mut Studio| match field {
                        Brand => &mut s.f.brand,
                        Name => &mut s.f.name,
                        Detail => &mut s.f.detail,
                        Footer => &mut s.f.footer,
                    })
                    .on_input_change(move |s: &mut Studio, tx| match field {
                        Brand => s.apply_brand(tx),
                        Name => s.apply_name(tx),
                        Detail => s.apply_detail(tx),
                        Footer => s.apply_footer(tx),
                    })
                    .on_input_key(move |s: &mut Studio, e, tx| {
                        if matches!(e.key, Key::Enter | Key::Escape) {
                            s.canvas.edit_template = false;
                            tx.focus_when_shown(key.clone(), true);
                            true
                        } else {
                            s.history_key(e)
                        }
                    }),
            );
        }
    }
    sheet
}

/// Local dot coordinates projected into a screen box anchored at the layer’s origin.
/// Rotation happens in printer dots before the two screen pitches are applied.
fn layer_point(l: &peelwell::Layer, local: [f32; 2], pitch: [f32; 2]) -> [f32; 2] {
    let [x, y] = l.label_point(local);
    [(x - l.x) * pitch[0], (y - l.y) * pitch[1]]
}

fn layer_edges(l: &peelwell::Layer, pitch: [f32; 2]) -> [[f32; 2]; 4] {
    let [w, h] = l.box_dots().map(|n| n as f32);
    [[0., 0.], [w, 0.], [w, h], [0., h]].map(|p| layer_point(l, p, pitch))
}

fn along_segment(start: [f32; 2], end: [f32; 2], thickness: f32, e: El) -> El {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let length = dx.hypot(dy);
    e.absolute(
        (start[0] + end[0] - length) / 2.,
        (start[1] + end[1] - thickness) / 2.,
    )
    .size(length, thickness)
    .rotate(dy.atan2(dx))
}

fn layer_hit_boxes(s: &Studio, p: Pal, mut sheet: El, grid: ProofGrid) -> El {
    let pitch = grid.pitch;
    for (i, l) in s.project.master.layers.iter().enumerate() {
        if s.proof_issue_layer == Some(i) {
            sheet = sheet.child(
                el().key("artwork-conflict")
                    .absolute(l.x * pitch[0], l.y * pitch[1])
                    .size(l.width * pitch[0], l.height * pitch[1])
                    .shape(
                        rune::Shape::new()
                            .fill(layer_edges(l, pitch), p.bad.alpha(0.28))
                            .stroke_with(
                                layer_edges(l, pitch),
                                true,
                                2.,
                                rune::LineCap::Butt,
                                p.bad,
                            ),
                    )
                    .a11y_hidden(),
            );
        }
        if l.hidden || l.locked {
            continue;
        }
        let selected = s.canvas.selected.contains(&i);
        let kind = match &l.kind {
            peelwell::LayerKind::Text { .. } => t!("stage.object.kind_text"),
            peelwell::LayerKind::Code {
                code: peelwell::CodeKind::Qr,
                ..
            } => t!("stage.object.kind_qr"),
            peelwell::LayerKind::Code { .. } => t!("stage.object.kind_barcode"),
            peelwell::LayerKind::Shape { .. } => t!("stage.object.kind_shape"),
            peelwell::LayerKind::Svg { .. } => t!("stage.object.kind_drawing"),
            peelwell::LayerKind::Table { .. } => t!("stage.object.kind_table"),
            peelwell::LayerKind::Image { .. } => t!("stage.object.kind_picture"),
        };
        let mm = |dots: f32| {
            crate::settings::fmt_len(peelwell::units::fractional_mm(
                dots,
                f32::from(s.project.master.dpi),
            ))
        };
        let mut object = el()
            .key(format!("canvas-layer-{i}"))
            .label(t!("stage.object.label", name = l.name, kind = kind))
            .a11y_value(t!(
                "stage.object.size",
                width = mm(l.width),
                height = mm(l.height),
                unit = crate::ui::unit(),
                x = mm(l.x),
                y = mm(l.y)
            ))
            .description(t!("stage.object.keys_help"))
            .checked(selected)
            .role("button")
            .focusable(true)
            .focus_ring(2., 2., p.accent)
            .absolute(l.x * pitch[0], l.y * pitch[1])
            .size(l.width * pitch[0], l.height * pitch[1])
            .rotate(l.rotation.to_radians())
            .on_key(move |s: &mut Studio, e, tx| {
                if e.key == Key::Function(2) {
                    if canvas::table(s, i).is_some() {
                        let (row, column) = s
                            .canvas
                            .cells
                            .filter(|c| c.layer == i)
                            .map_or((0, 0), |c| c.focus);
                        canvas::begin_cell(s, i, row, column, canvas::TextPick::All, tx);
                        return true;
                    }
                    s.select_layer(i);
                    canvas::begin_text(s, i, tx);
                    return true;
                }
                if e.key == Key::Enter || matches!(&e.key, Key::Text(t) if t == " ") {
                    s.select_layer(i);
                    return true;
                }
                // Reached with Tab, the object takes the editing keys itself.
                let editing = matches!(e.key, Key::Left | Key::Right | Key::Up | Key::Down)
                    || matches!(&e.key, Key::Text(t) if matches!(t.as_str(), "[" | "]" | "{" | "}"));
                if editing && !e.mods.alt {
                    if !s.canvas.selected.contains(&i) {
                        s.select_layer(i);
                    }
                    return s.layer_key(e, tx);
                }
                false
            });
        object = grid.pointer(object);
        if selected {
            let corners = layer_edges(l, pitch);
            sheet = sheet.child(
                el().key(format!("layer-outline-{i}"))
                    .absolute(l.x * pitch[0], l.y * pitch[1])
                    .size(l.width * pitch[0], l.height * pitch[1])
                    .shape(
                        rune::Shape::new()
                            .stroke_with(corners, true, 3., rune::LineCap::Butt, p.panel)
                            .stroke_with(corners, true, 1., rune::LineCap::Butt, p.accent),
                    )
                    .a11y_hidden(),
            );
        }
        if let peelwell::LayerKind::Table { table } = &l.kind {
            object = table_cells(s, p, object, i, l, table, grid);
        }
        sheet = sheet.child(object);
    }
    sheet
}

fn selection_handles(s: &Studio, p: Pal, mut sheet: El, pitch: [f32; 2]) -> El {
    if let [i] = s.canvas.selected.as_slice()
        && let Some(l) = s
            .project
            .master
            .layers
            .get(*i)
            .filter(|l| !l.hidden && !l.locked)
    {
        let i = *i;
        let [w, h] = l.box_dots().map(|n| n as f32);
        let place = |p| layer_point(l, p, pitch);
        let mut grips = el()
            .key("canvas-handles")
            .absolute(l.x * pitch[0], l.y * pitch[1])
            .size(w * pitch[0], h * pitch[1]);
        for (hx, hy) in [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ] {
            let (x, y) = ((f32::from(hx) + 1.) * w / 2., (f32::from(hy) + 1.) * h / 2.);
            grips = grips.child(
                grip(p, format!("resize-{hx}-{hy}"), place([x, y]), false).on_drag(
                    move |s: &mut Studio, d, tx| {
                        canvas::drag(s, Grip::Resize(hx, hy), d, pitch, tx)
                    },
                ),
            );
        }
        let top = place([w / 2., 0.]);
        let turn = place([w / 2., -canvas::rotate_offset(l.rotation, pitch)]);
        grips =
            grips
                .child(along_segment(
                    top,
                    turn,
                    1.,
                    el().key("stem").fill(p.accent).a11y_hidden(),
                ))
                .child(grip(p, "rotate-handle".into(), turn, true).on_drag(
                    move |s: &mut Studio, d, tx| canvas::drag(s, Grip::Rotate, d, pitch, tx),
                ));
        if let peelwell::LayerKind::Text {
            arc: Some(path), ..
        } = &l.kind
        {
            let [ux, uy] = path.radial();
            let point = [w / 2. + ux * path.radius, h / 2. + uy * path.radius];
            grips = grips.child(
                grip(p, "arc-radius-handle".into(), place(point), true)
                    .label(t!("stage.handle.arc_radius"))
                    .on_drag(move |s: &mut Studio, d, tx| {
                        canvas::drag(s, Grip::Radius, d, pitch, tx)
                    }),
            );
        }
        if let peelwell::LayerKind::Table { table } = &l.kind {
            grips = table_dividers(p, grips, i, l, table, s.project.master.dpi, pitch);
        }
        if let peelwell::LayerKind::Shape { shape, options, .. } = &l.kind
            && matches!(shape.as_str(), "line" | "arrow")
        {
            let ends = options.endpoints.unwrap_or([0., 0.5, 1., 0.5]);
            for end in [0, 2] {
                grips = grips.child(
                    grip(
                        p,
                        format!("endpoint-{end}"),
                        place([ends[end] * w, ends[end + 1] * h]),
                        true,
                    )
                    .label(if end == 0 {
                        t!("stage.handle.line_start")
                    } else {
                        t!("stage.handle.line_end")
                    })
                    .on_drag(move |s: &mut Studio, d, _| canvas::endpoint(s, i, end, d, pitch)),
                );
            }
        }
        sheet = sheet.child(grips);
    }
    sheet
}

fn selection_marquee(s: &Studio, p: Pal, mut sheet: El, pitch: [f32; 2]) -> El {
    if let Some([l, t, r, b]) = s.canvas.marquee {
        sheet = sheet.child(
            el().key("marquee")
                .absolute(l * pitch[0], t * pitch[1])
                .size((r - l) * pitch[0], (b - t) * pitch[1])
                .fill(p.accent.alpha(0.12))
                .border(1., p.accent)
                .outline(1., 0., p.panel)
                .a11y_hidden(),
        );
    }
    sheet
}

fn inline_editors(s: &Studio, p: Pal, mut sheet: El, pitch: [f32; 2]) -> El {
    if let Some(i) = s.canvas.inline
        && let Some((row, column)) = s.canvas.inline_cell
        && let Some(l) = s
            .project
            .master
            .layers
            .get(i)
            .filter(|l| !l.locked && !l.hidden)
        && let peelwell::LayerKind::Table { table } = &l.kind
        && row < table.row_count()
        && column < table.column_count()
    {
        sheet = sheet.child(cell_editor(s, p, l, table, (row, column), pitch));
    }
    if let Some(i) = s.canvas.inline
        && s.canvas.inline_cell.is_none()
        && let Some(l) = s.project.master.layers.get(i).filter(|l| {
            !l.locked && !l.hidden && matches!(l.kind, peelwell::LayerKind::Text { .. })
        })
    {
        sheet = sheet.child(inline_editor(s, p, l, pitch));
        // The third click of a triple-click lands here, over the editor the double-click opened.
        if let Some((run, _)) = s.canvas.inline_run
            && run == i
        {
            sheet = sheet.child(
                el().key("canvas-inline-run")
                    .absolute(l.x * pitch[0], l.y * pitch[1])
                    .size(
                        (l.width * pitch[0]).max(72.),
                        (l.height * pitch[1]).max(32.),
                    )
                    .rotate(l.rotation.to_radians())
                    .cursor(Cursor::Text)
                    .hit()
                    .a11y_hidden()
                    .on_drag(|s: &mut Studio, d, tx| {
                        if d.phase == rune::Phase::Down {
                            if s.canvas
                                .inline_run
                                .is_some_and(|(_, at)| tx.clock() - at <= canvas::TRIPLE_CLICK)
                            {
                                canvas::select_all_text(s, tx);
                            } else {
                                s.canvas.inline_run = None;
                                tx.focus("canvas-inline", true);
                            }
                        }
                    }),
            );
        }
    }
    sheet
}

/// A text layer edited where it sits: on the label's own stock, in its ink and its own family,
/// at about the size it prints, turned as it is on the label.
fn inline_editor(s: &Studio, p: Pal, l: &peelwell::Layer, pitch: [f32; 2]) -> El {
    let peelwell::LayerKind::Text {
        font,
        font_size,
        bold,
        weight,
        align,
        ..
    } = &l.kind
    else {
        return el();
    };
    let variant = s.project.variants.get(s.selected);
    let stock = variant.map_or_else(|| Stock::White.rgb(), |v| v.paper_rgb());
    let ribbon = variant.map_or(Ribbon::Black, |v| v.ribbon);
    let (paper, ink) = if s.plain_proof() {
        (Color::WHITE, Color::BLACK)
    } else {
        (crate::ui_theme::paper_chip(stock), ribbon_chip(ribbon))
    };
    let edit = match s.canvas.inline_field {
        Some(peelwell::TemplateField::Name) => &s.f.name,
        Some(peelwell::TemplateField::Detail) => &s.f.detail,
        _ => &s.canvas.text,
    };
    let lines = edit.text.split('\n').count().max(1) as f32;
    let longest = edit
        .text
        .split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let (w, h) = (
        (l.width * pitch[0]).max(72.),
        (l.height * pitch[1]).max(32.),
    );
    // The printed size, but no bigger than a line's share of the box and about what the
    // longest line needs to fit across, as the label shrinks it; never under the interface's
    // smallest type.
    let size = (font_size * pitch[1])
        .min(h / lines * 0.86)
        .min(w / (longest * 0.52))
        .max(12.);
    let weight = f32::from(peelwell::text_weight(*bold, *weight));
    let style = crate::font_picker::face_style(font, size, weight).lh(size * 1.15);
    let input = rune::text_input(edit, style)
        .key("canvas-inline")
        .label(match s.canvas.inline_field {
            Some(peelwell::TemplateField::Name) => t!("stage.inline.edit_variant_name").to_string(),
            Some(peelwell::TemplateField::Detail) => {
                t!("stage.inline.edit_variant_detail").to_string()
            }
            _ => t!("stage.inline.edit_layer", name = l.name),
        })
        .w_full()
        .color(ink)
        .pill_colors(ink.alpha(0.12), Some(ink))
        .caret(ink, ink.alpha(0.22))
        .align(match align.as_str() {
            "center" => rune::Align::Center,
            "right" => rune::Align::End,
            _ => rune::Align::Start,
        })
        .on_edit(canvas::inline_edit)
        .on_input_change(canvas::change_inline)
        .on_input_key(|s: &mut Studio, e, tx| {
            if s.history_key(e)
                || (s.canvas.inline_field.is_none() && crate::layer_view::span_edit::shortcut(s, e))
            {
                return true;
            }
            if e.key == Key::Tab && !e.mods.cmd && !e.mods.alt {
                // Tab writes on: the next line of text on the label, all of it selected.
                if let Some(next) = s
                    .canvas
                    .inline
                    .and_then(|i| canvas::next_text(s, i, e.mods.shift))
                {
                    canvas::begin_text_with(s, next, canvas::TextPick::All, tx);
                    return true;
                }
                return false;
            }
            if e.key == Key::Escape || (e.key == Key::Enter && !e.mods.shift) {
                if let Some(i) = s.canvas.inline.take() {
                    s.canvas.inline_run = None;
                    tx.focus(format!("canvas-layer-{i}"), true);
                }
                true
            } else {
                false
            }
        });
    // A variant's name or detail is one line.
    let input = if s.canvas.inline_field.is_some() {
        input.single_line()
    } else {
        input
    };
    col()
        .key("canvas-inline-box")
        .absolute(l.x * pitch[0], l.y * pitch[1])
        .size(w, h)
        .rotate(l.rotation.to_radians())
        .px(2.)
        .justify_center()
        .fill(paper)
        .border(1., p.accent)
        .outline(1., 0., p.panel)
        .child(input)
}

/// A table's cells as targets on its canvas object: a press chooses a cell, a drag moves the
/// table, a double-click edits the cell and a right-click opens the table's actions. The
/// chosen cells are tinted.
fn table_cells(
    s: &Studio,
    p: Pal,
    mut object: El,
    i: usize,
    l: &peelwell::Layer,
    table: &peelwell::tables::Table,
    grid: ProofGrid,
) -> El {
    let pitch = grid.pitch;
    let dpi = s.project.master.dpi;
    let (xs, ys) = table.grid(l.width.round() as i32, l.height.round() as i32, dpi);
    let picked = s
        .canvas
        .cells
        .filter(|c| c.layer == i && s.canvas.selected == [i])
        .map(|c| c.area(table));
    if let Some(area) = picked {
        let [x, y, w, h] = scaled_rect(table.cell_rect(area, &xs, &ys), pitch);
        // The label is light stock in both themes, so the mark pairs the accent with the panel
        // colour: whichever is dark shows as a ring and a tint on the paper.
        object = object.child(
            el().key("table-pick")
                .absolute(x, y)
                .size(w.max(6.), h.max(6.))
                .fill(p.accent.alpha(0.1))
                .border(2., p.accent)
                .a11y_hidden()
                .child(
                    el().key("inner")
                        .absolute(2., 2.)
                        .size((w - 4.).max(2.), (h - 4.).max(2.))
                        .fill(p.panel.alpha(0.1))
                        .border(1.5, p.panel),
                ),
        );
    }
    for area in table.areas() {
        let [x, y, w, h] = scaled_rect(table.cell_rect(area, &xs, &ys), pitch);
        let at = (area.top, area.left);
        let words = &table.cells[at.0][at.1].text;
        object = object.child(
            grid.pointer(
                el().key(format!("table-cell-{}-{}", at.0, at.1))
                    .role("gridcell")
                    .label(if words.is_empty() {
                        t!("stage.table.cell_empty", row = at.0 + 1, column = at.1 + 1)
                    } else {
                        t!(
                            "stage.table.cell_text",
                            row = at.0 + 1,
                            column = at.1 + 1,
                            text = words
                        )
                    })
                    .checked(picked.is_some_and(|a| a.contains(at.0, at.1)))
                    .absolute(x, y)
                    .size(w.max(1.), h.max(1.))
                    .cursor(Cursor::Cell),
            ),
        );
    }
    object
}

/// Handles on a selected table's inner column and row edges, dragged to resize the tracks
/// either side.
fn table_dividers(
    p: Pal,
    mut grips: El,
    i: usize,
    l: &peelwell::Layer,
    table: &peelwell::tables::Table,
    dpi: u16,
    pitch: [f32; 2],
) -> El {
    use peelwell::tables::Axis;
    let (xs, ys) = table.grid(l.width.round() as i32, l.height.round() as i32, dpi);
    let [w, h] = l.box_dots().map(|n| n as f32);
    for (axis, edges) in [(Axis::Columns, &xs), (Axis::Rows, &ys)] {
        for (n, &edge) in edges.iter().enumerate().skip(1).take(edges.len() - 2) {
            let at = edge as f32;
            let (a, b, cursor) = match axis {
                Axis::Columns => ([at, 0.], [at, h], Cursor::ResizeColumn),
                Axis::Rows => ([0., at], [w, at], Cursor::ResizeRow),
            };
            grips = grips.child(
                along_segment(
                    layer_point(l, a, pitch),
                    layer_point(l, b, pitch),
                    6.,
                    el().key(format!("table-{}-divider-{n}", axis.name())),
                )
                .label(match axis {
                    Axis::Rows => t!("stage.table.resize_rows", first = n, second = n + 1),
                    Axis::Columns => {
                        t!("stage.table.resize_columns", first = n, second = n + 1)
                    }
                })
                .radius(3.)
                .hover(p.accent.alpha(0.35))
                .cursor(cursor)
                .hit()
                .on_drag(move |s: &mut Studio, d, _| canvas::divider(s, i, axis, n - 1, d, pitch)),
            );
        }
    }
    grips
}

/// A table cell edited where it sits: on the label's stock, in the cell's own family, inside
/// its rules and padding. Tab and Shift+Tab move through the cells in reading order.
fn cell_editor(
    s: &Studio,
    p: Pal,
    l: &peelwell::Layer,
    table: &peelwell::tables::Table,
    (row, column): (usize, usize),
    pitch: [f32; 2],
) -> El {
    let dpi = s.project.master.dpi;
    let (xs, ys) = table.grid(l.width.round() as i32, l.height.round() as i32, dpi);
    let area = table.area_at(row, column);
    let [x, y, w, h] = scaled_rect(table.text_box(area, &xs, &ys, dpi), pitch);
    let style = table.resolved(row, column, dpi);
    let variant = s.project.variants.get(s.selected);
    let (paper, ink) = if s.plain_proof() {
        (Color::WHITE, Color::BLACK)
    } else {
        (
            crate::ui_theme::paper_chip(
                variant.map_or_else(|| Stock::White.rgb(), |v| v.paper_rgb()),
            ),
            ribbon_chip(variant.map_or(Ribbon::Black, |v| v.ribbon)),
        )
    };
    let (w, h) = (w.max(72.), h.max(28.));
    let size = (style.font_size * pitch[1]).min(h * 0.8).max(12.);
    let face =
        crate::font_picker::face_style(&style.font, size, f32::from(style.weight)).lh(size * 1.15);
    let input = rune::text_input(&s.canvas.text, face)
        .key("canvas-cell-input")
        .label(t!(
            "stage.table.edit_cell",
            row = row + 1,
            column = column + 1,
            name = l.name
        ))
        .w_full()
        .color(ink)
        .pill_colors(ink.alpha(0.12), Some(ink))
        .caret(ink, ink.alpha(0.22))
        .align(match style.align.as_str() {
            "center" => rune::Align::Center,
            "right" => rune::Align::End,
            _ => rune::Align::Start,
        })
        .on_edit(|s: &mut Studio| &mut s.canvas.text)
        .on_input_change(|s: &mut Studio, _| canvas::change_cell(s))
        .on_input_key(|s: &mut Studio, e, tx| {
            if s.history_key(e) {
                return true;
            }
            let (Some(i), Some(at)) = (s.canvas.inline, s.canvas.inline_cell) else {
                return false;
            };
            if e.key == Key::Tab && !e.mods.cmd && !e.mods.alt {
                if let Some(table) = canvas::table(s, i) {
                    let (r, c) = canvas::next_cell(table, at, e.mods.shift);
                    canvas::begin_cell(s, i, r, c, canvas::TextPick::All, tx);
                }
                return true;
            }
            if e.key == Key::Escape || (e.key == Key::Enter && !e.mods.shift) {
                s.canvas.inline = None;
                s.canvas.inline_cell = None;
                tx.focus(format!("canvas-layer-{i}"), true);
                return true;
            }
            false
        });
    el().key("canvas-cell-layer")
        .absolute(l.x * pitch[0], l.y * pitch[1])
        .size(l.width * pitch[0], l.height * pitch[1])
        .rotate(l.rotation.to_radians())
        .child(
            col()
                .key("canvas-cell-box")
                .absolute(x, y)
                .size(w, h)
                .px(2.)
                .justify_center()
                .fill(paper)
                .border(1., p.accent)
                .outline(1., 0., p.panel)
                .child(input),
        )
}

fn grip(p: Pal, key: String, at: [f32; 2], round: bool) -> El {
    el().key(key)
        .absolute(at[0] - 6., at[1] - 6.)
        .size(12., 12.)
        .center()
        .hit()
        .child(
            el().key("mark")
                .size(8., 8.)
                .radius(if round { 4. } else { 1. })
                .fill(p.panel)
                .border(1.5, p.accent)
                .a11y_hidden(),
        )
}
