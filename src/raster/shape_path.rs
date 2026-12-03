//! Rasterize the contour in local dot coordinates, sampling at pixel centres.
use super::Drawing;
use crate::shapes::{ShapeOptions, StrokePattern};
use std::f32::consts::{FRAC_PI_2, TAU};
type Point = [f32; 2];

fn segment(
    mask: &mut Drawing<'_>,
    a: Point,
    b: Point,
    weight: f32,
    pattern: StrokePattern,
    phase: f32,
) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx.hypot(dy);
    let r = weight / 2.;
    let [left, top, right, bottom] = mask.bounds();
    for y in ((a[1].min(b[1]) - r).ceil() as i32).max(top)
        ..=((a[1].max(b[1]) + r).floor() as i32).min(bottom - 1)
    {
        // Intersect this row with the segment's vertical neighbourhood first so
        // even a thin diagonal on a wide label visits only nearby dots.
        let (t0, t1) = if dy.abs() > 0.001 {
            let t0 = (y as f32 - r - a[1]) / dy;
            let t1 = (y as f32 + r - a[1]) / dy;
            (t0.min(t1).clamp(0., 1.), t0.max(t1).clamp(0., 1.))
        } else {
            (0., 1.)
        };
        let (x0, x1) = (a[0] + dx * t0, a[0] + dx * t1);
        for x in ((x0.min(x1) - r).ceil() as i32).max(left)
            ..=((x0.max(x1) + r).floor() as i32).min(right - 1)
        {
            let along = if length > 0. {
                (((x as f32 - a[0]) * dx + (y as f32 - a[1]) * dy) / length).clamp(0., length)
            } else {
                0.
            };
            let t = if length > 0. { along / length } else { 0. };
            let dist2 = (x as f32 - a[0] - dx * t).powi(2) + (y as f32 - a[1] - dy * t).powi(2);
            let at = phase + along;
            let on = match pattern {
                StrokePattern::Solid => true,
                StrokePattern::Dashed => at.rem_euclid(6. * weight) < 4. * weight,
                StrokePattern::Dotted => {
                    let d = (at + 1.5 * weight).rem_euclid(3. * weight) - 1.5 * weight;
                    dist2 + d * d <= r * r + 0.001
                }
            };
            if on && dist2 <= r * r + 0.001 {
                mask.set(x, y, true);
            }
        }
    }
    phase + length
}

fn fill_convex(mask: &mut Drawing<'_>, points: &[Point]) {
    let [_, top, _, bottom] = mask.bounds();
    let mut spans = vec![[f32::INFINITY, f32::NEG_INFINITY]; (bottom - top) as usize];
    for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
        if a[1] == b[1] {
            continue;
        }
        let y0 = (a[1].min(b[1]).ceil() as i32).clamp(top, bottom);
        let y1 = (a[1].max(b[1]).floor() as i32 + 1).clamp(top, bottom);
        for (offset, span) in spans[(y0 - top) as usize..(y1 - top) as usize]
            .iter_mut()
            .enumerate()
        {
            let x = a[0] + (b[0] - a[0]) * ((y0 + offset as i32) as f32 - a[1]) / (b[1] - a[1]);
            span[0] = span[0].min(x);
            span[1] = span[1].max(x);
        }
    }
    for (y, [left, right]) in spans.into_iter().enumerate() {
        if left <= right {
            let start = left.ceil() as i32;
            mask.rect(
                start,
                y as i32 + top,
                right.floor() as i32 - start + 1,
                1,
                true,
            );
        }
    }
}

pub(super) fn draw(
    mask: &mut Drawing<'_>,
    shape: &str,
    filled: bool,
    stroke: f32,
    options: &ShapeOptions,
) {
    let (w, h) = (mask.width as f32 - 1., mask.height as f32 - 1.);
    let weight = stroke.round().max(1.);
    let inset = ((weight - 1.) / 2.).min(w.min(h) / 2.);
    let (rx, ry) = (w / 2. - inset, h / 2. - inset);
    let mut points = Vec::new();
    if matches!(shape, "line" | "arrow") {
        let [x0, y0, x1, y1] = options.endpoints.unwrap_or([0., 0.5, 1., 0.5]);
        let (a, b) = ([x0 * w, y0 * h], [x1 * w, y1 * h]);
        segment(mask, a, b, weight, options.pattern, 0.);
        if shape == "arrow" {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            if len > 0. {
                let head = (weight * 4.).max(len * 0.18).min(len * 0.45);
                for side in [-0.55, 0.55] {
                    let wing = [
                        b[0] - head * (dx + side * dy) / len,
                        b[1] - head * (dy - side * dx) / len,
                    ];
                    segment(mask, b, wing, weight, StrokePattern::Solid, 0.);
                }
            }
        }
        return;
    }
    match shape {
        "rect" => points.extend([
            [inset, inset],
            [w - inset, inset],
            [w - inset, h - inset],
            [inset, h - inset],
        ]),
        "triangle" => points.extend([[w / 2., inset], [w - inset, h - inset], [inset, h - inset]]),
        "rounded_rect" => {
            let radius = options
                .radius
                .unwrap_or((w.min(h) + 1.) / 6.)
                .min(rx.min(ry));
            let steps = (radius.sqrt().ceil() as usize).max(1);
            for (corner, (x, y)) in [
                (w - inset - radius, inset + radius),
                (w - inset - radius, h - inset - radius),
                (inset + radius, h - inset - radius),
                (inset + radius, inset + radius),
            ]
            .into_iter()
            .enumerate()
            {
                for step in 0..=steps {
                    let angle = (corner as f32 - 1. + step as f32 / steps as f32) * FRAC_PI_2;
                    points.push([x + angle.cos() * radius, y + angle.sin() * radius]);
                }
            }
        }
        _ => {
            let (n, rx, ry) = match shape {
                "ellipse" => ((8. * rx.max(ry).sqrt()).ceil().max(16.) as usize, rx, ry),
                _ => (
                    usize::from(options.sides.unwrap_or(6)),
                    rx.min(ry),
                    rx.min(ry),
                ),
            };
            for i in 0..n {
                let angle = TAU * i as f32 / n as f32 - FRAC_PI_2;
                points.push([w / 2. + rx * angle.cos(), h / 2. + ry * angle.sin()]);
            }
        }
    }
    if filled {
        fill_convex(mask, &points);
    }
    let mut phase = 0.;
    for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
        phase = segment(mask, a, b, weight, options.pattern, phase);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mask;
    fn rendered(shape: &str, filled: bool, options: ShapeOptions) -> Mask {
        let mut m = Mask::blank(41, 41);
        draw(&mut m.drawing(), shape, filled, 2., &options);
        m
    }
    #[test]
    fn shapes_have_distinct_outlines_and_fills() {
        for shape in ["triangle", "rounded_rect", "polygon", "ellipse"] {
            let outline = rendered(shape, false, Default::default());
            let fill = rendered(shape, true, Default::default());
            assert!(!outline.ink(20, 20), "{shape}");
            assert!(fill.ink(20, 20), "{shape}");
            assert!(!fill.ink(0, 0), "{shape}");
        }
        assert!(rendered("triangle", true, Default::default()).ink(20, 39));
        let polygon = |sides| {
            rendered(
                "polygon",
                false,
                ShapeOptions {
                    sides: Some(sides),
                    ..Default::default()
                },
            )
        };
        assert_ne!(polygon(5), polygon(6));
        assert_ne!(
            rendered(
                "rounded_rect",
                false,
                ShapeOptions {
                    radius: Some(2.),
                    ..Default::default()
                }
            ),
            rendered(
                "rounded_rect",
                false,
                ShapeOptions {
                    radius: Some(12.),
                    ..Default::default()
                }
            )
        );
    }
    #[test]
    fn endpoints_and_strokes_are_rasterized_in_the_box() {
        let options = ShapeOptions {
            endpoints: Some([0., 1., 1., 0.]),
            ..Default::default()
        };
        let line = rendered("line", false, options.clone());
        assert!(line.ink(0, 40) && line.ink(20, 20) && line.ink(40, 0));
        assert!(!line.ink(0, 0));
        let arrow = rendered("arrow", false, options);
        assert_ne!(line, arrow);
        let patterned = |pattern| {
            rendered(
                "line",
                false,
                ShapeOptions {
                    pattern,
                    ..Default::default()
                },
            )
        };
        assert!((0..41).all(|x| patterned(StrokePattern::Solid).ink(x, 20)));
        assert_ne!(
            patterned(StrokePattern::Dashed),
            patterned(StrokePattern::Dotted)
        );
        assert!(!patterned(StrokePattern::Dashed).ink(9, 20));
    }
}
