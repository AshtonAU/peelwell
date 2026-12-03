//! A serial occupies fixed slots on the approved lines. Surrounding glyphs keep their pens.
use super::*;
use crate::typeset::{Placed, Setting};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct TextLayout {
    size: f32,
    slots: Vec<Slot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Slot {
    glyphs: Range<usize>,
    token: usize,
    digits: Range<usize>,
    pen: f32,
    baseline: f32,
    right: f32,
}

impl TextLayout {
    pub(super) fn capture(
        setting: &Setting,
        value: &str,
        digits: &[Range<usize>],
        uppercase: bool,
        stacked: bool,
        width: i32,
    ) -> Result<Self, String> {
        // Match the source positions in typeset::set, which counts one separator after
        // each paragraph. In stacked text each non-space character is its own paragraph.
        let mut origins = Vec::new();
        let mut end = 0;
        for (token, span) in digits.iter().enumerate() {
            let literal = &value[end..span.start];
            let paragraphs = typeset::paragraphs(literal, uppercase, stacked);
            let length =
                paragraphs.iter().map(|p| p.len() + 1).sum::<usize>() - usize::from(!stacked);
            origins.resize(origins.len() + length, None);
            for index in 0..span.len() {
                origins.push(Some((token, index)));
                if stacked {
                    origins.push(None);
                }
            }
            end = span.end;
        }
        let mut slots: Vec<Slot> = Vec::new();
        for (i, glyph) in setting.glyphs.iter().enumerate() {
            let Some(&(token, index)) = origins.get(glyph.source).and_then(Option::as_ref) else {
                continue;
            };
            if !glyph.ch.is_ascii_digit() {
                return Err("The numbered text could not be mapped to its approved lines.".into());
            }
            if let Some(last) = slots.last_mut()
                && last.token == token
                && last.digits.end == index
                && last.baseline == glyph.baseline
                && last.glyphs.end == i
            {
                last.digits.end += 1;
                last.glyphs.end += 1;
            } else {
                slots.push(Slot {
                    glyphs: i..i + 1,
                    token,
                    digits: index..index + 1,
                    pen: glyph.pen,
                    baseline: glyph.baseline,
                    right: width as f32,
                });
            }
        }
        if slots.iter().map(|s| s.digits.len()).sum::<usize>()
            != digits.iter().map(Range::len).sum::<usize>()
        {
            return Err("The typeface cannot set individually numbered digits.".into());
        }
        for slot in &mut slots {
            if let Some(next) = setting.glyphs.get(slot.glyphs.end)
                && next.baseline == slot.baseline
            {
                slot.right = next.pen.min(width as f32);
            }
        }
        Ok(Self {
            size: setting.size,
            slots,
        })
    }

    pub(super) fn place(
        &self,
        setting: &Setting,
        spec: &Spec,
        value: &str,
        digits: &[Range<usize>],
        original: &[Range<usize>],
        [width, height]: [i32; 2],
    ) -> Result<Setting, String> {
        let mut out = Vec::new();
        let mut end = 0;
        for slot in &self.slots {
            out.extend_from_slice(&setting.glyphs[end..slot.glyphs.start]);
            let text = &value[digits[slot.token].clone()];
            let last_digit = if slot.digits.end == original[slot.token].len() {
                text.len()
            } else {
                slot.digits.end
            };
            let mut pen = slot.pen;
            let chars = text
                .get(slot.digits.start..last_digit)
                .ok_or("The serial does not fit its approved lines.")?;
            for (i, ch) in chars.chars().enumerate() {
                let id = spec.font.lookup_glyph_index(ch);
                let metric = spec.font.metrics_indexed(id, self.size);
                let stamp = glyph::stamp(spec.font, id, self.size, spec.dropout, spec.renderer)?;
                let left = pen.round() as i32 + stamp.left;
                let top = slot.baseline.round() as i32 - stamp.top;
                if left < 0
                    || top < 0
                    || top + stamp.height as i32 > height
                    || left + stamp.width as i32 > width.min(slot.right.ceil() as i32)
                {
                    return Err("The formatted serial overflows its approved text space. Widen the box or add padding and approve again.".into());
                }
                out.push(Placed {
                    ch,
                    id,
                    source: 0,
                    pen,
                    baseline: slot.baseline,
                });
                // Preserve the typeface's original spacing between approved tabular digits.
                let glyphs = &setting.glyphs[slot.glyphs.clone()];
                let advance = if let Some((old, next)) = glyphs.get(i).zip(glyphs.get(i + 1)) {
                    next.pen - old.pen + metric.advance_width
                        - spec.font.metrics_indexed(old.id, self.size).advance_width
                } else {
                    metric.advance_width + spec.letter_spacing
                };
                pen += advance;
            }
            end = slot.glyphs.end;
        }
        out.extend_from_slice(&setting.glyphs[end..]);
        Ok(Setting {
            size: self.size,
            glyphs: out,
        })
    }
}
