//! Comparisons of serials as visible label text or decoded payloads.
//! Calendar values cannot distinguish future print runs in independently edited files.
use super::{Pattern, Variant};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) enum Namespace {
    Fixed,
    Calendar { before: Vec<String>, tail: String },
}

// Whitespace does not mark a label. Formatting controls, joiners, variation
// selectors and the Unicode blank glyphs do not identify a series either.
fn invisible(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c as u32,
        0x00ad | 0x034f | 0x061c | 0x115f..=0x1160 | 0x17b4..=0x17b5 |
        0x180b..=0x180f | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x206f |
        0x2800 | 0x3164 | 0xfe00..=0xfe0f | 0xfeff | 0xffa0 | 0xfff0..=0xfff8 |
        0x1bca0..=0x1bca3 | 0x1d173..=0x1d17a | 0xe0000..=0xe0fff)
}

pub(super) fn visible_counter_affix(v: &Variant) -> bool {
    v.counter
        .prefix
        .chars()
        .chain(v.counter.suffix.chars())
        .any(|c| !invisible(c))
}

pub(super) fn visible_text(s: &str) -> String {
    // Whitespace can change placement, line breaking, or nothing at all.
    // A visible identifier must differ in the glyphs themselves.
    s.chars().filter(|&c| !invisible(c)).collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Atom {
    Byte(u8),
    /// Exactly one decimal digit: every serial slot prints at least one.
    Digit,
    /// Any further run of decimal digits, possibly none.
    Digits,
    Any,
}

impl Pattern {
    pub(super) fn legacy(&self) -> bool {
        self.namespace.is_none()
    }

    pub(super) fn same_recorded(&self, other: &Self) -> bool {
        self.slots == other.slots && self.tail == other.tail && self.scan == other.scan
    }

    pub(super) fn legacy_visible(&self) -> Option<Self> {
        if !self.legacy()
            || self.scan.is_some()
            || !self.slots.iter().any(|s| s.before.chars().any(invisible))
                && !self.tail.chars().any(invisible)
        {
            return None;
        }
        let mut canonical = self.clone();
        for s in &mut canonical.slots {
            s.before = visible_text(&s.before);
        }
        canonical.tail = visible_text(&canonical.tail);
        canonical.namespace = Some(Namespace::Fixed);
        Some(canonical)
    }

    fn atoms(&self) -> Vec<Atom> {
        let mut result = Vec::new();
        let calendar = match self.namespace.as_ref() {
            Some(Namespace::Calendar { before, tail }) => Some((before, tail)),
            _ => None,
        };
        let append = |out: &mut Vec<Atom>, s: &str| {
            out.extend(s.bytes().map(|b| {
                if calendar.is_some() && b == 0 {
                    Atom::Any
                } else {
                    Atom::Byte(b)
                }
            }));
        };
        if let Some((kind, _)) = self.scan
            && kind != crate::CodeKind::Code39
        {
            // A check digit or UPC compression can change any numeric position.
            return vec![Atom::Digit, Atom::Digits];
        }
        for (i, slot) in self.slots.iter().enumerate() {
            append(
                &mut result,
                calendar
                    .and_then(|(before, _)| before.get(i))
                    .unwrap_or(&slot.before),
            );
            result.extend([Atom::Digit, Atom::Digits]);
        }
        append(&mut result, calendar.map_or(&self.tail, |(_, tail)| tail));
        if self.scan.is_some() {
            result.push(Atom::Any); // The optional Code 39 check character.
        }
        result
    }

    pub(super) fn possible_scanned_overlap(&self, other: &Self) -> bool {
        if self.legacy() || other.legacy() {
            // Older entries retained a timestamp's expansion only. A literal
            // in that expansion may change arbitrarily at the next approval.
            return true;
        }
        if matches!(self.namespace, Some(Namespace::Fixed))
            && matches!(other.namespace, Some(Namespace::Fixed))
        {
            return self.fixed_scanned_overlap(other);
        }
        intersects(&self.atoms(), &other.atoms())
    }
}

// Explore pairs of positions reachable by consuming the same bytes. Calendar
// fields admit any byte sequence; digit slots admit one or more decimal bytes.
// The deliberately relaxed widths and budget can refuse a choice, never clear one.
fn intersects(a: &[Atom], b: &[Atom]) -> bool {
    use Atom::*;
    let mut queue = vec![(0, 0)];
    let mut seen = HashSet::new();
    while let Some((i, j)) = queue.pop() {
        if i == a.len() && j == b.len() {
            return true;
        }
        if !seen.insert((i, j)) {
            continue;
        }
        if seen.len() > 32_768 {
            return true;
        }
        let (left, right) = (a.get(i), b.get(j));
        if matches!(left, Some(Any | Digits)) {
            queue.push((i + 1, j));
        }
        if matches!(right, Some(Any | Digits)) {
            queue.push((i, j + 1));
        }
        let digit = |atom: Option<&Atom>| match atom {
            Some(Byte(b)) => b.is_ascii_digit(),
            Some(Digit) => true,
            _ => false,
        };
        match (left, right) {
            (Some(Byte(x)), Some(Byte(y))) if x == y => queue.push((i + 1, j + 1)),
            (Some(Byte(_) | Digit), Some(Any)) => queue.push((i + 1, j)),
            (Some(Any), Some(Byte(_) | Digit)) => queue.push((i, j + 1)),
            (Some(Digit), right) if digit(right) => queue.push((i + 1, j + 1)),
            (left, Some(Digit)) if digit(left) => queue.push((i + 1, j + 1)),
            (left, Some(Digits)) if digit(left) => queue.push((i + 1, j)),
            (Some(Digits), right) if digit(right) => queue.push((i, j + 1)),
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::super::{choice_patterns, patterns};
    use super::*;
    use crate::fields::Context;
    use crate::{CodeKind, Layer, LayerKind, Project};

    fn format(kind: LayerKind, choice: bool) -> Pattern {
        let mut p = Project::demo();
        p.master.dynamic_fields = true;
        p.master.layers = vec![Layer {
            name: "Serial".into(),
            x: 0.,
            y: 0.,
            width: 240.,
            height: 50.,
            rotation: 0.,
            hidden: false,
            locked: false,
            group: None,
            kind,
        }];
        let v = &p.variants[0];
        let result = if choice {
            choice_patterns(&p.master, v)
        } else {
            patterns(
                &p.master,
                v,
                &Context {
                    stamp: "2024-02-01T02:03:04Z".parse().unwrap(),
                    number: 1,
                },
            )
        };
        result.unwrap().into_iter().next().unwrap()
    }
    fn text(value: &str, choice: bool) -> Pattern {
        format(LayerKind::text(value, 20., false, "left"), choice)
    }

    #[test]
    fn calendar_literals_cannot_distinguish_series_in_either_direction() {
        for clock in ["{date:%Y}", "{time:%H%M}", "{date+2d:%Y}"] {
            for (a, b) in [
                (format!("{clock}-{{serial}}"), "2026-{serial}".to_string()),
                (
                    format!("ID-{{serial}}-{clock}"),
                    "ID-{serial}-2026".to_string(),
                ),
                (
                    format!("{{serial}}{clock}{{serial}}"),
                    "{serial}2026{serial}".to_string(),
                ),
            ] {
                let literal = text(&b, true);
                for choice in [true, false] {
                    let date = text(&a, choice);
                    // A serial run with frozen date 2024 must protect the fork's
                    // future namespace even after only its saved pattern remains.
                    let saved = serde_json::to_vec(&date).unwrap();
                    let date: Pattern = serde_json::from_slice(&saved).unwrap();
                    assert!(literal.possible_scanned_overlap(&date));
                    assert!(date.possible_scanned_overlap(&literal));
                }
            }
        }
        let a = text("A-{date:%Y}-{serial}", true);
        let b = text("B-{date:%Y}-{serial}", true);
        assert!(!a.possible_scanned_overlap(&b));
        assert!(
            text("{date:%Y}-{serial}", false)
                .value(3)
                .starts_with("2024-")
        );
    }

    #[test]
    fn only_visible_text_distinguishes_serial_namespaces() {
        let plain = text("LOT{serial}", true);
        for blank in [
            " ", "\u{a0}", "\u{200b}", "\u{2060}", "\u{fe0f}", "\u{2800}",
        ] {
            let alias = text(&format!(" {blank}LOT{{serial}}{blank}"), true);
            assert_eq!(alias.value(12), plain.value(12));
            let mut v = Variant::default();
            v.counter.prefix = blank.into();
            assert!(!visible_counter_affix(&v));
            v.counter.suffix = "M".into();
            assert!(visible_counter_affix(&v));
        }
        let qr = format(LayerKind::code("LOT{serial} ", CodeKind::Qr), false);
        assert_eq!(qr.value(12), "LOT12 ");
        let mut old = text("LOT{serial}", true);
        old.namespace = None;
        old.tail = " ".into();
        assert!(old.possible_scanned_overlap(&text("NEW-{serial}", true)));
        assert_eq!(old.legacy_visible().unwrap().value(12), plain.value(12));
    }
}
