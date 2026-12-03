use super::*;
use crate::shapes::ShapeOptions;
use std::f32::consts::TAU;

pub(super) fn line(
    name: Option<&str>,
    start: [f32; 2],
    end: [f32; 2],
    stroke: f32,
) -> Result<Layer> {
    let min = [start[0].min(end[0]), start[1].min(end[1])];
    let width = (start[0] - end[0]).abs() + stroke;
    let height = (start[1] - end[1]).abs() + stroke;
    let x = min[0] - stroke / 2.;
    let y = min[1] - stroke / 2.;
    let options = ShapeOptions {
        endpoints: Some([
            (start[0] - x) / width,
            (start[1] - y) / height,
            (end[0] - x) / width,
            (end[1] - y) / height,
        ]),
        ..Default::default()
    };
    layer(
        name,
        [x, y, width, height],
        0.,
        styled_shape("line", stroke, false, options),
    )
}

// The canvas can edit regular polygons, including rotated ones, inside a square.
pub(super) fn polygon(
    name: Option<&str>,
    mut points: Vec<[f32; 2]>,
    stroke: f32,
    filled: bool,
) -> Result<Layer> {
    if points.first() == points.last() {
        points.pop();
    }
    if !u8::try_from(points.len()).is_ok_and(|n| crate::layer_limits::POLYGON_SIDES.contains(&n)) {
        return Err(issue!("layers.unsupported.reason.polygon_count"));
    }
    let n = points.len() as f32;
    let cx = points.iter().map(|p| p[0]).sum::<f32>() / n;
    let cy = points.iter().map(|p| p[1]).sum::<f32>() / n;
    let (dx, dy) = (points[0][0] - cx, points[0][1] - cy);
    let radius = dx.hypot(dy);
    let start = dy.atan2(dx);
    let tolerance = radius * 0.001;
    let regular = |step: f32| {
        points.iter().enumerate().all(|(i, p)| {
            let angle = start + i as f32 * step;
            (p[0] - cx - radius * angle.cos()).hypot(p[1] - cy - radius * angle.sin()) <= tolerance
        })
    };
    if radius <= 0. || !(regular(TAU / n) || regular(-TAU / n)) {
        return Err(issue!("layers.unsupported.reason.polygon_irregular"));
    }
    let half = radius + stroke / 2.;
    layer(
        name,
        [cx - half, cy - half, 2. * half, 2. * half],
        start.to_degrees() + 90.,
        styled_shape(
            "polygon",
            stroke,
            filled,
            ShapeOptions {
                sides: Some(points.len() as u8),
                ..Default::default()
            },
        ),
    )
}
