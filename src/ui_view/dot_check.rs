//! The dot check on the canvas: its line in the status area under the label, quiet markers on
//! the proof where something was found, and the list of findings it opens.

use super::*;
use peelwell::dotcheck::{Finding, Kind as Problem, Report, Severity};

/// The status line's button; the list hangs from it and focus returns to it.
pub(super) const OPENER: &str = "dot-check";
const LIST: &str = "dot-check-list";
/// The status line's height, a compact control.
pub(super) const LINE_H: f32 = 28.0;
/// A marker is never smaller than this on screen, so a one-dot finding still shows.
const MARKER_MIN: f32 = 12.0;
/// The list's width, and its rows: one height each, and as many whole rows as it shows
/// before it scrolls under a faded edge.
const LIST_W: f32 = 340.0;
const ROW_H: f32 = 52.0;
const ROW_GAP: f32 = 2.0;
const ROWS_SHOWN: f32 = 5.0;
const LIST_MAX_H: f32 = ROWS_SHOWN * ROW_H + (ROWS_SHOWN - 1.0) * ROW_GAP;

/// Findings that read as one row: the same problem in the same layer.
fn same_group(a: &Finding, b: &Finding) -> bool {
    !matches!(a.kind, Problem::Measured(_))
        && a.kind == b.kind
        && a.in_text == b.in_text
        && a.layer == b.layer
        && a.layer_name == b.layer_name
}

/// Each row's findings, by index, in the report's order: one row per problem and layer.
pub(super) fn groups(report: &Report) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, f) in report.findings.iter().enumerate() {
        match out
            .iter_mut()
            .find(|g| same_group(&report.findings[g[0]], f))
        {
            Some(group) => group.push(i),
            None => out.push(vec![i]),
        }
    }
    out
}

/// What a row of findings is, in a few words: `f` is the first, `n` how many places in all.
pub(super) fn title(f: &Finding, n: usize) -> String {
    match f.kind {
        Problem::Measured(m) => {
            let polarity = if m.ink {
                t!("quality.refine.ink")
            } else {
                t!("quality.refine.gap")
            };
            let mut title = t!(
                "quality.refine.width",
                axis = m.axis.key(),
                polarity = polarity,
                width = m.width.to_string(),
                limit = m.minimum.to_string()
            );
            let mut letters = Vec::new();
            for c in f.spots.iter().filter_map(|s| s.character) {
                if !letters.contains(&c.ch) {
                    letters.push(c.ch);
                }
            }
            if !letters.is_empty() {
                title.push_str(&format!(
                    " · {}",
                    letters
                        .iter()
                        .map(char::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            title
        }
        Problem::ClosedCounter if n == 1 => match f.spots.first().and_then(|s| s.character) {
            Some(c) => t!("dots.counter_letter", letter = c.ch.to_string()),
            None => t!("dots.counter_unknown").into(),
        },
        Problem::ClosedCounter => tn!("dots.counters", n),
        Problem::Speck if f.in_text && n == 1 => t!("dots.broken_stroke").into(),
        Problem::Speck if f.in_text => tn!("dots.broken_strokes", n),
        Problem::Speck if n == 1 => t!("dots.speck").into(),
        Problem::Speck => tn!("dots.specks", n),
        Problem::Pinhole if f.in_text && n == 1 => t!("dots.small_counter").into(),
        Problem::Pinhole if f.in_text => tn!("dots.small_counters", n),
        Problem::Pinhole if n == 1 => t!("dots.pinhole").into(),
        Problem::Pinhole => tn!("dots.pinholes", n),
        Problem::HairlineGap if n == 1 => t!("dots.gap").into(),
        Problem::HairlineGap => tn!("dots.gaps", n),
        Problem::HairlineStroke if n == 1 => t!("dots.stroke").into(),
        Problem::HairlineStroke => tn!("dots.strokes", n),
    }
}

pub(super) fn profile_source(s: &Studio, source: &str) -> String {
    if let Some(p) = &s.media_profile
        && p.reading_label(p.stock.name(), p.ribbon.name()) == source
    {
        return p.reading_label(stock_name(p.stock), ribbon_name(p.ribbon));
    }
    source.to_owned()
}

/// What to do about a finding, for its tooltip.
fn advice(s: &Studio, f: &Finding) -> String {
    if let Some(profile) = &f.profile {
        return profile_source(s, profile);
    }
    match (f.kind, f.in_text) {
        (Problem::Measured(_), _) => t!("quality.refine.sample"),
        (Problem::ClosedCounter, _) => t!("dots.advice.counter"),
        (Problem::Speck, true) => t!("dots.advice.speck_text"),
        (Problem::Speck, false) => t!("dots.advice.speck"),
        (Problem::Pinhole, true) => t!("dots.advice.pinhole_text"),
        (Problem::Pinhole, false) => t!("dots.advice.pinhole"),
        (Problem::HairlineGap, true) => t!("dots.advice.gap_text"),
        (Problem::HairlineGap, false) => t!("dots.advice.gap"),
        (Problem::HairlineStroke, true) => t!("dots.advice.stroke_text"),
        (Problem::HairlineStroke, false) => t!("dots.advice.stroke"),
    }
    .into()
}

fn layer_name(s: &Studio, f: &Finding) -> String {
    match f.layer {
        Some(i) => s
            .project
            .master
            .layers
            .get(i)
            .map_or_else(|| f.layer_name.clone(), |l| l.name.clone()),
        None => t!("dots.built_in").into(),
    }
}

pub(super) fn counts(report: &Report) -> String {
    if report.is_clear() {
        return t!("dots.clear").into();
    }
    let mut parts = Vec::new();
    if report.warnings() > 0 {
        parts.push(tn!("count.warnings", report.warnings()));
    }
    if report.notes() > 0 {
        parts.push(tn!("count.notes", report.notes()));
    }
    if report.advisories() > 0 {
        parts.push(tn!("count.advisories", report.advisories()));
    }
    parts.join(" · ")
}

fn severity_colour(p: Pal, severity: Severity) -> Color {
    match severity {
        Severity::Warning => p.warn,
        Severity::Info => p.ink3,
    }
}

/// The line under the label: what the dot check found, opening the list. `None` until the
/// first check of a proof that draws.
pub(super) fn status_line(s: &Studio, p: Pal) -> Option<El> {
    s.proof_mask.as_ref()?;
    let report = s.dot_check.report();
    let current = s.current_dot_check().is_some();
    let (dot, facts) = match report {
        Some(r) if r.warnings() > 0 => (Some(p.warn), counts(r)),
        Some(r) if !r.is_clear() => (Some(p.ink3), counts(r)),
        Some(r) => (Some(p.ok), counts(r)),
        None if let Some(error) = s.dot_check_error() => {
            (Some(p.bad), t!("dots.failed", error = error))
        }
        None => (None, t!("dots.checking").into()),
    };
    let lead = t!("dots.title");
    let open = s.menu == Some(Menu::DotCheck);
    let mut line = row()
        .key(OPENER)
        .role("button")
        .label(t!("dots.status_label", facts = facts.clone()))
        .help(t!("dots.help"))
        .expanded(open)
        .h(LINE_H)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(R_CONTROL)
        .fill(if open { p.select } else { Color::TRANSPARENT })
        .focusable(true)
        .focus_ring(2.0, 0.0, p.accent)
        .hover(p.hover)
        .press(p.press)
        .cursor(Cursor::Pointer)
        .on_press_tx(|s: &mut Studio, tx| {
            if s.menu == Some(Menu::DotCheck) {
                s.menu = None;
            } else {
                open_list(s, tx);
            }
        });
    // The dot keeps its slot while checking, so the words don't shift when it arrives.
    line = line.child(
        el().key("dot")
            .size(7.0, 7.0)
            .radius(3.5)
            .fill(dot.unwrap_or(Color::TRANSPARENT))
            .a11y_hidden(),
    );
    line = line
        .child(
            text(lead)
                .key("lead")
                .font(ty::BUTTON)
                .color(p.mat_ink)
                .a11y_hidden(),
        )
        .child(
            text(facts)
                .key("facts")
                .font(ty::CHOICE)
                .color(if current { p.mat_ink2 } else { p.ink3 })
                .a11y_hidden(),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, 14.0)
                .key("chevron")
                .color(p.mat_ink2)
                .a11y_hidden(),
        );
    Some(line)
}

/// Quiet marks on the proof: a box around every warning, and every note
/// while the list is open. The finding under the pointer lights up with each of its places.
pub(super) fn markers(s: &Studio, p: Pal, mut canvas: El, pitch: [f32; 2]) -> El {
    let Some(report) = s.current_dot_check() else {
        return canvas;
    };
    let open = s.menu == Some(Menu::DotCheck);
    // Hovering a row lights every place its findings were found.
    let hovered = s.dot_check.hovered.and_then(|h| report.findings.get(h));
    let lit = |f: &Finding| hovered.is_some_and(|h| same_group(h, f));
    // A box `pad` points outside `bounds` (in dots), never smaller than a marker.
    let frame = |key: String, [x, y, w, h]: [u32; 4], pad: f32| {
        let [x, y, w, h] = [
            x as f32 * pitch[0],
            y as f32 * pitch[1],
            w as f32 * pitch[0],
            h as f32 * pitch[1],
        ];
        let (mw, mh) = (w.max(MARKER_MIN) + 2.0 * pad, h.max(MARKER_MIN) + 2.0 * pad);
        el().key(key)
            .absolute(x + w / 2.0 - mw / 2.0, y + h / 2.0 - mh / 2.0)
            .size(mw, mh)
            .radius(4.0)
            .a11y_hidden()
    };
    for (i, f) in report.findings.iter().enumerate() {
        let colour = severity_colour(p, f.severity);
        if lit(f) {
            canvas = canvas.child(
                frame(format!("dot-mark-{i}"), f.bounds, 4.0)
                    .fill(colour.alpha(0.12))
                    .border(2.0, colour)
                    .outline(1.0, 0.0, p.panel),
            );
            if f.count > 1 {
                for (j, spot) in f.spots.iter().enumerate() {
                    canvas = canvas.child(
                        frame(format!("dot-spot-{i}-{j}"), spot.bounds, 1.0)
                            .fill(colour.alpha(0.3))
                            .border(1.0, colour),
                    );
                }
            }
        } else if open || f.severity == Severity::Warning {
            let alpha = if hovered.is_some() { 0.3 } else { 0.8 };
            canvas = canvas.child(
                frame(format!("dot-mark-{i}"), f.bounds, 3.0).border(1.0, colour.alpha(alpha)),
            );
        }
    }
    canvas
}

/// One problem in one layer: what's wrong, how often, and a way to the layer. Where each
/// one is shows on the label while the row is hovered. `i` is the group's first finding.
fn finding_row(s: &Studio, p: Pal, i: usize, f: &Finding, count: usize) -> El {
    let what = title(f, count);
    let layer = layer_name(s, f);
    let lit = s.dot_check.hovered == Some(i);
    let mut r = row()
        .key(format!("finding-{i}"))
        .role("listitem")
        .label(format!("{what}. {layer}"))
        .help(advice(s, f))
        .w_full()
        .h(ROW_H)
        .px(8.0)
        .gap(12.0)
        .center_y()
        .radius(R_ROW)
        .on_hover_change(move |s: &mut Studio, inside, _| {
            if inside {
                s.dot_check.hovered = Some(i);
            } else if s.dot_check.hovered == Some(i) {
                s.dot_check.hovered = None;
            }
        });
    if lit {
        r = r.fill(p.hover);
    }
    r = r
        .child(
            el().key("slot")
                .size(8.0, 20.0)
                .center()
                .a11y_hidden()
                .child(
                    el().key("dot")
                        .size(7.0, 7.0)
                        .radius(3.5)
                        .fill(severity_colour(p, f.severity)),
                ),
        )
        .child(
            col()
                .key("words")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .a11y_hidden()
                .child(
                    text(what)
                        .key("what")
                        .font(ty::BODY)
                        .color(p.ink)
                        .truncate(),
                )
                .child(
                    text(layer.clone())
                        .key("where")
                        .font(ty::SMALL)
                        .color(p.ink2)
                        .truncate(),
                ),
        );
    if let Some(index) = f.layer.filter(|&l| l < s.project.master.layers.len()) {
        r = r.child(
            button(
                p,
                &format!("select-{i}"),
                t!("dots.select_layer"),
                Kind::Quiet,
                s.job.is_none(),
                move |s, tx| {
                    s.menu = None;
                    s.dot_check.hovered = None;
                    s.select_layer(index);
                    tx.focus_when_shown(format!("layer-{index}"), true);
                    tx.scroll_into_view(format!("layer-{index}"));
                },
            )
            .label(t!("dots.select_layer_named", layer = layer)),
        );
    }
    r
}

/// Opens the list with focus on its first way to a layer, or on the list itself.
pub(super) fn open_list(s: &mut Studio, tx: &mut Tx) {
    s.menu = Some(Menu::DotCheck);
    let layers = s.project.master.layers.len();
    let first = s.current_dot_check().and_then(|r| {
        r.findings
            .iter()
            .position(|f| f.layer.is_some_and(|l| l < layers))
    });
    match first {
        Some(i) => tx.focus(format!("select-{i}"), true),
        None => tx.focus(LIST, true),
    }
}

/// The findings beside the label, where the marks they light stay in view, and the scrim
/// that closes them.
pub(super) fn list(s: &Studio, p: Pal) -> [El; 2] {
    let close = |s: &mut Studio| {
        s.menu = None;
        s.dot_check.hovered = None;
    };
    let report = s.current_dot_check().or_else(|| s.dot_check.report());
    let mut body = col()
        .key("findings")
        .role("list")
        .w_full()
        .gap(ROW_GAP)
        .max_h(LIST_MAX_H)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(16.0);
    let summary = match report {
        Some(r) if !r.findings.is_empty() => {
            for group in groups(r) {
                let first = &r.findings[group[0]];
                let count = group.iter().map(|&i| r.findings[i].count).sum();
                body = body.child(finding_row(s, p, group[0], first, count));
            }
            counts(r)
        }
        Some(r) => {
            body = body.child(
                text(t!("dots.empty_detail"))
                    .key("empty")
                    .font(ty::SMALL)
                    .color(p.ink2)
                    .wrap()
                    .px(8.0)
                    .pb(4.0),
            );
            counts(r)
        }
        None if let Some(error) = s.dot_check_error() => {
            body = body.child(button(
                p,
                "dot-check-retry",
                t!("dots.retry"),
                Kind::Secondary,
                true,
                |s, _| s.retry_dot_check(),
            ));
            t!("dots.failed", error = error)
        }
        None => t!("dots.checking").into(),
    };
    for (i, code) in report.iter().flat_map(|r| &r.barcodes).enumerate() {
        body = body.child(
            col()
                .key(format!("code-{i}"))
                .w_full()
                .gap(4.0)
                .px(8.0)
                .pb(4.0)
                .child(
                    text(code.name.clone())
                        .font(ty::BODY_BOLD)
                        .color(p.ink)
                        .wrap(),
                )
                .child(
                    text(super::refinement::code_message(code))
                        .font(ty::SMALL)
                        .color(p.ink2)
                        .wrap(),
                ),
        );
    }
    let mut panel = col()
        .key(LIST)
        .role("dialog")
        .label(t!("dots.list_label"))
        // Beside the label, over the supporting panel, so the marks it lights stay in view.
        .anchored_fit("canvas-proof-pixels", Side::Right, Align::Center, 40.0)
        .w(LIST_W)
        .min_h(0.0)
        .padding(8.0)
        .gap(8.0)
        .radius(R_ROW + 2.0)
        .fill(p.popover)
        .border(1.0, p.rule)
        .float()
        .focusable(true)
        .focus_group()
        .on_key(move |s: &mut Studio, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                close(s);
                tx.focus(OPENER, true);
                true
            } else {
                false
            }
        })
        .child(
            row()
                .key("head")
                .w_full()
                .px(8.0)
                .pt(4.0)
                .gap(8.0)
                .center_y()
                .child(
                    text(t!("dots.title"))
                        .key("title")
                        .role("heading")
                        .font(ty::BODY_BOLD)
                        .color(p.ink),
                )
                .child(spacer())
                .child(text(summary).key("summary").font(ty::SMALL).color(p.ink2)),
        );
    if let Some(source) = report.and_then(|r| r.findings.iter().find_map(|f| f.profile.as_deref()))
    {
        panel = panel.child(
            text(profile_source(s, source))
                .key("quality-material")
                .font(ty::SMALL)
                .color(p.ink2)
                .px(8.)
                .wrap(),
        );
    }
    let panel = panel.child(body).child(
        text(t!("dots.never_blocks"))
            .key("note")
            .font(ty::SMALL)
            .color(p.ink3)
            .wrap()
            .px(8.0)
            .pb(4.0),
    );
    [super::menus::menu_scrim(close), panel]
}
