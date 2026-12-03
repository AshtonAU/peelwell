//! Rigid glyph stamps along a circular guide. Sample backwards from destination dot
//! centres so diagonally rotated stems stay solid.

use super::text_ink::GlyphTarget;
use crate::TextArc;

#[derive(Clone, Copy)]
pub(super) struct Tangent {
    cx: f32,
    cy: f32,
    half: f32,
    s: f32,
    c: f32,
}

impl Tangent {
    pub(super) fn new(
        [width, height]: [i32; 2],
        path: TextArc,
        pen: [f32; 2],
        advance: f32,
        ascent: f32,
        descent: f32,
    ) -> Option<Self> {
        let direction = if path.counterclockwise { -1.0 } else { 1.0 };
        // The selected side is the side carrying the whole em. Clockwise letters have
        // their ascenders pointing away from the centre, anticlockwise letters towards it.
        let shift = match (path.inside, path.counterclockwise) {
            (true, false) => -ascent,
            (true, true) => descent,
            (false, false) => -descent,
            (false, true) => ascent,
        };
        let radius = path.radius + shift - direction * pen[1];
        if radius < 0.5 {
            return None;
        }
        let half = advance / 2.;
        let angle = path.start_angle.to_radians() + direction * (pen[0] + half) / radius;
        let (sin, cos) = angle.sin_cos();
        let cx = width as f32 / 2. + radius * sin;
        let cy = height as f32 / 2. - radius * cos;
        let (s, c) = (direction * sin, direction * cos);
        Some(Self { cx, cy, half, s, c })
    }

    /// The destination clip in the glyph's unturned coordinates, relative to its pen.
    pub(super) fn window(self, [l, t, r, b]: [i32; 4]) -> [i32; 4] {
        let corners = [[l, t], [r, t], [l, b], [r, b]].map(|[x, y]| {
            let (dx, dy) = (x as f32 - self.cx, y as f32 - self.cy);
            [
                self.c * dx + self.s * dy + self.half,
                -self.s * dx + self.c * dy,
            ]
        });
        let lo = |axis: usize| {
            corners
                .iter()
                .map(|p| p[axis])
                .fold(f32::INFINITY, f32::min)
                .floor() as i32
        };
        let hi = |axis: usize| {
            corners
                .iter()
                .map(|p| p[axis])
                .fold(f32::NEG_INFINITY, f32::max)
                .ceil() as i32
        };
        [lo(0), lo(1), hi(0), hi(1)]
    }

    pub(super) fn draw(
        self,
        target: &mut GlyphTarget,
        offset: [i32; 2],
        [w, h]: [usize; 2],
        dots: &[bool],
        ink: bool,
    ) {
        if w == 0 || h == 0 {
            return;
        }
        let Self { cx, cy, half, s, c } = self;
        let left = offset[0] as f32 - half;
        let top = offset[1] as f32;
        let mid_x = left + w as f32 / 2.;
        let mid_y = top + h as f32 / 2.;
        let mx = cx + c * mid_x - s * mid_y;
        let my = cy + s * mid_x + c * mid_y;
        let hw = (c.abs() * w as f32 + s.abs() * h as f32) / 2.;
        let hh = (s.abs() * w as f32 + c.abs() * h as f32) / 2.;
        let mut bounds = [
            (mx - hw).floor() as i32,
            (my - hh).floor() as i32,
            (mx + hw).ceil() as i32,
            (my + hh).ceil() as i32,
        ];
        // A proof keeps its own window; measurement keeps every stamped cell.
        if let Some([x0, y0, x1, y1]) = target.bounds() {
            bounds = [
                bounds[0].max(x0),
                bounds[1].max(y0),
                bounds[2].min(x1),
                bounds[3].min(y1),
            ];
        }
        for y in bounds[1]..bounds[3] {
            for x in bounds[0]..bounds[2] {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let u = (c * dx + s * dy - left).floor() as i32;
                let v = (-s * dx + c * dy - top).floor() as i32;
                if u >= 0
                    && v >= 0
                    && u < w as i32
                    && v < h as i32
                    && dots[v as usize * w + u as usize]
                {
                    target.set(x, y, ink);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mask;

    fn points(angle: f32, counterclockwise: bool, inside: bool) -> Vec<(u32, u32)> {
        let mut m = Mask::blank(64, 64);
        let path = TextArc {
            radius: 16.,
            start_angle: angle,
            counterclockwise,
            inside,
        };
        let mut drawing = m.drawing();
        let mut target = GlyphTarget::Proof(&mut drawing);
        Tangent::new(target.size(), path, [0., 0.], 0., 4., -1.)
            .unwrap()
            .draw(&mut target, [0, -2], [1, 2], &[true, true], true);
        (0..64)
            .flat_map(|y| (0..64).map(move |x| (x, y)))
            .filter(|&(x, y)| m.ink(x, y))
            .collect()
    }

    #[test]
    fn glyphs_turn_with_the_tangent_and_follow_the_selected_side() {
        assert_eq!(points(0., false, false), [(32, 13), (32, 14)]);
        assert_eq!(points(90., false, false), [(49, 32), (50, 32)]);
        assert_eq!(points(0., true, false), [(31, 12), (31, 13)]);
        assert_eq!(points(0., false, true), [(32, 18), (32, 19)]);
    }
}
