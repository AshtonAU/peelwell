//! Layer selection and arrangement in the coordinate system of the proof.
use crate::{Layer, Master};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// File containers keep the original stacking order, even when group members straddle
/// an unrelated layer. Separate runs with the same number belong to the same group.
pub mod stack {
    use super::*;
    use serde::{Deserializer, Serialize, Serializer, ser::SerializeSeq};

    #[derive(Serialize)]
    struct Group<'a> {
        group: u32,
        layers: &'a [Layer],
    }
    pub fn serialize<S: Serializer>(layers: &[Layer], s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        let mut rest = layers;
        while let Some(first) = rest.first() {
            if let Some(group) = first.group {
                let count = rest.iter().take_while(|l| l.group == Some(group)).count();
                seq.serialize_element(&Group {
                    group,
                    layers: &rest[..count],
                })?;
                rest = &rest[count..];
            } else {
                seq.serialize_element(first)?;
                rest = &rest[1..];
            }
        }
        seq.end()
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Item {
        Group { group: u32, layers: Vec<Layer> },
        Layer(Box<Layer>),
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Layer>, D::Error> {
        let mut result = Vec::new();
        for item in Vec::<Item>::deserialize(d)? {
            match item {
                Item::Layer(l) => result.push(*l),
                Item::Group { group, layers } => {
                    if layers.is_empty() {
                        return Err(serde::de::Error::custom(
                            "A layer group must contain artwork.",
                        ));
                    }
                    result.extend(layers.into_iter().map(|mut l| {
                        l.group = Some(group);
                        l
                    }));
                }
            }
        }
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    Horizontal,
    Vertical,
    MatchSize,
    MatchWidth,
    MatchHeight,
    SnapDots,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    #[default]
    Selection,
    Label,
    Frame,
    Printable,
}

pub fn bounds(layer: &Layer) -> [f32; 4] {
    box_bounds(layer.x, layer.y, layer.width, layer.height, layer.rotation)
}

/// Bounds of an editable box in document coordinates, before rounding to printer dots.
pub fn box_bounds(x: f32, y: f32, width: f32, height: f32, rotation: f32) -> [f32; 4] {
    crate::layers::Placement::from_box([x, y], [width, height], rotation.to_radians().sin_cos())
        .bounds()
}

fn group_indices(layers: &[Layer], index: usize) -> impl Iterator<Item = usize> + '_ {
    let group = layers.get(index).and_then(|l| l.group);
    layers
        .iter()
        .enumerate()
        .filter_map(move |(i, l)| (i == index || group.is_some() && group == l.group).then_some(i))
}

pub fn members(layers: &[Layer], index: usize) -> Vec<usize> {
    if layers.get(index).is_none_or(|l| l.hidden || l.locked) {
        return vec![];
    }
    let members: Vec<_> = group_indices(layers, index).collect();
    if members.iter().any(|&i| layers[i].locked) {
        Vec::new()
    } else {
        members
    }
}

fn selection(layers: &[Layer], selected: &[usize]) -> Result<BTreeSet<usize>, String> {
    if selected.is_empty() || selected.iter().any(|&i| i >= layers.len()) {
        return Err("Select layers in this design first.".into());
    }
    let indices: BTreeSet<_> = selected
        .iter()
        .flat_map(|&i| group_indices(layers, i))
        .collect();
    if indices.iter().any(|&i| layers[i].locked) {
        return Err("Unlock the selected layers first.".into());
    }
    Ok(indices)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Object {
    Group(u32),
    Layer(usize),
}

fn object(layer: &Layer, index: usize) -> Object {
    layer.group.map_or(Object::Layer(index), Object::Group)
}

pub fn object_count(layers: &[Layer], selected: &[usize]) -> usize {
    selected
        .iter()
        .filter_map(|&i| layers.get(i).map(|l| object(l, i)))
        .collect::<BTreeSet<_>>()
        .len()
}

fn next_id(layers: &[Layer]) -> u32 {
    let used: BTreeSet<_> = layers.iter().filter_map(|l| l.group).collect();
    (1..)
        .find(|v| !used.contains(v))
        .expect("more numbers than layers")
}

pub fn group(layers: &mut [Layer], selected: &[usize]) -> Result<(), String> {
    let indices = selection(layers, selected)?;
    if indices.len() < 2 {
        return Err("Select at least two layers to group.".into());
    }
    let group = Some(next_id(layers));
    for i in indices {
        layers[i].group = group;
    }
    Ok(())
}

pub fn ungroup(layers: &mut [Layer], selected: &[usize]) -> Result<(), String> {
    for i in selection(layers, selected)? {
        layers[i].group = None;
    }
    Ok(())
}

/// Allocate fresh group numbers when inserting copied layers.
fn remap_groups(existing: &[Layer], incoming: &mut [Layer]) {
    let mut used: BTreeSet<_> = existing.iter().filter_map(|l| l.group).collect();
    let mut ids = BTreeMap::new();
    for layer in incoming {
        if let Some(old) = layer.group {
            let new = ids.entry(old).or_insert_with(|| {
                let id = (1..)
                    .find(|v| !used.contains(v))
                    .expect("more numbers than layers");
                used.insert(id);
                id
            });
            layer.group = Some(*new);
        }
    }
}

/// Remove selected, unlocked layers. Kept layers retain their relative order.
pub fn remove_layers(layers: &mut Vec<Layer>, selected: &[usize]) {
    let mut index = 0;
    layers.retain(|layer| {
        let keep = layer.locked || !selected.contains(&index);
        index += 1;
        keep
    });
}

pub fn move_layer(layers: &mut Vec<Layer>, from: usize, to: usize) -> Result<(), String> {
    if from >= layers.len() || to >= layers.len() {
        return Err("Choose an existing layer.".into());
    }
    if layers[from].locked {
        return Err("Unlock this layer before moving it.".into());
    }
    let layer = layers.remove(from);
    layers.insert(to, layer);
    Ok(())
}

/// Paste in stack order, preserving group membership with fresh group numbers.
pub fn paste_layers(
    existing: &mut Vec<Layer>,
    mut layers: Vec<Layer>,
    offset: f32,
) -> Result<std::ops::Range<usize>, String> {
    let first = existing.len();
    if layers.len() > crate::layer_limits::MAX_LAYERS.saturating_sub(first) {
        return Err(crate::i18n::english(k!("layer.error.paste_limit")).into());
    }
    remap_groups(existing, &mut layers);
    for layer in &mut layers {
        layer.x += offset;
        layer.y += offset;
        layer.validate()?;
    }
    existing.extend(layers);
    Ok(first..existing.len())
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Align each group as a rigid object. Distribution keeps the outer edges and divides the
/// intervening space evenly, including negative gaps when items overlap.
pub fn arrange(
    master: &mut Master,
    selected: &[usize],
    op: Operation,
    to_label: bool,
) -> Result<(), String> {
    let target = to_label.then(|| label_bounds(master)).transpose()?;
    arrange_in(master, selected, op, target, &BTreeMap::new())
}

fn label_bounds(master: &Master) -> Result<[f32; 4], String> {
    let (width, height) = master.size_dots()?;
    Ok([0., 0., width as f32, height as f32])
}

pub fn arrange_project(
    project: &mut crate::Project,
    selected: &[usize],
    op: Operation,
    target: Target,
    optical: bool,
    variant: usize,
) -> Result<(), String> {
    let master = &project.master;
    let resizing = matches!(
        op,
        Operation::SnapDots | Operation::MatchSize | Operation::MatchWidth | Operation::MatchHeight
    );
    if resizing {
        let mut next = master.clone();
        arrange_in(&mut next, selected, op, None, &BTreeMap::new())?;
        crate::Project::validate_artwork(&project.title, &next, &project.variants, false)?;
        project.master = next;
        return Ok(());
    }
    let reference = match target {
        Target::Selection => None,
        Target::Label => Some(label_bounds(master)?),
        Target::Frame => {
            Some(crate::refine::frame_bounds(master).ok_or(crate::diag!("refine.no_frame"))?)
        }
        Target::Printable => {
            let [_, _, w, h] = label_bounds(master)?;
            let printer = master
                .printer_model()
                .ok_or(crate::diag!("refine.no_printer"))?;
            let head = printer.head_dots as f32;
            let feed = printer.max_feed_dots.map_or(f32::INFINITY, |d| d as f32);
            let (max_w, max_h) = if printer.direction.sideways() {
                (feed, head)
            } else {
                (head, feed)
            };
            Some([0., 0., w.min(max_w), h.min(max_h)])
        }
    };
    let mut measured = BTreeMap::new();
    if optical {
        for i in selection(&master.layers, selected)? {
            if matches!(master.layers[i].kind, crate::LayerKind::Text { .. }) {
                measured.insert(
                    i,
                    crate::refine::ink_bounds(project, variant, i)?
                        .ok_or(crate::diag!("refine.no_text"))?,
                );
            }
        }
    }
    arrange_in(&mut project.master, selected, op, reference, &measured)
}

fn resize(
    master: &mut Master,
    selected: &[usize],
    indices: BTreeSet<usize>,
    op: Operation,
) -> Result<(), String> {
    let first = &master.layers[selected[0]];
    let (width, height) = (first.width, first.height);
    if op != Operation::SnapDots && indices.len() < 2 {
        return Err(crate::diag!("refine.two_sizes").into());
    }
    let mut changes = Vec::new();
    for i in indices {
        let mut layer = master.layers[i].clone();
        if layer.group.is_some() {
            return Err(crate::diag!("refine.grouped").into());
        }
        match op {
            Operation::SnapDots => {
                layer.x = layer.x.round();
                layer.y = layer.y.round();
                layer.width = layer.width.round().max(1.);
                layer.height = layer.height.round().max(1.);
            }
            Operation::MatchSize => {
                layer.width = width;
                layer.height = height;
            }
            Operation::MatchWidth => layer.width = width,
            Operation::MatchHeight => layer.height = height,
            _ => unreachable!(),
        }
        layer.validate()?;
        changes.push((i, layer));
    }
    for (i, layer) in changes {
        master.layers[i] = layer;
    }
    Ok(())
}

fn arrange_in(
    master: &mut Master,
    selected: &[usize],
    op: Operation,
    reference: Option<[f32; 4]>,
    measured: &BTreeMap<usize, [f32; 4]>,
) -> Result<(), String> {
    let indices = selection(&master.layers, selected)?;
    if matches!(
        op,
        Operation::SnapDots | Operation::MatchSize | Operation::MatchWidth | Operation::MatchHeight
    ) {
        return resize(master, selected, indices, op);
    }
    let mut objects: BTreeMap<Object, Vec<usize>> = BTreeMap::new();
    for i in indices {
        objects
            .entry(object(&master.layers[i], i))
            .or_default()
            .push(i);
    }
    let mut objects: Vec<_> = objects
        .into_values()
        .map(|ids| {
            let b = ids
                .iter()
                .map(|&i| {
                    measured
                        .get(&i)
                        .copied()
                        .unwrap_or_else(|| bounds(&master.layers[i]))
                })
                .reduce(union)
                .expect("group has members");
            (b, ids)
        })
        .collect();
    let distribute = matches!(op, Operation::Horizontal | Operation::Vertical);
    if (distribute && objects.len() < 3) || (reference.is_none() && objects.len() < 2) {
        return Err(if distribute {
            "Select at least three objects to distribute."
        } else {
            "Select two objects or align to the label."
        }
        .into());
    }
    let target = if let Some(reference) = reference {
        reference
    } else {
        objects
            .iter()
            .map(|(b, _)| *b)
            .reduce(union)
            .expect("nonempty selection")
    };
    let axis = usize::from(matches!(
        op,
        Operation::Top | Operation::Middle | Operation::Bottom | Operation::Vertical
    ));
    objects.sort_by(|(a, _), (b, _)| a[axis].total_cmp(&b[axis]));
    let extent = |b: &[f32; 4]| b[axis + 2] - b[axis];
    let gap = if distribute {
        (extent(&target) - objects.iter().map(|(b, _)| extent(b)).sum::<f32>())
            / (objects.len() - 1) as f32
    } else {
        0.
    };
    let mut cursor = target[axis];
    let mut moves = vec![];
    for (b, ids) in objects {
        let delta = match op {
            Operation::Left | Operation::Top => target[axis] - b[axis],
            Operation::Center | Operation::Middle => {
                (target[axis] + target[axis + 2] - b[axis] - b[axis + 2]) / 2.
            }
            Operation::Right | Operation::Bottom => target[axis + 2] - b[axis + 2],
            Operation::Horizontal | Operation::Vertical => {
                let d = cursor - b[axis];
                cursor += extent(&b) + gap;
                d
            }
            _ => unreachable!(),
        };
        for i in ids {
            let layer = &master.layers[i];
            let v = if axis == 0 { layer.x } else { layer.y } + delta;
            if !crate::layer_limits::POSITION.contains(&v) {
                return Err("The arrangement would move artwork outside the allowed range.".into());
            }
            moves.push((i, v));
        }
    }
    for (i, v) in moves {
        if axis == 0 {
            master.layers[i].x = v;
        } else {
            master.layers[i].y = v;
        }
    }
    Ok(())
}

/// Choose an insertion point on the dot grid. Prefer keeping code boxes clear, then
/// minimise covered artwork. A bounded grid keeps the search cheap on dense designs.
pub fn free_position(master: &crate::Master, size: [f32; 2], artwork: [f32; 2]) -> [f32; 2] {
    let mut boxes: Vec<_> = master
        .layers
        .iter()
        .filter(|l| !l.hidden)
        .map(|l| (bounds(l), matches!(&l.kind, crate::LayerKind::Code { .. })))
        .collect();
    if master.built_in_layout() {
        let (w, h) = (size[0] as i32, size[1] as i32);
        for bounds in crate::TemplateField::ALL
            .map(|f| f.geometry(master, w, h))
            .into_iter()
            .chain(crate::template_layout::rules(master, w, h))
            .chain(crate::template_layout::logo_box(master, w, h))
        {
            let [x, y, width, height] = bounds;
            boxes.push((
                [x as f32, y as f32, (x + width) as f32, (y + height) as f32],
                false,
            ));
        }
    }
    let [w, h] = artwork;
    let (mx, my) = ((size[0] - w).max(0.).floor(), (size[1] - h).max(0.).floor());
    let mut best = [(mx / 2.).round(), (my / 2.).round()];
    let mut score = (f32::INFINITY, f32::INFINITY, f32::INFINITY);
    for j in 0..=16 {
        for i in 0..=16 {
            let x = (mx * i as f32 / 16.).round();
            let y = (my * j as f32 / 16.).round();
            let mut covered = 0.;
            let mut code = 0.;
            for &([left, top, right, bottom], protected) in &boxes {
                let area = ((x + w).min(right) - x.max(left)).max(0.)
                    * ((y + h).min(bottom) - y.max(top)).max(0.);
                covered += area;
                if protected {
                    code += area;
                }
            }
            let rank = (code, covered, (x - mx / 2.).powi(2) + (y - my / 2.).powi(2));
            if rank < score {
                score = rank;
                best = [x, y];
            }
        }
    }
    if score.1 > 0. {
        boxes.sort_unstable_by(|a, b| a.0[1].total_cmp(&b.0[1]));
        // At the leftmost free origin the new box touches the label edge or sits
        // immediately right of some obstacle. Sweep the y intervals at each such x.
        for x in std::iter::once(0.).chain(
            boxes
                .iter()
                .map(|(r, _)| r[2].ceil())
                .filter(|&x| x >= 0. && x <= mx),
        ) {
            let mut y = 0.;
            for &([left, top, right, bottom], _) in &boxes {
                if x < right && x + w > left && y < bottom && y + h > top {
                    y = bottom.ceil();
                }
            }
            if y <= my {
                return [x, y];
            }
        }
    }
    best
}

/// Inked dots in a mask, counted over any rectangle at once (a summed-area table).
struct InkCount {
    w: usize,
    h: usize,
    sums: Vec<u32>,
}

impl InkCount {
    fn new(mask: &crate::Mask) -> Self {
        let (w, h) = (mask.width as usize, mask.height as usize);
        let mut sums = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += u32::from(mask.ink(x as u32, y as u32));
                sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
            }
        }
        Self { w, h, sums }
    }

    /// Inked dots in `[left, top, right, bottom)`, clipped to the mask.
    fn within(&self, rect: [i64; 4]) -> u32 {
        let clip = |v: i64, max: usize| v.clamp(0, max as i64) as usize;
        let (l, t) = (clip(rect[0], self.w), clip(rect[1], self.h));
        let (r, b) = (clip(rect[2], self.w), clip(rect[3], self.h));
        if r <= l || b <= t {
            return 0;
        }
        let at = |x: usize, y: usize| self.sums[y * (self.w + 1) + x];
        at(r, b) + at(l, t) - at(l, b) - at(r, t)
    }
}

#[cfg(test)]
fn place_clear_of_ink(
    mask: &crate::Mask,
    artwork: [f32; 2],
    min_scale: f32,
) -> Option<([f32; 2], f32)> {
    place_in_free_space(mask, artwork, min_scale).map(|p| (p.at, p.scale))
}

/// Where [`place_in_free_space`] puts new artwork.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The top-left corner, in dots.
    pub at: [f32; 2],
    pub scale: f32,
    /// The artwork clears every inked dot there. When false, nothing was clear even at the
    /// smallest scale, and this is the spot covering the fewest dots.
    pub clear: bool,
}

/// Where new artwork `artwork` dots wide and tall goes on a label whose printed dots are
/// `mask`, and the scale it goes in at: full size where it clears every inked dot and the
/// label's edge by a little under a millimetre, otherwise a step smaller, down to `min_scale`. Among the
/// clear spots it takes the one with the most room around it. When nothing is clear even
/// at `min_scale`, it takes the spot that covers the fewest dots at that size. `None` for a
/// label with no ink yet, where any spot is as good as the centre.
pub fn place_in_free_space(
    mask: &crate::Mask,
    artwork: [f32; 2],
    min_scale: f32,
) -> Option<Placement> {
    let ink = InkCount::new(mask);
    if ink.within([0, 0, ink.w as i64, ink.h as i64]) == 0 {
        return None;
    }
    let clearance = (crate::units::dots_per_mm(mask.dpi) * 0.8).round() as i64;
    let step = ((ink.w.min(ink.h) / 64).max(1)) as i64;
    let mut fallback: Option<(u32, [f32; 2], f32)> = None;
    let scales: Vec<f32> = [1.0f32, 0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.25, 0.2]
        .into_iter()
        .filter(|s| *s >= min_scale - 1e-3)
        .collect();
    let smallest = scales.last().copied().unwrap_or(1.);
    for &scale in &scales {
        let aw = (artwork[0] * scale).round().max(1.) as i64;
        let ah = (artwork[1] * scale).round().max(1.) as i64;
        let (max_x, max_y) = (ink.w as i64 - aw, ink.h as i64 - ah);
        if max_x < 0 || max_y < 0 {
            continue;
        }
        let mut best: Option<(i64, [i64; 2])> = None;
        let mut y = 0;
        while y <= max_y {
            let mut x = 0;
            while x <= max_x {
                let covered = ink.within([x, y, x + aw, y + ah]);
                if covered == 0 {
                    // Room: how far the box grows before it meets ink, up to a few millimetres.
                    let mut room = 0;
                    while room < clearance * 4
                        && ink.within([
                            x - room - 1,
                            y - room - 1,
                            x + aw + room + 1,
                            y + ah + room + 1,
                        ]) == 0
                    {
                        room += 1;
                    }
                    // The label's edge bounds the room too: artwork stays off it.
                    let room = room
                        .min(x)
                        .min(y)
                        .min(ink.w as i64 - x - aw)
                        .min(ink.h as i64 - y - ah);
                    if room >= clearance && best.is_none_or(|(r, _)| room > r) {
                        best = Some((room, [x, y]));
                    }
                }
                if scale == smallest && fallback.is_none_or(|(c, ..)| covered < c) {
                    fallback = Some((covered, [x as f32, y as f32], scale));
                }
                x += step;
            }
            y += step;
        }
        if let Some((_, [x, y])) = best {
            return Some(Placement {
                at: [x as f32, y as f32],
                scale,
                clear: true,
            });
        }
    }
    fallback.map(|(_, at, scale)| Placement {
        at,
        scale,
        clear: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerKind, Project};

    fn layer(x: f32, y: f32, w: f32, h: f32) -> Layer {
        Layer {
            name: "Artwork".into(),
            x,
            y,
            width: w,
            height: h,
            rotation: 0.,
            hidden: false,
            locked: false,
            group: None,
            kind: LayerKind::text("A", 8., false, "left"),
        }
    }

    #[test]
    fn finds_a_one_dot_insertion_slot_between_grid_samples() {
        let mut master = Project::demo().master;
        master.set_built_in_layout(false).unwrap();
        master.layers = vec![
            layer(0., 0., 37., 100.),
            layer(47., 0., 53., 100.),
            layer(37., 0., 10., 27.),
            layer(37., 47., 10., 53.),
        ];
        assert_eq!(free_position(&master, [100., 100.], [10., 20.]), [37., 27.]);
    }

    #[test]
    fn aligns_rotated_edges_and_distributes_groups_without_changing_their_offsets() {
        let mut m = Project::demo().master;
        m.layers = vec![
            layer(5., 6., 10., 20.),
            layer(10., 9., 8., 8.),
            layer(60., 50., 10., 8.),
            layer(100., 80., 20., 8.),
        ];
        m.layers[0].rotation = 90.;
        group(&mut m.layers, &[0, 1]).unwrap();
        arrange(&mut m, &[0, 2, 3], Operation::Horizontal, false).unwrap();
        let first_right = bounds(&m.layers[0])[2].max(bounds(&m.layers[1])[2]);
        assert!(
            (m.layers[2].x - first_right - (m.layers[3].x - m.layers[2].x - 10.)).abs() < 0.001
        );
        assert_eq!(m.layers[1].x - m.layers[0].x, 5.);
        arrange(&mut m, &[0, 2], Operation::Bottom, true).unwrap();
        let h = m.size_dots().unwrap().1 as f32;
        assert_eq!(bounds(&m.layers[0])[3].max(bounds(&m.layers[1])[3]), h);
        assert_eq!(bounds(&m.layers[2])[3], h);
        m.layers[1].locked = true;
        let before = m.clone();
        assert!(arrange(&mut m, &[0, 2], Operation::Top, true).is_err());
        assert_eq!(m, before);
    }

    #[test]
    fn matching_uses_the_first_selected_layer_and_snap_rounds_geometry() {
        let mut project = Project::demo();
        project.master.layers = vec![layer(3.6, 8.2, 10., 12.), layer(46., 20., 26.4, 9.9)];
        arrange_project(
            &mut project,
            &[1, 0],
            Operation::MatchSize,
            Target::Selection,
            false,
            0,
        )
        .unwrap();
        arrange_project(
            &mut project,
            &[0],
            Operation::SnapDots,
            Target::Selection,
            false,
            0,
        )
        .unwrap();
        let l = &project.master.layers[0];
        assert_eq!([l.x, l.y, l.width, l.height], [4., 8., 26., 10.]);
    }

    #[test]
    fn optical_alignment_centres_the_printed_text() {
        let mut project = Project::demo();
        project.master.set_built_in_layout(false).unwrap();
        project.master.layers = vec![layer(20., 10., 100., 30.)];
        arrange_project(
            &mut project,
            &[0],
            Operation::Center,
            Target::Label,
            true,
            0,
        )
        .unwrap();
        let proof = project.render(0).unwrap();
        let [l, _, r, _] = proof.ink_bounds().unwrap();
        assert!(proof.width.abs_diff(l + r + 1) <= 1);
        assert!((project.master.layers[0].x + 50. - proof.width as f32 / 2.).abs() > 10.);
    }

    #[test]
    fn printable_target_follows_the_printhead_direction() {
        let mut project = Project::demo();
        project.master.width_mm = 100.;
        project.master.height_mm = 100.;
        project.master.layers = vec![layer(1., 2., 14., 10.)];
        let printer = project.master.printer_model().unwrap();
        let (op, axis) = if printer.direction.sideways() {
            (Operation::Bottom, 3)
        } else {
            (Operation::Right, 2)
        };
        arrange_project(&mut project, &[0], op, Target::Printable, false, 0).unwrap();
        assert_eq!(
            bounds(&project.master.layers[0])[axis],
            printer.head_dots as f32
        );
    }

    #[test]
    fn all_six_alignment_anchors_use_visual_edges() {
        use Operation::*;
        for (operation, axis, fraction) in [
            (Left, 0, 0.),
            (Center, 0, 0.5),
            (Right, 0, 1.),
            (Top, 1, 0.),
            (Middle, 1, 0.5),
            (Bottom, 1, 1.),
        ] {
            let mut m = Project::demo().master;
            m.layers = vec![layer(5., 8., 12., 24.), layer(41., 31., 26., 14.)];
            m.layers[1].rotation = 37.;
            let selection = union(bounds(&m.layers[0]), bounds(&m.layers[1]));
            let anchor = |b: [f32; 4]| b[axis] + (b[axis + 2] - b[axis]) * fraction;
            arrange(&mut m, &[1, 0], operation, false).unwrap();
            for l in &m.layers {
                assert!((anchor(bounds(l)) - anchor(selection)).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn groups_roundtrip_in_place_and_hidden_artwork_leaves_frozen_dots_alone() {
        let mut p = Project::demo();
        p.master.set_built_in_layout(false).unwrap();
        p.master.layers = vec![
            layer(0., 0., 20., 10.),
            layer(30., 0., 20., 10.),
            layer(60., 0., 20., 10.),
        ];
        let old = serde_json::to_value(&p).unwrap();
        assert!(old["master"]["layers"][0].get("locked").is_none());
        assert!(old["master"]["layers"][0].get("hidden").is_none());
        assert!(old["master"]["layers"][0].get("group").is_none());
        let before = p.render(0).unwrap();
        let restored: Project = serde_json::from_value(old).unwrap();
        assert_eq!(before, restored.render(0).unwrap());
        group(&mut p.master.layers, &[0, 2]).unwrap();
        p.approve(0).unwrap();
        let frozen = serde_json::to_value(&p.approvals).unwrap();
        let grouped = serde_json::to_value(&p).unwrap();
        let stack = &grouped["master"]["layers"];
        assert_eq!(stack[0]["group"], stack[2]["group"]);
        assert!(stack[1].get("layers").is_none());
        let mut p: Project = serde_json::from_value(grouped).unwrap();
        assert_eq!(before, p.render(0).unwrap());
        assert_eq!(members(&p.master.layers, 2), vec![0, 2]);
        assert_eq!(object_count(&p.master.layers, &[0, 2]), 1);
        let mut pasted = p.master.layers.clone();
        remap_groups(&p.master.layers, &mut pasted);
        assert_eq!(pasted[0].group, pasted[2].group);
        assert_ne!(p.master.layers[0].group, pasted[0].group);
        p.master.layers[2].locked = true;
        assert!(members(&p.master.layers, 0).is_empty());
        p.master.layers[2].locked = false;
        p.master.layers[2].hidden = true;
        assert_ne!(before, p.render(0).unwrap());
        assert_eq!(frozen, serde_json::to_value(&p.approvals).unwrap());
        ungroup(&mut p.master.layers, &[0]).unwrap();
        assert!(p.master.layers.iter().all(|l| l.group.is_none()));
    }

    fn mask_with(width: u32, height: u32, inked: &[[u32; 4]]) -> crate::Mask {
        let mut mask = crate::Mask::blank(width, height);
        mask.dpi = 300;
        for &[l, t, r, b] in inked {
            for y in t..b {
                for x in l..r {
                    mask.set(x as i32, y as i32, true);
                }
            }
        }
        mask
    }

    #[test]
    fn new_artwork_goes_where_nothing_is_printed() {
        // Text across the top half of a 40 × 30 mm label; the bottom half is clear.
        let mask = mask_with(472, 354, &[[20, 20, 452, 170]]);
        let ([x, y], scale) = place_clear_of_ink(&mask, [140., 140.], 0.6).unwrap();
        assert_eq!(scale, 1.);
        assert!(y >= 170., "below the text, at {y}");
        assert!(x >= 0. && x + 140. <= 472.);
    }

    #[test]
    fn new_artwork_shrinks_a_little_to_fit_a_gap() {
        // Ink everywhere but a 100-dot square gap on the right.
        let mask = mask_with(
            472,
            354,
            &[[0, 0, 340, 354], [340, 0, 472, 120], [340, 230, 472, 354]],
        );
        let ([x, y], scale) = place_clear_of_ink(&mask, [140., 140.], 0.5).unwrap();
        assert!((0.5..1.).contains(&scale), "scale {scale}");
        let side = 140. * scale;
        assert!(
            x >= 340. && y >= 120. && y + side <= 230.,
            "in the gap at {x}, {y}"
        );
    }

    #[test]
    fn a_full_label_gets_the_least_covered_spot_and_a_blank_one_none() {
        assert!(place_clear_of_ink(&mask_with(200, 100, &[]), [40., 40.], 0.5).is_none());
        let full = mask_with(200, 100, &[[0, 0, 200, 100]]);
        let (_, scale) = place_clear_of_ink(&full, [40., 40.], 0.6).unwrap();
        assert_eq!(scale, 0.6, "as small as allowed");
        assert!(!place_in_free_space(&full, [40., 40.], 0.6).unwrap().clear);
    }

    #[test]
    fn a_picture_shrinks_below_half_size_rather_than_cover_text() {
        // Text fills the label but for a 102 × 94-dot gap at the bottom right; a 300-dot
        // picture only fits there, clear of the ink, at a quarter of its size or less.
        let mask = mask_with(472, 354, &[[0, 0, 472, 260], [0, 260, 370, 354]]);
        let at_half = place_in_free_space(&mask, [300., 300.], 0.5).unwrap();
        assert!(!at_half.clear, "no clear spot at half size");
        let placed = place_in_free_space(&mask, [300., 300.], 0.2).unwrap();
        assert!(placed.clear, "{placed:?}");
        assert!(placed.scale < 0.5);
        assert!(placed.at[0] >= 370. && placed.at[1] >= 260., "{placed:?}");
    }
}
