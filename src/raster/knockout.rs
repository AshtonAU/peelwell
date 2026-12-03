//! Directional spread in the reversed text box, before placing it on the label.
use crate::{KnockoutSpread, LayerKind, Mask, Project, fields::Context};

impl Mask {
    pub(super) fn spread_reversed_text(&mut self, kind: &LayerKind, scale: u32) {
        if let LayerKind::Text {
            invert: true,
            knockout_spread,
            ..
        } = kind
            && !knockout_spread.is_none()
        {
            self.invert_colours();
            knockout_spread.apply(self, scale as usize);
            self.invert_colours();
        }
    }

    fn invert_colours(&mut self) {
        for byte in &mut self.bits {
            *byte = !*byte;
        }
        // Unused row-end bits must stay clear in exported one-bit masks.
        let used = self.width % 8;
        if used != 0 {
            let stride = self.width.div_ceil(8) as usize;
            for row in self.bits.chunks_exact_mut(stride) {
                row[stride - 1] &= u8::MAX << (8 - used);
            }
        }
    }
}

impl KnockoutSpread {
    /// Add one native dot to set pixels in the positive letter mask. A smooth
    /// artwork tile has several samples to that dot; printed proofs use one.
    pub(crate) fn apply(self, letters: &mut Mask, dots: usize) {
        let [horizontal, vertical] = self.axes();
        let step = dots as u32;
        if horizontal {
            for y in 0..letters.height {
                for x in (step..letters.width).rev() {
                    if letters.ink(x - step, y) {
                        letters.set(x as i32, y as i32, true);
                    }
                }
            }
        }
        if vertical {
            for y in (step..letters.height).rev() {
                for x in 0..letters.width {
                    if letters.ink(x, y - step) {
                        letters.set(x as i32, y as i32, true);
                    }
                }
            }
        }
    }
}

/// Set bits identify clear letters in the original and changed text boxes.
pub struct SpreadDifference {
    pub before: Mask,
    pub after: Mask,
    pub added: u32,
    pub clipped: bool,
    pub merged: bool,
    pub lost_island: Option<[u32; 2]>,
}

impl Project {
    /// The fitted, unspread clear letters, isolated from the rest of the artwork.
    pub fn knockout_letters(
        &self,
        variant: usize,
        index: usize,
        ctx: &Context,
    ) -> Result<Mask, String> {
        let master = self.fitted_master(ctx)?;
        let layer = master
            .layers
            .get(index)
            .ok_or_else(|| crate::diag!("spread.select").to_owned())?;
        if !matches!(layer.kind, LayerKind::Text { invert: true, .. }) {
            return Err(crate::diag!("spread.select").into());
        }
        let [w, h] = layer.box_dots();
        if w.saturating_mul(h) > crate::units::MAX_DOTS {
            return Err(crate::diag!("stage.proof.view_limit").into());
        }
        let mut letters = Mask::blank(w, h);
        letters.dpi = master.dpi;
        super::text_ink::render(
            &mut letters.drawing(),
            &layer.kind,
            self.variants
                .get(variant)
                .ok_or_else(|| crate::diag!("spread.select").to_owned())?,
            &master,
            ctx,
            None,
            "its own straight text layer",
            1,
            master.renderer,
        )?;
        letters.invert_colours();
        Ok(letters)
    }

    pub fn spread_difference(
        &self,
        variant: usize,
        index: usize,
        ctx: &Context,
        spread: KnockoutSpread,
    ) -> Result<SpreadDifference, String> {
        let before = self.knockout_letters(variant, index, ctx)?;
        let [dx, dy] = spread.axes();
        let mut after = before.clone();
        spread.apply(&mut after, 1);
        let mut clipped = (dx && (0..before.height).any(|y| before.ink(before.width - 1, y)))
            || (dy && (0..before.width).any(|x| before.ink(x, before.height - 1)));
        let added = before
            .bits
            .iter()
            .zip(&after.bits)
            .map(|(a, b)| (b ^ a).count_ones())
            .sum();
        let layer = &self.master.layers[index];
        let (w, h) = self.master.size_dots()?;
        let place = crate::layers::Placement::of(layer);
        if !clipped && !place.fits(w, h, 0, 0) {
            clipped = (0..after.height).any(|y| {
                (0..after.width).any(|x| {
                    let [lx, ly] = place.to_label([x as f32 + 0.5, y as f32 + 0.5]);
                    after.ink(x, y)
                        && !before.ink(x, y)
                        && (lx < 0. || ly < 0. || lx >= w as f32 || ly >= h as f32)
                })
            });
        }
        let (merged, lost_island) = crate::dotcheck::spread_losses(&before, &after);
        Ok(SpreadDifference {
            before,
            after,
            added,
            clipped,
            merged,
            lost_island,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_total_dot_grows_only_towards_the_selected_edges() {
        for (spread, expected) in [
            (KnockoutSpread::None, [0x40, 0]),
            (KnockoutSpread::X, [0x60, 0]),
            (KnockoutSpread::Y, [0x40, 0x40]),
            (KnockoutSpread::Xy, [0x60, 0x60]),
        ] {
            let mut mask = Mask::blank(4, 2);
            mask.set(1, 0, true);
            spread.apply(&mut mask, 1);
            assert_eq!(mask.bits, expected);
        }
    }

    #[test]
    fn reports_a_lost_island_even_when_spread_encloses_another() {
        let mut letters = Mask::blank(15, 7);
        letters.rect(1, 1, 3, 3, true);
        letters.set(2, 2, false);
        letters.rect(7, 1, 5, 4, true);
        letters.rect(8, 2, 3, 2, false);
        letters.set(9, 1, false);
        let mut after = letters.clone();
        KnockoutSpread::X.apply(&mut after, 1);
        assert!(after.ink(9, 1) && !after.ink(9, 2));
        assert_eq!(
            crate::dotcheck::spread_losses(&letters, &after).1,
            Some([2, 2])
        );
    }

    #[test]
    fn warns_when_a_single_dot_island_vanishes_and_separate_letters_touch() {
        let mut letters = Mask::blank(9, 5);
        letters.rect(1, 1, 3, 3, true);
        letters.set(2, 2, false);
        letters.rect(5, 1, 1, 3, true);
        let mut expanded = letters.clone();
        KnockoutSpread::X.apply(&mut expanded, 1);
        assert_eq!(
            crate::dotcheck::spread_losses(&letters, &letters),
            (false, None)
        );
        assert_eq!(
            crate::dotcheck::spread_losses(&letters, &expanded),
            (true, Some([2, 2]))
        );
    }
}
