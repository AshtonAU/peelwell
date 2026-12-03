//! Follow narrow cross sections along consecutive scan lines. The sustained length
//! is measured perpendicular to the width, so a single short cap cannot qualify.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Axis {
    X,
    Y,
}

impl Axis {
    pub fn key(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Feature {
    /// Across the printhead (X) or along the feed (Y).
    pub axis: Axis,
    pub ink: bool,
    /// Greatest width along this sustained narrow feature.
    pub width: u8,
    pub minimum: u8,
}

impl Feature {
    pub fn polarity(self) -> &'static str {
        if self.ink { "ink" } else { "gap" }
    }
}

struct Run {
    owner: u16,
    feature: Feature,
    bounds: [u32; 4],
    lines: usize,
}

impl Run {
    fn finish(self, drawn: &Drawn, required: usize, raw: &mut Vec<Raw>) {
        if self.lines < required {
            return;
        }
        let [l, t, r, b] = self.bounds;
        let source = drawn.source(self.owner);
        let character = source
            .placement
            .and_then(|place| {
                let text = drawn.texts.iter().find(|t| Some(t.layer) == source.layer)?;
                glyph_at(
                    &text.glyphs,
                    place.to_local([(l + r + 1) as f32 / 2., (t + b + 1) as f32 / 2.]),
                )
            })
            .map(|g| Character {
                index: g.index,
                ch: g.ch,
            });
        raw.push(Raw {
            kind: Kind::Measured(self.feature),
            severity: Severity::Warning,
            bounds: self.bounds,
            owner: self.owner,
            character,
        });
    }
}

pub(super) fn features(
    mask: &Mask,
    drawn: &Drawn,
    widths: [u8; 4],
    direction: crate::printers::Direction,
) -> Vec<Raw> {
    let mut raw = Vec::new();
    let required = Limits::at(mask.dpi).run;
    for vertical in [false, true] {
        let (across, along) = if vertical {
            (mask.height, mask.width)
        } else {
            (mask.width, mask.height)
        };
        let point = |a, b| if vertical { (b, a) } else { (a, b) };
        let axis = if vertical != direction.sideways() {
            Axis::Y
        } else {
            Axis::X
        };
        let thresholds = if axis == Axis::X {
            &widths[..2]
        } else {
            &widths[2..]
        };
        if thresholds.iter().all(|w| *w <= 1) {
            continue;
        }
        let mut previous: BTreeMap<u32, Run> = BTreeMap::new();
        let mut current = BTreeMap::new();
        for b in 0..along {
            let index = |a| {
                let (x, y) = point(a, b);
                (y * mask.width + x) as usize
            };
            let ink = |a| {
                let (x, y) = point(a, b);
                mask.ink(x, y)
            };
            let mut start = 0;
            while start < across {
                let colour = ink(start);
                let mut end = start + 1;
                while end < across && ink(end) == colour {
                    end += 1;
                }
                let (first, last) = (start, end - 1);
                start = end;
                let width = end - first;
                let minimum = thresholds[usize::from(!colour)];
                if width >= u32::from(minimum) || (!colour && (first == 0 || end == across)) {
                    continue;
                }
                let owner = if colour {
                    majority(&drawn.owners, (first..end).map(index))
                } else {
                    majority(
                        &drawn.owners,
                        [index(first - 1), index(end)]
                            .into_iter()
                            .chain((first..end).map(index).filter(|&i| drawn.owners[i] != 0)),
                    )
                };
                if matches!(drawn.source(owner).role, Role::Code | Role::Dithered) {
                    continue;
                }
                let centre = (first + last) / 2;
                let (x, y) = point(first, b);
                let (r, bottom) = point(last, b);
                // Neighbouring centre dots may touch diagonally, as on an italic stem.
                let prior = [Some(centre), centre.checked_sub(1), centre.checked_add(1)]
                    .into_iter()
                    .flatten()
                    .find(|c| {
                        previous
                            .get(c)
                            .is_some_and(|r| r.owner == owner && r.feature.ink == colour)
                    });
                let mut run = prior.and_then(|c| previous.remove(&c)).unwrap_or(Run {
                    owner,
                    feature: Feature {
                        axis,
                        ink: colour,
                        width: 0,
                        minimum,
                    },
                    bounds: [x, y, r, bottom],
                    lines: 0,
                });
                run.feature.width = run.feature.width.max(width as u8);
                run.lines += 1;
                run.bounds = [
                    run.bounds[0].min(x),
                    run.bounds[1].min(y),
                    run.bounds[2].max(r),
                    run.bounds[3].max(bottom),
                ];
                current.insert(centre, run);
            }
            for run in previous.into_values() {
                run.finish(drawn, required, &mut raw);
            }
            previous = std::mem::take(&mut current);
        }
        for run in previous.into_values() {
            run.finish(drawn, required, &mut raw);
        }
    }
    raw
}
