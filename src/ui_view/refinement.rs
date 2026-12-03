//! Layout findings and the dimensions of the ink in the current variant.
use super::*;
use peelwell::refine::{Fix, LayerMeasure};

fn note(value: impl Into<String>, p: Pal) -> El {
    text(value.into()).font(ty::SMALL).color(p.ink2).wrap()
}
fn values(numbers: &[f32]) -> String {
    numbers
        .iter()
        .map(|x| {
            format!("{x:.2}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join(" · ")
}
fn metric(p: Pal, title: &str, value: String) -> El {
    col()
        .w_full()
        .gap(4.)
        .child(note(title, p))
        .child(text(value).font(ty::BODY).color(p.ink).wrap())
}

fn measurement(s: &Studio, p: Pal, m: &LayerMeasure) -> El {
    let index = m.layer;
    let expanded = s.refinement.expanded == Some(index);
    let mut block = col().w_full().gap(8.).child(button(
        p,
        &format!("measure-layer-{index}"),
        &m.name,
        Kind::Secondary,
        true,
        move |s, _| s.refinement.expanded = if expanded { None } else { Some(index) },
    ));
    if !expanded {
        return block;
    }
    if let Some(error) = &m.error {
        return block.child(note(error.clone(), p));
    }
    if let (Some(dots), Some(mm)) = (m.ink_dots, m.ink_mm) {
        block = block.child(metric(
            p,
            t!("refine.bounds"),
            format!(
                "{} {}\n{} mm",
                values(&dots.map(|x| x as f32)),
                t!("calibration.dots"),
                values(&mm)
            ),
        ));
    } else {
        block = block.child(note(t!("refine.blank"), p));
    }
    if let Some(t) = &m.text {
        block = block.child(metric(
            p,
            t!("layer.type.title"),
            format!(
                "{} {}\n{}",
                values(&[t.size_dots]),
                t!("calibration.dots"),
                t.lines.join("\n")
            ),
        ));
        if t.overflow {
            block = block.child(note(t!("refine.overflow"), p));
        }
    }
    for (label, gaps) in [
        (t!("refine.edge"), m.edge_gaps),
        (t!("refine.frame"), m.frame_gaps),
        (t!("refine.box"), m.box_gaps),
    ] {
        if let Some(gaps) = gaps {
            block = block.child(metric(
                p,
                label,
                format!("{} {}", values(&gaps), t!("calibration.dots")),
            ));
        }
    }
    if let Some(center) = m.visual_center {
        block = block.child(metric(
            p,
            t!("refine.centres"),
            format!("({}) / ({})", values(&center), values(&m.box_center)),
        ));
    }
    block
}
fn issue_title(kind: &str) -> &'static str {
    match kind {
        "text_overflow" => t!("refine.overflow"),
        "varying_size" => t!("refine.varying"),
        "edge_clearance" => t!("refine.close"),
        "near_alignment" => t!("refine.near"),
        "uneven_spacing" => t!("refine.uneven"),
        "off_center" => t!("refine.offset"),
        "inconsistent_margins" => t!("refine.margins"),
        "collision" => t!("refine.collision"),
        "inverted_overhang" => t!("refine.overhang"),
        _ => t!("refine.findings"),
    }
}

fn measured_difference(issue: &peelwell::refine::Issue) -> String {
    let axis = |n: f32| if n == 0. { "x" } else { "y" };
    let quantity = match (issue.kind, issue.actual_dots.as_slice()) {
        ("edge_clearance", [-1.0]) => return t!("refine.crossing").into(),
        ("edge_clearance", [gap]) => return tn!("refine.dot_count", *gap),
        ("text_overflow", amounts) => {
            return [
                t!("element.crop.left"),
                t!("element.crop.top"),
                t!("element.crop.right"),
                t!("element.crop.bottom"),
            ]
            .into_iter()
            .zip(amounts)
            .filter(|(_, n)| **n > 0.)
            .map(|(edge, n)| format!("{edge}  {}", tn!("refine.dot_count", *n)))
            .collect::<Vec<_>>()
            .join("\n");
        }
        ("near_alignment", [a, offset]) => format!("Δ{} {}", axis(*a), values(&[*offset])),
        ("inconsistent_margins", [first, last, a]) => {
            format!("{}  {}", axis(*a), values(&[*first, *last]))
        }
        ("varying_size", [small, large]) => format!("{}–{}", values(&[*small]), values(&[*large])),
        (_, dots) => values(dots),
    };
    format!("{quantity} {}", t!("calibration.dots"))
}

pub(super) fn code_message(f: &peelwell::dotcheck::CodeFinding) -> String {
    use peelwell::dotcheck::CodeWarning;
    let width = f.module_dots.to_string();
    match f.warning {
        CodeWarning::QrModule { minimum } => t!(
            "quality.refine.qr",
            width = width,
            min = minimum.to_string()
        ),
        CodeWarning::LadderModule { minimum } => t!(
            "quality.refine.ladder",
            width = width,
            min = minimum.to_string()
        ),
        CodeWarning::RetailModule {
            minimum,
            target,
            maximum,
        } => t!(
            "quality.refine.retail",
            width = width,
            min = minimum.to_string(),
            max = maximum.to_string(),
            target = target.to_string()
        ),
        CodeWarning::QuietZone { required_modules } => t!(
            "quality.refine.quiet",
            margins = required_modules.map(|v| v.to_string()).join("/")
        ),
    }
}

const PAGE_SIZE: usize = 8;

#[derive(Clone, Copy)]
enum Pages {
    Issues,
    Dots,
    Quality,
}
fn page_controls(p: Pal, page: usize, count: usize, pages: Pages) -> El {
    let name = match pages {
        Pages::Issues => "issues",
        Pages::Dots => "dots",
        Pages::Quality => "quality",
    };
    let turn = move |s: &mut Studio, dest: usize| match pages {
        Pages::Issues => s.refinement.issues_page = dest,
        Pages::Dots => s.refinement.dots_page = dest,
        Pages::Quality => s.refinement.quality_page = dest,
    };
    row()
        .w_full()
        .gap(8.)
        .center_y()
        .child(button(
            p,
            &format!("{name}-previous"),
            t!("order.pages.previous"),
            Kind::Quiet,
            page > 0,
            move |s, _| turn(s, page.saturating_sub(1)),
        ))
        .child(note(format!("{} / {}", page + 1, count), p))
        .child(button(
            p,
            &format!("{name}-next"),
            t!("order.pages.next"),
            Kind::Quiet,
            page + 1 < count,
            move |s, _| turn(s, page + 1),
        ))
}

pub(super) fn panel(s: &Studio, p: Pal) -> El {
    let mut pane = col()
        .w_full()
        .gap(16.)
        .child(
            col()
                .gap(4.)
                .child(text(t!("refine.title")).font(ty::PAGE_TITLE).color(p.ink))
                .child(note(tn!("count.variants", s.project.variants.len()), p)),
        )
        .child(segmented(
            p,
            "refine-mode",
            t!("refine.title"),
            "tab",
            vec![
                Segment {
                    key: "refine-findings",
                    label: t!("refine.findings").into(),
                    selected: !s.refinement.measuring,
                    on: Box::new(|s| s.refinement.measuring = false),
                },
                Segment {
                    key: "refine-measure",
                    label: t!("refine.measure").into(),
                    selected: s.refinement.measuring,
                    on: Box::new(|s| s.refinement.measuring = true),
                },
            ],
        ));
    let Some(result) = s.refinement_result() else {
        return pane.child(note(t!("dots.checking"), p));
    };
    let report = match result {
        Ok(r) => r,
        Err(e) => return pane.child(note(e.clone(), p)),
    };
    if s.refinement.measuring {
        if let Some(variant) = report.measurements.get(s.selected) {
            pane = pane.child(overline(p, "measure-variant", &variant.name));
            if variant.layers.is_empty() {
                pane = pane.child(note(t!("layers.empty.title"), p));
            }
            for m in &variant.layers {
                pane = pane.child(measurement(s, p, m));
            }
            if let Some(layer) = s.refinement.expanded {
                for gap in variant.gaps.iter().filter(|g| g.layers.contains(&layer)) {
                    let other = if gap.layers[0] == layer {
                        gap.layers[1]
                    } else {
                        gap.layers[0]
                    };
                    if let Some(l) = s.project.master.layers.get(other) {
                        pane = pane.child(metric(
                            p,
                            &l.name,
                            format!(
                                "Δx {}  Δy {} {}",
                                values(&[gap.horizontal]),
                                values(&[gap.vertical]),
                                t!("calibration.dots")
                            ),
                        ));
                    }
                }
            }
        }
        return pane;
    }
    if let Some(r) = report.dots.get(s.selected) {
        let measured = r.findings.iter().filter(|f| f.profile.is_some());
        let rows = measured
            .clone()
            .map(|f| (f.layer_name.clone(), super::dot_check::title(f, f.count)))
            .chain(r.barcodes.iter().map(|f| (f.name.clone(), code_message(f))))
            .collect::<Vec<_>>();
        if !rows.is_empty() {
            let pages = rows.len().div_ceil(4);
            let page = s.refinement.quality_page.min(pages - 1);
            let mut quality = col()
                .key("quality-checks")
                .w_full()
                .gap(12.)
                .child(overline(p, "quality-title", t!("quality.refine.sample")));
            if let Some(profile) = measured.filter_map(|f| f.profile.as_deref()).next() {
                quality = quality.child(note(super::dot_check::profile_source(s, profile), p));
            }
            for (name, message) in rows.into_iter().skip(page * 4).take(4) {
                quality = quality.child(
                    col()
                        .w_full()
                        .gap(4.)
                        .child(text(name).font(ty::BODY_BOLD).color(p.ink).wrap())
                        .child(note(message, p)),
                );
            }
            if pages > 1 {
                quality = quality.child(page_controls(p, page, pages, Pages::Quality));
            }
            pane = pane.child(quality);
        }
    }
    let mut rows = col()
        .w_full()
        .gap(16.)
        .child(overline(p, "layout-title", t!("refine.layout")));
    if report.issues.is_empty() {
        rows = rows.child(note(t!("dots.clear"), p));
    }
    let pages = report.issues.len().div_ceil(PAGE_SIZE);
    let page = s.refinement.issues_page.min(pages.saturating_sub(1));
    for (i, issue) in report
        .issues
        .iter()
        .enumerate()
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE)
    {
        let variant = &s.project.variants[issue.variant];
        let title = issue_title(issue.kind);
        let mut row = col()
            .w_full()
            .gap(4.)
            .child(text(title).font(ty::BODY_BOLD).color(p.ink).wrap())
            .child(note(
                format!("{} · {}", variant.name, issue.names.join(", ")),
                p,
            ))
            .child(note(measured_difference(issue), p));
        let fix = match &issue.fix {
            Some(Fix::FitText(_)) => Some(("fit", t!("layer.wrap.fit"))),
            Some(Fix::Uniform(_)) => Some(("uniform", t!("refine.uniform"))),
            Some(Fix::Center(_) | Fix::Middle(_)) => Some(("center", t!("refine.center"))),
            Some(Fix::Even { .. }) => Some(("even", t!("refine.even"))),
            Some(Fix::ClipToBacking(_)) => Some(("clip", t!("refine.clip"))),
            _ => None,
        };
        if let Some((key, label)) = fix {
            row = row.child(button(
                p,
                &format!("refine-{key}-{i}"),
                label,
                Kind::Secondary,
                s.job.is_none(),
                move |s, _| s.apply_refinement(i),
            ));
        } else {
            let advice = match issue.kind {
                "text_overflow" => t!("refine.enlarge"),
                "edge_clearance" => t!("refine.move_in"),
                "near_alignment" => t!("refine.move_ink"),
                "collision" => t!("refine.separate"),
                "inconsistent_margins" => t!("refine.balance"),
                "uneven_spacing" => t!("refine.even"),
                "off_center" => t!("refine.center"),
                _ => t!("refine.uniform"),
            };
            row = row.child(note(advice, p));
        }
        rows = rows.child(row);
    }
    if pages > 1 {
        rows = rows.child(page_controls(p, page, pages, Pages::Issues));
    }
    pane = pane.child(rows);
    let mut dots = col()
        .w_full()
        .gap(12.)
        .child(overline(p, "dots-title", t!("dots.title")));
    let pages = report.dots.len().div_ceil(PAGE_SIZE);
    let page = s.refinement.dots_page.min(pages.saturating_sub(1));
    for (i, r) in report
        .dots
        .iter()
        .enumerate()
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE)
    {
        let mut group = col()
            .w_full()
            .gap(4.)
            .child(
                text(s.project.variants[i].name.clone())
                    .font(ty::BODY_BOLD)
                    .color(p.ink)
                    .wrap(),
            )
            .child(note(super::dot_check::counts(r), p));
        for indices in super::dot_check::groups(r) {
            let f = &r.findings[indices[0]];
            if f.profile.is_some() {
                continue;
            }
            group = group.child(note(
                format!(
                    "{} · {}",
                    super::dot_check::title(f, indices.len()),
                    f.layer
                        .and_then(|i| s.project.master.layers.get(i))
                        .map_or(t!("dots.built_in"), |l| l.name.as_str())
                ),
                p,
            ));
        }
        dots = dots.child(group);
    }
    if pages > 1 {
        dots = dots.child(page_controls(p, page, pages, Pages::Dots));
    }
    pane.child(dots)
}
