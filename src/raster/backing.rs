//! Inverted text boxes and the ink beneath them. A box placed on a backing, such as a bar,
//! prints only where the backing has ink when it asks to be kept to it; Refine reports a box
//! that doesn't, wherever it prints black past its backing.
use super::{Mask, Trace, compose};
use crate::{Master, Variant};

/// How an inverted text box sits on the ink already on the label beneath it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BoxBacking {
    /// Ink beneath covers at least nine tenths of the letters (of the whole box, when it has
    /// none): the box is placed on a backing, such as a bar, rather than standing alone.
    pub backed: bool,
    /// Dots of the box's fill with no ink beneath them.
    pub outside: u32,
    /// The farthest of those dots from ink beneath, in dots counting diagonal steps as one.
    pub overhang: u32,
}

impl BoxBacking {
    /// The box over the label's ink `beneath`: its own dots `local`, placed by `place`.
    pub(super) fn measure(local: &Mask, place: &crate::layers::Placement, beneath: &Mask) -> Self {
        let (width, height) = (beneath.width, beneath.height);
        let [x0, y0, x1, y1] = place.bounds();
        let left = (x0.floor() as i32).max(0);
        let top = (y0.floor() as i32).max(0);
        let right = (x1.ceil() as i32).min(width as i32);
        let bottom = (y1.ceil() as i32).min(height as i32);
        if left >= right || top >= bottom {
            return Self::default();
        }
        let (w, h) = (local.width as i32, local.height as i32);
        let [mut letters, mut letters_backed, mut dots, mut dots_backed] = [0u64; 4];
        let mut bare = Vec::new();
        for y in top..bottom {
            for x in left..right {
                let [lx, ly] = place.sample_dot(x, y);
                if lx < 0 || ly < 0 || lx >= w || ly >= h {
                    continue;
                }
                let under = beneath.ink(x as u32, y as u32);
                let fill = local.ink(lx as u32, ly as u32);
                dots += 1;
                dots_backed += u64::from(under);
                if !fill {
                    letters += 1;
                    letters_backed += u64::from(under);
                } else if !under {
                    bare.push([x, y]);
                }
            }
        }
        let backed = if letters > 0 {
            letters_backed * 10 >= letters * 9
        } else {
            dots > 0 && dots_backed * 10 >= dots * 9
        };
        let overhang = if backed && !bare.is_empty() {
            // Chessboard distance to the nearest ink beneath, within the box's bounds.
            let (rw, rh) = ((right - left) as usize, (bottom - top) as usize);
            let far = u32::MAX / 2;
            let mut distance: Vec<u32> = (0..rw * rh)
                .map(|i| {
                    let (x, y) = ((i % rw) as i32 + left, (i / rw) as i32 + top);
                    if beneath.ink(x as u32, y as u32) {
                        0
                    } else {
                        far
                    }
                })
                .collect();
            for pass in 0..2 {
                let order: Box<dyn Iterator<Item = usize>> = if pass == 0 {
                    Box::new(0..rw * rh)
                } else {
                    Box::new((0..rw * rh).rev())
                };
                for i in order {
                    let (x, y) = ((i % rw) as i64, (i / rw) as i64);
                    let step: i64 = if pass == 0 { -1 } else { 1 };
                    let mut nearest = distance[i];
                    for (dx, dy) in [(step, 0), (-1, step), (0, step), (1, step)] {
                        let (nx, ny) = (x + dx, y + dy);
                        if nx >= 0 && ny >= 0 && (nx as usize) < rw && (ny as usize) < rh {
                            nearest = nearest.min(distance[ny as usize * rw + nx as usize] + 1);
                        }
                    }
                    distance[i] = nearest;
                }
            }
            bare.iter()
                .map(|[x, y]| distance[(y - top) as usize * rw + (x - left) as usize])
                .max()
                .unwrap_or(0)
                .min(rw.max(rh) as u32)
        } else {
            0
        };
        Self {
            backed,
            outside: bare.len() as u32,
            overhang,
        }
    }
}

/// How each visible inverted text box of `variant` sits on the ink beneath it.
pub(crate) fn box_backings(
    master: &Master,
    variant: &Variant,
    ctx: &crate::fields::Context,
) -> Result<Vec<(usize, BoxBacking)>, String> {
    let mut trace = Trace::new(master)?;
    compose(master, variant, ctx, None, None, Some(&mut trace), None)?;
    Ok(trace.backings)
}

#[cfg(test)]
mod tests {
    use crate::{Layer, LayerKind, Mask, Project};

    /// A bar 300 × 40 dots at (40, 70), and over it an inverted name box `extra` dots taller,
    /// overhanging it equally above and below.
    fn name_on_bar(extra: f32, kept: bool) -> Project {
        let mut p = Project::demo();
        p.master.set_built_in_layout(false).unwrap();
        let mut bar = LayerKind::shape("rect", 1.);
        if let LayerKind::Shape { filled, .. } = &mut bar {
            *filled = true;
        }
        let mut name = LayerKind::text("MAGNESIUM", 28., true, "center");
        if let LayerKind::Text {
            invert,
            clip_to_backing,
            ..
        } = &mut name
        {
            *invert = true;
            *clip_to_backing = kept;
        }
        p.master.layers = vec![
            Layer::placed("Bar".into(), [40., 70., 300., 40.], bar),
            Layer::placed(
                "Name".into(),
                [40., 70. - extra / 2., 300., 40. + extra],
                name,
            ),
        ];
        p
    }

    fn proof(p: &Project) -> Mask {
        let ctx = crate::fields::Context::now(&p.variants[0]);
        let (mask, issue) = super::super::preview(&p.master, &p.variants[0], &ctx).unwrap();
        assert!(issue.is_none(), "{issue:?}");
        mask
    }

    fn ink_outside_bar(mask: &Mask) -> usize {
        (0..mask.height)
            .flat_map(|y| (0..mask.width).map(move |x| (x, y)))
            .filter(|&(x, y)| mask.ink(x, y) && !((40..340).contains(&x) && (70..110).contains(&y)))
            .count()
    }

    #[test]
    fn a_box_kept_to_its_backing_adds_no_black_past_it() {
        let kept = proof(&name_on_bar(2., true));
        assert_eq!(ink_outside_bar(&kept), 0);
        // The letters are still knocked out of the bar.
        let clear = (70..110)
            .flat_map(|y| (40..340).map(move |x| (x, y)))
            .filter(|&(x, y)| !kept.ink(x, y))
            .count();
        assert!(clear > 100, "{clear} clear dots in the bar");
        // A file from before the rule keeps drawing the box whole: a black line above and
        // below the bar.
        let whole = proof(&name_on_bar(2., false));
        assert!((40..340).all(|x| whole.ink(x, 69) && whole.ink(x, 110)));
        for y in 70..110 {
            for x in 40..340 {
                assert_eq!(kept.ink(x, y), whole.ink(x, y), "({x}, {y})");
            }
        }
    }

    #[test]
    fn a_box_standing_alone_still_prints_whole() {
        for crossing in [false, true] {
            let draw = |kept: bool| {
                let mut p = name_on_bar(2., kept);
                if crossing {
                    // A thin frame line under the box is no backing.
                    p.master.layers[0] = Layer::placed("Rule".into(), [0., 85., 380., 1.], {
                        let mut k = LayerKind::shape("rect", 1.);
                        if let LayerKind::Shape { filled, .. } = &mut k {
                            *filled = true;
                        }
                        k
                    });
                } else {
                    p.master.layers.remove(0);
                }
                proof(&p)
            };
            let kept = draw(true);
            assert_eq!(kept, draw(false));
            assert!((40..340).all(|x| kept.ink(x, 69)));
        }
    }

    #[test]
    fn refine_reports_the_overhang_and_keeps_the_box_to_its_backing() {
        let mut p = name_on_bar(2., false);
        let issues = crate::refine::check_layout(&p, 2).unwrap();
        let overhang: Vec<_> = issues
            .iter()
            .filter(|i| i.kind == "inverted_overhang")
            .collect();
        assert_eq!(overhang.len(), p.variants.len());
        assert_eq!(overhang[0].actual_dots, vec![1.]);
        assert_eq!(overhang[0].layers, vec![1]);
        let fix = overhang[0].fix.clone().unwrap();
        assert_eq!(fix, crate::refine::Fix::ClipToBacking(1));
        assert_eq!(
            fix.call("bar.peelwell")["arguments"]["clip_to_backing"],
            true
        );
        fix.apply(&mut p).unwrap();
        assert_eq!(ink_outside_bar(&proof(&p)), 0);
        assert!(
            crate::refine::check_layout(&p, 2)
                .unwrap()
                .iter()
                .all(|i| i.kind != "inverted_overhang")
        );
        // A box inside its backing has nothing to report.
        let inside = name_on_bar(-4., false);
        assert!(
            crate::refine::check_layout(&inside, 2)
                .unwrap()
                .iter()
                .all(|i| i.kind != "inverted_overhang")
        );
    }

    #[test]
    fn artwork_keeps_the_box_to_its_backing_as_the_proof_does() {
        let scale = 4;
        for kept in [true, false] {
            let art = name_on_bar(2., kept).artwork(0, scale).unwrap();
            // The pixel rows of the dot row above the bar, across the box.
            let above: u32 = (69 * scale..70 * scale)
                .flat_map(|y| (41 * scale..339 * scale).map(move |x| (x, y)))
                .map(|(x, y)| u32::from(art.coverage[(y * art.width + x) as usize]))
                .max()
                .unwrap();
            if kept {
                assert!(above < 32, "{above}");
            } else {
                assert!(above > 200, "{above}");
            }
        }
    }

    #[test]
    fn the_new_rules_mark_the_file_for_this_release() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bar.peelwell");
        name_on_bar(2., true).save(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["version"], 13);
        assert_eq!(
            Project::load(&path).unwrap().master.layers[1],
            name_on_bar(2., true).master.layers[1]
        );
    }
}
