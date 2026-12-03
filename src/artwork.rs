//! Artwork previews: a design drawn smooth from its original artwork, in its stock and ribbon
//! colours, to compare with the dots that print and to show customers. See
//! [`crate::raster`]'s artwork renderer for how each layer is drawn.
//!
//! An artwork preview is never a proof. Approvals, print jobs and every exported mask use the
//! 1-bit dots alone.

use std::path::Path;

pub use crate::raster::artwork::{Artwork, MAX_PIXELS, MAX_SCALE, colourize, fit_scale};
use crate::raster::artwork::{blend, encode_rgb};
use crate::{Project, fields::Context};

/// Pixels to the printer's dot for an exported artwork preview: about 2,400 pixels per inch
/// on a 300 dpi printer, enough to print or zoom into.
pub const EXPORT_SCALE: u32 = 8;
/// Pixels to the dot for each label on a contact sheet.
pub const SHEET_SCALE: u32 = 4;

/// The sheet's background, between the labels: a neutral warm grey.
const SHEET_PAPER: [u8; 3] = [236, 234, 229];
/// Captions on the sheet.
const SHEET_INK: [u8; 3] = [52, 54, 52];

/// Draw a single editable variant, independent of its production history.
pub fn draw_variant(
    title: &str,
    master: &crate::Master,
    variant: &crate::Variant,
    context: &Context,
    scale: u32,
) -> Result<Artwork, String> {
    Project::validate_preview(title, master, variant, false)?;
    crate::raster::artwork::render(master, variant, context, scale, false)
}

/// The visible part of an editable variant. Bounds are half-open and measured in printer dots.
/// A failed layer is reported to the canvas so an incomplete drawing cannot appear finished.
pub fn draw_region(
    title: &str,
    master: &crate::Master,
    variant: &crate::Variant,
    context: &Context,
    scale: u32,
    bounds: [u32; 4],
) -> Result<Artwork, String> {
    Project::validate_preview(title, master, variant, false)?;
    crate::raster::artwork::render_region(master, variant, context, scale, bounds, true)
}

/// The dots used for a variant thumbnail.
pub fn thumbnail(
    title: &str,
    master: &crate::Master,
    variant: &crate::Variant,
) -> Result<crate::Mask, String> {
    Project::validate_preview(title, master, variant, true)?;
    crate::raster::render(master, variant)
}

impl Project {
    /// Variant `index` drawn as artwork, `scale` pixels to the printer's dot, with dates and
    /// serials filled in from `context`. Like the editing proof, a layer that can't be drawn
    /// is left out rather than failing the whole preview.
    pub fn artwork_at(
        &self,
        index: usize,
        context: &Context,
        scale: u32,
    ) -> Result<Artwork, String> {
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        draw_variant(
            &self.title,
            self.fitted_master(context)?.as_ref(),
            v,
            context,
            scale,
        )
    }

    /// Variant `index` drawn as artwork now, `scale` pixels to the printer's dot.
    pub fn artwork(&self, index: usize, scale: u32) -> Result<Artwork, String> {
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        self.artwork_at(index, &Context::now(v), scale)
    }
}

/// Saves variant `index` as an artwork PNG in its stock and ribbon colours, `scale` pixels to
/// the dot (fewer for a very large label). Returns the image.
pub fn save_png(
    project: &Project,
    index: usize,
    scale: u32,
    path: &Path,
) -> Result<Artwork, String> {
    project.guard_export(path)?;
    let v = project
        .variants
        .get(index)
        .ok_or(crate::diag!("validation.no_variant"))?;
    let ctx = Context::now(v);
    let art = export_variant(
        &project.title,
        project.fitted_master(&ctx)?.as_ref(),
        v,
        &ctx,
        scale,
    )?;
    crate::dirs::atomic_export(path, &art.png(v.paper_rgb(), v.ribbon.rgb())?)?;
    Ok(art)
}

pub(crate) fn export_variant(
    title: &str,
    master: &crate::Master,
    variant: &crate::Variant,
    ctx: &Context,
    scale: u32,
) -> Result<Artwork, String> {
    Project::validate_preview(title, master, variant, false)?;
    crate::raster::artwork::render(master, variant, ctx, scale, true)
}

/// A contact sheet: a header line with the design's title, its variants, labels, size and
/// finishes, then every variant as artwork in its own stock and ribbon colours, in a grid,
/// each captioned with its quantity, name and detail.
pub struct Sheet {
    pub width: u32,
    pub height: u32,
    /// Pixels to the printer's dot for each label.
    pub scale: u32,
    pub columns: u32,
    pub rgb: Vec<u8>,
}

impl Sheet {
    pub fn png(&self) -> Result<Vec<u8>, String> {
        encode_rgb(self.width, self.height, &self.rgb)
    }
}

/// Every variant of `project` on one sheet, about `scale` pixels to the dot (fewer when the
/// sheet would be too large).
pub fn sheet(project: &Project, scale: u32) -> Result<Sheet, String> {
    let n = project.variants.len() as u32;
    if n == 0 {
        return Err("Add a variant to make a contact sheet.".into());
    }
    let (dw, dh) = project.master.size_dots()?;
    let columns = (n as f32 * dh as f32 / dw as f32)
        .sqrt()
        .ceil()
        .clamp(1.0, n as f32) as u32;
    let rows = n.div_ceil(columns);
    let mut scale = scale.clamp(1, MAX_SCALE);
    let (lw, lh, gap, text_px, caption, header_px, header, cell_h, width, top, height) = loop {
        let (lw, lh) = (dw * scale, dh * scale);
        let gap = (lw.min(lh) / 8).clamp(24, 96);
        let text_px = (lw as f32 * CAPTION_SHARE).round().max(14.0);
        let caption = (text_px / CAP_FILL).ceil() as u32;
        let header_px = (text_px * 1.2).round();
        let header = (header_px / CAP_FILL).ceil() as u32;
        let cell_h = lh + gap / 2 + caption;
        let top = gap + header + gap / 2;
        let width = u64::from(columns) * u64::from(lw + gap) + u64::from(gap);
        let height = u64::from(rows) * u64::from(cell_h + gap) + u64::from(top);
        if width
            .checked_mul(height)
            .is_some_and(|area| area <= MAX_PIXELS)
        {
            break (
                lw,
                lh,
                gap,
                text_px,
                caption,
                header_px,
                header,
                cell_h,
                width as u32,
                top,
                height as u32,
            );
        }
        if scale == 1 {
            return Err(format!(
                "{n} variants of this size don't fit one contact sheet. Export them one at a time."
            ));
        }
        scale -= 1;
    };
    let mut rgb = SHEET_PAPER.repeat((width * height) as usize);
    // The bundled Barlow Semi Condensed, so the sheet looks the same on every computer.
    let face = crate::fonts::face(crate::fonts::DEFAULT_FAMILY, crate::fonts::REGULAR, false);
    let bold = crate::fonts::face(crate::fonts::DEFAULT_FAMILY, crate::fonts::BOLD, false);
    write_caption(
        &mut rgb,
        width,
        &bold.font,
        &sheet_header(project),
        [gap, gap],
        [width - 2 * gap, header],
        header_px,
    );
    let context = Context::now(&project.variants[0]);
    let master = project.fitted_master(&context)?;
    for (i, v) in project.variants.iter().enumerate() {
        let ctx = Context {
            number: v.counter.start,
            ..context
        };
        let art = export_variant(&project.title, master.as_ref(), v, &ctx, scale)?;
        let (col, row) = (i as u32 % columns, i as u32 / columns);
        let (x0, y0) = (gap + col * (lw + gap), top + row * (cell_h + gap));
        let (paper, ink) = (v.paper_rgb(), v.ribbon.rgb());
        for y in 0..art.height.min(lh) {
            for x in 0..art.width.min(lw) {
                let c = art.coverage[(y * art.width + x) as usize];
                let at = (((y0 + y) * width + x0 + x) * 3) as usize;
                rgb[at..at + 3].copy_from_slice(&blend(paper, ink, c));
            }
        }
        write_caption(
            &mut rgb,
            width,
            &face.font,
            &variant_caption(v),
            [x0, y0 + lh + gap / 2],
            [lw, caption],
            text_px,
        );
    }
    Ok(Sheet {
        width,
        height,
        scale,
        columns,
        rgb,
    })
}

/// A caption's text height as a share of a label image's width.
const CAPTION_SHARE: f32 = 0.035;
/// How much of a caption's box its text fills.
const CAP_FILL: f32 = 0.72;

/// "1 label" or "200 labels".
fn labels(n: u64) -> String {
    if n == 1 {
        "1 label".into()
    } else {
        format!("{n} labels")
    }
}

/// A label's caption: "200 labels · Chamomile 50 g".
fn variant_caption(v: &crate::Variant) -> String {
    let name = if v.detail.trim().is_empty() {
        v.name.trim().to_string()
    } else {
        format!("{} {}", v.name.trim(), v.detail.trim())
    };
    format!("{} · {name}", labels(u64::from(v.quantity)))
}

/// The sheet's header: title, variants, total labels, size, and the stocks and ribbons used.
fn sheet_header(project: &Project) -> String {
    let n = project.variants.len();
    let total: u64 = project.variants.iter().map(|v| u64::from(v.quantity)).sum();
    let mut stocks: Vec<&str> = Vec::new();
    let mut ribbons: Vec<&str> = Vec::new();
    for v in &project.variants {
        let (s, r) = (
            v.stock_product
                .as_ref()
                .map_or(crate::batch::stock_name(v.stock), |product| &product.name),
            v.ribbon.name(),
        );
        if !stocks.contains(&s) {
            stocks.push(s);
        }
        if !ribbons.contains(&r) {
            ribbons.push(r);
        }
    }
    format!(
        "{} · {} · {} · {} · {} stock · {} ribbon",
        project.title.trim(),
        if n == 1 {
            "1 variant".to_string()
        } else {
            format!("{n} variants")
        },
        labels(total),
        crate::labels::describe(project.master.width_mm, project.master.height_mm),
        stocks.join(" and "),
        ribbons.join(" and ")
    )
}

/// Saves the contact sheet as a PNG.
pub fn save_sheet(project: &Project, scale: u32, path: &Path) -> Result<Sheet, String> {
    project.guard_export(path)?;
    let sheet = sheet(project, scale)?;
    crate::dirs::atomic_export(path, &sheet.png()?)?;
    Ok(sheet)
}

/// One line of `text`, `size` pixels, in the box at `at`, cut short with an ellipsis when it's
/// too wide.
fn write_caption(
    rgb: &mut [u8],
    width: u32,
    font: &crate::fonts::Loaded,
    text: &str,
    at: [u32; 2],
    [box_w, _]: [u32; 2],
    size: f32,
) {
    let advance = |c: char| font.metrics(c, size).advance_width;
    let mut line: Vec<char> = text.chars().filter(|c| !c.is_control()).collect();
    let fits = |line: &[char]| line.iter().map(|&c| advance(c)).sum::<f32>() <= box_w as f32;
    if !fits(&line) {
        while !line.is_empty() && !fits(&[line.as_slice(), &['…']].concat()) {
            line.pop();
        }
        line.push('…');
    }
    let ascent = font
        .horizontal_line_metrics(size)
        .map_or(size * 0.8, |m| m.ascent);
    let baseline = at[1] as f32 + ascent;
    let mut pen = at[0] as f32;
    let height = rgb.len() as u32 / 3 / width;
    for c in line {
        let (m, coverage) = font.rasterize(c, size);
        let left = pen.round() as i32 + m.xmin;
        let top = baseline.round() as i32 - m.ymin - m.height as i32;
        for row in 0..m.height {
            for col in 0..m.width {
                let (x, y) = (left + col as i32, top + row as i32);
                if x < at[0] as i32 || x >= (at[0] + box_w) as i32 || y < 0 || y as u32 >= height {
                    continue;
                }
                let i = ((y as u32 * width + x as u32) * 3) as usize;
                let under = [rgb[i], rgb[i + 1], rgb[i + 2]];
                rgb[i..i + 3].copy_from_slice(&blend(
                    under,
                    SHEET_INK,
                    coverage[row * m.width + col],
                ));
            }
        }
        pen += m.advance_width;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_budget_includes_captions_for_thin_labels() {
        let mut project = Project::demo();
        project.master.width_mm = 250.0;
        project.master.height_mm = 1.0;
        project.master.dpi = 300;
        project.variants.resize(1000, project.variants[0].clone());
        assert!(sheet(&project, 1).is_err());
    }

    #[test]
    fn captions_tell_variants_of_one_name_apart() {
        let mut p = Project::demo();
        p.title = "Herbal teas".into();
        for (v, (detail, quantity)) in
            p.variants
                .iter_mut()
                .zip([("50 g", 200), ("100 g", 1), ("250 g", 50)])
        {
            v.name = "Chamomile".into();
            v.detail = detail.into();
            v.quantity = quantity;
        }
        let captions: Vec<String> = p.variants.iter().map(variant_caption).collect();
        assert_eq!(
            captions,
            [
                "200 labels · Chamomile 50 g",
                "1 label · Chamomile 100 g",
                "50 labels · Chamomile 250 g"
            ]
        );
        assert_eq!(
            sheet_header(&p),
            "Herbal teas · 3 variants · 251 labels · 40 × 20 mm · Gold and Silver stock · Green and Black ribbon"
        );
    }
}
