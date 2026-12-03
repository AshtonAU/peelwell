//! Look up a scanned or displayed string against a compact reservation. Each
//! supported barcode has a bounded set of possible inputs for a given scan.
use super::Spent;
use crate::{CodeKind, codes};
use std::collections::BTreeSet;

impl Spent {
    fn has_output(&self, value: &str, except: Option<u64>) -> bool {
        let matches = |raw: &str| {
            self.pattern
                .matching_number(raw, self)
                .is_some_and(|n| Some(n) != except)
        };
        if matches(value) {
            return true;
        }
        let Some((kind, check)) = self.pattern.scan else {
            return false;
        };
        if !value.is_ascii() || value.is_empty() {
            return false;
        }
        let numeric = kind != CodeKind::Code39;
        if numeric && !value.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }

        // Numeric encoders trim the input. Restore the surrounding whitespace
        // from the template before matching its slots and checking the range.
        let before = &self.pattern.slots[0].before;
        let tail = &self.pattern.tail;
        let leading = &before[..before.len() - before.trim_start().len()];
        let trailing = &tail[tail.trim_end().len()..];
        let accepts = |input: &str| {
            let restored;
            let raw = if numeric && (!leading.is_empty() || !trailing.is_empty()) {
                restored = format!("{leading}{input}{trailing}");
                &restored
            } else {
                input
            };
            matches(raw) && codes::scan_text(kind, raw, check).is_ok_and(|scan| scan == value)
        };

        // Encoders can retain a supplied check digit or append one. Verify the
        // forward encoding as a candidate may have an incorrect check digit.
        let body = &value[..value.len() - 1];
        if accepts(value) || accepts(body) {
            return true;
        }
        if kind != CodeKind::UpcE {
            return false;
        }
        let Some(expanded) = codes::expanded_upce(value) else {
            return false;
        };
        (value.starts_with('0') && accepts(&body[1..]))
            || accepts(&expanded[..11])
            || accepts(&expanded)
    }
}

pub(super) fn validate_range(history: &BTreeSet<Spent>, proposed: &[Spent]) -> Result<(), String> {
    for row in proposed {
        let pattern = &row.pattern;
        let may_alias = |other: &&Spent| {
            other.pattern.scan.is_some()
                || pattern.scan.is_some()
                || ((other.pattern != *pattern || other.counter_id != row.counter_id)
                    && other.pattern.may_overlap(pattern))
        };
        let past: Vec<_> = history.iter().filter(may_alias).collect();
        let peers: Vec<_> = proposed.iter().filter(may_alias).collect();
        if past.is_empty() && peers.is_empty() {
            continue;
        }
        let range = super::SerialRange {
            first: row.first,
            step: row.step,
        };
        for i in 0..row.count {
            let number = range.at(i)?;
            let raw = pattern.value(number);
            let scan = pattern
                .scan
                .map(|(kind, check)| codes::scan_text(kind, &raw, check))
                .transpose()?;
            for value in std::iter::once(&raw).chain(scan.as_ref().filter(|scan| *scan != &raw)) {
                if past.iter().any(|r| r.has_output(value, None))
                    || peers.iter().any(|r| r.has_output(value, Some(number)))
                {
                    return Err(crate::diag!(
                        "workflow.print.blocker.reissued_serial",
                        value = format_args!("{value:?}")
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Layer, LayerKind, Project};
    use serde_json::json;

    fn row(before: &str, width: u8, tail: &str, first: u64) -> Spent {
        // Read the original wire format so new optional fields exercise their defaults.
        serde_json::from_value(json!({
            "pattern": {"slots": [{"before": before, "width": width}], "tail": tail},
            "first": first, "step": 1, "count": 1
        }))
        .unwrap()
    }

    #[test]
    fn compact_barcode_reservations_match_each_input_form_in_both_directions() {
        use CodeKind::*;
        for (kind, check, input) in [
            (Ean8, false, "1234567"),
            (Ean8, false, "12345670"),
            (Ean13, false, "123456789012"),
            (UpcA, false, "01234567890"),
            (UpcE, false, "123450"),
            (UpcE, false, "0123450"),
            (UpcE, false, "01200000345"),
            (Itf14, false, "1234567890123"),
            (Itf, false, "012345"),
            (Itf, true, "12345"),
            (Code39, true, "12345"),
        ] {
            let raw = format!(" {input} ");
            let scan = codes::scan_text(kind, &raw, check).unwrap();
            let mut original = row(" ", input.len() as u8, " ", input.parse().unwrap());
            original.pattern.scan = Some((kind, check));
            assert!(original.has_output(&scan, None), "{kind:?}, {raw}");
            assert!(!original.has_output(&scan, Some(original.first)));
            // Express the scanned string from a different serial slot while
            // retaining any leading zeros, spaces or non-numeric check character.
            let digit = scan.find(|c: char| c.is_ascii_digit()).unwrap();
            let text = row(
                &scan[..digit],
                1,
                &scan[digit + 1..],
                (scan.as_bytes()[digit] - b'0').into(),
            );
            for (past, next) in [(&original, &text), (&text, &original)] {
                assert!(
                    validate_range(&[past.clone()].into(), std::slice::from_ref(next)).is_err(),
                    "{kind:?}, {scan}"
                );
            }
        }
    }

    #[test]
    fn a_different_counter_cannot_repeat_identical_displayed_numbers() {
        let original = row("LOT-", 1, "", 17);
        let mut other = original.clone();
        other.counter_id = "another counter".into();
        assert!(validate_range(&[original].into(), &[other]).is_err());
    }

    #[test]
    fn different_numbers_in_one_batch_cannot_yield_the_same_checked_code() {
        let mut bar = row("", 1, "", 1_234_567);
        bar.pattern.scan = Some((CodeKind::Ean8, false));
        bar.count = 2;
        bar.step = 12_345_670 - bar.first;
        assert!(
            validate_range(&BTreeSet::new(), &[bar])
                .unwrap_err()
                .contains("12345670")
        );
    }

    #[test]
    fn a_large_checked_range_stays_compact_after_save_and_reopen() {
        let mut project = Project::demo();
        let mut bar = row("", 7, "", 100_001);
        bar.count = 500_000;
        bar.step = 2;
        bar.pattern.scan = Some((CodeKind::Ean8, false));
        let range = super::super::SerialRange {
            first: bar.first,
            step: bar.step,
        };
        project
            .printed_ledger
            .add_run(
                crate::fields::DEFAULT_COUNTER,
                bar.pattern.clone(),
                range,
                bar.count,
            )
            .unwrap();
        let wire = serde_json::to_value(&project.printed_ledger).unwrap();
        assert!(serde_json::to_vec(&wire).unwrap().len() < 512);
        assert!(wire.get("scans").is_none());

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("large.peelwell");
        project.save(&path).unwrap();
        let reopened = Project::load(path).unwrap();
        let old = reopened.printed_ledger.spent.first().unwrap();
        for number in [bar.first, bar.first + 1, bar.last().unwrap()] {
            let scan = codes::scan_text(CodeKind::Ean8, &bar.pattern.value(number), false).unwrap();
            assert_eq!(old.has_output(&scan, None), bar.contains(number));
        }
    }

    #[test]
    fn a_v5_saved_check_digit_survives_migration_and_a_second_load() {
        let mut old_bar = row("", 7, "", 1_234_567);
        old_bar.pattern.scan = Some((CodeKind::Ean8, false));
        let mut old = serde_json::to_value(Project::original_demo()).unwrap();
        old["version"] = 5.into();
        old["printed_ledger"] = json!({"spent":[old_bar],"scans":["12345670"]});
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("older.peelwell");
        std::fs::write(&path, old.to_string()).unwrap();
        let project = Project::load(&path).unwrap();
        project.save(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved["printed_ledger"].get("scans").is_none());
        let project = Project::load(path).unwrap();
        let text = row("", 1, "", 12_345_670);
        assert!(validate_range(&project.printed_ledger.spent, &[text]).is_err());
    }

    #[test]
    fn new_series_checks_scanner_output_in_either_direction() {
        let mut project = Project::demo();
        project.master.set_built_in_layout(false).unwrap();
        project.master.dynamic_fields = true;
        let plain = LayerKind::text("{serial}", 28., true, "left");
        project.master.layers.push(Layer {
            name: "Serial".into(),
            locked: false,
            hidden: false,
            group: None,
            x: 0.,
            y: 0.,
            width: 350.,
            height: 120.,
            rotation: 0.,
            kind: plain.clone(),
        });
        for kind in [CodeKind::Ean8, CodeKind::Codabar] {
            let barcode = LayerKind::code("{serial}", kind);
            for (old, new, prefix, suffix) in [
                (&barcode, &plain, "1", ""),
                (
                    &plain,
                    &barcode,
                    if kind == CodeKind::Codabar { "A" } else { "1" },
                    if kind == CodeKind::Codabar { "D" } else { "" },
                ),
            ] {
                project.master.layers[0].kind = old.clone();
                let mut copy = project.duplicate(None);
                copy.master.layers[0].kind = new.clone();
                assert!(
                    copy.start_numbering_series(0, prefix.into(), suffix.into(), 1)
                        .unwrap_err()
                        .contains("distinct"),
                    "{kind:?}"
                );
                copy.master.layers[0].kind = plain.clone();
                copy.start_numbering_series(0, "NEW-".into(), "".into(), 1)
                    .unwrap();
            }
        }
    }
}
