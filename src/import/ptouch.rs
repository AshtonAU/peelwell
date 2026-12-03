use super::*;

pub(super) fn read<'a>(
    root: N<'a>,
    art: &mut Artwork<'a>,
    assets: &HashMap<String, Vec<u8>>,
) -> Result<()> {
    let body = nested(root, "body").ok_or("Missing label body.")?;
    let sheet = body
        .children()
        .find(|n| {
            n.has_tag_name("sheet")
                && body
                    .attribute("currentSheet")
                    .is_none_or(|s| Some(s) == n.attribute("name"))
        })
        .ok_or("Missing current label sheet.")?;
    let p = nested(sheet, "paper").ok_or("Missing paper size.")?;
    let (mut w, mut h) = (attr(p, "width", PT)?, attr(p, "height", PT)?);
    let landscape = p.attribute("orientation") == Some("landscape");
    if landscape {
        std::mem::swap(&mut w, &mut h)
    }
    if yes(p.attribute("autoLength")) {
        let bg = nested(sheet, "backGround").ok_or("Missing automatic label length.")?;
        if landscape {
            w = attr(bg, "width", PT)? + attr(p, "marginTop", PT)? + attr(p, "marginBottom", PT)?
        } else {
            h = attr(bg, "height", PT)? + attr(p, "marginTop", PT)? + attr(p, "marginBottom", PT)?
        }
    }
    art.size(w, h);
    for n in nested(sheet, "objects")
        .ok_or("Missing label objects.")?
        .children()
        .filter(Node::is_element)
    {
        let result = convert(n, assets, &mut art.images);
        art.object(n, result)?;
    }
    for n in body
        .children()
        .filter(|n| n.has_tag_name("sheet") && *n != sheet)
    {
        art.object(n, Err(issue!("layers.unsupported.reason.extra_sheet")))?
    }
    Ok(())
}

fn convert<'a>(
    n: N<'a>,
    assets: &HashMap<String, Vec<u8>>,
    cache: &mut Images<'a>,
) -> Result<Layer> {
    let embedded = if tag(n) == "image" {
        let key = nested(n, "imageStyle")
            .and_then(|s| s.attribute("fileName"))
            .ok_or(issue!("layers.unsupported.reason.missing_image_name"))?;
        Some(cache.resolve(key, || {
            image(
                assets
                    .get(key)
                    .ok_or(issue!("layers.unsupported.reason.missing_image"))?,
            )
        })?)
    } else {
        None
    };
    let b = nested(n, "objectStyle")
        .ok_or(issue!("layers.unsupported.reason.missing_object_bounds"))?;
    if b.attribute("flip").is_some_and(|s| s != "NONE")
        || b.attribute("angle").is_some_and(|s| s != "0")
    {
        return Err(issue!("layers.unsupported.reason.rotation"));
    }
    let bbox = rect(b, ["x", "y", "width", "height"], PT)?;
    if tag(n) == "poly" {
        return polygon(n, b, bbox);
    }
    let kind = match (tag(n), embedded) {
        (_, Some(image)) => image,
        ("text", None) => text_runs(n)?,
        ("barcode", None) => code(
            nested(n, "barcodeStyle")
                .and_then(|s| s.attribute("protocol"))
                .unwrap_or(""),
            val(n, "data").ok_or(issue!("layers.unsupported.reason.missing_barcode_payload"))?,
        )?,
        ("rectangle" | "ellipse" | "line", None) => shape(
            if tag(n) == "rectangle" {
                "rect"
            } else {
                tag(n)
            },
            length(
                nested(b, "pen")
                    .and_then(|p| p.attribute("widthX"))
                    .unwrap_or("1pt"),
                PT,
            )?,
            nested(b, "brush")
                .and_then(|p| p.attribute("style"))
                .is_some_and(|s| s != "NULL"),
        ),
        _ => return Err(issue!("layers.unsupported.reason.artwork")),
    };
    layer(
        nested(b, "expanded").and_then(|p| p.attribute("objectName")),
        bbox,
        0.,
        kind,
    )
}

fn polygon(n: N, b: N, bbox: [f32; 4]) -> Result<Layer> {
    let style = nested(n, "polyStyle")
        .ok_or(issue!("layers.unsupported.reason.missing_polygon_geometry"))?;
    let points = nested(style, "polyLinePoints")
        .and_then(|p| p.attribute("points"))
        .ok_or(issue!("layers.unsupported.reason.missing_line_endpoints"))?;
    let origin = nested(style, "polyOrgPos").ok_or(issue!(
        "layers.unsupported.reason.missing_original_line_bounds"
    ))?;
    let [x, y, w, h] = rect(origin, ["x", "y", "width", "height"], PT)?;
    let point = |s: &str| -> Result<[f32; 2]> {
        let (px, py) = s
            .split_once(',')
            .ok_or(issue!("layers.unsupported.reason.invalid_endpoint"))?;
        let remap = |value, start, size, pos, extent| {
            if size == 0. {
                pos
            } else {
                pos + (value - start) * extent / size
            }
        };
        Ok([
            remap(length(px, PT)?, x, w, bbox[0], bbox[2]),
            remap(length(py, PT)?, y, h, bbox[1], bbox[3]),
        ])
    };
    let stroke = length(
        nested(b, "pen")
            .and_then(|p| p.attribute("widthX"))
            .unwrap_or("1pt"),
        PT,
    )?
    .max(1. / DOTS);
    let name = nested(b, "expanded").and_then(|p| p.attribute("objectName"));
    let mut vertices = points.split_whitespace();
    match style.attribute("shape") {
        Some("LINE") => {
            let a = point(
                vertices
                    .next()
                    .ok_or(issue!("layers.unsupported.reason.missing_first_endpoint"))?,
            )?;
            let b = point(
                vertices
                    .next()
                    .ok_or(issue!("layers.unsupported.reason.missing_second_endpoint"))?,
            )?;
            if vertices.next().is_some() {
                return Err(issue!("layers.unsupported.reason.segments"));
            }
            geometry::line(name, a, b, stroke)
        }
        Some("POLYGON") => {
            // Allow a closing vertex, and one extra to detect overflow without storing the list.
            let points = vertices.take(34).map(point).collect::<Result<Vec<_>>>()?;
            let filled = nested(b, "brush")
                .and_then(|b| b.attribute("style"))
                .is_some_and(|s| s != "NULL");
            geometry::polygon(name, points, stroke, filled)
        }
        _ => Err(issue!("layers.unsupported.reason.polygon")),
    }
}

fn text_runs(n: N) -> Result<LayerKind> {
    let style = |run| -> Result<TextStyle<'_>> {
        let font = nested(run, "logFont");
        let attr = |key| font.and_then(|f| f.attribute(key));
        Ok(TextStyle {
            family: attr("faceName").or_else(|| attr("name")),
            pt: length(
                nested(run, "fontExt")
                    .and_then(|f| f.attribute("size"))
                    .unwrap_or("12pt"),
                PT,
            )? / PT,
            weight: font_weight(attr("weight").filter(|s| *s != "0"))?,
            italic: yes(attr("italic")),
            underline: yes(attr("underline")),
            strikethrough: yes(attr("strikeOut").or_else(|| attr("strikeout"))),
        })
    };
    let items = || n.descendants().filter(|v| v.has_tag_name("stringItem"));
    let data = val(n, "data").ok_or(issue!("layers.unsupported.reason.missing_text"))?;
    let first = style(items().next().unwrap_or(n))?;
    let mut runs = TextRuns::default();
    if items()
        .map(style)
        .try_fold(true, |same, s| s.map(|s| same && s == first))?
    {
        runs.push(data, Some(first))?;
    } else {
        // Archived string lengths count UTF-16 units, while layer ranges count scalars.
        let mut rest = data;
        for item in items() {
            let mut units: usize = item
                .attribute("charLen")
                .and_then(|s| s.parse().ok())
                .ok_or(issue!("layers.unsupported.reason.style_size"))?;
            let mut end = 0;
            for c in rest.chars() {
                if units == 0 {
                    break;
                }
                units = units
                    .checked_sub(c.len_utf16())
                    .ok_or(issue!("layers.unsupported.reason.style_split"))?;
                end += c.len_utf8();
            }
            if units != 0 {
                return Err(issue!("layers.unsupported.reason.string_length"));
            }
            runs.push(&rest[..end], Some(style(item)?))?;
            rest = &rest[end..];
        }
        if !rest.is_empty() {
            return Err(issue!("layers.unsupported.reason.style_coverage"));
        }
    }
    let alignment = nested(n, "textAlign");
    let control = nested(n, "textControl");
    let wrap = match (
        yes(control.and_then(|c| c.attribute("autoLF"))),
        yes(control.and_then(|c| c.attribute("shrink"))),
    ) {
        (true, true) => Wrap::Fit,
        (true, false) => Wrap::Wrap,
        (false, _) => Wrap::Shrink,
    };
    runs.text(
        alignment.and_then(|a| a.attribute("horizontalAlignment")),
        alignment.and_then(|a| a.attribute("verticalAlignment")),
        wrap,
    )
}
