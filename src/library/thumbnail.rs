//! Each catalogue row stores a thumbnail rendered from its design.

use super::*;

impl Thumbnail {
    pub(super) fn from_project(project: &Project, index: usize) -> Option<Self> {
        let v = project.variants.get(index)?;
        let mask = project.render(index).ok()?;
        let scale = (MAX_THUMB_W as f64 / f64::from(mask.width))
            .min(MAX_THUMB_H as f64 / f64::from(mask.height))
            .min(1.0);
        let w = (f64::from(mask.width) * scale).round().max(1.0) as u32;
        let h = (f64::from(mask.height) * scale).round().max(1.0) as u32;
        let stride = w.div_ceil(8);
        let mut bits = vec![0; (stride * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let source_x = ((x * 2 + 1) * mask.width / (2 * w)).min(mask.width - 1);
                let source_y = ((y * 2 + 1) * mask.height / (2 * h)).min(mask.height - 1);
                if mask.ink(source_x, source_y) {
                    bits[(y * stride + x / 8) as usize] |= 0x80 >> (x % 8);
                }
            }
        }
        Some(Self {
            mask: Mask {
                bits,
                width: w,
                height: h,
                dpi: mask.dpi,
            },
            stock: v.stock,
            paper: v.stock_product.as_ref().map(|_| v.paper_rgb()),
            ribbon: v.ribbon,
        })
    }

    pub(super) fn display(&self) -> Option<Preview> {
        let m = &self.mask;
        if m.width > MAX_THUMB_W || m.height > MAX_THUMB_H || m.validate().is_err() {
            return None;
        }
        let pixels = Pixels::new();
        pixels.set(
            m.width,
            m.height,
            m.colourize(
                self.paper.unwrap_or_else(|| self.stock.rgb()),
                self.ribbon.rgb(),
            ),
        );
        Some(Preview {
            pixels,
            ratio: m.width as f32 / m.height as f32,
        })
    }
}
