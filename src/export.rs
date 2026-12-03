//! Physical-size PDF and SVG sheets generated from draft or frozen proof masks.
use std::{borrow::Cow, fmt::Write as _, io::Write, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};

use crate::{Mask, Project};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Svg,
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Svg => "svg",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Variant(usize),
    All,
    Approved,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    Label,
    A4,
    Letter,
}
#[derive(Clone, Copy)]
pub struct Options {
    pub format: Format,
    pub selection: Selection,
    pub paper: Paper,
    pub margin_mm: f32,
    pub cut_marks: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            format: Format::Pdf,
            selection: Selection::All,
            paper: Paper::Label,
            margin_mm: 10.,
            cut_marks: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Label {
    index: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
struct Page {
    w: f32,
    h: f32,
    labels: Vec<Label>,
}

fn layout(doc: &Project, opt: Options) -> Result<Vec<Page>, String> {
    doc.validate()?;
    if opt.selection != Selection::Approved && !doc.master.unconverted().is_empty() {
        return Err(crate::diag!("workflow.production.export_problem.unconverted").into());
    }
    let indices = match opt.selection {
        Selection::Approved if doc.approvals.is_empty() => {
            return Err(crate::diag!("workflow.production.export_problem.no_proofs").into());
        }
        Selection::Approved => 0..doc.approvals.len(),
        Selection::All => 0..doc.variants.len(),
        Selection::Variant(i) if i < doc.variants.len() => i..i + 1,
        Selection::Variant(_) => return Err(crate::diag!("validation.no_variant").into()),
    };
    let sheet = match opt.paper {
        Paper::Label => None,
        Paper::A4 => Some((210., 297.)),
        Paper::Letter => Some((215.9, 279.4)),
    };
    let margin = opt.margin_mm;
    if !margin.is_finite() || margin < 0. || (sheet.is_some() && opt.cut_marks && margin < 2.) {
        return Err(crate::diag!("workflow.production.export_problem.margin").into());
    }
    let mut pages = Vec::new();
    let (mut x, mut y, mut row_height) = (margin, margin, 0f32);
    for index in indices {
        let (w, h) = if opt.selection == Selection::Approved {
            let a = &doc.approvals[index];
            (a.width_mm, a.height_mm)
        } else {
            (doc.master.width_mm, doc.master.height_mm)
        };
        let Some((sw, sh)) = sheet else {
            pages.push(Page {
                w,
                h,
                labels: vec![Label {
                    index,
                    x: 0.,
                    y: 0.,
                    w,
                    h,
                }],
            });
            continue;
        };
        if w + margin * 2. > sw || h + margin * 2. > sh {
            return Err(crate::diag!("workflow.production.export_problem.fit").into());
        }
        if x + w > sw - margin {
            x = margin;
            y += row_height + 4.;
            row_height = 0.;
        }
        if pages.is_empty() || y + h > sh - margin {
            pages.push(Page {
                w: sw,
                h: sh,
                labels: vec![],
            });
            x = margin;
            y = margin;
            row_height = 0.;
        }
        pages
            .last_mut()
            .unwrap()
            .labels
            .push(Label { index, x, y, w, h });
        x += w + 4.;
        row_height = row_height.max(h);
    }
    Ok(pages)
}

fn mask(
    doc: &Project,
    sel: Selection,
    index: usize,
    stamp: chrono::DateTime<chrono::FixedOffset>,
) -> Result<Cow<'_, Mask>, String> {
    if sel == Selection::Approved {
        Ok(Cow::Borrowed(&doc.approvals[index].mask))
    } else {
        let variant = &doc.variants[index];
        doc.render_variant(variant, &crate::fields::Context::at(variant, stamp))
            .map(Cow::Owned)
    }
}

fn marks(label: Label) -> impl Iterator<Item = [f32; 4]> {
    let Label { x, y, w, h, .. } = label;
    [
        (x, y, -1., -1.),
        (x + w, y, 1., -1.),
        (x, y + h, -1., 1.),
        (x + w, y + h, 1., 1.),
    ]
    .into_iter()
    .flat_map(|(x, y, dx, dy)| {
        [
            [x + dx * 0.5, y, x + dx * 2., y],
            [x, y + dy * 0.5, x, y + dy * 2.],
        ]
    })
}

pub(crate) fn check_pdf_size(bytes: usize) -> Result<(), String> {
    if bytes > 128 * 1024 * 1024 {
        Err(crate::diag!("workflow.production.export_problem.pdf_limit").into())
    } else {
        Ok(())
    }
}

fn pdf(
    doc: &Project,
    opt: Options,
    pages: &[Page],
    material_colours: bool,
) -> Result<Vec<u8>, String> {
    const PT: f32 = 72. / crate::units::MM_PER_INCH;
    let stamp = chrono::Local::now().fixed_offset();
    let mut pdf = Pdf::new();
    let catalog = Ref::new(1);
    let tree = Ref::new(2);
    let mut next = Ref::new(3);
    let mut ids = Vec::new();
    pdf.catalog(catalog).pages(tree);
    for pg in pages {
        let id = next.bump();
        ids.push(id);
        let stream = next.bump();
        let mut content = Content::new();
        let mut images = vec![];
        for (i, &label) in pg.labels.iter().enumerate() {
            let mask = mask(doc, opt.selection, label.index, stamp)?;
            let image_id = next.bump();
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(&mask.bits).map_err(|e| e.to_string())?;
            let compressed = encoder.finish().map_err(|e| e.to_string())?;
            let mut image = pdf.image_xobject(image_id, &compressed);
            image.filter(pdf_writer::Filter::FlateDecode);
            image
                .width(mask.width as i32)
                .height(mask.height as i32)
                .bits_per_component(1)
                .interpolate(false);
            if material_colours {
                let (paper, ink) = if opt.selection == Selection::Approved {
                    let a = &doc.approvals[label.index];
                    (a.paper_rgb(), a.ribbon.rgb())
                } else {
                    let v = &doc.variants[label.index];
                    (v.paper_rgb(), v.ribbon.rgb())
                };
                image
                    .color_space()
                    .indexed(Name(b"DeviceRGB"), 1, &[paper, ink].concat());
            } else {
                image.decode([1., 0.]);
                image.color_space().device_gray();
            }
            image.finish();
            let name = format!("L{i}");
            content
                .save_state()
                .transform([
                    label.w * PT,
                    0.,
                    0.,
                    label.h * PT,
                    label.x * PT,
                    (pg.h - label.y - label.h) * PT,
                ])
                .x_object(Name(name.as_bytes()))
                .restore_state();
            images.push((name, image_id));
            if opt.cut_marks && opt.paper != Paper::Label {
                content.set_line_width(0.14 * PT);
                for [x, y, x2, y2] in marks(label) {
                    content
                        .move_to(x * PT, (pg.h - y) * PT)
                        .line_to(x2 * PT, (pg.h - y2) * PT);
                }
                content.stroke();
            }
            check_pdf_size(pdf.len())?;
        }
        pdf.stream(stream, &content.finish());
        let mut page = pdf.page(id);
        page.parent(tree)
            .contents(stream)
            .media_box(Rect::new(0., 0., pg.w * PT, pg.h * PT));
        let mut resources = page.resources();
        let mut objects = resources.x_objects();
        for (name, id) in images {
            objects.pair(Name(name.as_bytes()), id);
        }
    }
    pdf.pages(tree).count(ids.len() as i32).kids(ids);
    let bytes = pdf.finish();
    check_pdf_size(bytes.len())?;
    Ok(bytes)
}

pub(crate) fn material_pdf(doc: &Project, approved: bool) -> Result<Vec<u8>, String> {
    let options = Options {
        selection: if approved {
            Selection::Approved
        } else {
            Selection::All
        },
        ..Default::default()
    };
    pdf(doc, options, &layout(doc, options)?, true)
}

fn svg(doc: &Project, opt: Options, pages: &[Page], out: &mut impl Write) -> Result<(), String> {
    let stamp = chrono::Local::now().fixed_offset();
    let w = pages.iter().map(|p| p.w).fold(0., f32::max);
    let h: f64 = pages.iter().map(|p| p.h as f64).sum();
    let mut offset = 0f64;
    writeln!(out,r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}">"#).map_err(|e| e.to_string())?;
    for (p, pg) in pages.iter().enumerate() {
        writeln!(out,r#"<view id="page-{}" viewBox="0 {offset} {} {}"/><g transform="translate(0 {offset})">"#,p+1,pg.w,pg.h).map_err(|e| e.to_string())?;
        for &label in &pg.labels {
            let Label { index, x, y, w, h } = label;
            let data = STANDARD.encode(mask(doc, opt.selection, index, stamp)?.png()?);
            writeln!(out,r#"<image x="{x}" y="{y}" width="{w}" height="{h}" preserveAspectRatio="none" style="image-rendering:pixelated" xlink:href="data:image/png;base64,{data}"/>"#).map_err(|e|e.to_string())?;
            if opt.cut_marks && opt.paper != Paper::Label {
                let mut path = String::new();
                for [x, y, x2, y2] in marks(label) {
                    write!(path, "M{x} {y}L{x2} {y2}").unwrap();
                }
                writeln!(
                    out,
                    r#"<path d="{path}" fill="none" stroke="black" stroke-width=".14"/>"#
                )
                .map_err(|e| e.to_string())?;
            }
        }
        writeln!(out, "</g>").map_err(|e| e.to_string())?;
        offset += pg.h as f64;
    }
    writeln!(out, "</svg>").map_err(|e| e.to_string())
}

/// Publish a complete export under a new name, atomically refusing collisions.
pub fn save(doc: &Project, opt: Options, path: &Path) -> Result<usize, String> {
    let ext = opt.format.extension();
    if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
    {
        return Err(format!("Choose a .{ext} file."));
    }
    let pages = layout(doc, opt)?;
    let result = crate::dirs::create_export_with(path, |file| match opt.format {
        Format::Pdf => {
            file.write_all(&pdf(doc, opt, &pages, false).map_err(std::io::Error::other)?)
        }
        Format::Svg => svg(doc, opt, &pages, file).map_err(std::io::Error::other),
    });
    result.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            crate::diag!("workflow.production.export_problem.name").to_owned()
        } else {
            e.to_string()
        }
    })?;
    Ok(pages.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_svg_preserves_old_dots_and_size_after_edits() {
        let mut doc = Project::demo();
        doc.approve(0).unwrap();
        let frozen = &doc.approvals[0];
        let png = STANDARD.encode(frozen.mask.png().unwrap());
        let w = frozen.width_mm;
        let h = frozen.height_mm;
        doc.master.width_mm += 2.;
        doc.variants[0].name = "Changed".into();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("label.svg");
        let opt = Options {
            selection: Selection::Approved,
            format: Format::Svg,
            ..Default::default()
        };
        assert_eq!(save(&doc, opt, &path).unwrap(), 1);
        let svg = std::fs::read_to_string(&path).unwrap();
        assert!(svg.contains(&format!(r#"width="{w}mm" height="{h}mm""#)));
        assert!(svg.contains(&png));
        assert!(
            save(&doc, opt, &path)
                .unwrap_err()
                .contains("already exists")
        );
        assert_eq!(svg, std::fs::read_to_string(path).unwrap());
    }

    #[test]
    fn styled_text_exports_match_draft_and_frozen_dots() {
        use crate::{Layer, LayerKind, TextArc, TextSpan, Wrap};

        let mut doc = Project::demo();
        doc.master.set_built_in_layout(false).unwrap();
        let mut kind = LayerKind::text("Lot {name}\nدفعة 102", 29., false, "center");
        if let LayerKind::Text {
            font,
            weight,
            italic,
            wrap,
            ..
        } = &mut kind
        {
            *font = "Source Serif 4".into();
            *weight = Some(700);
            *italic = true;
            *wrap = Wrap::Fit;
        }
        doc.master.layers.push(Layer {
            locked: false,
            hidden: false,
            group: None,
            name: "Batch".into(),
            kind,
            x: 8.,
            y: 12.,
            width: 155.,
            height: 105.,
            rotation: 0.,
        });
        let plain = doc.render(0).unwrap();
        if let LayerKind::Text {
            multilingual,
            arc,
            spans,
            strikethrough,
            outline_dots,
            hollow,
            ..
        } = &mut doc.master.layers[0].kind
        {
            *multilingual = true;
            *arc = Some(TextArc {
                radius: 32.,
                start_angle: -55.,
                counterclockwise: false,
                inside: false,
            });
            spans.push(TextSpan {
                start: 0,
                end: 3,
                font_size: Some(17.),
                underline: Some(true),
                ..Default::default()
            });
            *strikethrough = true;
            *outline_dots = 1;
            *hollow = true;
        }
        let original = doc.render(0).unwrap();
        assert_ne!(original.bits, plain.bits);
        assert!(original.bits.iter().any(|&byte| byte != 0));
        doc.master.dynamic_fields = true;
        doc.variants[0].counter.start = 99;
        doc.master.layers.push(Layer {
            name: "Pack date and number".into(),
            x: 12.,
            y: 120.,
            width: 230.,
            height: 40.,
            rotation: 0.,
            locked: false,
            hidden: false,
            group: None,
            kind: LayerKind::text("{date}  {serial}", 18., false, "left"),
        });
        let stamp = crate::fields::Context {
            stamp: "2002-04-01T12:30:00+00:00".parse().unwrap(),
            number: 99,
        };
        let original = doc.render_at(0, &stamp).unwrap();
        doc.approve_at(0, stamp).unwrap();
        doc.variants[0].counter.start = 100;
        if let LayerKind::Text { font, .. } = &mut doc.master.layers[0].kind {
            *font = "JetBrains Mono".into();
        }
        let edited = doc.render(0).unwrap();
        assert_ne!(edited.bits, original.bits);

        assert_export_masks(&doc, edited, original);
    }

    #[test]
    fn code_and_dither_exports_match_draft_and_frozen_dots() {
        use crate::{CodeKind, Dither, ImageSource, Layer, LayerKind};
        let mut doc = Project::demo();
        doc.master.set_built_in_layout(false).unwrap();
        let mut source = ImageSource::from_rgba(8, 8, &[127, 127, 127, 255].repeat(64)).unwrap();
        source.adjust.dither = Dither::Atkinson;
        let (image, _, _) = crate::image_prep::new_image(source, 8., 8.).unwrap();
        for (x, width, kind) in [
            (8., 200., LayerKind::code("590123412345", CodeKind::Ean13)),
            (220., 8., image),
        ] {
            doc.master.layers.push(Layer {
                name: "Artwork".into(),
                x,
                y: 10.,
                width,
                height: 60.,
                rotation: 0.,
                hidden: false,
                locked: false,
                group: None,
                kind,
            });
        }
        let original = doc.render(0).unwrap();
        doc.approve(0).unwrap();
        doc.master.layers[1].hidden = true;
        let edited = doc.render(0).unwrap();
        assert_ne!(edited.bits, original.bits);
        assert_export_masks(&doc, edited, original);
    }

    #[test]
    fn table_exports_match_draft_and_frozen_dots() {
        let mut doc = Project::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/table-panel.peelwell"
        ))
        .unwrap();
        let original = doc.render(0).unwrap();
        doc.approve(0).unwrap();
        if let crate::LayerKind::Table { table } = &mut doc.master.layers[0].kind {
            table.header = false;
            table.cells[2][0].text = "Fibre".into();
        }
        let edited = doc.render(0).unwrap();
        assert_ne!(edited.bits, original.bits);
        assert_export_masks(&doc, edited, original);
    }

    #[test]
    fn industrial_codes_export_their_exact_proof_dots() {
        use crate::{CodeKind, LayerKind};
        let mut doc = Project::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/elements-v1.peelwell"
        ))
        .unwrap();
        doc.master.layers.truncate(1);
        let layer = &mut doc.master.layers[0];
        layer.x = 10.;
        layer.width = 440.;
        layer.height = 160.;
        for kind in [CodeKind::Aztec, CodeKind::Gs1_128, CodeKind::Gs1DataMatrix] {
            doc.master.layers[0].kind = LayerKind::code(kind.sample(), kind);
            let proof = doc.render(0).unwrap();
            doc.approvals.clear();
            doc.approve(0).unwrap();
            assert_export_masks(&doc, proof.clone(), proof);
        }
    }

    fn assert_export_masks(doc: &Project, edited: crate::Mask, original: crate::Mask) {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        for (stem, selection, expected) in [
            ("draft", Selection::Variant(0), edited),
            ("approved", Selection::Approved, original),
        ] {
            let opts = Options {
                selection,
                ..Default::default()
            };
            let path = dir.path().join(format!("{stem}.pdf"));
            save(doc, opts, &path).unwrap();
            let bytes = std::fs::read(path).unwrap();
            let image = bytes
                .windows(15)
                .position(|w| w == b"/Subtype /Image")
                .unwrap();
            let image = &bytes[image..];
            let start = image.windows(7).position(|w| w == b"stream\n").unwrap() + 7;
            let dictionary = std::str::from_utf8(&image[..start]).unwrap();
            assert!(dictionary.contains(&format!("/Width {}\n", expected.width)));
            assert!(dictionary.contains(&format!("/Height {}\n", expected.height)));
            assert!(dictionary.contains("/BitsPerComponent 1"));
            assert!(dictionary.contains("/Decode [1 0]"));
            let mut dots = Vec::new();
            flate2::read::ZlibDecoder::new(&image[start..])
                .read_to_end(&mut dots)
                .unwrap();
            assert_eq!(dots, expected.bits);

            let path = dir.path().join(format!("{stem}.svg"));
            save(
                doc,
                Options {
                    format: Format::Svg,
                    ..opts
                },
                &path,
            )
            .unwrap();
            let source = std::fs::read_to_string(path).unwrap();
            let svg = roxmltree::Document::parse(&source).unwrap();
            let image = svg
                .descendants()
                .find(|node| node.has_tag_name("image"))
                .unwrap();
            let uri = image
                .attribute(("http://www.w3.org/1999/xlink", "href"))
                .unwrap();
            let png = STANDARD
                .decode(uri.strip_prefix("data:image/png;base64,").unwrap())
                .unwrap();
            assert_eq!(png, expected.png().unwrap());
        }
    }

    #[test]
    fn sheets_wrap_rows_and_pages_and_reject_clipped_labels() {
        let mut doc = Project::demo();
        doc.master.width_mm = 85.;
        doc.master.height_mm = 45.;
        let first = doc.variants[0].clone();
        doc.variants = (1..=20)
            .map(|id| crate::Variant {
                id,
                ..first.clone()
            })
            .collect();
        let opts = Options {
            paper: Paper::Letter,
            cut_marks: true,
            ..Default::default()
        };
        let pages = layout(&doc, opts).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].labels.len(), 10);
        assert_eq!((pages[0].labels[1].x, pages[0].labels[1].y), (99., 10.));
        assert_eq!((pages[1].labels[0].x, pages[1].labels[0].y), (10., 10.));
        assert!(
            layout(
                &doc,
                Options {
                    margin_mm: 100.,
                    ..opts
                }
            )
            .is_err()
        );
        assert!(
            layout(
                &doc,
                Options {
                    margin_mm: 0.,
                    ..opts
                }
            )
            .is_err()
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proof.pdf");
        assert_eq!(save(&doc, opts, &path).unwrap(), 2);
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        let source = String::from_utf8_lossy(&bytes);
        assert_eq!(source.matches("/BitsPerComponent 1").count(), 20);
        assert!(source.contains("/Decode [1 0]"));
        assert!(
            save(&doc, opts, &path)
                .unwrap_err()
                .contains("already exists")
        );
    }
}
