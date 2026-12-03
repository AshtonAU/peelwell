use super::*;
const TWIP: f32 = crate::units::MM_PER_INCH / 1440.;

pub(super) fn legacy<'a>(root: N<'a>, art: &mut Artwork<'a>) -> Result<()> {
    if root.attribute("Units").is_some_and(|s| s != "twips") {
        return Err("Unsupported label units.".into());
    }
    let outline = nested(root, "DrawCommands").ok_or("Missing physical label outline.")?;
    let (mut w, mut h) = (0_f32, 0_f32);
    for n in outline.descendants().filter(Node::is_element) {
        for (side, keys) in [
            (&mut w, ["Width", "X", "X1", "X2"]),
            (&mut h, ["Height", "Y", "Y1", "Y2"]),
        ] {
            for k in keys {
                if let Some(s) = n.attribute(k) {
                    *side = side.max(length(s, TWIP)?);
                }
            }
        }
    }
    if val(root, "PaperOrientation") == Some("Landscape") {
        std::mem::swap(&mut w, &mut h)
    }
    art.size(w, h);
    for info in root.children().filter(|n| n.has_tag_name("ObjectInfo")) {
        let result = (|| {
            let object = info
                .children()
                .find(|n| n.is_element() && !n.has_tag_name("Bounds"))
                .ok_or(issue!("layers.unsupported.reason.missing_object"))?;
            let embedded = embedded_image(object, &mut art.images)?;
            let bounds = rect(
                nested(info, "Bounds")
                    .ok_or(issue!("layers.unsupported.reason.missing_object_bounds"))?,
                ["X", "Y", "Width", "Height"],
                TWIP,
            )?;
            convert(object, bounds, false, embedded)
        })();
        art.object(info, result)?;
    }
    Ok(())
}
fn inches(n: N, key: &str) -> Result<f32> {
    length(
        val(n, key).ok_or_else(|| issue!("layers.unsupported.reason.missing", field = key))?,
        crate::units::MM_PER_INCH,
    )
}
pub(super) fn connect<'a>(root: N<'a>, art: &mut Artwork<'a>) -> Result<()> {
    let page = nested(root, "DYMORect").ok_or("Missing label dimensions.")?;
    let (w, h) = (inches(page, "Width")?, inches(page, "Height")?);
    let offset = |key| {
        val(page, key)
            .map(|s| length(s, crate::units::MM_PER_INCH))
            .unwrap_or(Ok(0.))
    };
    let (x, y) = (offset("X")?, offset("Y")?);
    // The printable rectangle of Address stock is inset from the physical roll.
    if matches!(
        val(root, "LabelName"),
        Some("Address" | "Address Clear176074")
    ) {
        let (long, short) = (
            3.5 * crate::units::MM_PER_INCH,
            1.125 * crate::units::MM_PER_INCH,
        );
        if w > h {
            art.size(long, short)
        } else {
            art.size(short, long)
        }
    } else {
        art.size(w + x, h + y);
        if x != 0. || y != 0. {
            art.object(page, Err(issue!("layers.unsupported.reason.inset")))?
        }
    }
    for n in nested(root, "LabelObjects")
        .ok_or("Missing label objects.")?
        .children()
        .filter(Node::is_element)
    {
        let result = connect_object(n, &mut art.images);
        match result {
            Ok(layers) => {
                for l in layers {
                    art.object(n, Ok(l))?
                }
            }
            Err(e) => art.object(n, Err(e))?,
        }
    }
    Ok(())
}
fn angle(n: N) -> Result<f32> {
    length(
        val(n, "Rotation")
            .unwrap_or("0")
            .trim_start_matches("Rotation"),
        1.,
    )
}

// Matching nodes arrive in document order. A match encloses another match exactly
// when its range contains the start of the next one.
fn innermost<'a>(n: N<'a>, key: &'static str) -> impl Iterator<Item = N<'a>> {
    let mut matches = n
        .descendants()
        .filter(move |child| child.has_tag_name(key))
        .peekable();
    std::iter::from_fn(move || {
        while let Some(span) = matches.next() {
            if matches
                .peek()
                .is_none_or(|next| next.range().start >= span.range().end)
            {
                return Some(span);
            }
        }
        None
    })
}

fn text_run<'a>(n: N<'a>, connect: bool, remaining: usize) -> Result<TextRuns<'a>> {
    let key = if connect { "TextSpan" } else { "Element" };
    let mut spans = innermost(n, key).peekable();
    spans
        .peek()
        .ok_or(issue!("layers.unsupported.reason.missing_text_span"))?;
    let mut runs = TextRuns::default();
    for span in spans {
        let font = nested(span, "Font").unwrap_or(span);
        let bold = yes(font.attribute("Bold").or_else(|| val(span, "IsBold")));
        let current = TextStyle {
            family: font
                .attribute("Family")
                .or_else(|| val(span, "FontName"))
                .or_else(|| val(span, "FontFamily")),
            pt: length(
                font.attribute("Size")
                    .or_else(|| val(span, "FontSize"))
                    .unwrap_or("12"),
                1.,
            )?,
            weight: font_weight(font.attribute("Weight").or_else(|| val(span, "FontWeight")))?
                .or(bold.then_some(crate::fonts::BOLD)),
            italic: yes(font.attribute("Italic").or_else(|| val(span, "IsItalic"))),
            underline: yes(font
                .attribute("Underline")
                .or_else(|| val(span, "IsUnderline"))
                .or_else(|| val(span, "IsUnderlined"))),
            strikethrough: yes(font
                .attribute("Strikeout")
                .or_else(|| font.attribute("StrikeOut"))
                .or_else(|| font.attribute("StrikeThrough"))
                .or_else(|| val(span, "IsStrikeout"))
                .or_else(|| val(span, "IsStrikeThrough"))
                .or_else(|| val(span, "IsStrikethrough"))),
        };
        let content = nested(span, if connect { "Text" } else { "String" })
            .ok_or(issue!("layers.unsupported.reason.missing_text"))?;
        let part = content.text().unwrap_or("");
        if part.len() > remaining - runs.value.len() {
            return Err(issue!("layers.unsupported.reason.text_length"));
        }
        runs.push(part, Some(current))?;
    }
    Ok(runs)
}

fn text_box(n: N, runs: TextRuns) -> Result<LayerKind> {
    let wrapping = yes(val(n, "IsTextWrapping").or_else(|| val(n, "WordWrap")));
    let wrap = match val(n, "TextFitMode").or_else(|| val(n, "FitMode")) {
        Some("AlwaysFit") => Wrap::Fit,
        Some("ShrinkToFit") if wrapping => Wrap::Fit,
        Some("Wrap" | "WordWrap") => Wrap::Wrap,
        _ if wrapping => Wrap::Wrap,
        _ => Wrap::Shrink,
    };
    let mut kind = runs.text(
        val(n, "HorizontalAlignment"),
        val(n, "VerticalAlignment"),
        wrap,
    )?;
    if let LayerKind::Text { stacked, .. } = &mut kind {
        *stacked = yes(val(n, "IsVertical")) || yes(val(n, "Verticalized"));
    }
    Ok(kind)
}
fn embedded_image<'a>(n: N<'a>, cache: &mut Images<'a>) -> Result<Option<LayerKind>> {
    if !n.has_tag_name("ImageObject") {
        return Ok(None);
    }
    let data = val(n, "Image")
        .or_else(|| val(n, "Data"))
        .ok_or(issue!("layers.unsupported.reason.not_embedded"))?;
    cache.resolve(data, || encoded_logo(data)).map(Some)
}

fn convert(n: N, bbox: [f32; 4], connect: bool, embedded: Option<LayerKind>) -> Result<Layer> {
    if yes(val(n, "IsMirrored"))
        || (!matches!(tag(n), "TextObject" | "AddressObject")
            && (yes(val(n, "IsVertical")) || yes(val(n, "Verticalized"))))
    {
        return Err(issue!("layers.unsupported.reason.vertical"));
    }
    let angle = angle(n)?;
    let kind = match (tag(n), embedded) {
        (_, Some(image)) => image,
        ("TextObject" | "AddressObject", None) => {
            let runs = text_run(n, connect, TEXT_BYTES)?;
            text_box(n, runs)?
        }
        ("BarcodeObject" | "QRCodeObject", None) => code(
            if tag(n) == "QRCodeObject" {
                "QR"
            } else {
                val(n, "Type")
                    .or_else(|| val(n, "BarcodeType"))
                    .unwrap_or("")
            },
            val(n, "Text")
                .or_else(|| val(n, "Data"))
                .ok_or(issue!("layers.unsupported.reason.missing_barcode_payload"))?,
        )?,
        (
            "ShapeObject"
            | "RectangleObject"
            | "RoundedRectangleObject"
            | "EllipseObject"
            | "LineObject",
            None,
        ) => {
            let t = val(n, "ShapeType").unwrap_or(tag(n));
            let s = match t {
                "Rectangle" | "RectangleObject" => "rect",
                "RoundRectangle" | "RoundedRectangle" | "RoundedRectangleObject" => "rounded_rect",
                "Ellipse" | "EllipseObject" => "ellipse",
                "HorizontalLine" | "VerticalLine" | "LineObject" => "line",
                _ => return Err(issue!("layers.unsupported.reason.shape")),
            };
            let filled = nested(n, "FillColor")
                .and_then(|v| v.attribute("Alpha"))
                .is_some_and(|a| a != "0")
                || nested(n, "FillBrush")
                    .and_then(|v| nested(v, "Color"))
                    .and_then(|v| v.attribute("A"))
                    .is_some_and(|a| a != "0");
            let unit = if connect { PT } else { TWIP };
            let stroke = length(val(n, "LineWidth").unwrap_or("1"), unit)?;
            let mut options = crate::shapes::ShapeOptions::default();
            if s == "line" {
                options.endpoints = Some(if t == "VerticalLine" {
                    [0.5, 0., 0.5, 1.]
                } else {
                    [0., 0.5, 1., 0.5]
                });
            }
            if s == "rounded_rect" {
                options.radius = val(n, "CornerRadius")
                    .map(|v| length(v, unit).map(|r| r * DOTS))
                    .transpose()?;
            }
            styled_shape(s, stroke, filled, options)
        }
        _ => return Err(issue!("layers.unsupported.reason.object")),
    };
    layer(val(n, "Name"), bbox, angle, kind)
}

fn connect_object<'a>(n: N<'a>, images: &mut Images<'a>) -> Result<Vec<Layer>> {
    let embedded = embedded_image(n, images)?;
    let b = nested(n, "ObjectLayout")
        .ok_or(issue!("layers.unsupported.reason.missing_object_layout"))?;
    let bounds = [
        inches(b, "X")?,
        inches(b, "Y")?,
        inches(b, "Width")?,
        inches(b, "Height")?,
    ];
    let lines: Vec<_> = innermost(n, "LineTextSpan")
        .take(crate::layer_limits::MAX_LAYERS + 1)
        .collect();
    if lines.len() <= 1 {
        return convert(n, bounds, true, embedded).map(|l| vec![l]);
    }
    if lines.len() > crate::layer_limits::MAX_LAYERS || yes(val(n, "IsMirrored")) {
        return Err(issue!("layers.unsupported.reason.multiline"));
    }
    let mut parsed = Vec::new();
    let mut remaining = TEXT_BYTES - (lines.len() - 1);
    for line in lines {
        let runs = text_run(line, true, remaining)?;
        remaining -= runs.value.len();
        parsed.push(runs);
    }
    let base = parsed
        .iter()
        .flat_map(|line| &line.runs)
        .next()
        .map(|r| r.0);
    if parsed
        .iter()
        .flat_map(|line| &line.runs)
        .all(|(style, _)| base.is_none_or(|b| b.compatible(*style)))
    {
        let mut combined = TextRuns::default();
        for (index, line) in parsed.into_iter().enumerate() {
            if index > 0 {
                combined.push("\n", None)?;
            }
            let offset = combined.chars;
            combined.runs.extend(
                line.runs
                    .into_iter()
                    .map(|(style, range)| (style, range.start + offset..range.end + offset)),
            );
            combined.chars += line.chars;
            combined.value.push_str(&line.value);
        }
        return layer(val(n, "Name"), bounds, angle(n)?, text_box(n, combined)?).map(|l| vec![l]);
    }
    if angle(n)? != 0. {
        return Err(issue!("layers.unsupported.reason.rotated_styles"));
    }
    let line_h = bounds[3] / parsed.len() as f32;
    let mut layers = Vec::new();
    let name = val(n, "Name");
    for (i, runs) in parsed.into_iter().enumerate() {
        layers.push(layer(
            name,
            [bounds[0], bounds[1] + i as f32 * line_h, bounds[2], line_h],
            0.,
            text_box(n, runs)?,
        )?);
    }
    Ok(layers)
}
