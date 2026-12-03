//! Small proofs of every variant for the variant list. They're rendered off the typing path:
//! the poll hook waits until edits are quiet, then starts one worker at a time,
//! giving rows on screen priority. Until a variant's thumbnail is ready the
//! list shows its stock and ribbon colours instead. Nothing renders while the list is hidden.

use std::ops::Range;

use peelwell::{Mask, Variant};
use rune::{Live, Pixels, Tx};

use super::Studio;

/// How long edits must be quiet before thumbnails catch up, in seconds.
const QUIET: f64 = 0.3;
/// Thumbnails are stored at this many pixels across, enough for a 2× display.
pub(super) const THUMB_PX: u32 = 128;
/// The distance from one variant row to the next in the rail, in points: a row's height and
/// the gap after it (`ui_view::rail`).
pub(crate) const RAIL_PITCH: f32 = 64.0;

/// One variant's thumbnail and what it was rendered from.
pub struct Thumb {
    pub pixels: Pixels,
    /// The thumbnail's pixel size, for its aspect ratio. Zero when the render failed.
    pub size: (u32, u32),
    variant: Variant,
    /// The document generation and revision a failed render was tried at. A later revision
    /// may have fixed what failed (the title, the master design), so it's tried again then.
    failed_at: Option<(u64, u64)>,
}

type Small = (u32, u32, Vec<u8>);

struct Pending {
    stamp: (u64, u64),
    plain: bool,
    index: usize,
    variant: Variant,
    work: std::thread::JoinHandle<Option<Small>>,
}

pub struct Thumbs {
    pending: Option<Pending>,
    items: Vec<Option<Thumb>>,
    /// The master design and view mode the thumbnails were rendered from.
    master: Option<((u64, u64), bool)>,
    /// The document revision last seen, and the clock when it was first seen.
    seen: Option<(u64, u64, f64)>,
    /// Where the variant rail is scrolled: its offset and height, in points.
    pub rail: Live<[f32; 2]>,
}

impl Default for Thumbs {
    fn default() -> Self {
        Thumbs {
            pending: None,
            items: Vec::new(),
            master: None,
            seen: None,
            rail: Live::new([0.0, 0.0]),
        }
    }
}

impl Thumbs {
    fn finish(&mut self, stamp: (u64, u64), plain: bool, pending: Pending) {
        let drawn = pending.work.join().ok().flatten();
        if stamp == pending.stamp && plain == pending.plain {
            self.store_thumb(pending.index, pending.variant, stamp, drawn);
        }
    }

    fn store_thumb(
        &mut self,
        index: usize,
        variant: Variant,
        stamp: (u64, u64),
        drawn: Option<Small>,
    ) {
        let pixels = Pixels::new();
        let (size, failed_at) = if let Some((w, h, rgba)) = drawn {
            pixels.set(w, h, rgba);
            ((w, h), None)
        } else {
            ((0, 0), Some(stamp))
        };
        if self.items.len() <= index {
            self.items.resize_with(index + 1, || None);
        }
        self.items[index] = Some(Thumb {
            pixels,
            size,
            variant,
            failed_at,
        });
    }

    /// The ready thumbnail for variant `index`, if it matches the variant as it is now.
    pub fn get(&self, index: usize, variant: &Variant) -> Option<&Thumb> {
        self.items
            .get(index)?
            .as_ref()
            .filter(|t| t.variant == *variant)
    }

    fn clear(&mut self) {
        self.items.clear();
    }

    /// The rail rows on screen, out of `count`, from where the rail is scrolled. Empty before
    /// the rail is first laid out.
    fn visible(&self, count: usize) -> Range<usize> {
        let [offset, height] = self.rail.get();
        if height <= 0.0 {
            return 0..0;
        }
        let offset = offset.max(0.0);
        let first = (offset / RAIL_PITCH).floor() as usize;
        let last = ((offset + height) / RAIL_PITCH).ceil() as usize;
        first.min(count)..last.min(count)
    }

    /// The next variant to render: a stale one on screen first, then any other. None while
    /// the rail is hidden (`visible` is None), so nothing renders for rows nobody can see.
    fn next(
        &self,
        variants: &[Variant],
        master: (u64, u64),
        plain: bool,
        stamp: (u64, u64),
        visible: Option<Range<usize>>,
    ) -> Option<usize> {
        let visible = visible?;
        let master_current = self
            .master
            .as_ref()
            .is_some_and(|(m, p)| *p == plain && *m == master);
        let stale = |i: usize| {
            !master_current
                || self.items.get(i).and_then(Option::as_ref).is_none_or(|th| {
                    th.variant != variants[i] || th.failed_at.is_some_and(|at| at != stamp)
                })
        };
        visible
            .chain(0..variants.len())
            .find(|&i| i < variants.len() && stale(i))
    }
}

impl Studio {
    fn thumb_master_revision(&self) -> u64 {
        if self.project.master.uses_shared_type() {
            self.rev
        } else {
            self.history.master_revision
        }
    }

    /// The next thumbnail to bring up to date, while the variant rail is on screen.
    fn stale_thumb(&self) -> Option<usize> {
        let count = self.project.variants.len();
        self.thumbs.next(
            &self.project.variants,
            (self.generation, self.thumb_master_revision()),
            self.plain_proof(),
            (self.generation, self.rev),
            self.design_shown().then(|| self.thumbs.visible(count)),
        )
    }

    /// Brings one stale thumbnail up to date once edits have been quiet. Called at the start of
    /// every frame; true when the view needs rebuilding.
    pub fn poll_thumbs(&mut self, clock: f64, tx: &mut Tx) -> bool {
        // Drag previews are tentative until release. A cancelled drag keeps its old revision.
        if self.canvas.active_edit() {
            return false;
        }
        let stamp = (self.generation, self.rev);
        let since = match self.thumbs.seen {
            Some((g, r, at)) if (g, r) == stamp => at,
            _ => {
                self.thumbs.seen = Some((stamp.0, stamp.1, clock));
                clock
            }
        };
        let plain = self.plain_proof();
        let key = ((self.generation, self.thumb_master_revision()), plain);
        if self.thumbs.master != Some(key) {
            self.thumbs.clear();
            self.thumbs.master = Some(key);
        }
        let headless = rune::tooling::is_headless();
        if self.thumbs.pending.is_none() {
            let Some(index) = self.stale_thumb() else {
                return false;
            };
            if clock - since < QUIET {
                tx.wake_at(since + QUIET);
                return false;
            }
            let title = self.project.title.clone();
            let variant = self.project.variants[index].clone();
            let context = peelwell::fields::Context::now(&variant);
            let master = self.project.fitted_master(&context).map(|m| m.into_owned());
            let input = variant.clone();
            let work = std::thread::Builder::new()
                .name("peelwell-thumbnail".into())
                .spawn(move || {
                    let mask = peelwell::artwork::thumbnail(&title, &master.ok()?, &input).ok()?;
                    let rgba = if plain {
                        mask.colourize([255; 3], [0; 3])
                    } else {
                        mask.colourize(input.paper_rgb(), input.ribbon.rgb())
                    };
                    Some(shrink(&mask, &rgba, THUMB_PX))
                });
            match work {
                Ok(work) => {
                    self.thumbs.pending = Some(Pending {
                        stamp,
                        plain,
                        index,
                        variant,
                        work,
                    })
                }
                Err(_) => {
                    self.thumbs.store_thumb(index, variant, stamp, None);
                    tx.wake_after(std::time::Duration::from_millis(16));
                    return true;
                }
            }
        }
        let Some(pending) = self.thumbs.pending.as_ref() else {
            return false;
        };
        if !headless && !pending.work.is_finished() {
            tx.wake_after(std::time::Duration::from_millis(16));
            return false;
        }
        if let Some(pending) = self.thumbs.pending.take() {
            self.thumbs.finish(stamp, plain, pending);
        }
        if self.stale_thumb().is_some() {
            tx.wake_after(std::time::Duration::from_millis(1));
        }
        true
    }
}

/// Box-filters `rgba` (the mask's size) down to at most `across` pixels on its longer side.
pub(crate) fn shrink(mask: &Mask, rgba: &[u8], across: u32) -> (u32, u32, Vec<u8>) {
    let (w, h) = (mask.width.max(1), mask.height.max(1));
    let scale = (across as f32 / w.max(h) as f32).min(1.0);
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for ty in 0..th {
        let y0 = ty * h / th;
        let y1 = ((ty + 1) * h / th).max(y0 + 1);
        for tx in 0..tw {
            let x0 = tx * w / tw;
            let x1 = ((tx + 1) * w / tw).max(x0 + 1);
            let mut sum = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(rgba[i + c]);
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    (tw, th, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use peelwell::Project;

    #[test]
    fn thumbnails_discard_a_previous_document_edit_or_view_mode() {
        let p = Project::demo();
        let mut thumbs = Thumbs::default();
        let pending = || Pending {
            stamp: (1, 1),
            plain: false,
            index: 0,
            variant: p.variants[0].clone(),
            work: std::thread::spawn(|| Some((1, 1, vec![0; 4]))),
        };
        for (stamp, plain) in [((2, 1), false), ((1, 2), false), ((1, 1), true)] {
            thumbs.finish(stamp, plain, pending());
            assert!(thumbs.items.is_empty());
        }
        thumbs.finish((1, 1), false, pending());
        assert_eq!(thumbs.get(0, &p.variants[0]).unwrap().size, (1, 1));
    }

    #[test]
    fn shrinking_keeps_the_aspect_and_averages_dots() {
        let mask = Mask {
            dpi: 300,
            width: 4,
            height: 2,
            bits: vec![0; 1],
        };
        // Left half black, right half white.
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 0 } else { 255 };
                rgba.extend([v, v, v, 255]);
            }
        }
        let (w, h, out) = shrink(&mask, &rgba, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(&out[..4], &[0, 0, 0, 255]);
        assert_eq!(&out[4..], &[255, 255, 255, 255]);
    }

    fn thumb(variant: &Variant, failed_at: Option<(u64, u64)>) -> Option<Thumb> {
        Some(Thumb {
            pixels: Pixels::new(),
            size: if failed_at.is_some() { (0, 0) } else { (8, 4) },
            variant: variant.clone(),
            failed_at,
        })
    }

    /// Up-to-date thumbnails for every variant of `project`.
    fn rendered(project: &Project) -> Thumbs {
        Thumbs {
            items: project.variants.iter().map(|v| thumb(v, None)).collect(),
            master: Some(((1, 1), false)),
            ..Thumbs::default()
        }
    }

    #[test]
    fn a_hidden_rail_renders_nothing() {
        let project = Project::demo();
        let thumbs = Thumbs::default();
        let next = |visible| thumbs.next(&project.variants, (1, 1), false, (1, 1), visible);
        assert_eq!(next(None), None, "nothing renders while the rail is hidden");
        assert_eq!(
            next(Some(0..0)),
            Some(0),
            "every row is stale once it shows"
        );
    }

    #[test]
    fn the_rows_on_screen_render_first() {
        let mut project = Project::demo();
        for i in 0..20 {
            let mut v = project.variants[0].clone();
            v.name = format!("Specimen {i}");
            project.variants.push(v);
        }
        let mut thumbs = rendered(&project);
        // Two rows went stale: one above the fold and one on screen.
        for i in [1, 15] {
            project.variants[i].quantity += 1;
        }
        let next = |thumbs: &Thumbs, visible| {
            thumbs.next(&project.variants, (1, 1), false, (1, 1), visible)
        };
        assert_eq!(
            next(&thumbs, Some(12..18)),
            Some(15),
            "the row on screen first"
        );
        assert_eq!(next(&thumbs, Some(0..6)), Some(1));
        thumbs.items[15] = thumb(&project.variants[15], None);
        assert_eq!(next(&thumbs, Some(12..18)), Some(1), "then the rest");

        // Scrolled 13 rows down in a rail eight rows tall.
        thumbs.rail.set([13.0 * RAIL_PITCH, 8.0 * RAIL_PITCH]);
        assert_eq!(thumbs.visible(project.variants.len()), 13..21);
        assert_eq!(thumbs.visible(15), 13..15, "never past the last row");
    }

    #[test]
    fn a_failed_thumbnail_is_tried_again_at_the_next_revision() {
        let project = Project::demo();
        let mut thumbs = rendered(&project);
        thumbs.items[2] = thumb(&project.variants[2], Some((1, 4)));
        let next = |thumbs: &Thumbs, stamp| {
            thumbs.next(&project.variants, (1, 1), false, stamp, Some(0..3))
        };
        assert_eq!(
            next(&thumbs, (1, 4)),
            None,
            "not again at the same revision"
        );
        assert_eq!(next(&thumbs, (1, 5)), Some(2), "but after the next edit");
        assert_eq!(next(&thumbs, (2, 4)), Some(2), "or in another document");
    }
}
