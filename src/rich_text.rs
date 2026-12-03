//! Character-indexed formatting for a text layer. Ranges refer to the stored template.
use crate::{Variant, layer_limits};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
}

impl TextSpan {
    fn style(self) -> Self {
        Self {
            start: 0,
            end: 0,
            ..self
        }
    }
}

pub(crate) fn validate(value: &str, spans: &[TextSpan]) -> Result<(), String> {
    let len = value.chars().count();
    let mut previous = 0;
    for span in spans {
        if span.start < previous || span.start >= span.end || span.end > len {
            return Err(
                "Text spans must be ordered, non-overlapping character ranges within the text."
                    .into(),
            );
        }
        if span.style() == TextSpan::default()
            || span
                .weight
                .is_some_and(|w| !layer_limits::WEIGHT.contains(&w))
            || span
                .font_size
                .is_some_and(|v| !layer_limits::FONT_SIZE.contains(&v))
        {
            return Err(
                "A text span needs a valid weight, italic, size or underline setting.".into(),
            );
        }
        previous = span.end;
    }
    Ok(())
}

/// Per-character styles, convenient for edits that split or merge styled ranges.
pub fn styles(len: usize, spans: &[TextSpan]) -> Vec<TextSpan> {
    let mut out = vec![TextSpan::default(); len];
    for span in spans {
        if let Some(range) = out.get_mut(span.start..span.end) {
            range.fill(span.style());
        }
    }
    out
}

pub fn compact(styles: &[TextSpan]) -> Vec<TextSpan> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < styles.len() {
        let style = styles[start].style();
        let mut end = start + 1;
        while end < styles.len() && styles[end].style() == style {
            end += 1;
        }
        if style != TextSpan::default() {
            out.push(TextSpan {
                start,
                end,
                ..style
            });
        }
        start = end;
    }
    out
}

/// Preserve unchanged text on either side of a replacement. The new caret disambiguates
/// insertions and deletions in repeated text. Insertions inherit the preceding character.
pub fn rebase(old: &str, new: &str, spans: &[TextSpan], caret: Option<usize>) -> Vec<TextSpan> {
    let old: Vec<_> = old.chars().collect();
    let new: Vec<_> = new.chars().collect();
    let old_styles = styles(old.len(), spans);
    let matching_suffix = |a: &[char], b: &[char]| {
        a.iter()
            .rev()
            .zip(b.iter().rev())
            .take_while(|(x, y)| x == y)
            .count()
    };
    // In a run of identical letters, favour the unchanged suffix after the editor's caret.
    let anchored = caret.map_or(0, |c| matching_suffix(&old, &new[c.min(new.len())..]));
    let prefix = old[..old.len() - anchored]
        .iter()
        .zip(&new[..new.len() - anchored])
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = matching_suffix(&old[prefix..], &new[prefix..]);
    let mut out = old_styles[..prefix].to_vec();
    let inherited = if prefix < old.len() - suffix {
        old_styles[prefix]
    } else {
        prefix
            .checked_sub(1)
            .and_then(|i| old_styles.get(i).copied())
            .unwrap_or_default()
    };
    out.resize(new.len() - suffix, inherited);
    out.extend_from_slice(&old_styles[old.len() - suffix..]);
    out
}

/// Expand each token using its opening brace's style and preserve range anchors across
/// line endings, uppercase expansions and stacked lines.
pub(crate) fn prepare(
    value: &str,
    spans: &[TextSpan],
    variant: &Variant,
    uppercase: bool,
    stacked: bool,
) -> (String, Vec<TextSpan>) {
    let mut text = value.to_owned();
    let mut styles = styles(value.chars().count(), spans);
    for (token, replacement) in [
        ("{name}", variant.name.as_str()),
        ("{detail}", variant.detail.as_str()),
        ("\r\n", "\n"),
        ("\r", "\n"),
    ] {
        if !text.contains(token) {
            continue;
        }
        let mut output = String::new();
        let mut mapped = Vec::new();
        let mut prev = 0;
        let mut char_index = 0;
        for (byte, _) in text.match_indices(token) {
            let prefix = &text[prev..byte];
            let count = prefix.chars().count();
            output.push_str(prefix);
            mapped.extend_from_slice(&styles[char_index..char_index + count]);
            char_index += count;
            output.push_str(replacement);
            mapped.extend(std::iter::repeat_n(
                styles[char_index],
                replacement.chars().count(),
            ));
            char_index += token.chars().count();
            prev = byte + token.len();
        }
        output.push_str(&text[prev..]);
        mapped.extend_from_slice(&styles[char_index..]);
        text = output;
        styles = mapped;
    }
    transform(&text, styles, uppercase, stacked)
}

pub(crate) fn prepare_fields(
    value: &str,
    spans: &[TextSpan],
    variant: &Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    uppercase: bool,
    stacked: bool,
) -> Result<(String, Vec<TextSpan>), String> {
    if !master.dynamic_fields && variant.fields.is_empty() {
        return Ok(prepare(value, spans, variant, uppercase, stacked));
    }
    let styles = styles(value.chars().count(), spans);
    let mut text = String::new();
    let mut mapped = Vec::new();
    let mut from = 0;
    let mut at = 0;
    for (range, _) in crate::fields::tokens(value) {
        let prefix = &value[from..range.start];
        let n = prefix.chars().count();
        text.push_str(prefix);
        mapped.extend_from_slice(&styles[at..at + n]);
        at += n;
        let token = &value[range.clone()];
        let resolved = crate::fields::resolve_layer(token, variant, ctx, master)?;
        if resolved == token {
            mapped.extend_from_slice(&styles[at..at + token.chars().count()]);
        } else {
            mapped.extend(std::iter::repeat_n(styles[at], resolved.chars().count()));
        }
        text.push_str(&resolved);
        at += token.chars().count();
        from = range.end;
    }
    text.push_str(&value[from..]);
    mapped.extend_from_slice(&styles[at..]);
    // Normalize newlines after substitution, including those in mapped cells.
    let mut normalized = String::new();
    let mut styles = Vec::new();
    let mut chars = text.chars().zip(mapped).peekable();
    while let Some((c, style)) = chars.next() {
        if c == '\r' && chars.peek().is_some_and(|(next, _)| *next == '\n') {
            chars.next();
        }
        normalized.push(if c == '\r' { '\n' } else { c });
        styles.push(style);
    }
    Ok(transform(&normalized, styles, uppercase, stacked))
}

fn transform(
    text: &str,
    styles: Vec<TextSpan>,
    uppercase: bool,
    stacked: bool,
) -> (String, Vec<TextSpan>) {
    let mut output = String::new();
    let mut mapped = Vec::new();
    let mut first = true;
    for (c, style) in text.chars().zip(styles) {
        let mut emit = |c: char| {
            if stacked && !first {
                output.push('\n');
                mapped.push(TextSpan::default());
            }
            first = false;
            if !(stacked && c.is_whitespace()) {
                output.push(c);
                mapped.push(style);
            }
        };
        if uppercase {
            c.to_uppercase().for_each(emit);
        } else {
            emit(c);
        }
    }
    (output, compact(&mapped))
}

/// A named variant field and its nominal size in printer dots.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinePart {
    pub field: String,
    pub font_size: f32,
}

/// Build one centred line; character ranges stay tied to the source field tokens.
pub fn compose_line(parts: &[LinePart], divider: &str) -> Result<crate::LayerKind, String> {
    let first = parts.first().ok_or("Choose at least one field.")?;
    let divider = divider.trim();
    if divider.contains(['{', '}']) || divider.chars().any(char::is_control) {
        return Err("Use a single-line divider without field braces.".into());
    }
    let mut value = String::new();
    let mut spans = Vec::new();
    let mut chars = 0;
    for part in parts {
        if !matches!(part.field.as_str(), "name" | "detail") {
            crate::fields::validate_name(&part.field)?;
        }
        crate::layers::checked_font_size(part.font_size)?;
        if chars != 0 {
            if !divider.is_empty() {
                value.push(' ');
                value.push_str(divider);
                chars += 1 + divider.chars().count();
            }
            value.push(' ');
            chars += 1;
        }
        let start = chars;
        value.push('{');
        value.push_str(&part.field);
        value.push('}');
        chars += part.field.chars().count() + 2;
        if chars > layer_limits::MAX_TEXT_CHARS {
            return Err("The composed line exceeds the text length limit.".into());
        }
        if part.font_size != first.font_size {
            spans.push(TextSpan {
                start,
                end: chars,
                font_size: Some(part.font_size),
                ..Default::default()
            });
        }
    }
    let mut kind = crate::LayerKind::text(value, first.font_size, false, "center");
    if let crate::LayerKind::Text {
        spans: ranges,
        uniform_size,
        ..
    } = &mut kind
    {
        *ranges = spans;
        *uniform_size = true;
    }
    Ok(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composed_fields_preserve_character_ranges_and_relative_type() {
        let parts = [
            LinePart {
                field: "name".into(),
                font_size: 24.,
            },
            LinePart {
                field: "濃度".into(),
                font_size: 16.,
            },
        ];
        let kind = compose_line(&parts, " / ").unwrap();
        let crate::LayerKind::Text {
            value,
            spans,
            align,
            uniform_size,
            ..
        } = kind
        else {
            unreachable!()
        };
        assert!(uniform_size);
        assert_eq!(align, "center");
        assert_eq!(value, "{name} / {濃度}");
        assert_eq!(
            (spans[0].start, spans[0].end, spans[0].font_size),
            (9, 13, Some(16.))
        );
        let mut p = crate::Project::demo();
        p.master.dynamic_fields = true;
        let variant = &mut p.variants[0];
        variant.fields.insert("濃度".into(), "5 mg".into());
        let (text, ranges) = prepare_fields(
            &value,
            &spans,
            variant,
            &p.master,
            &crate::fields::Context::now(variant),
            false,
            false,
        )
        .unwrap();
        assert!(text.ends_with(" / 5 mg"));
        assert_eq!(
            text.chars().skip(ranges[0].start).collect::<String>(),
            "5 mg"
        );
        assert!(compose_line(&[], "/").is_err());
    }

    #[test]
    fn substitutions_and_case_expansion_keep_the_template_style() {
        let mut v = crate::Project::demo().variants.remove(0);
        v.name = "Straße".into();
        let style = TextSpan {
            start: 1,
            end: 7,
            weight: Some(650),
            ..TextSpan::default()
        };
        let (text, ranges) = prepare("園{name}\r\n!", &[style], &v, true, false);
        assert_eq!(text, "園STRASSE\n!");
        assert_eq!(ranges, [TextSpan { end: 8, ..style }]);
        let (text, ranges) = prepare(
            "ß白",
            &[TextSpan {
                start: 0,
                end: 1,
                ..style
            }],
            &v,
            true,
            true,
        );
        assert_eq!(text, "S\nS\n白");
        assert_eq!(ranges.len(), 2);
    }

    #[test]
    fn insertion_in_repeated_text_honours_the_caret() {
        let style = TextSpan {
            start: 2,
            end: 3,
            italic: Some(true),
            ..TextSpan::default()
        };
        assert_eq!(
            compact(&rebase("好好好", "好好好好", &[style], Some(1))),
            [TextSpan {
                start: 3,
                end: 4,
                ..style
            }]
        );
        assert!(
            validate(
                "é字",
                &[TextSpan {
                    start: 0,
                    end: 3,
                    ..style
                }]
            )
            .is_err()
        );
        assert!(validate("text", &[style, style]).is_err());
    }
}
