//! The settled proof has one image texel per screen pixel. Tiles bound the work to the
//! visible region even when a long roll is magnified eight times.
use crate::canvas::ProofGrid;
use peelwell::Mask;
use rune::{Align, El, Pixels, SurfaceFit, el};
use std::collections::BTreeMap;

const TILE: u32 = 512;

impl super::Studio {
    pub(crate) fn print_pixels(
        &self,
        mask: &Mask,
        colours: [[u8; 3]; 2],
        grid: ProofGrid,
        visible: [u32; 4],
    ) -> El {
        self.print_tiles
            .borrow_mut()
            .draw(mask, colours, grid, visible)
            .a11y_hidden()
    }
}

#[derive(Default)]
pub struct PrintTiles {
    size: [u32; 2],
    colours: [[u8; 3]; 2],
    tiles: BTreeMap<[u32; 2], Pixels>,
}

impl PrintTiles {
    pub(super) fn clear(&mut self) {
        self.tiles.clear();
    }

    fn draw(
        &mut self,
        mask: &Mask,
        colours: [[u8; 3]; 2],
        grid: ProofGrid,
        visible: [u32; 4],
    ) -> El {
        let extent = grid.extent;
        let dpr = grid.dpr;
        if self.size != extent || self.colours != colours {
            self.clear();
            self.size = extent;
            self.colours = colours;
        }
        let [left, top, right, bottom] = visible;
        let xs = left / TILE..right.div_ceil(TILE);
        let ys = top / TILE..bottom.div_ceil(TILE);
        self.tiles
            .retain(|[x, y], _| xs.contains(x) && ys.contains(y));
        let mut view = el()
            .key("print-surface")
            .w_full()
            .h_full()
            .transition(rune::Transition::none());
        for y in ys {
            for x in xs.clone() {
                let origin = [x * TILE, y * TILE];
                let [width, height] =
                    std::array::from_fn(|axis| TILE.min(extent[axis] - origin[axis]));
                let pixels = self.tiles.entry([x, y]).or_insert_with(|| {
                    let pixels = Pixels::new();
                    let data = sample(mask, colours, grid, [origin[0], origin[1], width, height]);
                    pixels.set(width, height, data);
                    pixels
                });
                view = view.child(
                    el().key(format!("dots-{x}-{y}"))
                        .absolute(origin[0] as f32 / dpr, origin[1] as f32 / dpr)
                        .size(width as f32 / dpr, height as f32 / dpr)
                        .motion_snaps()
                        .pixels_fit(pixels, SurfaceFit::Fit)
                        .surface_anchor(Align::Start, Align::Start)
                        .surface_unscaled(true),
                );
            }
        }
        view
    }
}

fn sample(
    mask: &Mask,
    colours: [[u8; 3]; 2],
    grid: ProofGrid,
    [x0, y0, w, h]: [u32; 4],
) -> Vec<u8> {
    let columns: Vec<_> = (x0..x0 + w)
        .map(|x| grid.dot(0, i64::from(x)) as u32)
        .collect();
    let rgba = colours.map(|[r, g, b]| [r, g, b, 255]);
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in y0..y0 + h {
        let row = grid.dot(1, i64::from(y)) as u32;
        for &column in &columns {
            pixels.extend_from_slice(&rgba[usize::from(mask.ink(column, row))]);
        }
    }
    pixels
}
