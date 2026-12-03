use super::*;
use std::collections::BTreeMap;

struct Inspection<'a> {
    project: &'a Project,
    view: &'a VariantMeasure,
    found: &'a mut Vec<Issue>,
}
impl Inspection<'_> {
    fn flag(
        &mut self,
        kind: &'static str,
        ids: &[usize],
        actual_dots: Vec<f32>,
        advice: &'static str,
        fix: Option<Fix>,
    ) {
        self.found.push(Issue {
            kind,
            variant: self.view.variant,
            layers: ids.to_vec(),
            names: ids
                .iter()
                .map(|&i| self.view.layers[i].name.clone())
                .collect(),
            actual_dots,
            advice,
            fix: fix.filter(|_| ids.iter().all(|&i| !self.project.master.layers[i].locked)),
        });
    }
    fn inspect(&mut self, min_edge: f32) {
        let master = &self.project.master;
        let frame = frame(master).map(|(i, _)| i);
        for l in &self.view.layers {
            if let Some(text) = &l.text
                && text.overflow
                && let Some(gaps) = text.box_gaps
            {
                self.flag(
                    "text_overflow",
                    &[l.layer],
                    gaps.map(|gap| (-gap).max(0) as f32).to_vec(),
                    "Enlarge the text box or reduce the type size until every glyph fits.",
                    Some(Fix::FitText(l.layer)),
                );
            }
            if l.text.is_some()
                && let Some(label) = l.edge_gaps
            {
                let gaps = l
                    .frame_gaps
                    .map_or(label, |f| std::array::from_fn(|i| f[i].min(label[i])));
                if gaps.iter().any(|&v| v < min_edge) {
                    self.flag(
                        "edge_clearance",
                        &[l.layer],
                        gaps.to_vec(),
                        "Move the text inwards or reduce its width.",
                        None,
                    );
                }
            }
            if let Some(dots) = l.overhang_dots {
                self.flag(
                    "inverted_overhang",
                    &[l.layer],
                    vec![dots as f32],
                    "The inverted box prints black past the ink beneath it. Keep it to its backing, or fit the box to the backing.",
                    Some(Fix::ClipToBacking(l.layer)),
                );
            }
            if let Some(backing) = &l.backing
                && (backing.clearance_dots as f32) < min_edge
            {
                let mut ids: Vec<_> = backing.contributors.keys().copied().collect();
                ids.push(l.layer);
                self.flag(
                    "edge_clearance",
                    &ids,
                    vec![backing.clearance_dots as f32],
                    "Move the text inwards or reduce its width.",
                    None,
                );
            }
        }
        for g in &self.view.gaps {
            if g.backing_clearance_dots.is_some() {
                continue;
            }
            if g.overlap_dots > 0 {
                self.flag(
                    "collision",
                    &g.layers,
                    vec![g.overlap_dots as f32],
                    "Separate the overlapping ink, or keep the overlap if intentional.",
                    None,
                );
                continue;
            }
            if frame.is_some_and(|i| g.layers.contains(&i)) {
                continue;
            }
            // Compare corresponding edges only between neighbours in a row or column.
            let axis = if g.horizontal >= 0. && g.vertical < 0. {
                1
            } else if g.vertical >= 0. && g.horizontal < 0. {
                0
            } else {
                continue;
            };
            let [a, b] = g
                .layers
                .map(|i| edges(self.view.layers[i].ink_dots.unwrap()));
            let delta = [
                a[axis] - b[axis],
                a[axis + 2] - b[axis + 2],
                center(a)[axis] - center(b)[axis],
            ]
            .into_iter()
            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap();
            if (1.0..=2.0).contains(&delta.abs()) {
                self.flag(
                    "near_alignment",
                    &g.layers,
                    vec![axis as f32, delta],
                    "Move the second layer by the measured offset to align the ink.",
                    None,
                );
            }
        }
        let Ok((w, h)) = master.size_dots() else {
            return;
        };
        let mut groups: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for l in &self.view.layers {
            if !l.hidden
                && let Some(group) = master.layers[l.layer].group
            {
                groups.entry(group).or_default().push(l.layer)
            }
        }
        for ids in groups.values() {
            let complete = master
                .layers
                .iter()
                .all(|l| l.group != master.layers[ids[0]].group || !l.hidden);
            // Near the centre is evidence of intent. A deliberately side-set group stays put.
            for (axis, side) in [w, h].into_iter().enumerate() {
                let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
                for &i in ids {
                    let b = crate::layers::Placement::of(&master.layers[i]).bounds();
                    low = low.min(b[axis]);
                    high = high.max(b[axis + 2]);
                }
                let delta = (side as f32 - low - high) / 2.;
                if (1.0..=(side as f32 * 0.04).max(2.)).contains(&delta.abs()) {
                    let (advice, fix) = if axis == 0 {
                        (
                            "Centre the group horizontally on the label.",
                            Fix::Center(ids.clone()),
                        )
                    } else {
                        (
                            "Centre the group vertically on the label.",
                            Fix::Middle(ids.clone()),
                        )
                    };
                    self.flag(
                        "off_center",
                        ids,
                        vec![delta],
                        advice,
                        complete.then_some(fix),
                    );
                }
            }
        }
        for axis in 0..2 {
            self.lanes(axis, frame);
        }
    }
    fn lanes(&mut self, axis: usize, frame: Option<usize>) {
        let master = &self.project.master;
        let mut items: Vec<_> = self
            .view
            .layers
            .iter()
            .filter(|l| frame != Some(l.layer))
            .filter_map(|l| Some((l.layer, edges(l.ink_dots?))))
            .collect();
        // Group by the perpendicular centreline, allowing two dots of drift.
        items.sort_by(|a, b| center(a.1)[1 - axis].total_cmp(&center(b.1)[1 - axis]));
        let mut rest = items.as_mut_slice();
        while let Some(first) = rest.first() {
            let c = center(first.1)[1 - axis];
            let len = rest
                .iter()
                .take_while(|(_, b)| center(*b)[1 - axis] - c <= 2.)
                .count();
            let (lane, tail) = rest.split_at_mut(len);
            rest = tail;
            if len < 2 {
                continue;
            }
            lane.sort_by(|a, b| a.1[axis].total_cmp(&b.1[axis]));
            let gaps: Vec<_> = lane
                .windows(2)
                .map(|p| p[1].1[axis] - p[0].1[axis + 2])
                .collect();
            if gaps.iter().any(|&g| g < 0.) {
                continue;
            }
            let ids: Vec<_> = lane.iter().map(|(i, _)| *i).collect();
            let first = lane[0].1;
            let last = lane[len - 1].1;
            let (w, h) = master.size_dots().expect("measured master");
            let margins = [first[axis], [w, h][axis] as f32 - last[axis + 2]];
            let delta = margins[0] - margins[1];
            if margins[0].min(margins[1]) >= 0. && (2.0..=8.0).contains(&delta.abs()) {
                self.flag(
                    "inconsistent_margins",
                    &ids,
                    vec![margins[0], margins[1], axis as f32],
                    "Balance the outer margins of the row or column.",
                    None,
                );
            }
            if len < 3
                || gaps.iter().copied().fold(f32::NEG_INFINITY, f32::max)
                    - gaps.iter().copied().fold(f32::INFINITY, f32::min)
                    <= 1.
            {
                continue;
            }
            // The existing distributor uses box edges. Only advertise a one-click
            // fix when box gaps and ink gaps differ by a constant on this lane.
            let offsets: Vec<_> = lane
                .windows(2)
                .zip(&gaps)
                .map(|(pair, g)| {
                    crate::layers::Placement::of(&master.layers[pair[1].0]).bounds()[axis]
                        - crate::layers::Placement::of(&master.layers[pair[0].0]).bounds()[axis + 2]
                        - g
                })
                .collect();
            let safe = offsets.iter().all(|v| (v - offsets[0]).abs() < 0.5)
                && ids.iter().all(|&i| master.layers[i].group.is_none());
            self.flag(
                "uneven_spacing",
                &ids,
                gaps,
                "Distribute the row or column with equal gaps.",
                safe.then(|| Fix::Even {
                    layers: ids.clone(),
                    vertical: axis == 1,
                }),
            );
        }
    }
}

// Check the same proposed master edit against every variant. The endpoints stay
// fixed, so a varying text inset in the middle can make one-click distribution
// inappropriate even when the currently selected row would become even.
pub(super) fn even_on_every_variant(
    master: &Master,
    views: &[VariantMeasure],
    ids: &[usize],
    vertical: bool,
) -> bool {
    let axis = usize::from(vertical);
    let mut arranged = master.clone();
    let op = if vertical {
        arrange::Operation::Vertical
    } else {
        arrange::Operation::Horizontal
    };
    if arrange::arrange(&mut arranged, ids, op, false).is_err() {
        return false;
    }
    views.iter().all(|view| {
        let mut previous = None;
        let mut smallest = f32::INFINITY;
        let mut largest = f32::NEG_INFINITY;
        for &id in ids {
            let Some(ink) = view.layers[id].ink_dots else {
                return false;
            };
            let b = edges(ink);
            let original = &master.layers[id];
            let placed = &arranged.layers[id];
            let shift = if vertical {
                placed.y - original.y
            } else {
                placed.x - original.x
            };
            if let Some(end) = previous {
                let gap = b[axis] + shift - end;
                smallest = smallest.min(gap);
                largest = largest.max(gap);
            }
            previous = Some(b[axis + 2] + shift);
        }
        smallest >= 0. && largest - smallest <= 1.
    })
}

pub(super) fn issues(project: &Project, views: &[VariantMeasure], min_edge: u32) -> Vec<Issue> {
    let mut found = Vec::new();
    if let Some(first) = views.first() {
        for layer in &first.layers {
            let sizes: Vec<_> = views
                .iter()
                .filter_map(|v| Some((v.variant, v.layers[layer.layer].text.as_ref()?.size_dots)))
                .collect();
            let Some(&(longest, small)) = sizes.iter().min_by(|a, b| a.1.total_cmp(&b.1)) else {
                continue;
            };
            let large = sizes.iter().map(|p| p.1).fold(small, f32::max);
            if large - small > 0.001 {
                Inspection {
                    project,
                    view: &views[longest],
                    found: &mut found,
                }
                .flag(
                    "varying_size",
                    &[layer.layer],
                    vec![small, large],
                    "Use the same type size on every variant.",
                    Some(Fix::Uniform(layer.layer)),
                );
            }
        }
    }
    for view in views {
        Inspection {
            project,
            view,
            found: &mut found,
        }
        .inspect(min_edge as f32);
    }
    // A shared fit edit can reflow every variant. Offer it only if every text
    // mask fits at the new setting, including outlines and curved baselines.
    let mut fitted = BTreeMap::new();
    for issue in &mut found {
        if let Some(Fix::FitText(i)) = issue.fix
            && !*fitted
                .entry(i)
                .or_insert_with(|| fit_clears_overflow(project, i))
        {
            issue.fix = None;
        }
    }
    let mut verified = BTreeMap::new();
    for issue in &mut found {
        if let Some(Fix::Even { layers, vertical }) = &issue.fix {
            let safe = *verified
                .entry((layers.clone(), *vertical))
                .or_insert_with(|| {
                    even_on_every_variant(&project.master, views, layers, *vertical)
                });
            if !safe {
                issue.fix = None;
            }
        }
    }
    found.sort_by_key(|i| match i.kind {
        "collision" => 0,
        "edge_clearance" => 1,
        "varying_size" => 2,
        _ => 3,
    });
    found
}

fn fit_clears_overflow(project: &Project, index: usize) -> bool {
    let mut layer = project.master.layers[index].clone();
    let LayerKind::Text {
        wrap,
        uniform_size,
        exact_fit,
        ..
    } = &mut layer.kind
    else {
        return false;
    };
    if *wrap == crate::Wrap::Fit && *exact_fit {
        return false;
    }
    *wrap = crate::Wrap::Fit;
    *exact_fit = true;
    let ctx = Context::now(&project.variants[0]);
    if *uniform_size && project.fit_shared_type(&mut layer, &ctx).is_err() {
        return false;
    }
    project.variants.iter().all(|v| {
        let ctx = Context {
            number: v.counter.start,
            ..ctx
        };
        matches!(raster::text_metrics(&layer, v, &project.master, &ctx), Ok(Some(t)) if !t.overflow)
    })
}

pub(super) fn edits(
    project: &Project,
    issues: &[Issue],
    dots: &[dotcheck::Report],
    min_edge: u32,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let dpi = crate::units::dots_per_mm(project.master.dpi);
    let mut add = |variant, reason, safe, name, args: Value| {
        if seen.insert((name, args.to_string())) {
            edits.push(Edit {
                variant,
                reason,
                safe,
                name,
                arguments: args,
            })
        }
    };
    for i in issues {
        if let Some(fix) = &i.fix {
            let call = fix.call("");
            let mut args = call["arguments"].clone();
            args.as_object_mut().unwrap().remove("path");
            add(
                i.variant,
                i.kind,
                true,
                if matches!(
                    fix,
                    Fix::Uniform(_) | Fix::FitText(_) | Fix::ClipToBacking(_)
                ) {
                    "update_layer"
                } else {
                    "arrange_layers"
                },
                args,
            );
            continue;
        }
        let id = *i.layers.last().expect("layout issue has a layer");
        let l = &project.master.layers[id];
        if l.locked || l.group.is_some() {
            continue;
        }
        let mut args = json!({"layer":id});
        match i.kind {
            "near_alignment" => {
                let a = i.actual_dots[0] as usize;
                args[["x_mm", "y_mm"][a]] = json!(([l.x, l.y][a] + i.actual_dots[1]) / dpi);
            }
            "edge_clearance" if i.actual_dots.len() == 4 => {
                for a in 0..2 {
                    let low = (min_edge as f32 - i.actual_dots[a]).max(0.);
                    let high = (min_edge as f32 - i.actual_dots[a + 2]).max(0.);
                    if low > 0. && high > 0. {
                        continue;
                    }
                    if low != high {
                        args[["x_mm", "y_mm"][a]] = json!(([l.x, l.y][a] + low - high) / dpi);
                    }
                }
            }
            "collision" => {
                let a = crate::layers::Placement::of(&project.master.layers[i.layers[0]]).bounds();
                let b = crate::layers::Placement::of(l).bounds();
                let (w, h) = project.master.size_dots().expect("measured master");
                let choices = [
                    (0, a[2] - b[0] + 1.),
                    (0, a[0] - b[2] - 1.),
                    (1, a[3] - b[1] + 1.),
                    (1, a[1] - b[3] - 1.),
                ];
                if let Some((axis, delta)) = choices
                    .into_iter()
                    .filter(|&(axis, d)| {
                        b[axis] + d >= 0. && b[axis + 2] + d <= [w, h][axis] as f32
                    })
                    .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                {
                    args[["x_mm", "y_mm"][axis]] = json!(([l.x, l.y][axis] + delta) / dpi);
                }
            }
            "inconsistent_margins" => {
                let a = i.actual_dots[2] as usize;
                args[["x_mm", "y_mm"][a]] =
                    json!(([l.x, l.y][a] + i.actual_dots[1] - i.actual_dots[0]) / dpi);
            }
            _ => {}
        }
        if args.as_object().unwrap().len() > 1 {
            add(i.variant, i.kind, false, "update_layer", args);
        }
    }
    for (v, report) in dots.iter().enumerate() {
        for f in &report.findings {
            if matches!(f.kind, dotcheck::Kind::Measured(_)) {
                continue;
            }
            let Some(i) = f.layer else { continue };
            let l = &project.master.layers[i];
            if l.locked {
                continue;
            }
            let args = match &l.kind {
                LayerKind::Text { letter_spacing, .. } if f.kind == dotcheck::Kind::HairlineGap => {
                    json!({"layer":i,"letter_spacing_mm":(letter_spacing+1.)/dpi})
                }
                LayerKind::Text { weight, bold, .. } => {
                    let current = crate::text_weight(*bold, *weight);
                    let next = match f.kind {
                        dotcheck::Kind::ClosedCounter | dotcheck::Kind::Pinhole => {
                            current.saturating_sub(100).max(1)
                        }
                        _ => current.saturating_add(100).min(1000),
                    };
                    if next == current {
                        continue;
                    }
                    json!({"layer":i,"weight":next})
                }
                LayerKind::Shape { stroke, .. }
                    if f.kind == dotcheck::Kind::HairlineStroke && *stroke < 2. =>
                {
                    json!({"layer":i,"stroke_mm":2./dpi})
                }
                _ => continue,
            };
            add(v, f.kind.key(), false, "update_layer", args);
        }
    }
    edits
}
