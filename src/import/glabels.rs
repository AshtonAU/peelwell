use super::*;

pub(super) fn read<'a>(root: N<'a>, art: &mut Artwork<'a>) -> Result<()> {
    let mut groups = root.children().filter(|n| n.has_tag_name("Objects"));
    let objects = groups.next().ok_or("Missing label objects.")?;
    let stock = root
        .descendants()
        .find(|n| tag(*n).starts_with("Label-") && n.attribute("id") == objects.attribute("id"))
        .ok_or("The file does not embed its label size.")?;
    let (w, h) = if let Some(r) = stock.attribute("radius") {
        let d = 2. * length(r, PT)?;
        (d, d)
    } else {
        (attr(stock, "width", PT)?, attr(stock, "height", PT)?)
    };
    if yes(objects.attribute("rotate")) {
        art.size(h, w)
    } else {
        art.size(w, h)
    }
    let images: HashMap<_, _> = root
        .descendants()
        .filter(|n| matches!(tag(*n), "File" | "Pixdata"))
        .filter_map(|n| Some((n.attribute("name")?, n)))
        .collect();
    for n in objects.children().filter(Node::is_element) {
        let result = convert(n, &images, &mut art.images);
        art.object(n, result)?;
    }
    for other in groups {
        art.object(other, Err(issue!("layers.unsupported.reason.extra_layout")))?
    }
    Ok(())
}

fn convert<'a>(n: N<'a>, images: &HashMap<&str, N>, cache: &mut Images<'a>) -> Result<Layer> {
    let name = tag(n).strip_prefix("Object-").unwrap_or(tag(n));
    let embedded = if name == "image" {
        let key = n
            .attribute("src")
            .ok_or(issue!("layers.unsupported.reason.not_embedded"))?;
        Some(cache.resolve(key, || {
            let resource = images
                .get(key)
                .ok_or(issue!("layers.unsupported.reason.not_embedded"))?;
            let data = resource
                .text()
                .ok_or(issue!("layers.unsupported.reason.empty_image"))?;
            let bytes = STANDARD
                .decode(data.split_ascii_whitespace().collect::<String>())
                .map_err(|e| e.to_string())?;
            if bytes.starts_with(b"GdkP") {
                pixdata(&bytes)
            } else {
                image(&bytes)
            }
        })?)
    } else {
        None
    };
    let number = |name, default| {
        n.attribute(name)
            .map(|v| length(v, 1.))
            .unwrap_or(Ok(default))
    };
    let (a, b, c, d) = (
        number("a0", 1.)?,
        number("a1", 0.)?,
        number("a2", 0.)?,
        number("a3", 1.)?,
    );
    if (a - d).abs() > 0.001
        || (b + c).abs() > 0.001
        || (a.hypot(b) - 1.).abs() > 0.001
        || yes(n.attribute("shadow"))
        || n.attributes()
            .any(|v| v.name().ends_with("_field") || v.name() == "field")
    {
        return Err(issue!("layers.unsupported.reason.dynamic"));
    }
    let x = attr(n, "x", PT)? + number("a4", 0.)? * PT;
    let y = attr(n, "y", PT)? + number("a5", 0.)? * PT;
    let stroke = length(n.attribute("line_width").unwrap_or("1pt"), PT)?.max(1. / DOTS);
    if name == "line" {
        let (dx, dy) = (attr(n, "dx", PT)?, attr(n, "dy", PT)?);
        let (dx, dy) = (dx * a + dy * c, dx * b + dy * d);
        return geometry::line(None, [x, y], [x + dx, y + dy], stroke);
    }
    let (w, h) = (attr(n, "w", PT)?, attr(n, "h", PT)?);
    let bounds = [
        x + (a * w + c * h - w) / 2.,
        y + (b * w + d * h - h) / 2.,
        w,
        h,
    ];
    let kind = match (name, embedded) {
        (_, Some(image)) => image,
        ("box" | "ellipse", None) => shape(
            if name == "box" { "rect" } else { "ellipse" },
            stroke,
            n.attribute("fill_color")
                .is_some_and(|s| s != "0" && !s.ends_with("00")),
        ),
        ("text", None) => {
            let mut runs = TextRuns::default();
            for run in n.children().filter(Node::is_element) {
                match tag(run) {
                    "NL" => runs.push("\n", None)?,
                    "Span" => {
                        if run.attribute("color_field").is_some() {
                            return Err(issue!("layers.unsupported.reason.dynamic_colour"));
                        }
                        let attr = |key| run.attribute(key).or_else(|| n.attribute(key));
                        let current = TextStyle {
                            family: attr("font_family"),
                            pt: length(attr("font_size").unwrap_or("12"), PT)? / PT,
                            weight: font_weight(attr("font_weight"))?,
                            italic: yes(attr("font_italic")),
                            underline: yes(attr("font_underline")),
                            strikethrough: yes(attr("font_strikethrough")),
                        };
                        for part in run.children() {
                            if part.is_text() {
                                runs.push(part.text().unwrap_or(""), Some(current))?;
                            } else if part.has_tag_name("NL") {
                                runs.push("\n", Some(current))?;
                            } else if part.is_element() {
                                return Err(issue!("layers.unsupported.reason.field"));
                            }
                        }
                    }
                    _ => return Err(issue!("layers.unsupported.reason.field")),
                }
            }
            let wrap = if yes(n.attribute("auto_shrink")) {
                Wrap::Fit
            } else {
                Wrap::Wrap
            };
            runs.text(n.attribute("justify"), n.attribute("valign"), wrap)?
        }
        ("barcode", None) => code(
            n.attribute("style").unwrap_or(""),
            n.attribute("data")
                .ok_or(issue!("layers.unsupported.reason.missing_barcode_data"))?,
        )?,
        _ => return Err(issue!("layers.unsupported.reason.artwork")),
    };
    layer(None, bounds, b.atan2(a).to_degrees(), kind)
}

// GdkPixdata serialises a six-word big-endian header followed by RGB(A) scanlines.
fn pixdata(bytes: &[u8]) -> Result<ImageSource> {
    let header = bytes
        .first_chunk::<24>()
        .ok_or(issue!("layers.unsupported.reason.inline_header"))?;
    let [_, size, format, stride, w, h] = header
        .as_chunks::<4>()
        .0
        .first_chunk::<6>()
        .expect("six header words")
        .map(u32::from_be_bytes);
    let channels = match format & 255 {
        1 => 3,
        2 => 4,
        _ => return Err(issue!("layers.unsupported.reason.image_colours")),
    };
    if !Logo::size_ok(w, h)
        || stride < w * channels
        || bytes.len() != size as usize
        || bytes.len() < 24
    {
        return Err(issue!("layers.unsupported.reason.image_bounds"));
    }
    let mut pos = 24;
    let size = (stride as usize)
        .checked_mul(h as usize)
        .filter(|s| *s <= LIMIT)
        .ok_or(issue!("layers.unsupported.reason.oversized"))?;
    let pixels = match format >> 24 {
        1 if bytes.len() - pos == size => bytes[pos..].to_vec(),
        2 => {
            let mut raw = Vec::new();
            while pos < bytes.len() {
                let count = bytes[pos];
                pos += 1;
                let n = usize::from(count & 127);
                let len = n * channels as usize;
                if n == 0 || raw.len() + len > size {
                    return Err(issue!("layers.unsupported.reason.invalid_run"));
                }
                let read = if count > 127 { channels as usize } else { len };
                let run = bytes
                    .get(pos..pos + read)
                    .ok_or(issue!("layers.unsupported.reason.inline_run"))?;
                pos += read;
                if count > 127 {
                    for _ in 0..n {
                        raw.extend_from_slice(run)
                    }
                } else {
                    raw.extend_from_slice(run)
                }
            }
            if raw.len() != size {
                return Err(issue!("layers.unsupported.reason.incomplete_image"));
            }
            raw
        }
        _ => return Err(issue!("layers.unsupported.reason.image_encoding")),
    };
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in pixels.chunks_exact(stride as usize) {
        for pixel in row[..(w * channels) as usize].chunks_exact(channels as usize) {
            rgba.extend_from_slice(&pixel[..3]);
            rgba.push(pixel.get(3).copied().unwrap_or(255));
        }
    }
    ImageSource::from_rgba(w, h, &rgba).map_err(Into::into)
}
