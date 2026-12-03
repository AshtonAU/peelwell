//! The Artwork view draws at the settled screen resolution. A large label renders only
//! the visible region; its sample grid stays fixed to the label as the view pans.

use std::cell::Cell;

use peelwell::artwork::{Artwork, MAX_PIXELS};
use rune::{El, Pixels, Transition, Tx, el, text};

use super::Studio;
use crate::settings::ProofView;
use crate::ui_theme::{Pal, ty};

// Rune streaming surfaces accept at most 8192 texels along either edge.
const SURFACE_SIDE: u32 = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    scale: u32,
    bounds: [u32; 4],
    extent: [u32; 2],
    size: [u32; 2],
}

impl Frame {
    fn requested(size: [u32; 2], extent: [u32; 2], visible: [u32; 4]) -> Option<Self> {
        if extent.contains(&0) {
            return None;
        }
        let [w, h] = size;
        // Round up from the actual framebuffer extent. Dividing logical points by the
        // label width and then multiplying by a fractional DPR can overshoot a whole dot.
        let scale = extent[0].div_ceil(w).max(extent[1].div_ceil(h));
        let width = u64::from(w) * u64::from(scale);
        let height = u64::from(h) * u64::from(scale);
        let bounds = if width <= u64::from(SURFACE_SIDE)
            && height <= u64::from(SURFACE_SIDE)
            && width * height <= MAX_PIXELS
        {
            [0, 0, w, h]
        } else {
            // Include a dot outside the clip so filtering at its edges sees the next texel.
            let start = |axis: usize| {
                let edge = u64::from(visible[axis]) * u64::from(size[axis]);
                ((edge / u64::from(extent[axis])) as u32).saturating_sub(1)
            };
            let end = |axis: usize| {
                let edge = u64::from(visible[axis + 2]) * u64::from(size[axis]);
                (edge.div_ceil(u64::from(extent[axis])) as u32)
                    .saturating_add(1)
                    .min(size[axis])
            };
            [start(0), start(1), end(0), end(1)]
        };
        (bounds[2] > bounds[0] && bounds[3] > bounds[1]).then_some(Frame {
            scale,
            bounds,
            extent,
            size,
        })
    }
    /// Whole device pixels whose complete footprint lies in this source crop.
    fn pixels(self) -> [u32; 4] {
        std::array::from_fn(|i| {
            let axis = i % 2;
            let n = u64::from(self.bounds[i]) * u64::from(self.extent[axis]);
            let d = u64::from(self.size[axis]);
            if i < 2 {
                n.div_ceil(d) as u32
            } else {
                (n / d) as u32
            }
        })
    }

    fn colourize(self, art: Artwork, paper: [u8; 3], ink: [u8; 3]) -> (u32, u32, Vec<u8>) {
        let source = self.size.map(|dots| dots * self.scale);
        if source == self.extent {
            return (art.width, art.height, art.colourize(paper, ink));
        }
        let [left, top, right, bottom] = self.pixels();
        let (w, h) = (right - left, bottom - top);
        let mut coverage = Vec::with_capacity(w as usize * h as usize);
        // Integer overlaps put the same source dot in the same framebuffer pixel
        // at fractional Fit, including when a large, panned label is rendered in pieces.
        let samples = |axis: usize, pixel: u32| {
            let span = u64::from(source[axis]);
            let unit = u64::from(self.extent[axis]);
            let start = u64::from(pixel) * span;
            let end = start + span;
            let origin = u64::from(self.bounds[axis] * self.scale);
            (start / unit..end.div_ceil(unit)).map(move |cell| {
                (
                    (cell - origin) as usize,
                    end.min((cell + 1) * unit) - start.max(cell * unit),
                )
            })
        };
        let area = u64::from(source[0]) * u64::from(source[1]);
        for y in top..bottom {
            for x in left..right {
                let mut sum = 0;
                for (row, dy) in samples(1, y) {
                    for (col, dx) in samples(0, x) {
                        sum += u64::from(art.coverage[row * art.width as usize + col]) * dx * dy;
                    }
                }
                coverage.push(((sum + area / 2) / area) as u8);
            }
        }
        (w, h, peelwell::artwork::colourize(&coverage, paper, ink))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    proof_revision: u64,
    frame: Frame,
}

#[derive(Default)]
pub struct ArtworkView {
    viewport: Cell<([u32; 2], [u32; 4])>,
    pixels: Pixels,
    result: Option<(Stamp, Result<(), String>)>,
    running: Option<Stamp>,
}

impl Studio {
    pub fn set_artwork_viewport(&self, extent: [u32; 2], visible: [u32; 4]) {
        let previous = self.artwork_stamp();
        self.artwork.viewport.set((extent, visible));
        // Rune polls before layout. An idle window may have no further input after a resize.
        if self.artwork_stamp() != previous
            && let Some(handle) = &self.handle
            && !rune::tooling::is_headless()
        {
            handle.update(|studio, _| {
                if studio.proof_view() == ProofView::Artwork {
                    studio.request_artwork();
                }
            });
        }
    }

    /// What the canvas shows: the artwork, the printed dots in the label's colours, or the
    /// dots in black on white.
    pub fn proof_view(&self) -> ProofView {
        self.prefs.settings.proof_view
    }

    /// Switches the canvas view and keeps it for later sessions. Approvals, exports and print
    /// jobs never depend on it.
    pub fn set_proof_view(&mut self, view: ProofView) {
        if self.proof_view() == view {
            return;
        }
        self.change_settings(|p| p.proof_view = view);
        self.refresh_proof();
    }

    /// Ctrl+Y: from the artwork to the printed dots last shown, or back.
    pub fn toggle_artwork(&mut self) {
        self.set_proof_view(if self.proof_view() == ProofView::Artwork {
            self.print_view
        } else {
            ProofView::Artwork
        });
    }

    fn artwork_stamp(&self) -> Option<Stamp> {
        let mask = self.proof_mask.as_ref()?;
        let (extent, visible) = self.artwork.viewport.get();
        Some(Stamp {
            proof_revision: self.proof_revision,
            frame: Frame::requested([mask.width, mask.height], extent, visible)?,
        })
    }

    /// Keeps the previous texture out of the current label while the next frame is pending.
    pub fn artwork_pixels(&self, w: f32, h: f32, p: Pal) -> El {
        // Replacing a texture or status must never crossfade the old artwork over its replacement.
        let label = el()
            .key("artwork-surface")
            .size(w, h)
            .fill(p.panel)
            .transition(Transition::none())
            .child_exit(Transition::none());
        let current = self
            .artwork
            .result
            .as_ref()
            .filter(|(stamp, _)| Some(*stamp) == self.artwork_stamp());
        let message = match current {
            Some((stamp, Ok(()))) => {
                let [x, y, right, bottom] = stamp.frame.pixels();
                let pitch = [
                    w / stamp.frame.extent[0] as f32,
                    h / stamp.frame.extent[1] as f32,
                ];
                return label.child(
                    el().key("artwork-image")
                        .absolute(x as f32 * pitch[0], y as f32 * pitch[1])
                        .size(
                            (right - x) as f32 * pitch[0],
                            (bottom - y) as f32 * pitch[1],
                        )
                        .motion_snaps()
                        .transition(Transition::none())
                        .pixels(&self.artwork.pixels)
                        .a11y_hidden(),
                );
            }
            Some((_, Err(message))) => message.as_str(),
            None => t!("stage.proof.rendering"),
        };
        let (extent, [left, top, right, bottom]) = self.artwork.viewport.get();
        let dx = w / extent[0].max(1) as f32;
        let dy = h / extent[1].max(1) as f32;
        label.child(
            el().absolute(left as f32 * dx, top as f32 * dy)
                .transition(Transition::none())
                .size((right - left) as f32 * dx, (bottom - top) as f32 * dy)
                .center()
                .child(
                    text(message)
                        .key("artwork-status")
                        .role("status")
                        .transition(Transition::none())
                        .max_w(((right - left) as f32 * dx - 16.).max(1.))
                        .font(ty::BODY)
                        .color(p.ink2)
                        .align(rune::Align::Center)
                        .wrap(),
                ),
        )
    }

    pub(super) fn request_artwork(&mut self) {
        let Some(stamp) = self.artwork_stamp() else {
            return;
        };
        if self.artwork.running.is_some()
            || self
                .artwork
                .result
                .as_ref()
                .is_some_and(|(s, _)| *s == stamp)
        {
            return;
        }
        let Some(context) = self.proof_context else {
            return;
        };
        let scale = stamp.frame.scale;
        let [x, y, right, bottom] = stamp.frame.pixels();
        if right - x > SURFACE_SIDE || bottom - y > SURFACE_SIDE {
            self.finish_artwork(stamp, Err(t!("stage.proof.view_limit").into()));
            return;
        }
        let title = self.project.title.clone();
        let master = self.project.fitted_master(&context).map(|m| m.into_owned());
        let variant = self.project.variants[self.selected].clone();
        let (paper, ink) = if self.features().finishes {
            (variant.paper_rgb(), variant.ribbon.rgb())
        } else {
            ([255; 3], [0; 3])
        };
        let draw = move || {
            peelwell::artwork::draw_region(
                &title,
                &master?,
                &variant,
                &context,
                scale,
                stamp.frame.bounds,
            )
            .map(|art| stamp.frame.colourize(art, paper, ink))
        };
        let handle = self
            .handle
            .clone()
            .filter(|_| !rune::tooling::is_headless());
        let Some(handle) = handle else {
            self.finish_artwork(stamp, draw());
            return;
        };
        self.artwork.running = Some(stamp);
        if let Err(error) = std::thread::Builder::new()
            .name("peelwell-artwork".into())
            .spawn(move || {
                let drawn = draw();
                handle.update(move |s: &mut Studio, _| {
                    s.finish_artwork(stamp, drawn);
                    if s.proof_view() == ProofView::Artwork {
                        s.request_artwork();
                    }
                });
            })
        {
            self.finish_artwork(stamp, Err(error.to_string()));
        }
    }

    fn finish_artwork(&mut self, stamp: Stamp, drawn: Result<(u32, u32, Vec<u8>), String>) {
        self.artwork.running = None;
        if self.proof_view() != ProofView::Artwork || self.artwork_stamp() != Some(stamp) {
            return;
        }
        let result = drawn.map(|(w, h, rgba)| self.artwork.pixels.set(w, h, rgba));
        self.artwork.result = Some((stamp, result));
    }

    /// The layout supplies the physical size after measuring the stage.
    pub fn poll_artwork(&mut self, _clock: f64, _tx: &mut Tx) -> bool {
        if self.proof_view() != ProofView::Artwork || self.proof_mask.is_none() {
            return false;
        }
        let before = self.artwork.result.as_ref().map(|(stamp, _)| *stamp);
        self.request_artwork();
        before != self.artwork.result.as_ref().map(|(stamp, _)| *stamp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obsolete_work_cannot_replace_the_current_frame_or_hide_its_error() {
        if !crate::ui::in_studio_sandbox() {
            return;
        }
        let mut studio = Studio::boot();
        studio.set_proof_view(ProofView::Artwork);
        let mask = studio.proof_mask.as_ref().unwrap();
        let size = [mask.width, mask.height];
        studio.set_artwork_viewport(size, [0, 0, 400, 300]);
        let first = studio.artwork_stamp().unwrap();
        studio.set_artwork_viewport(size.map(|n| n * 4), [0, 0, 400, 300]);
        let current = studio.artwork_stamp().unwrap();
        studio.finish_artwork(first, Err("Earlier drawing".into()));
        assert!(studio.artwork.result.is_none());
        studio.finish_artwork(current, Err("Current drawing failed".into()));
        studio.finish_artwork(first, Ok((1, 1, vec![0; 4])));
        assert_eq!(
            studio.artwork.result,
            Some((current, Err("Current drawing failed".into())))
        );
        assert_eq!(studio.artwork.pixels.size(), (0, 0));
    }

    #[test]
    fn zoom_and_window_scale_select_enough_physical_samples() {
        for (extent, scale) in [
            ([354, 177], 1),
            ([472, 236], 1),
            ([473, 236], 2),
            ([944, 472], 2),
            ([1888, 944], 4),
            ([3776, 1888], 8),
        ] {
            let frame = Frame::requested([472, 236], extent, [0, 0, 600, 400]).unwrap();
            assert_eq!(
                frame,
                Frame {
                    scale,
                    bounds: [0, 0, 472, 236],
                    size: [472, 236],
                    extent
                }
            );
        }
    }

    #[test]
    fn long_and_large_labels_crop_to_the_visible_region_without_reducing_resolution() {
        for size in [[3000, 20], [2500, 2500]] {
            let frame = Frame::requested(size, size.map(|n| n * 4), [1201, 13, 2407, 59]).unwrap();
            assert_eq!(
                frame,
                Frame {
                    scale: 4,
                    bounds: [299, 2, 603, 16],
                    size,
                    extent: size.map(|n| n * 4)
                }
            );
        }
    }
}
