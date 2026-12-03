//! Frozen variable artwork and the numbers allocated to production segments.
mod ledger;
use crate::{Approval, Master, Project, Variant, fields::Context};
pub(crate) use ledger::PrintedLedger;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const OVERLAPPING_RESERVATIONS: &str = "Overlapping serial reservations.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrozenDate {
    pub stamp: String,
    pub values: BTreeMap<String, String>,
}

impl FrozenDate {
    pub fn day(&self) -> &str {
        self.stamp.split('T').next().unwrap_or(&self.stamp)
    }

    pub fn stale(&self) -> bool {
        self.stale_on(crate::device::local_day())
    }

    pub(crate) fn stale_on(&self, day: chrono::NaiveDate) -> bool {
        self.day() != day.to_string()
    }

    pub fn caption(&self) -> String {
        format!(
            "This proof was approved on {}. Its date reads {}.",
            self.day(),
            self.values
                .values()
                .cloned()
                .collect::<Vec<_>>()
                .join(" · ")
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NumberedTemplate {
    pub master: Master,
    pub variant: Variant,
    pub stamp: String,
    pub fonts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) layout: Option<crate::raster::FrozenLayout>,
}

fn font_digest(master: &Master) -> String {
    let mut h = blake3::Hasher::new();
    let mut add = |name: &str, weight, italic| {
        let face = crate::fonts::face(name, weight, italic);
        h.update(&face.font.fingerprint());
    };
    master.visit_font_faces(&mut add);
    h.finalize().to_hex().to_string()
}

impl NumberedTemplate {
    pub(crate) fn freeze(
        master: &Master,
        variant: &Variant,
        context: &Context,
        approved: &crate::Mask,
    ) -> Result<Self, String> {
        let mut layout = crate::raster::FrozenLayout::new();
        let mask = crate::raster::render_layers(master, variant, context, Some(&mut layout), None)?;
        if mask != *approved {
            return Err("The numbering cannot reproduce this text layout. Choose another typeface or widen the text.".into());
        }
        Ok(Self {
            layout: Some(layout),
            master: master.clone(),
            variant: variant.clone(),
            stamp: context.stamp.to_rfc3339(),
            fonts: font_digest(master),
        })
    }

    pub fn mask(&self, number: u64) -> Result<crate::Mask, String> {
        if self.fonts != font_digest(&self.master) {
            return Err(
                "A typeface used by this numbered proof changed. Approve the artwork again.".into(),
            );
        }
        let ctx = Context {
            number,
            stamp: self
                .stamp
                .parse()
                .map_err(|_| "Invalid numbered proof timestamp.")?,
        };
        let layout = self
            .layout
            .as_ref()
            .ok_or(crate::diag!("workflow.print.blocker.serial_legacy"))?;
        crate::raster::render_layers(&self.master, &self.variant, &ctx, None, Some(layout))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SerialRange {
    pub first: u64,
    pub step: u64,
}

impl SerialRange {
    pub fn at(self, index: u32) -> Result<u64, String> {
        if self.step == 0 {
            return Err("Serial step must be positive.".into());
        }
        self.step
            .checked_mul(u64::from(index))
            .and_then(|n| self.first.checked_add(n))
            .ok_or_else(|| "Serial range exceeds the largest supported number.".into())
    }

    fn contains(self, number: u64, count: u32) -> bool {
        self.step != 0
            && number >= self.first
            && (number - self.first).is_multiple_of(self.step)
            && (number - self.first) / self.step < u64::from(count)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reprint {
    pub proof: u64,
    pub number: u64,
}

/// Last number reserved for each printed serial format. More than one format can
/// appear on a label (for example, padded text and unpadded QR data).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Series {
    prefix: String,
    suffix: String,
    padding: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SerialMark {
    #[serde(flatten)]
    series: Series,
    last: u64,
}

impl NumberedTemplate {
    fn series(&self) -> Vec<Series> {
        let counter = &self.variant.counter;
        let mut widths = std::collections::BTreeSet::new();
        for layer in self.master.layers.iter().filter(|l| !l.hidden) {
            for text in crate::fields::templates(&layer.kind) {
                for (_, expr) in crate::fields::tokens(text) {
                    if let Some(Ok(width)) = crate::fields::serial_padding(expr, counter) {
                        widths.insert(width.max(1));
                    }
                }
            }
        }
        widths
            .into_iter()
            .map(|padding| Series {
                prefix: counter.prefix.clone(),
                suffix: counter.suffix.clone(),
                padding,
            })
            .collect()
    }
}

impl Project {
    fn recorded_counter_marks(&self) -> BTreeMap<Series, u64> {
        let mut history = BTreeMap::new();
        // Files saved before per-series marks retain their reservations in the ledger.
        for proof in &self.approvals {
            let Some(t) = &proof.numbered else { continue };
            let last = proof
                .segments
                .iter()
                .filter_map(|s| {
                    let r = s.serials?;
                    Some(r.at(s.reserved.saturating_sub(1)).unwrap_or(u64::MAX))
                })
                .max();
            if let Some(last) = last {
                for series in t.series() {
                    let high = history.entry(series).or_insert(last);
                    *high = (*high).max(last);
                }
            }
        }
        history
    }

    /// Carry forward reservations from the known original when resolving two copies.
    pub fn inherit_reservations(&mut self, original: &Project) -> Result<bool, String> {
        let mut changed = self.inherit_printed(original)?;
        if original.serial_marks.is_empty() {
            let recovered = original.recorded_counter_marks();
            let n = self.serial_marks.len();
            self.serial_marks
                .retain(|m| recovered.get(&m.series).is_none_or(|high| *high < m.last));
            changed |= n != self.serial_marks.len();
        }
        for mark in &original.serial_marks {
            if let Some(existing) = self
                .serial_marks
                .iter_mut()
                .find(|m| m.series == mark.series)
            {
                if mark.last > existing.last {
                    existing.last = mark.last;
                    changed = true;
                }
            } else {
                self.serial_marks.push(mark.clone());
                changed = true;
            }
        }
        if changed {
            self.inherit_fork_limits(original);
        }
        Ok(changed)
    }

    /// Saving a second independent file gives it its own identity and requires
    /// fresh approval for all numbered production, including explicit reprints.
    pub fn fork_identity(&mut self, source: Option<String>) {
        self.printed_ledger = self.fork_ledger();
        self.approvals
            .retain(|a| a.numbered.is_none() && a.reprint.is_none());
        // A fork keeps print history. Only the original design owns its inventory debits.
        for segment in self.approvals.iter_mut().flat_map(|a| &mut a.segments) {
            segment.stock_usage = None;
        }
        self.identity = Some(crate::Identity::new(source));
    }

    pub fn next_range(&self, proof: &Approval, copies: u32) -> Result<Option<SerialRange>, String> {
        let Some(template) = &proof.numbered else {
            if let Some(reprint) = proof.reprint {
                let original = self
                    .approvals
                    .iter()
                    .find(|p| p.id == reprint.proof)
                    .and_then(|p| p.numbered.as_ref())
                    .ok_or("Missing original numbered proof.")?;
                self.guard_choice(original)?;
            }
            return Ok(None);
        };
        if template.layout.is_none() {
            return Err(crate::diag!("workflow.print.blocker.serial_legacy").into());
        }
        self.guard_choice(template)?;
        self.printed_range(template, copies).map(Some)
    }

    fn reserved_serial(&self, original: u64, number: u64, before: u64) -> bool {
        self.approvals
            .iter()
            .filter(|p| p.id < before && (p.id == original || p.extra_of == Some(original)))
            .flat_map(|p| &p.segments)
            .any(|s| s.serials.is_some_and(|r| r.contains(number, s.reserved)))
    }

    pub fn prepare_reprint(&mut self, id: u64, number: u64) -> Result<u64, String> {
        let mut proof = self
            .approvals
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or(crate::diag!("validation.unknown_proof"))?;
        if proof.extra_of.is_some() || proof.sent != proof.confirmed || !self.is_current(&proof) {
            return Err(crate::diag!("workflow.approval.reprint_problem.current").into());
        }
        self.guard_choice(
            proof
                .numbered
                .as_ref()
                .ok_or(crate::diag!("workflow.approval.reprint_problem.numbered"))?,
        )?;
        if !self.reserved_serial(id, number, u64::MAX) {
            return Err(crate::diag!("workflow.approval.reprint_problem.unreserved").into());
        }
        proof.mask = proof
            .numbered
            .take()
            .ok_or(crate::diag!("workflow.approval.reprint_problem.numbered"))?
            .mask(number)?;
        proof.reprint = Some(Reprint { proof: id, number });
        proof.quantity = 1;
        proof.changes.clear();
        proof.misprints.clear();
        proof.sent = 0;
        proof.confirmed = 0;
        proof.segments.clear();
        proof.id = self.next_approval_id()?;
        proof.approved_at = Some(chrono::Utc::now());
        proof.approved_by = Some(crate::model::ApprovalOrigin::Person);
        let new_id = proof.id;
        self.approvals.push(proof);
        Ok(new_id)
    }
}

impl Approval {
    pub fn date_blocker(&self) -> Option<String> {
        self.date
            .as_ref()
            .filter(|d| d.stale())
            .map(|d| format!("{} Approve today's date before printing.", d.caption()))
    }
}

impl Project {
    pub(crate) fn validate_numbering(&self) -> Result<(), String> {
        self.printed_ledger.validate()?;
        if self.version >= crate::model::COUNTER_VERSION {
            self.validate_counter_highs()?;
        }
        for v in self
            .variants
            .iter()
            .chain(self.versions.iter().flat_map(|v| &v.variants))
            .chain(
                self.approvals
                    .iter()
                    .filter_map(|a| a.numbered.as_ref().map(|t| &t.variant)),
            )
        {
            if !self.printed_ledger.known(v.counter.key()) {
                return Err(
                    "Unknown serial counter identity. Start a new series explicitly.".into(),
                );
            }
        }
        let mut ranges = BTreeMap::new();
        for mark in &self.serial_marks {
            crate::model::validate_text(
                crate::diag!("validation.field.prefix"),
                &mark.series.prefix,
                None,
            )?;
            crate::model::validate_text(
                crate::diag!("validation.field.suffix"),
                &mark.series.suffix,
                None,
            )?;
            if !(1..=crate::units::SERIAL_DIGITS).contains(&mark.series.padding) {
                return Err("Invalid serial padding.".into());
            }
        }
        let mut proofs: Vec<_> = self.approvals.iter().collect();
        proofs.sort_by_key(|a| a.id);
        for proof in proofs {
            if let Some(date) = &proof.date
                && (date.values.is_empty()
                    || date
                        .stamp
                        .parse::<chrono::DateTime<chrono::FixedOffset>>()
                        .is_err())
            {
                return Err("Invalid frozen proof date.".into());
            }
            if let Some(t) = &proof.numbered {
                Project::validate_artwork(
                    &proof.name,
                    &t.master,
                    std::slice::from_ref(&t.variant),
                    true,
                )?;
                let stamp = t
                    .stamp
                    .parse()
                    .map_err(|_| "Invalid numbered proof timestamp.")?;
                let usage = crate::fields::usage(
                    &t.master,
                    &t.variant,
                    &Context {
                        stamp,
                        number: t.variant.counter.start,
                    },
                )?;
                let date_matches = match &proof.date {
                    None => usage.dates.is_empty(),
                    Some(d) => d.values == usage.dates && d.stamp == t.stamp,
                };
                if !usage.serial
                    || !date_matches
                    || (proof.extra_of.is_none() && t.variant.quantity != proof.order_quantity())
                    || t.variant.stock != proof.stock
                    || t.variant.ribbon != proof.ribbon
                    || t.master.printer_name() != proof.printer_name()
                    || t.master.media() != proof.media()
                    || t.master.dpi != proof.dpi
                    || t.variant.id != proof.variant_id
                    || proof.variant_id == 0
                    || t.variant.counter.step == 0
                    || t.master.size_dots()? != (proof.mask.width, proof.mask.height)
                {
                    return Err("Invalid numbered proof template.".into());
                }
            }
            if let Some(r) = proof.reprint {
                let original = self
                    .approvals
                    .iter()
                    .find(|a| {
                        a.id == r.proof && a.id < proof.id && a.variant_id == proof.variant_id
                    })
                    .ok_or("Missing original numbered proof.")?;
                if proof.date != original.date
                    || proof.stock != original.stock
                    || proof.ribbon != original.ribbon
                    || proof.printer_name() != original.printer_name()
                    || proof.media() != original.media()
                    || proof.print_mode != original.print_mode
                    || proof.width_mm != original.width_mm
                    || proof.height_mm != original.height_mm
                    || proof.dpi != original.dpi
                    || proof.quantity != 1
                    || proof.numbered.is_some()
                    || !self.reserved_serial(original.id, r.number, proof.id)
                {
                    return Err("Invalid reprint number.".into());
                }
            }
            for segment in &proof.segments {
                match (segment.serials, &proof.numbered) {
                    (None, None) => (),
                    (Some(r), Some(t)) => {
                        if r.step != t.variant.counter.step || r.first < t.variant.counter.start {
                            return Err("Overlapping or invalid serial range.".into());
                        }
                        let last = r.at(segment
                            .reserved
                            .checked_sub(1)
                            .ok_or("Empty serial range.")?)?;
                        if self.version >= crate::model::COUNTER_VERSION
                            && !self.valid_high(t.variant.counter.key(), last)
                        {
                            return Err("A counter ceiling is below a reserved number.".into());
                        }
                        // Earlier writers permitted equal printed strings under different
                        // counter settings. Preserve those proofs and their frozen masks.
                        let formats = t.series();
                        for pattern in t.printed_patterns()? {
                            for series in &formats {
                                ranges
                                    .entry((proof.variant_id, pattern.clone(), series.clone()))
                                    .or_insert_with(Vec::new)
                                    .push((r.first, last));
                            }
                        }
                    }
                    _ => return Err("Serial reservation does not match the proof.".into()),
                }
            }
        }
        // Legacy files may already have overlapping numbers on separate variants.
        // Accept their history and reserve above the largest number in all of them.
        for spans in ranges.values_mut() {
            spans.sort_unstable();
            if spans.windows(2).any(|pair| pair[0].1 >= pair[1].0) {
                return Err(OVERLAPPING_RESERVATIONS.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LayerKind;
    use crate::{
        Layer,
        device::{Job, virtual_run},
        roll::RollStatus,
    };

    fn design(value: &str) -> Project {
        let mut p = Project::demo();
        p.master.set_built_in_layout(false).unwrap();
        p.master.dynamic_fields = true;
        p.master.layers.push(Layer {
            name: "Batch".into(),
            locked: false,
            hidden: false,
            group: None,
            x: 10.,
            y: 10.,
            width: 330.,
            height: 45.,
            rotation: 0.,
            kind: LayerKind::text(value, 28., true, "left"),
        });
        p.variants[0].counter.start = 101;
        p.variants[0].counter.step = 3;
        p
    }

    fn legacy_design(value: &str) -> Project {
        let mut project = design(value);
        project.master.renderer = crate::RendererRevision::Original;
        project
    }

    #[test]
    fn interruption_release_restart_roll_change_and_reprint_do_not_recycle_serials() {
        let mut p = design("JAR-{serial:0001}");
        let id = p.approve(0).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("kitchen.peelwell");
        let roll = RollStatus {
            tag: [0; 8],
            used: 4,
            total: 7,
        };
        p.reserve_segment(id, 3, Some(roll), Default::default())
            .unwrap();
        p.save(&file).unwrap();
        let mut p = Project::load(&file).unwrap();
        assert_eq!(
            p.reserve_segment(id, 1, None, Default::default()),
            Err(crate::diag!("workflow.print.blocker.serial_balance").into())
        );
        p.record_confirmed(id, 1).unwrap();
        p.release_unsuccessful(id, 2).unwrap();
        let roll = RollStatus {
            tag: [1; 8],
            used: 0,
            total: 8,
        };
        p.reserve_segment(id, 2, Some(roll), Default::default())
            .unwrap();
        assert_eq!(p.approvals[0].segments[1].serials.unwrap().first, 110);
        p.record_confirmed(id, 2).unwrap();
        assert_eq!(
            p.prepare_reprint(id, 103),
            Err(crate::diag!("workflow.approval.reprint_problem.unreserved").into())
        );
        let repeat = p.prepare_reprint(id, 104).unwrap();
        assert_eq!(
            p.approvals[1].mask,
            p.approvals[0].numbered.as_ref().unwrap().mask(104).unwrap()
        );
        assert!(p.is_current(&p.approvals[0]));
        assert!(p.is_current(&p.approvals[1]));
        p.record_sent(repeat, 1).unwrap();
        p.record_confirmed(repeat, 1).unwrap();
        p.save(&file).unwrap();
        let mut p = Project::load(&file).unwrap();
        let revised = p.approve(0).unwrap();
        p.record_sent(revised, 1).unwrap();
        assert_eq!(p.approvals[2].segments[0].serials.unwrap().first, 116);
        p.approvals[2].segments[0].serials.as_mut().unwrap().first = 101;
        assert_eq!(p.validate(), Err(OVERLAPPING_RESERVATIONS.into()));
    }

    #[test]
    fn variants_share_formatted_series_after_duplicate_delete_and_legacy_reload() {
        let mut p = legacy_design("{serial:0001}");
        let id = p.approve(0).unwrap();
        p.record_sent(id, 2).unwrap();
        p.release_unsuccessful(id, 2).unwrap();
        let mut legacy = serde_json::to_value(&p).unwrap();
        legacy.as_object_mut().unwrap().remove("serial_marks");
        legacy.as_object_mut().unwrap().remove("printed_ledger");
        legacy["version"] = 3.into();
        let mut p: Project = serde_json::from_value(legacy).unwrap();
        let index = p.duplicate_variant(0).unwrap();
        p.variants[index].counter.padding = 9; // The token explicitly sets four digits.
        let copy_id = p.approve(index).unwrap();
        p.record_sent(copy_id, 1).unwrap();
        p.record_confirmed(copy_id, 1).unwrap();
        assert_eq!(p.approvals[1].segments[0].serials.unwrap().first, 107);
        p.remove_variant(index).unwrap();
        p.remove_variant(0).unwrap();
        let index = p.add_variant("Replacement".into()).unwrap();
        p.approve(index).unwrap();
        assert_eq!(
            p.next_range(p.approvals.last().unwrap(), 1)
                .unwrap()
                .unwrap()
                .first,
            108
        );
        p.variants[index].counter.prefix = "New-".into();
        p.approve(index).unwrap();
        assert_eq!(
            p.next_range(p.approvals.last().unwrap(), 1)
                .unwrap()
                .unwrap()
                .first,
            108
        );
        assert!(p.validate().is_ok());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("replacement.peelwell");
        p.save(&file).unwrap();
        let reopened = Project::load(&file).unwrap();
        assert_eq!(reopened.serial_marks, p.serial_marks);
    }

    #[test]
    fn replacement_import_keeps_numbered_rows_and_accepts_append() {
        let mut p = design("{serial}");
        p.approve(0).unwrap();
        let before = p.clone();
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("rows.csv");
        std::fs::write(&csv, "name\nNew row\n").unwrap();
        let mapping = BTreeMap::new();
        assert!(
            crate::batch::import_mapped_csv(&mut p, &csv, &mapping, true)
                .unwrap_err()
                .contains("numbered approvals")
        );
        assert_eq!(p, before);
        crate::batch::import_mapped_csv(&mut p, &csv, &mapping, false).unwrap();
        assert_eq!(p.variants.len(), before.variants.len() + 1);
        assert_eq!(p.approvals, before.approvals);
    }

    #[test]
    fn independent_padding_advances_when_a_range_reaches_shared_digits() {
        let mut p = design("{serial}");
        p.variants[0].counter.start = 10;
        p.variants[0].counter.step = 1;
        let first = p.approve(0).unwrap();
        p.record_sent(first, 2).unwrap();
        p.record_confirmed(first, 2).unwrap();
        let index = p.duplicate_variant(0).unwrap();
        p.variants[index].counter.padding = 2;
        p.variants[index].counter.start = 9;
        p.approve(index).unwrap();
        let proof = p.approvals.last().unwrap();
        assert_eq!(p.next_range(proof, 1).unwrap().unwrap().first, 12);
        assert_eq!(p.next_range(proof, 2).unwrap().unwrap().first, 12);
    }

    #[test]
    fn editable_copies_keep_the_largest_legacy_reservation_after_reapproval() {
        let mut p = design("{serial}");
        let id = p.approve(0).unwrap();
        p.record_sent(id, 3).unwrap();
        p.record_confirmed(id, 3).unwrap();
        p.prepare_reprint(id, 104).unwrap();
        p.serial_marks.clear(); // Earlier files only stored ranges on the proof.
        p.capture_version().unwrap();
        let mut archive = p.clone();
        archive.fork_identity(None);
        for mut copy in [archive, p.duplicate(None), p.version_copy(0).unwrap()] {
            assert!(copy.approvals.is_empty());
            copy.approve(0).unwrap();
            assert!(copy.next_range(&copy.approvals[0], 1).is_err());
            copy.start_numbering_series(0, "COPY-".into(), "".into(), 110)
                .unwrap();
            copy.approve(0).unwrap();
            assert_eq!(
                copy.next_range(copy.approvals.last().unwrap(), 1)
                    .unwrap()
                    .unwrap()
                    .first,
                110
            );
        }
        assert_eq!(p.approvals.len(), 2);
    }

    fn numbered_format(p: &mut Project, text: &str, prefix: &str, start: u64, width: u8) {
        p.master.layers[0].kind = LayerKind::text(text, 24., false, "left");
        let counter = &mut p.variants[0].counter;
        counter.start = start;
        counter.step = 1;
        counter.prefix = prefix.into();
        counter.padding = width;
    }

    #[test]
    fn numbered_extra_runs_use_fresh_serials_and_allow_reprints_from_the_original() {
        let mut p = design("{serial}");
        let id = p.approve(0).unwrap();
        p.record_sent(id, 1).unwrap();
        p.record_confirmed(id, 1).unwrap();
        let original_range = p.approvals[0].segments[0].serials.unwrap();
        let ordered = p.approvals[0].quantity;
        assert_eq!(p.extra_run(id, 2, false).unwrap(), id);
        assert_eq!(p.approvals[0].quantity, ordered + 2);
        p.record_sent(id, 2).unwrap();
        p.record_confirmed(id, 2).unwrap();
        let range = p.approvals[0].segments[1].serials.unwrap();
        assert!(range.first > original_range.first);
        p.prepare_reprint(id, range.first).unwrap();
        let loaded = reopen(&p);
        assert_eq!(loaded.approvals[0].extras(), 2);
        assert_eq!(
            loaded.approvals[1].reprint.map(|r| r.number),
            Some(range.first)
        );
        assert_eq!(loaded.current_approval(0).unwrap().id, id);
    }

    #[test]
    fn printed_strings_survive_aliases_releases_and_removed_approvals() {
        for (old, old_prefix, first, width, new, new_prefix, start, new_width, collision) in [
            ("LOT-{serial}", "", 1, 1, "{serial}", "LOT-", 1, 1, None),
            (
                "A{serial}",
                "1",
                23,
                1,
                "{serial}",
                "A",
                123,
                1,
                Some("A123"),
            ),
            ("{serial}", "0", 7, 3, "{serial}", "", 7, 4, None),
            ("{serial}1", "", 12, 1, "{serial}", "", 121, 1, Some("121")),
            (
                "{serial}{serial}",
                "",
                12,
                1,
                "{serial}",
                "",
                1212,
                1,
                Some("1212"),
            ),
        ] {
            let mut p = design(old);
            numbered_format(&mut p, old, old_prefix, first, width);
            let id = p.approve(0).unwrap();
            p.record_sent(id, 1).unwrap();
            p.release_unsuccessful(id, 1).unwrap();
            p.approvals.clear();
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("alias.peelwell");
            p.save(&file).unwrap();
            let mut p = Project::load(&file).unwrap();
            numbered_format(&mut p, new, new_prefix, start, new_width);
            let id = p.approve(0).unwrap();
            let result = p.next_range(&p.approvals[0], 1);
            if let Some(collision) = collision {
                let expected = crate::diag!(
                    "workflow.print.blocker.reissued_serial",
                    value = format_args!("{collision:?}")
                );
                assert_eq!(result.unwrap_err(), expected);
                assert_eq!(p.record_sent(id, 1), Err(expected));
                assert_eq!(p.approvals[0].sent, 0);
            } else {
                assert_eq!(result.unwrap().unwrap().first, first + 1);
            }
            numbered_format(&mut p, "UNRELATED-{serial}", "", 1, 1);
            p.approve(0).unwrap();
            assert_eq!(
                p.next_range(p.approvals.last().unwrap(), 1)
                    .unwrap()
                    .unwrap()
                    .first,
                first + 1
            );
        }
    }

    #[test]
    fn counter_identity_owns_the_ceiling_across_edits_and_explicit_resets() {
        let mut p = design("LOT-{serial}");
        numbered_format(&mut p, "LOT-{serial}", "", 1, 1);
        let id = p.approve(0).unwrap();
        p.record_sent(id, 3).unwrap();
        p.record_confirmed(id, 3).unwrap();
        assert_eq!(p.counter_high(0), Some(3));
        for text in ["ITEM {name}/{serial}", "{detail} {serial}", "{serial:0001}"] {
            numbered_format(&mut p, text, "EDIT-", 1, 1);
            p.approve(0).unwrap();
            assert_eq!(
                p.next_range(p.approvals.last().unwrap(), 1)
                    .unwrap()
                    .unwrap()
                    .first,
                4
            );
        }
        let i = p.duplicate_variant(0).unwrap();
        p.start_numbering_series(i, "FRESH-".into(), "".into(), 1)
            .unwrap();
        let counter_id = p.variants[i].counter.id.clone();
        assert_ne!(counter_id, "default");
        let id = p.approve(i).unwrap();
        p.record_sent(id, 1).unwrap();
        p.record_confirmed(id, 1).unwrap();
        assert_eq!(p.counter_high(i), Some(1));
        assert_eq!(p.counter_high(0), Some(3));
        let path = tempfile::tempdir().unwrap();
        let file = path.path().join("counters.peelwell");
        p.save(&file).unwrap();
        let mut p = Project::load(&file).unwrap();
        assert_eq!(p.variants[i].counter.id, counter_id);
        assert!(
            p.start_numbering_series(i, "FRESH-".into(), "".into(), 1)
                .is_err()
        );
        p.variants[i].counter.id = crate::model::new_id();
        assert!(p.validate().is_err());
    }

    #[test]
    fn a_plain_copy_can_add_its_first_serial_without_inheriting_a_hold() {
        let mut p = Project::demo();
        let mut copy = p.duplicate(None);
        assert!(
            serde_json::to_value(&copy)
                .unwrap()
                .get("printed_ledger")
                .is_none()
        );
        let numbered = design("{serial}");
        copy.master = numbered.master.clone();
        let id = copy.approve(0).unwrap();
        copy.record_sent(id, 1).unwrap();
        p.master = numbered.master;
        let mut fork = p.duplicate(None);
        assert!(fork.numbering_choice_required(0).unwrap());
        let id = fork.approve(0).unwrap();
        let choice = fork
            .next_range(fork.approvals.last().unwrap(), 1)
            .unwrap_err();
        assert_eq!(
            choice,
            crate::diag!("workflow.approval.reprint_problem.fork")
        );
        assert_eq!(fork.record_sent(id, 1), Err(choice));
    }

    #[test]
    fn v5_default_ceiling_survives_without_a_source_proof() {
        let mut p = legacy_design("{serial}");
        let id = p.approve(0).unwrap();
        p.record_sent(id, 2).unwrap();
        p.record_confirmed(id, 2).unwrap();
        let mut wire = serde_json::to_value(&p).unwrap();
        wire["version"] = 5.into();
        wire["approvals"] = serde_json::json!([]);
        wire["printed_ledger"]
            .as_object_mut()
            .unwrap()
            .remove("counter_high");
        for r in wire["printed_ledger"]["spent"].as_array_mut().unwrap() {
            r.as_object_mut().unwrap().remove("counter_id");
            r["pattern"].as_object_mut().unwrap().remove("namespace");
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("v5.peelwell");
        std::fs::write(&path, serde_json::to_vec(&wire).unwrap()).unwrap();
        let mut p = Project::load(path).unwrap();
        assert_eq!(p.counter_high(0), Some(104));
        numbered_format(&mut p, "ITEM {serial}", "", 1, 1);
        p.approve(0).unwrap();
        assert_eq!(
            p.next_range(&p.approvals[0], 1).unwrap().unwrap().first,
            105
        );
    }

    #[test]
    fn moving_lot_prefix_from_artwork_to_counter_continues_at_four() {
        let mut p = design("LOT-{serial}");
        numbered_format(&mut p, "LOT-{serial}", "", 1, 1);
        let id = p.approve(0).unwrap();
        p.record_sent(id, 3).unwrap();
        p.release_unsuccessful(id, 3).unwrap();
        numbered_format(&mut p, "{serial}", "LOT-", 1, 1);
        let id = p.approve(0).unwrap();
        p.record_sent(id, 1).unwrap();
        assert_eq!(
            p.approvals.last().unwrap().segments[0]
                .serials
                .unwrap()
                .first,
            4
        );
    }

    #[test]
    fn scanned_linear_values_cannot_be_reserved_again_in_text_or_other_codes() {
        let set_code = |p: &mut Project, kind, value: &str| {
            p.master.layers[0].kind = LayerKind::Code {
                code: kind,
                value: value.into(),
                readable: false,
                check: false,
                ecc: Default::default(),
                qr: None,
            };
            p.master.layers[0].width = 420.;
            p.master.layers[0].height = 120.;
        };
        for (kind, template, start, width, scan) in [
            (crate::CodeKind::Codabar, "A{serial}B", 12345, 5, 12345),
            (crate::CodeKind::Ean8, "{serial}", 1234567, 7, 12345670),
        ] {
            let mut p = legacy_design("{serial}");
            numbered_format(&mut p, "{serial}", "", start, width);
            set_code(&mut p, kind, template);
            let id = p.approve(0).unwrap();
            p.record_sent(id, 1).unwrap();
            p.record_confirmed(id, 1).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("codes.peelwell");
            let mut legacy = serde_json::to_value(&p).unwrap();
            legacy["version"] = 4.into();
            legacy.as_object_mut().unwrap().remove("printed_ledger");
            std::fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();
            let mut p = Project::load(&file).unwrap();
            p.approvals.clear();
            numbered_format(&mut p, "{serial}", "", scan, 1);
            p.approve(0).unwrap();
            let result = p.next_range(&p.approvals[0], 1);
            assert!(result.is_err() || result.unwrap().unwrap().first > scan);

            let mut reverse = design("{serial}");
            numbered_format(&mut reverse, "{serial}", "", scan, 1);
            let id = reverse.approve(0).unwrap();
            reverse.record_sent(id, 1).unwrap();
            reverse.record_confirmed(id, 1).unwrap();
            numbered_format(&mut reverse, "{serial}", "", start, width);
            set_code(&mut reverse, kind, template);
            reverse.approve(0).unwrap();
            let result = reverse.next_range(reverse.approvals.last().unwrap(), 1);
            assert!(result.is_err() || result.unwrap().unwrap().first > start);
        }
    }

    #[test]
    fn already_overlapping_legacy_proofs_keep_their_masks_and_advance_together() {
        let mut p = legacy_design("LOT-{serial}");
        numbered_format(&mut p, "LOT-{serial}", "", 1, 1);
        let id = p.approve(0).unwrap();
        p.record_sent(id, 1).unwrap();
        p.record_confirmed(id, 1).unwrap();
        let mut other = legacy_design("{serial}");
        numbered_format(&mut other, "{serial}", "LOT-", 1, 1);
        let id = other.approve(0).unwrap();
        other.record_sent(id, 1).unwrap();
        other.record_confirmed(id, 1).unwrap();
        let mut proof = other.approvals.remove(0);
        proof.id = 2;
        let mask = proof.mask.clone();
        p.approvals.push(proof);
        let mut wire = serde_json::to_value(&p).unwrap();
        wire["version"] = 4.into();
        wire.as_object_mut().unwrap().remove("printed_ledger");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("coinciding.peelwell");
        std::fs::write(&path, serde_json::to_vec(&wire).unwrap()).unwrap();
        let p = Project::load(&path).unwrap();
        assert_eq!(p.approvals[1].mask, mask);
        assert_eq!(p.next_range(&p.approvals[1], 1).unwrap().unwrap().first, 2);
        p.save(&path).unwrap();
        assert_eq!(Project::load(path).unwrap().approvals, p.approvals);
    }

    #[test]
    fn a_legacy_fork_can_count_a_reprint_but_cannot_reserve_another() {
        let mut p = legacy_design("{serial}");
        let id = p.approve(0).unwrap();
        p.record_sent(id, 2).unwrap();
        p.record_confirmed(id, 2).unwrap();
        let pending = p.prepare_reprint(id, 101).unwrap();
        let queued = p.prepare_reprint(id, 104).unwrap();
        p.record_sent(pending, 1).unwrap();
        let mut old = serde_json::to_value(&p).unwrap();
        old["version"] = 4.into();
        old["identity"] =
            serde_json::to_value(crate::Identity::new(Some(crate::model::new_id()))).unwrap();
        old.as_object_mut().unwrap().remove("printed_ledger");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("legacy-copy.peelwell");
        std::fs::write(&file, serde_json::to_vec(&old).unwrap()).unwrap();
        let mut fork = Project::load(file).unwrap();
        fork.record_confirmed(pending, 1).unwrap();
        assert!(
            fork.prepare_reprint(id, 101)
                .unwrap_err()
                .contains("numbering choice")
        );
        assert!(
            fork.prepare_numbered_segment(queued, 1, &Default::default(), false)
                .is_err()
        );
        assert!(
            fork.reserve_prepared_segment(queued, 1, None, Default::default(), None)
                .is_err()
        );
        assert_eq!(fork.approvals.last().unwrap().sent, 0);
    }

    #[test]
    fn orphaned_legacy_counter_requires_the_original_printed_history() {
        let mut source = legacy_design("LOT-{serial}");
        let id = source.approve(0).unwrap();
        source.record_sent(id, 2).unwrap();
        let mask = source.approvals[0].mask.clone();
        let mut wire = serde_json::to_value(&source).unwrap();
        wire["version"] = 4.into();
        wire["identity"] =
            serde_json::to_value(crate::Identity::new(Some(crate::model::new_id()))).unwrap();
        wire["serial_marks"] =
            serde_json::json!([{"prefix":"","suffix":"","padding":1,"last":104}]);
        wire.as_object_mut().unwrap().remove("printed_ledger");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("counter-only.peelwell");
        std::fs::write(&file, serde_json::to_vec(&wire).unwrap()).unwrap();
        let mut copy = Project::load(&file).unwrap();
        assert_eq!(copy.approvals[0].mask, mask);
        copy.release_unsuccessful(id, 2).unwrap();
        assert!(
            copy.start_numbering_series(0, "NEW-".into(), "".into(), 1)
                .unwrap_err()
                .contains("Open the original design")
        );
        let id = copy.approve(0).unwrap();
        let choice = copy
            .next_range(copy.approvals.last().unwrap(), 1)
            .unwrap_err();
        assert_eq!(
            choice,
            crate::diag!("workflow.approval.series_problem.legacy")
        );
        assert_eq!(copy.record_sent(id, 1), Err(choice));

        copy.inherit_reservations(&source).unwrap();
        copy.start_numbering_series(0, "FRESH-".into(), "".into(), 1)
            .unwrap();
        let id = copy.approve(0).unwrap();
        copy.record_sent(id, 1).unwrap();
        assert_eq!(copy.approvals.last().unwrap().sent, 1);
    }

    #[test]
    fn a_clock_field_does_not_expire_the_fork_choice() {
        let mut source = design("{time:%H%M%S} {serial}");
        source.approve(0).unwrap();
        let mut fork = source.duplicate(None);
        // The clock could spell any prefix, so the new series ends in a suffix.
        fork.start_numbering_series(0, "".into(), "-C".into(), 101)
            .unwrap();
        let ctx = Context {
            stamp: "2000-01-02T00:01:02Z".parse().unwrap(),
            number: 101,
        };
        fork.approve_at(0, ctx).unwrap();
        assert_eq!(
            fork.next_range(&fork.approvals[0], 1)
                .unwrap()
                .unwrap()
                .first,
            101
        );
    }

    #[test]
    fn old_segments_migrate_to_their_frozen_printed_patterns() {
        let mut p = legacy_design("LOT-{serial}");
        numbered_format(&mut p, "LOT-{serial}", "", 1, 1);
        let id = p.approve(0).unwrap();
        p.record_sent(id, 1).unwrap();
        let mut wire = serde_json::to_value(p).unwrap();
        wire["version"] = 4.into();
        wire.as_object_mut().unwrap().remove("printed_ledger");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("old.peelwell");
        std::fs::write(&file, serde_json::to_vec(&wire).unwrap()).unwrap();
        let mut old = Project::load(&file).unwrap();
        old.record_confirmed(id, 1).unwrap();
        numbered_format(&mut old, "{serial}", "LOT-", 1, 1);
        let id = old.approve(0).unwrap();
        old.record_sent(id, 1).unwrap();
        assert_eq!(
            old.approvals.last().unwrap().segments[0]
                .serials
                .unwrap()
                .first,
            2
        );
        old.save(&file).unwrap();
        let wire: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(wire["version"], 6);
        assert_eq!(wire["printed_ledger"]["spent"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_run_cannot_alias_a_different_label_in_the_same_run() {
        let mut p = design("{serial}");
        numbered_format(&mut p, "{serial}", "", 1, 1);
        let mut layer = p.master.layers[0].clone();
        layer.kind = LayerKind::text("1{serial}", 24., false, "left");
        layer.y += 60.;
        p.master.layers.push(layer);
        p.approve(0).unwrap();
        assert!(p.next_range(&p.approvals[0], 10).is_ok());
        assert!(
            p.next_range(&p.approvals[0], 11)
                .unwrap_err()
                .contains("11")
        );
    }

    #[test]
    fn numbered_forks_require_a_recorded_decision_for_the_current_pattern_and_start() {
        let mut source = design("LOT-{serial}");
        numbered_format(&mut source, "LOT-{serial}", "", 1, 1);
        let id = source.approve(0).unwrap();
        source.record_sent(id, 2).unwrap();
        source.record_confirmed(id, 2).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut lib = crate::assets::Library::from_dir(Some(dir.path().join("assets")));
        let id = lib.add_template("Stock labels", &source).unwrap();
        let copy_from_template = lib.instantiate(&id).unwrap();
        source.capture_version().unwrap();
        let mut registered = source.clone();
        registered.fork_identity(None);
        for mut fork in [
            source.duplicate(None),
            source.version_copy(0).unwrap(),
            registered,
            copy_from_template,
        ] {
            assert_eq!(fork.inherited_serial_high(), Some(2));
            assert!(fork.numbering_choice_required(0).unwrap());
            let id = fork.approve(0).unwrap();
            assert!(
                fork.record_sent(id, 1)
                    .unwrap_err()
                    .contains("numbering choice")
            );
            assert_eq!(fork.approvals[0].sent, 0);
            // A higher start alone is no choice: only a distinct new series is.
            fork.variants[0].counter.start = 3;
            assert!(fork.numbering_choice_required(0).unwrap());
            numbered_format(&mut fork, "{serial}", "", 3, 1);
            assert!(
                fork.start_numbering_series(0, "LOT-".into(), "".into(), 3)
                    .is_err()
            );
            numbered_format(&mut fork, "LOT-{serial}", "", 3, 1);
            fork.start_numbering_series(0, "COPY-".into(), "".into(), 3)
                .unwrap();
            assert!(!fork.numbering_choice_required(0).unwrap());
            fork.approve(0).unwrap();
            assert_eq!(
                fork.next_range(fork.approvals.last().unwrap(), 1)
                    .unwrap()
                    .unwrap()
                    .first,
                3
            );
            let id = fork.approve(0).unwrap();
            fork.record_sent(id, 1).unwrap();
            fork.record_confirmed(id, 1).unwrap();
            let file = dir
                .path()
                .join(format!("{}.peelwell", crate::model::new_id()));
            fork.save(&file).unwrap();
            let mut fork = Project::load(file).unwrap();
            assert!(!fork.numbering_choice_required(0).unwrap());
            // Moving the copy's labels back onto the original's format blocks it again.
            numbered_format(&mut fork, "{serial}", "LOT-", 1, 1);
            assert!(fork.numbering_choice_required(0).unwrap());
            assert!(
                fork.start_numbering_series(0, "LOT-".into(), "".into(), 1)
                    .is_err()
            );
            fork.start_numbering_series(0, "STOCK-".into(), "".into(), 1)
                .unwrap();
            let id = fork.approve(0).unwrap();
            fork.record_sent(id, 1).unwrap();
            assert_eq!(
                fork.approvals.last().unwrap().segments[0]
                    .serials
                    .unwrap()
                    .first,
                1
            );
            assert!(fork.duplicate(None).numbering_choice_required(0).unwrap());
        }
    }

    #[test]
    fn stale_date_blocks_reservation_and_reapproval_keeps_frozen_dots() {
        let mut p = design("Packed {date:%d %b %Y}");
        let context = Context {
            stamp: "2000-02-29T23:59:00+10:00".parse().unwrap(),
            number: 101,
        };
        let id = p.approve_at(0, context).unwrap();
        let old = p.approvals[0].clone();
        assert!(old.date_blocker().unwrap().contains("29 Feb 2000"));
        assert!(p.is_current(&old));
        assert_eq!(p.record_sent(id, 1), Err(old.date_blocker().unwrap()));
        p.approve(0).unwrap();
        assert_eq!(old, p.approvals[0]);
        assert!(p.approvals[1].date_blocker().is_none());
    }

    #[test]
    fn numbered_dispatch_sends_distinct_images_and_stops_on_uncertain_page() {
        use crate::niimbot::session::{Routine, Session};
        use crate::niimbot::simulated::SimulatedPrinter;
        // Virtual time: the simulated printer's waits pass instantly.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        for interrupt in [None, Some(2)] {
            let mut p = design("{serial:0001}");
            let id = p.approve(0).unwrap();
            p.record_sent(id, 3).unwrap();
            let a = &p.approvals[0];
            let range = a.segments[0].serials.unwrap();
            let t = a.numbered.as_ref().unwrap();
            let job = Job {
                print_mode: Default::default(),
                model: crate::printers::named(a.printer_name()).unwrap(),
                media: a.media(),
                mask: &a.mask,
                copies: 3,
                density: 2,
                offset: Default::default(),
                experimental: false,
            };
            let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
            printer.interrupt_page = interrupt;
            let masks = crate::device::numbered_masks(&job, t, range).unwrap();
            let session = Session::new(&mut printer);
            let result = runtime.block_on(crate::device::print_transfers(
                &job,
                None,
                Some(&masks),
                None,
                None,
                move || std::future::ready(Ok(session)),
            ));
            let pages = printer.pages;
            assert_eq!(pages.len(), interrupt.unwrap_or(3));
            for (i, received) in pages.iter().enumerate() {
                let mask = t.mask(range.at(i as u32).unwrap()).unwrap();
                let image = Job {
                    mask: &mask,
                    copies: 1,
                    ..job
                }
                .image()
                .unwrap();
                for y in 0..image.height {
                    for x in 0..image.width {
                        let ink = received.rows[y as usize]
                            .get(x as usize / 8)
                            .is_some_and(|byte| byte & (0x80 >> (x % 8)) != 0);
                        assert_eq!(ink, image.ink(x, y), "page {i}, dot ({x},{y})");
                    }
                }
            }
            assert_ne!(pages[0], pages[1]);
            if interrupt.is_some() {
                assert!(result.unwrap_err().uncertain);
                let outstanding = p.check_numbered_balance(&p.approvals[0]).unwrap_err();
                assert_eq!(p.record_sent(id, 1), Err(outstanding));
                p.record_confirmed(id, 1).unwrap();
                p.release_unsuccessful(id, 2).unwrap();
                assert_eq!(
                    p.next_range(&p.approvals[0], 1).unwrap().unwrap().first,
                    110
                );
            } else {
                result.unwrap();
            }
        }
    }

    #[test]
    fn a_serial_in_a_table_cell_keeps_its_approved_slots() {
        let mut p = design("unused");
        let mut table = crate::tables::Table::new(2, 2).unwrap();
        table.header = true;
        table.cells[0][0].text = "Jar".into();
        table.cells[0][1].text = "{name}".into();
        table.cells[1][0].text = "Lot".into();
        table.cells[1][1].text = "JAR-{serial:0001}".into();
        table.cells[1][1].style.wrap = Some(crate::Wrap::Shrink);
        let layer = &mut p.master.layers[0];
        layer.height = 120.;
        layer.kind = LayerKind::Table { table };
        p.approve(0).unwrap();
        let proof = p.approvals[0].clone();
        let template = proof.numbered.as_ref().unwrap();
        let Some(crate::raster::FrozenLayer::Table(cells)) =
            template.layout.as_ref().unwrap().get(&0)
        else {
            panic!("the table's numbered cell wasn't frozen")
        };
        // Row 1, column 1 of a two-column table.
        assert!(matches!(
            cells.get(&3),
            Some(crate::raster::FrozenLayer::Text(_))
        ));
        assert_eq!(cells.len(), 1);
        let next = template.mask(104).unwrap();
        assert_ne!(next, proof.mask);
        // The header row and the label column keep their approved dots.
        for y in 0..60 {
            for x in 0..proof.mask.width {
                assert_eq!(next.ink(x, y), proof.mask.ink(x, y), "{x},{y}");
            }
        }
        // Editing the table afterwards leaves the frozen proof alone.
        if let LayerKind::Table { table } = &mut p.master.layers[0].kind {
            table.cells[1][0].text = "Batch".into();
        }
        assert_eq!(
            p.approvals[0].numbered.as_ref().unwrap().mask(104).unwrap(),
            next
        );
        // The serial format is read from the cell, so a run reserves and checks it.
        let range = p.next_range(&p.approvals[0], 2).unwrap().unwrap();
        assert_eq!(range.first, 101);
        // A serial in a cell with fallback shaping can't be frozen, as in a text layer.
        let mut rich = design("unused");
        let mut table = crate::tables::Table::new(1, 1).unwrap();
        table.cells[0][0].text = "Партия {serial}".into();
        rich.master.layers[0].kind = LayerKind::Table { table };
        let error = rich.approve(0).unwrap_err();
        assert!(
            error.contains("row 1, column 1") && error.contains("a cell of its own"),
            "{error}"
        );
    }

    #[test]
    fn serial_growth_keeps_the_approved_lines_and_size() {
        for start in [9, 99, 9999] {
            for wrap in [crate::Wrap::Shrink, crate::Wrap::Wrap, crate::Wrap::Fit] {
                let mut p = design("Fixed heading\nLot {serial}");
                p.variants[0].counter.start = start;
                let layer = &mut p.master.layers[0];
                layer.height = 100.;
                if let LayerKind::Text {
                    wrap: mode, align, ..
                } = &mut layer.kind
                {
                    *mode = wrap;
                    *align = "center".into();
                }
                p.approve(0).unwrap();
                let proof = &p.approvals[0];
                let template = proof.numbered.as_ref().unwrap();
                let next = template.mask(start + 1).unwrap();
                assert_ne!(next, proof.mask);
                let Some(crate::raster::FrozenLayer::Text(_)) =
                    template.layout.as_ref().unwrap().get(&0)
                else {
                    panic!("missing approved type size and slots")
                };
                // The heading keeps its complete first line. The literal prefix keeps its dots,
                // even though centering the longer number again would shift it left.
                let rows = template.layout.as_ref().unwrap();
                let data = serde_json::to_value(rows).unwrap();
                let x = data["0"]["Text"]["slots"][0]["pen"].as_f64().unwrap() as u32 + 10;
                for y in 0..next.height {
                    for col in 0..next.width {
                        if y < 58 || col < x {
                            assert_eq!(
                                next.ink(col, y),
                                proof.mask.ink(col, y),
                                "{start} {wrap:?} {col},{y}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn serial_growth_cannot_reflow_suffix_or_resize_a_qr() {
        use crate::niimbot::session::{Routine, Session};
        use crate::niimbot::simulated::SimulatedPrinter;
        // Virtual time: the simulated printer's waits pass instantly.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        for qr in [false, true] {
            let mut p = design("{serial}kg");
            p.variants[0].counter.start = 9;
            p.variants[0].counter.step = 1;
            if qr {
                p.master.layers[0].kind =
                    LayerKind::code("abcdefghijklm{serial}", crate::CodeKind::Qr);
                p.master.layers[0].width = 128.;
                p.master.layers[0].height = 128.;
            }
            p.approve(0).unwrap();
            let a = &p.approvals[0];
            let t = a.numbered.as_ref().unwrap();
            assert_eq!(t.mask(9).unwrap(), a.mask);
            let range = p.next_range(a, 2).unwrap().unwrap();
            let job = Job {
                print_mode: Default::default(),
                model: crate::printers::named(a.printer_name()).unwrap(),
                media: a.media(),
                mask: &a.mask,
                copies: 2,
                density: 2,
                offset: Default::default(),
                experimental: false,
            };
            let mut printer = SimulatedPrinter::new("M3", Routine::SelfDescribed);
            let session = Session::new(&mut printer);
            let error = crate::device::numbered_masks(&job, t, range)
                .map_err(crate::device::LinkError::from)
                .map_err(crate::device::PrintFailure::from)
                .and_then(|pages| {
                    runtime.block_on(crate::device::print_transfers(
                        &job,
                        None,
                        Some(&pages),
                        None,
                        None,
                        move || std::future::ready(Ok(session)),
                    ))
                })
                .unwrap_err();
            assert!(!error.uncertain);
            assert!(error.detail.contains("Serial 10"), "{error}");
            assert!(
                error
                    .detail
                    .contains(if qr { "QR version" } else { "overflows" }),
                "{error}"
            );
            assert!(printer.pages.is_empty());
            assert!(printer.log.iter().all(|f| f.op != 0x01));
            let dir = tempfile::tempdir().unwrap();
            assert!(virtual_run(&job, dir.path(), "test", Some((t, range))).is_err());
            assert!(dir.path().read_dir().unwrap().next().is_none());
            let before = p.clone();
            assert!(p.record_sent(a.id, 2).unwrap_err().contains("Serial 10"));
            assert_eq!(p, before);
        }
    }

    #[test]
    fn only_the_checked_range_and_settings_can_be_reserved() {
        let mut p = design("{serial}");
        let id = p.approve(0).unwrap();
        let settings = crate::profiles::AppliedProfile {
            density: 2,
            ..Default::default()
        };
        let pages = p
            .prepare_numbered_segment(id, 1, &settings, false)
            .unwrap()
            .unwrap();
        assert!(
            p.reserve_prepared_segment(id, 2, None, settings.clone(), Some(&pages))
                .is_err()
        );
        let mut changed = settings.clone();
        changed.offset.x = 1;
        assert!(
            p.reserve_prepared_segment(id, 1, None, changed, Some(&pages))
                .is_err()
        );
        assert!(p.approvals[0].segments.is_empty());
        p.reserve_prepared_segment(id, 1, None, settings.clone(), Some(&pages))
            .unwrap();
        p.record_confirmed(id, 1).unwrap();
        assert!(
            p.reserve_prepared_segment(id, 1, None, settings, Some(&pages))
                .is_err()
        );
        assert_eq!(p.approvals[0].segments.len(), 1);
    }

    #[test]
    fn legacy_numbered_proofs_keep_their_dots_and_require_a_new_layout() {
        let mut p = legacy_design("{serial}");
        let id = p.approve(0).unwrap();
        p.record_sent(id, 2).unwrap();
        p.record_confirmed(id, 2).unwrap();
        let repeat = p.prepare_reprint(id, 101).unwrap();
        p.record_sent(repeat, 1).unwrap();
        let frozen_repeat = p.approvals[1].mask.clone();
        let mask = p.approvals[0].mask.clone();
        let mut wire = serde_json::to_value(&p).unwrap();
        assert_eq!(wire["version"], 6);
        wire.as_object_mut().unwrap().remove("printed_ledger");
        wire["version"] = 3.into();
        wire["approvals"][0]["numbered"]
            .as_object_mut()
            .unwrap()
            .remove("layout");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("legacy.peelwell");
        std::fs::write(&file, serde_json::to_vec(&wire).unwrap()).unwrap();
        let mut old = Project::load(&file).unwrap();
        assert_eq!(old.approvals[1].mask, frozen_repeat);
        old.record_confirmed(repeat, 1).unwrap();
        old.save(&file).unwrap();
        let mut old = Project::load(&file).unwrap();
        assert!(
            old.record_sent(id, 1)
                .unwrap_err()
                .contains("Approve it again")
        );
        assert_eq!(old.approvals[1].confirmed, 1);
        assert_eq!(old.approvals[0].mask, mask);
        assert!(
            old.approvals[0]
                .numbered
                .as_ref()
                .unwrap()
                .mask(103)
                .unwrap_err()
                .contains("Approve it again")
        );
    }

    #[test]
    fn virtual_numbered_run_writes_each_mask_without_spending_numbers() {
        let mut p = design("JAR-{serial:0001}");
        p.approve(0).unwrap();
        let a = &p.approvals[0];
        let t = a.numbered.as_ref().unwrap();
        let job = Job {
            print_mode: Default::default(),
            model: crate::printers::named(a.printer_name()).unwrap(),
            media: a.media(),
            mask: &a.mask,
            copies: 3,
            density: 2,
            offset: Default::default(),
            experimental: false,
        };
        let dir = tempfile::tempdir().unwrap();
        let range = p.next_range(a, 3).unwrap().unwrap();
        let files = virtual_run(&job, dir.path(), "Jars", Some((t, range))).unwrap();
        assert_eq!(files.len(), 3);
        for (i, path) in files.iter().enumerate() {
            let number = range.at(i as u32).unwrap();
            let expected = dir.path().join("expected.png");
            Job {
                mask: &t.mask(number).unwrap(),
                copies: 1,
                ..job
            }
            .image()
            .unwrap()
            .save_png(&expected)
            .unwrap();
            assert_eq!(
                std::fs::read(path).unwrap(),
                std::fs::read(expected).unwrap()
            );
        }
        assert_ne!(
            std::fs::read(&files[0]).unwrap(),
            std::fs::read(&files[1]).unwrap()
        );
        // A long name is shortened; each file keeps its whole serial.
        let long = "Pantry jars for the long shelf by the window ".repeat(3);
        let named = tempfile::tempdir().unwrap();
        let files = virtual_run(&job, named.path(), &long, Some((t, range))).unwrap();
        for (i, path) in files.iter().enumerate() {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with("Pantry_jars"), "{name}");
            assert!(
                name.contains(&format!("-{}-", range.at(i as u32).unwrap())),
                "{name} lost its serial"
            );
        }
        assert_eq!(p.next_range(a, 3).unwrap(), Some(range));
    }

    fn print(p: &mut Project, index: usize, copies: u32) -> SerialRange {
        let id = p.approve(index).unwrap();
        p.record_sent(id, copies).unwrap();
        p.record_confirmed(id, copies).unwrap();
        p.approvals.last().unwrap().segments[0].serials.unwrap()
    }

    fn next_first(p: &mut Project, index: usize) -> u64 {
        p.approve(index).unwrap();
        p.next_range(p.approvals.last().unwrap(), 1)
            .unwrap()
            .unwrap()
            .first
    }

    fn reopen(p: &Project) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("reopened.peelwell");
        p.save(&file).unwrap();
        Project::load(file).unwrap()
    }

    #[test]
    fn editing_the_text_around_a_serial_never_restarts_its_counter() {
        for edit in [
            "No. {serial}",
            "{serial}",
            "S/N {serial} ",
            "Serial {serial:0001}",
            "{date:%Y} {serial}",
            "{name} #{serial}",
        ] {
            let mut p = design("S/N {serial}");
            numbered_format(&mut p, "S/N {serial}", "LOT-", 1, 1);
            assert_eq!(print(&mut p, 0, 3).first, 1);
            let mut p = reopen(&p);
            numbered_format(&mut p, edit, "LOT-", 1, 1);
            assert_eq!(next_first(&mut p, 0), 4, "{edit}");
            // Clearing or moving the counter's own prefix keeps the mark too.
            numbered_format(&mut p, &format!("LOT-{edit}"), "", 1, 1);
            assert_eq!(next_first(&mut p, 0), 4, "{edit}");
        }
    }

    #[test]
    fn a_lower_start_on_the_counter_is_ignored_until_a_new_series_starts() {
        let mut p = design("LOT-{serial}");
        numbered_format(&mut p, "LOT-{serial}", "", 1, 1);
        print(&mut p, 0, 3);
        p.variants[0].counter.start = 1;
        assert_eq!(next_first(&mut p, 0), 4);
        p.variants[0].counter.start = 50;
        assert_eq!(next_first(&mut p, 0), 50);
        p.start_numbering_series(0, "B-".into(), "".into(), 1)
            .unwrap();
        let mut p = reopen(&p);
        assert_eq!(next_first(&mut p, 0), 1);
        assert_eq!(p.variants[0].counter.prefix, "B-");
    }

    #[test]
    fn every_variant_and_layer_on_one_counter_draws_from_its_mark() {
        let mut p = design("{name} #{serial}");
        numbered_format(&mut p, "{name} #{serial}", "", 1, 1);
        let mut qr = p.master.layers[0].clone();
        qr.kind = LayerKind::code("{serial}", crate::CodeKind::Qr);
        qr.y = 60.;
        qr.width = 120.;
        qr.height = 120.;
        p.master.layers.push(qr);
        assert_eq!(print(&mut p, 0, 3), SerialRange { first: 1, step: 1 });
        // Other rows share the counter, whatever their name renders as.
        assert_eq!(print(&mut p, 1, 2).first, 4);
        let copy = p.duplicate_variant(0).unwrap();
        assert_eq!(next_first(&mut p, copy), 6);
        assert_eq!(reopen(&p).counter_high(0), Some(5));
    }

    #[test]
    fn invisible_whitespace_neither_restarts_nor_distinguishes_a_series() {
        let mut p = design("LOT-{serial}");
        numbered_format(&mut p, "LOT-{serial}", "", 1, 1);
        print(&mut p, 0, 3);
        for spaced in ["LOT-{serial} ", " LOT-{serial}", "LOT- {serial}"] {
            numbered_format(&mut p, spaced, "", 1, 1);
            assert_eq!(next_first(&mut p, 0), 4, "{spaced:?}");
        }
        for (prefix, suffix) in [(" ", ""), ("", "\u{a0}"), ("\u{200b}", "\u{3000}")] {
            assert!(
                p.start_numbering_series(0, prefix.into(), suffix.into(), 1)
                    .unwrap_err()
                    .contains("visible")
            );
        }
        // A visible affix that spells the old text again is not distinct either.
        numbered_format(&mut p, "{serial} ", "", 1, 1);
        assert!(
            p.start_numbering_series(0, "LOT-".into(), "".into(), 1)
                .unwrap_err()
                .contains("distinct")
        );
        let mut copy = p.duplicate(None);
        numbered_format(&mut copy, "LOT-{serial}", "", 1, 1);
        for (prefix, suffix) in [(" ", ""), ("", " ")] {
            assert!(
                copy.start_numbering_series(0, prefix.into(), suffix.into(), 1)
                    .is_err()
            );
        }
        numbered_format(&mut copy, "{serial}", "", 1, 1);
        assert!(
            copy.start_numbering_series(0, " LOT- ".into(), "".into(), 1)
                .unwrap_err()
                .contains("distinct")
        );
        assert!(copy.numbering_choice_required(0).unwrap());
    }

    #[test]
    fn a_date_in_the_artwork_cannot_make_a_new_series_look_distinct() {
        let fixture_stamp = chrono::Local::now().fixed_offset();
        let year = fixture_stamp.format("%Y").to_string();
        let mut source = design("{serial}");
        let printed = format!("{year}-{{serial}}");
        numbered_format(&mut source, &printed, "", 1, 1);
        print(&mut source, 0, 3);
        for (artwork, prefix, suffix) in [
            ("{date:%Y}{serial}", "-", ""),
            ("{date:%Y}-{serial}", "", "\u{200b}"),
            ("{date}{serial}", "-", ""),
            ("{time:%H%M}{serial}", "-", ""),
        ] {
            for mut file in [source.clone(), source.duplicate(None)] {
                numbered_format(&mut file, artwork, "", 1, 1);
                assert!(
                    file.start_numbering_series(0, prefix.into(), suffix.into(), 1)
                        .is_err(),
                    "{artwork} {prefix:?}"
                );
            }
        }
        let mut copy = source.duplicate(None);
        numbered_format(&mut copy, "{date:%Y}-{serial}", "", 1, 1);
        copy.start_numbering_series(0, "B".into(), "".into(), 1)
            .unwrap();
        let mut copy = reopen(&copy);
        // Taking the distinguishing prefix away again, or spelling it with a date,
        // blocks the new series until another choice is made.
        let mut undone = copy.clone();
        undone.variants[0].counter.prefix.clear();
        let id = undone.approve(0).unwrap();
        assert!(undone.numbering_choice_required(0).unwrap());
        let choice = undone.next_range(&undone.approvals[0], 1).unwrap_err();
        assert_eq!(
            choice,
            crate::diag!("workflow.approval.reprint_problem.fork")
        );
        assert_eq!(undone.record_sent(id, 1), Err(choice));
        numbered_format(&mut undone, "{date:%Y}{serial}", "-", 1, 1);
        undone.variants[0].counter.id = copy.variants[0].counter.id.clone();
        assert!(undone.numbering_choice_required(0).unwrap());
        let range = print(&mut copy, 0, 1);
        assert_eq!(range.first, 1);
        let label = crate::fields::resolve(
            "{date:%Y}-{serial}",
            &copy.variants[0],
            &Context {
                stamp: fixture_stamp,
                number: range.first,
            },
        )
        .unwrap();
        assert_eq!(label, format!("{year}-B1"));
        // The source keeps counting its own numbers.
        assert_eq!(next_first(&mut source, 0), 4);
    }

    #[test]
    fn copies_without_a_serial_or_numbering_history_stay_plain() {
        let mut dated = design("Packed {date}");
        dated.master.renderer = crate::RendererRevision::Original;
        dated.variants[0].counter.prefix = "JAR-".into();
        for source in [Project::original_demo(), dated] {
            let copy = source.duplicate(None);
            assert!(copy.printed_ledger.is_empty());
            assert!(!copy.numbering_choice_required(0).unwrap());
            let wire = serde_json::to_value(&copy).unwrap();
            assert!(wire.get("printed_ledger").is_none());
            assert!(wire["version"].as_u64().unwrap() < 5);
            let reopened = reopen(&copy);
            assert!(reopened.printed_ledger.is_empty());
        }
        // Serial artwork with no prints yet still needs a choice in the copy.
        let serial = design("{serial}");
        assert!(serial.duplicate(None).numbering_choice_required(0).unwrap());
    }

    #[test]
    fn copies_inherit_every_counter_mark_and_need_a_choice_to_reserve() {
        let mut source = design("LOT-{serial}");
        numbered_format(&mut source, "LOT-{serial}", "", 1, 1);
        print(&mut source, 0, 3);
        source
            .start_numbering_series(1, "B-".into(), "".into(), 10)
            .unwrap();
        print(&mut source, 1, 2);
        let mut copy = reopen(&source.duplicate(None));
        assert_eq!(copy.counter_high(0), Some(3));
        assert_eq!(copy.counter_high(1), Some(11));
        for index in [0, 1] {
            assert!(copy.numbering_choice_required(index).unwrap());
            let id = copy.approve(index).unwrap();
            assert!(
                copy.record_sent(id, 1)
                    .unwrap_err()
                    .contains("numbering choice")
            );
        }
        copy.variants[1].counter.start = 20;
        assert!(copy.numbering_choice_required(1).unwrap());
        copy.start_numbering_series(1, "C-".into(), "".into(), 1)
            .unwrap();
        assert_eq!(next_first(&mut copy, 1), 1);
        assert!(copy.numbering_choice_required(0).unwrap());
    }

    /// The original never sees a copy's runs, so a copy that continued its counter
    /// would print the same serials as the original's next run.
    #[test]
    fn a_copy_can_never_continue_the_originals_counter() {
        for printed in [3, 0] {
            let mut original = design("LOT-{serial}");
            numbered_format(&mut original, "LOT-{serial}", "", 1, 1);
            if printed > 0 {
                assert_eq!(print(&mut original, 0, printed).first, 1);
            }
            let mut copy = reopen(&original.duplicate(None));
            assert!(copy.numbering_choice_required(0).unwrap(), "{printed}");
            // Neither a start above the mark nor the original's own start lets it reserve.
            for start in [printed as u64 + 1, 1] {
                copy.variants[0].counter.start = start;
                let id = copy.approve(0).unwrap();
                let choice = copy
                    .next_range(copy.approvals.last().unwrap(), 1)
                    .unwrap_err();
                assert_eq!(
                    choice,
                    crate::diag!("workflow.approval.reprint_problem.fork")
                );
                assert_eq!(copy.record_sent(id, 1), Err(choice));
                assert_eq!(copy.approvals.last().unwrap().sent, 0);
            }
            // Its own format can't be reused either: the new series must look different.
            for (prefix, suffix) in [(" ", ""), ("", " ")] {
                assert_eq!(
                    copy.start_numbering_series(0, prefix.into(), suffix.into(), 1),
                    Err(crate::diag!("workflow.approval.series_problem.visible").into())
                );
            }
            let mut moved = copy.clone();
            numbered_format(&mut moved, "{serial}", "", 1, 1);
            assert_eq!(
                moved.start_numbering_series(0, "LOT-".into(), "".into(), 1),
                Err(crate::diag!("workflow.approval.series_problem.overlap").into())
            );
            copy.start_numbering_series(0, "COPY-".into(), "".into(), 1)
                .unwrap();
            let mut copy = reopen(&copy);
            let first = print(&mut copy, 0, 3).first;
            let next = next_first(&mut original, 0);
            assert_eq!(next, printed as u64 + 1);
            let shown = |p: &Project, n: u64| {
                crate::fields::resolve(
                    "LOT-{serial}",
                    &p.variants[0],
                    &Context {
                        stamp: chrono::Local::now().fixed_offset(),
                        number: n,
                    },
                )
                .unwrap()
            };
            for n in first..first + 3 {
                assert_ne!(shown(&copy, n), shown(&original, next), "{printed}");
            }
        }
    }

    #[test]
    fn a_recorded_continue_still_opens_but_needs_a_new_series() {
        let mut original = legacy_design("LOT-{serial}");
        numbered_format(&mut original, "LOT-{serial}", "", 1, 1);
        print(&mut original, 0, 3);
        let copy = original.duplicate(None);
        let mut wire = serde_json::to_value(&copy).unwrap();
        wire["version"] = 6.into();
        wire["printed_ledger"]["fork"]["choices"] = serde_json::json!([{
            "counter_id": "default", "choice": "continue", "start": 4, "patterns": []
        }]);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("continued.peelwell");
        std::fs::write(&file, serde_json::to_vec(&wire).unwrap()).unwrap();
        let mut copy = Project::load(&file).unwrap();
        assert!(copy.numbering_choice_required(0).unwrap());
        let id = copy.approve(0).unwrap();
        let choice = copy
            .next_range(copy.approvals.last().unwrap(), 1)
            .unwrap_err();
        assert_eq!(
            choice,
            crate::diag!("workflow.approval.reprint_problem.fork")
        );
        assert_eq!(copy.record_sent(id, 1), Err(choice));
        copy.start_numbering_series(0, "COPY-".into(), "".into(), 1)
            .unwrap();
        assert_eq!(next_first(&mut copy, 0), 1);
        // A file from before counter identities loses its continue the same way.
        wire["version"] = 5.into();
        std::fs::write(&file, serde_json::to_vec(&wire).unwrap()).unwrap();
        assert!(
            Project::load(&file)
                .unwrap()
                .numbering_choice_required(0)
                .unwrap()
        );
    }
}
