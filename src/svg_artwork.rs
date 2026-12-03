//! Self-contained vector pictures, drawn at the current layer dimensions in printer dots.
use crate::{Layer, LayerKind, Mask, Master};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Artwork {
    #[serde(with = "shared_text")]
    pub svg: std::sync::Arc<str>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
}

mod shared_text {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;
    pub fn serialize<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(text)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Arc<str>, D::Error> {
        String::deserialize(deserializer).map(Into::into)
    }
}

pub fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("svg") || s.eq_ignore_ascii_case("svgz"))
}

pub(crate) fn unpack_svg(data: &[u8]) -> Result<Vec<u8>, String> {
    crate::dirs::read_bounded(
        flate2::read::MultiGzDecoder::new(data),
        crate::layer_limits::MAX_SVG_BYTES,
        crate::diag!("validation.svg_unpacked"),
    )
    .map_err(|e| e.to_string())
}

pub fn from_file(master: &Master, path: &Path) -> Result<Layer, String> {
    let data = std::fs::File::open(path)
        .and_then(|file| {
            crate::dirs::read_bounded(
                file,
                crate::layer_limits::MAX_SVG_BYTES,
                crate::diag!("validation.svg_import_limit"),
            )
        })
        .map_err(|e| format!("Cannot read SVG artwork: {e}"))?;
    let xml = if data.starts_with(&[0x1f, 0x8b]) {
        unpack_svg(&data)?
    } else {
        data
    };
    let svg = String::from_utf8(xml).map_err(|_| "SVG artwork must use UTF-8.")?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("SVG artwork")
        .chars()
        .filter(|c| !c.is_control())
        .take(crate::layers::MAX_NAME)
        .collect();
    from_text(master, name, svg)
}

pub fn from_text(master: &Master, name: String, svg: String) -> Result<Layer, String> {
    check_import_size(svg.len())?;
    if master.layers.len() >= crate::layer_limits::MAX_LAYERS {
        return Err("The design already has 1,000 layers.".into());
    }
    let (w, h) = master.size_dots()?;
    let artwork = Artwork {
        svg: svg.into(),
        flip_horizontal: false,
        flip_vertical: false,
    };
    let size = artwork.tree()?.size();
    let limit = *crate::layer_limits::SIZE.end();
    let (max_w, max_h) = crate::image_prep::picture_bounds(w as f32, h as f32);
    let scale = (max_w.min(limit) / size.width()).min(max_h.min(limit) / size.height());
    let width = (size.width() * scale).round().max(1.);
    let height = (size.height() * scale).round().max(1.);
    Layer::validate_name(&name)?;
    let [x, y] = crate::arrange::free_position(master, [w as f32, h as f32], [width, height]);
    Ok(Layer {
        locked: false,
        hidden: false,
        group: None,
        name,
        x,
        y,
        width,
        height,
        rotation: 0.,
        kind: LayerKind::Svg { artwork },
    })
}

// Filter primitives retain intermediate RGBA images. Their region can extend
// well beyond the output pixmap, so check its dimensions at the actual scale.
fn filter_bounds(
    group: &usvg::Group,
    parent: tiny_skia::Transform,
    mut visible: tiny_skia::Rect,
    needed: &mut tiny_skia::Rect,
    mut culled: Option<&mut Vec<bool>>,
) -> Result<(), String> {
    let transform = parent.pre_concat(group.transform());
    for filter in group.filters() {
        let region = filter
            .rect()
            .transform(transform)
            .ok_or("Invalid SVG filter region.")?;
        let dots = (region.width().ceil() as u64)
            .saturating_mul(region.height().ceil() as u64)
            .saturating_mul(filter.primitives().len() as u64);
        let filter = region.to_rect();
        if culled.is_some() || visible.intersect(&filter).is_some() {
            // A visible filtered group may read a distant input, for example feOffset.
            // Its full filter region must be available to this group and its descendants.
            let union = |a: tiny_skia::Rect| {
                tiny_skia::Rect::from_ltrb(
                    a.left().min(filter.left()),
                    a.top().min(filter.top()),
                    a.right().max(filter.right()),
                    a.bottom().max(filter.bottom()),
                )
                .ok_or("Invalid SVG filter region.")
            };
            visible = union(visible)?;
            *needed = union(*needed)?;
        }
        if dots > u64::from(crate::units::MAX_DOTS) {
            return Err("An SVG filter exceeds the 8-megapixel working limit at this size.".into());
        }
    }
    for node in group.children() {
        if let usvg::Node::Group(child) = node {
            if let Some(output) = child.filters().last()
                && let Some(culled) = &mut culled
            {
                let output = output
                    .rect()
                    .transform(transform.pre_concat(child.transform()))
                    .ok_or("Invalid SVG filter region.")?;
                let offscreen = visible.intersect(&output.to_rect()).is_none();
                culled.push(offscreen);
                if offscreen {
                    continue;
                }
            }
            filter_bounds(child, transform, visible, needed, culled.as_deref_mut())?;
        }
        let mut check = Ok(());
        node.subroots(|subroot| {
            if check.is_ok() {
                // Resource content (patterns, masks and filter inputs) can have its own coordinates.
                check = filter_bounds(subroot, transform, visible, needed, None);
            }
        });
        check?;
    }
    Ok(())
}

/// usvg keeps the resolved tree immutable. Remove discarded groups from its self-contained
/// serialization so resvg cannot allocate a filter intermediate outside the requested crop.
/// Resource definitions stay intact; only groups in drawing order were classified above.
fn visible_tree(tree: &usvg::Tree, culled: &[bool]) -> Result<usvg::Tree, String> {
    let xml = tree.to_string(&usvg::WriteOptions {
        coordinates_precision: 12,
        transforms_precision: 12,
        ..Default::default()
    });
    let doc = parse_xml(&xml)?;
    let mut visible = String::with_capacity(xml.len());
    let mut start = 0;
    let mut groups = culled.iter();
    let nodes = doc
        .root_element()
        .children()
        .filter(|n| n.is_element() && !n.has_tag_name("defs"));
    for n in nodes.flat_map(|n| n.descendants()) {
        if n.has_tag_name("g")
            && n.has_attribute("filter")
            && n.range().start >= start
            && *groups.next().ok_or("Invalid SVG filter tree.")?
        {
            let range = n.range();
            visible.push_str(&xml[start..range.start]);
            start = range.end;
        }
    }
    if groups.next().is_some() {
        return Err("Invalid SVG filter tree.".into());
    }
    visible.push_str(&xml[start..]);
    usvg::Tree::from_xmltree(&parse_xml(&visible)?, &usvg::Options::default())
        .map_err(|e| e.to_string())
}

fn parse_xml(xml: &str) -> Result<usvg::roxmltree::Document<'_>, String> {
    usvg::roxmltree::Document::parse_with_options(
        xml,
        usvg::roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 200_000,
        },
    )
    .map_err(|e| match e {
        usvg::roxmltree::Error::NodesLimitReached => crate::diag!("validation.svg_nodes").into(),
        other => format!("Invalid SVG: {other}"),
    })
}

fn check_import_size(bytes: usize) -> Result<(), String> {
    if bytes > crate::layer_limits::MAX_SVG_BYTES {
        return Err(crate::diag!("validation.svg_import_limit").into());
    }
    Ok(())
}

pub(crate) fn with_bounded_xml<T: Send>(
    xml: &str,
    render: impl FnOnce() -> Result<T, String> + Send,
) -> Result<T, String> {
    check_import_size(xml.len())?;
    crate::import::with_xml_stack(xml, || {
        parse_xml(xml)?;
        render()
    })
}

impl Artwork {
    fn tree(&self) -> Result<std::sync::Arc<usvg::Tree>, String> {
        use std::sync::{Arc, Mutex};
        type Cache = std::collections::VecDeque<(blake3::Hash, Arc<usvg::Tree>)>;
        static CACHE: Mutex<Cache> = Mutex::new(Cache::new());
        // Earlier files could keep larger drawings. All drawings still pass the XML limits.
        if self.svg.len() > 32 << 20 {
            return Err(crate::diag!("validation.svg_stored_limit").into());
        }
        let hash = blake3::hash(self.svg.as_bytes());
        if let Some((_, tree)) = CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(key, _)| *key == hash)
        {
            return Ok(tree.clone());
        }
        let tree = Arc::new(self.parse_tree()?);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= 4 {
            cache.pop_front();
        }
        cache.push_back((hash, tree.clone()));
        Ok(tree)
    }

    fn parse_tree(&self) -> Result<usvg::Tree, String> {
        crate::import::with_xml_stack(&self.svg, || {
            let doc = parse_xml(&self.svg)?;
            if doc.descendants().any(|n| {
                matches!(
                    n.tag_name().name(),
                    "image" | "text" | "foreignObject" | "script"
                ) || n
                    .attributes()
                    .any(|a| a.name() == "href" && !a.value().starts_with('#'))
            }) {
                return Err(crate::diag!("validation.svg_self_contained").into());
            }
            let opts = usvg::Options {
                image_href_resolver: usvg::ImageHrefResolver {
                    resolve_data: Box::new(|_, _, _| None),
                    resolve_string: Box::new(|_, _| None),
                },
                ..Default::default()
            };
            let tree = usvg::Tree::from_xmltree(&doc, &opts)
                .map_err(|e| format!("Cannot draw the SVG: {e}"))?;
            if tree.root().children().is_empty() {
                return Err("This SVG contains no drawable vectors.".into());
            }
            Ok(tree)
        })
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        self.tree().map(drop)
    }

    /// Ink coverage is measured after compositing onto white label stock.
    pub fn mask(&self, width: u32, height: u32) -> Result<Mask, String> {
        if width == 0 || height == 0 || width.saturating_mul(height) > crate::units::MAX_DOTS {
            return Err("Invalid SVG proof dimensions.".into());
        }
        let darkness = self.darkness(width, height)?;
        let mut mask = Mask::blank(width, height);
        for (i, &dark) in darkness.iter().enumerate() {
            if u32::from(dark) > INK_DARKNESS {
                mask.set((i as u32 % width) as i32, (i as u32 / width) as i32, true);
            }
        }
        Ok(mask)
    }

    /// How dark each of `width` × `height` pixels comes out on white label stock, 0 to 255,
    /// fitted and mirrored as the dots are. Callers bound the size.
    pub(crate) fn darkness(&self, width: u32, height: u32) -> Result<Vec<u8>, String> {
        self.darkness_region([width, height], [0, 0, width, height])
    }

    pub(crate) fn darkness_region(
        &self,
        [width, height]: [u32; 2],
        [left, top, right, bottom]: [u32; 4],
    ) -> Result<Vec<u8>, String> {
        let tree = self.tree()?;
        let size = tree.size();
        let k = (width as f32 / size.width()).min(height as f32 / size.height());
        let dx = (width as f32 - k * size.width()) * 0.5;
        let dy = (height as f32 - k * size.height()) * 0.5;
        let x = if self.flip_horizontal {
            width - right
        } else {
            left
        };
        let y = if self.flip_vertical {
            height - bottom
        } else {
            top
        };
        let full = tiny_skia::IntRect::from_xywh(0, 0, width, height).ok_or("Invalid SVG size.")?;
        let visible = tiny_skia::IntRect::from_xywh(x as i32, y as i32, right - left, bottom - top)
            .ok_or("Invalid SVG view.")?;
        let transform = tiny_skia::Transform::from_row(k, 0., 0., k, dx, dy);
        let mut draw = visible;
        let mut culled = Vec::new();
        if !tree.filters().is_empty() {
            let mut needed = visible.to_rect();
            filter_bounds(
                tree.root(),
                transform,
                needed,
                &mut needed,
                (visible != full).then_some(&mut culled),
            )?;
            if visible != full {
                draw = needed
                    .round_out()
                    .and_then(|r| r.intersect(&full))
                    .ok_or("Invalid SVG filter region.")?;
                if u64::from(draw.width()) * u64::from(draw.height())
                    > crate::raster::artwork::LAYER_PIXELS
                {
                    return Err(crate::diag!("stage.proof.view_limit").into());
                }
            }
        }
        let mut pix =
            tiny_skia::Pixmap::new(draw.width(), draw.height()).ok_or("Invalid SVG size.")?;
        let transform = transform.post_translate(-draw.x() as f32, -draw.y() as f32);
        if culled.contains(&true) {
            resvg::render(&visible_tree(&tree, &culled)?, transform, &mut pix.as_mut());
        } else {
            resvg::render(&tree, transform, &mut pix.as_mut());
        }
        let (width, height) = (visible.width(), visible.height());
        let x0 = (visible.x() - draw.x()) as usize;
        let y0 = (visible.y() - draw.y()) as usize;
        let pixels = pix
            .pixels()
            .chunks_exact(draw.width() as usize)
            .skip(y0)
            .take(height as usize)
            .flat_map(|row| &row[x0..x0 + width as usize]);
        let mut darkness = vec![0; (width as usize) * (height as usize)];
        for (i, px) in pixels.enumerate() {
            let luma = (54 * u32::from(px.red())
                + 183 * u32::from(px.green())
                + 19 * u32::from(px.blue()))
                / 256;
            let lightness = (255 - u32::from(px.alpha()) + luma).min(255);
            let x = i as u32 % width;
            let y = i as u32 / width;
            let x = if self.flip_horizontal {
                width - 1 - x
            } else {
                x
            };
            let y = if self.flip_vertical {
                height - 1 - y
            } else {
                y
            };
            darkness[(y * width + x) as usize] = (255 - lightness) as u8;
        }
        Ok(darkness)
    }
}

/// Darkness, out of 255, above which a pixel prints: lightness on white stock under 160.
const INK_DARKNESS: u32 = 95;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crop_budgets_only_filters_that_can_reach_it() {
        let xml = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 400"><defs><filter id="large" filterUnits="userSpaceOnUse" x="0" y="0" width="400" height="400"><feFlood flood-color="black"/></filter></defs><g opacity=".5"><path d="M395 0h205v400H395z"/><g transform="translate(600)" filter="url(#large)"><rect width="400" height="400"/></g></g></svg>"##;
        let art = Artwork {
            svg: xml.into(),
            flip_horizontal: false,
            flip_vertical: false,
        };
        let size = [8000, 3200];
        // The filtered group is nested inside the visible, translucent group. Its output
        // starts one dot beyond the crop, well inside resvg's usual offscreen working area.
        let plain = art.darkness_region(size, [4000, 100, 4792, 180]).unwrap();
        assert!(plain.iter().all(|&v| v == 128));
        assert!(
            art.darkness_region(size, [4792, 100, 4808, 180])
                .unwrap_err()
                .contains("filter exceeds")
        );
    }

    #[test]
    fn a_vector_window_includes_the_input_of_a_visible_filter() {
        let art = Artwork {
            svg: r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 60"><defs><filter id="slide" filterUnits="userSpaceOnUse" x="0" y="0" width="200" height="60"><feOffset dx="150"/></filter></defs><rect x="10" y="10" width="20" height="25" filter="url(#slide)"/></svg>"##.into(),
            flip_horizontal: false, flip_vertical:false,
        };
        let patch = art
            .darkness_region([2000, 600], [1650, 170, 1660, 180])
            .unwrap();
        assert_eq!(patch, vec![255; 100]);
    }

    #[test]
    fn a_vector_window_keeps_its_global_fit_and_mirrors() {
        let size = [211, 148];
        let bounds = [37, 19, 81, 93];
        for flip_horizontal in [false, true] {
            for flip_vertical in [false, true] {
                let art = Artwork {
                    svg: r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 6"><path d="M0 0h8L1 6Z"/></svg>"#.into(),
                    flip_horizontal,flip_vertical,
                };
                let full = art.darkness(size[0], size[1]).unwrap();
                let patch = art.darkness_region(size, bounds).unwrap();
                assert_eq!(
                    patch.len(),
                    ((bounds[2] - bounds[0]) * (bounds[3] - bounds[1])) as usize
                );
                let expected = (bounds[1]..bounds[3]).flat_map(|y| {
                    &full[(y * size[0] + bounds[0]) as usize..(y * size[0] + bounds[2]) as usize]
                });
                assert!(patch.iter().zip(expected).all(|(a, b)| a.abs_diff(*b) <= 1));
            }
        }
    }

    #[test]
    fn vector_and_picture_readers_enforce_the_same_xml_limits() {
        let drawings = [
            format!(
                "<?xml version='1.0'?><!DOCTYPE svg><svg xmlns='http://www.w3.org/2000/svg'>{}</svg>",
                "<path/>"
            ),
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg'>{}</svg>",
                "<g/>".repeat(200_000)
            ),
        ];
        for svg in drawings {
            assert!(crate::ImageSource::decode(svg.as_bytes()).is_err());
            let a = Artwork {
                svg: svg.into(),
                flip_horizontal: false,
                flip_vertical: false,
            };
            assert!(a.validate().is_err());
        }
    }

    #[test]
    fn vector_edges_stay_sharp_when_resized_and_mirrored() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><path d="M0 0h1v2H0Z"/></svg>"#;
        let mut artwork = Artwork {
            svg: svg.into(),
            flip_horizontal: false,
            flip_vertical: false,
        };
        let json = serde_json::to_string(&artwork).unwrap();
        assert!(!json.contains("flip"));
        for side in [64, 96] {
            assert_eq!(
                artwork.mask(side, side).unwrap().ink_bounds(),
                Some([0, 0, side / 4 - 1, side / 2 - 1])
            );
        }
        artwork.flip_horizontal = true;
        artwork.flip_vertical = true;
        assert_eq!(
            artwork.mask(96, 96).unwrap().ink_bounds(),
            Some([72, 48, 95, 95])
        );
    }

    #[test]
    fn self_contained_filters_reopen_with_the_same_dots() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><defs><filter id="soft"><feGaussianBlur stdDeviation="1.5"/></filter></defs><rect filter="url(#soft)" x="4" y="4" width="8" height="8"/></svg>"##;
        let artwork = Artwork {
            svg: svg.into(),
            flip_horizontal: false,
            flip_vertical: false,
        };
        let mask = artwork.mask(64, 64).unwrap();
        assert!(mask.ink(32, 32));
        assert!(!mask.ink(16, 16));
        let sharp = Artwork {
            svg: svg.replace(r##"filter="url(#soft)""##, "").into(),
            ..artwork.clone()
        };
        assert!(sharp.mask(64, 64).unwrap().ink(16, 16));
        let restored: Artwork =
            serde_json::from_slice(&serde_json::to_vec(&artwork).unwrap()).unwrap();
        assert_eq!(restored.mask(64, 64).unwrap(), mask);
        let oversized = Artwork {
            svg: svg
                .replace(
                    "<filter id=",
                    r#"<filter filterUnits="userSpaceOnUse" width="100000" height="100000" id="#,
                )
                .into(),
            ..artwork
        };
        assert!(
            oversized
                .mask(64, 64)
                .unwrap_err()
                .contains("filter exceeds")
        );
    }

    #[test]
    fn portable_svg_survives_removing_the_original_and_preserves_a_frozen_proof() {
        let dir = tempfile::tempdir().unwrap();
        let svg = dir.path().join("corner.svg");
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M0 0h16v32H0Z"/></svg>"#).unwrap();
        let mut design = crate::Project::original_demo();
        design.approve(0).unwrap();
        let approved = design.approvals[0].mask.clone();
        design
            .master
            .layers
            .push(from_file(&design.master, &svg).unwrap());
        std::fs::remove_file(svg).unwrap();
        let expected = design.render(0).unwrap();
        let path = dir.path().join("saved.peelwell");
        design.save(&path).unwrap();
        let stored = crate::Project::load(&path).unwrap();
        assert_eq!(stored.version, 2);
        assert_eq!(stored.render(0).unwrap(), expected);
        assert_ne!(expected, approved);
        assert_eq!(stored.approvals[0].mask, approved);
    }
}
