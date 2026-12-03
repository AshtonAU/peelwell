//! Portable proof pages at label size, with the same palette and dots as the HTML sheet.
use crate::Project;
use std::path::Path;

pub(super) fn write(project: &Project, path: &Path, approved: bool) -> Result<(), String> {
    crate::dirs::atomic_export(path, &crate::export::material_pdf(project, approved)?)
}

#[cfg(test)]
mod tests {
    use crate::{Layer, LayerKind, Project, batch};

    /// The writer emits indirect objects with plain dictionaries and length-delimited streams.
    fn object<'a>(pdf: &'a [u8], id: &str) -> &'a [u8] {
        let marker = format!("\n{id} 0 obj\n");
        let start = pdf
            .windows(marker.len())
            .position(|w| w == marker.as_bytes())
            .unwrap()
            + marker.len();
        let end = pdf[start..]
            .windows(7)
            .position(|w| w == b"\nendobj")
            .unwrap();
        &pdf[start..start + end]
    }

    fn stream(object: &[u8]) -> (&str, &[u8]) {
        let split = object.windows(7).position(|v| v == b"stream\n").unwrap();
        let dictionary = std::str::from_utf8(&object[..split]).unwrap();
        let length: usize = dictionary
            .split_once("/Length ")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        (dictionary, &object[split + 7..split + 7 + length])
    }

    fn first_value<'a>(dict: &'a str, key: &str) -> &'a str {
        dict.split_once(key)
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap()
    }

    #[test]
    fn draft_and_frozen_pdf_pages_embed_their_respective_printer_dots() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::demo();
        p.variants.truncate(1);
        p.master.set_built_in_layout(false).unwrap();
        p.variants[0].fields.insert("lot".into(), "Old".into());
        p.master.layers.push(Layer {
            name: "Lot".into(),
            locked: false,
            hidden: false,
            group: None,
            x: 0.,
            y: 0.,
            width: 120.,
            height: 36.,
            rotation: 0.,
            kind: LayerKind::text("{lot}", 22., false, "left"),
        });
        p.approve(0).unwrap();
        p.variants[0].fields.insert("lot".into(), "Fresh".into());
        p.variants[0].ribbon = crate::Ribbon::Blue;
        p.variants[0].stock = crate::Stock::White;
        let live = p.render(0).unwrap();
        assert_ne!(live, p.approvals[0].mask);
        let path = dir.path().join("proof.pdf");
        for (approved, mask) in [(true, &p.approvals[0].mask), (false, &live)] {
            if approved {
                batch::export_approvals(&p, &path)
            } else {
                batch::export_proof(&p, &path)
            }
            .unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let trailer = String::from_utf8_lossy(&bytes);
            let root = object(
                &bytes,
                first_value(trailer.rsplit_once("trailer").unwrap().1, "/Root"),
            );
            let pages = object(
                &bytes,
                first_value(std::str::from_utf8(root).unwrap(), "/Pages"),
            );
            let page = object(
                &bytes,
                first_value(std::str::from_utf8(pages).unwrap(), "/Kids ["),
            );
            let page = std::str::from_utf8(page).unwrap();
            let bounds: Vec<f32> = page
                .split_once("/MediaBox [")
                .unwrap()
                .1
                .split(']')
                .next()
                .unwrap()
                .split_whitespace()
                .map(|n| n.parse().unwrap())
                .collect();
            assert_eq!(&bounds[..2], &[0., 0.]);
            let pt = 72. / crate::units::MM_PER_INCH;
            assert!((bounds[2] - p.master.width_mm * pt).abs() < 0.001);
            assert!((bounds[3] - p.master.height_mm * pt).abs() < 0.001);
            let (_, content) = stream(object(&bytes, first_value(page, "/Contents")));
            let content = std::str::from_utf8(content).unwrap();
            let name = content
                .lines()
                .find_map(|line| line.trim().strip_suffix(" Do"))
                .unwrap();
            let resources = page
                .split_once("/Resources")
                .unwrap()
                .1
                .split_once("/XObject")
                .unwrap()
                .1;
            let (image, compressed) = stream(object(&bytes, first_value(resources, name)));
            assert!(image.contains("/Subtype /Image"));
            assert_eq!(first_value(image, "/Width"), mask.width.to_string());
            assert_eq!(first_value(image, "/Height"), mask.height.to_string());
            let colours = if approved {
                [p.approvals[0].paper_rgb(), p.approvals[0].ribbon.rgb()]
            } else {
                [p.variants[0].paper_rgb(), p.variants[0].ribbon.rgb()]
            }
            .concat();
            let palette = colours
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<String>();
            assert!(
                image.contains(&format!("/ColorSpace [/Indexed /DeviceRGB 1 <{palette}>]")),
                "{image}"
            );
            let pixels = miniz_oxide::inflate::decompress_to_vec_zlib(compressed).unwrap();
            assert_eq!(pixels, mask.bits);
        }
    }
}
