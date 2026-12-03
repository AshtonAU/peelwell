//! How many labels an approval covers can change without approving its dots again: a new
//! order quantity for exactly the same frozen proof, or extra copies added to its row. The
//! dots, the print mode and every count already printed stay as they are.
use super::{Approval, ApprovalOrigin, Project};
use serde::{Deserialize, Serialize};

/// One change to an approval's quantity after it was approved, oldest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantityChange {
    pub at: chrono::DateTime<chrono::Utc>,
    pub from: u32,
    pub to: u32,
    /// Extra copies beyond the order, rather than a new order quantity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extra: bool,
    /// Copies that replace misprinted labels, rather than a new order quantity or extras.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replacement: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<ApprovalOrigin>,
}

/// Why an approval's quantity changed after it was approved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Order,
    Extra,
    Replacement,
}

/// More changes than anyone makes by hand; the bound keeps a damaged file from growing.
pub(super) const MAX_CHANGES: usize = 1024;

impl Approval {
    /// Extra copies added to this run after it was approved.
    pub fn extras(&self) -> u32 {
        self.changes
            .iter()
            .filter(|c| c.extra)
            .fold(0u32, |sum, c| {
                sum.saturating_add(c.to.saturating_sub(c.from))
            })
    }

    /// Copies added to replace misprinted labels, test labels included.
    pub fn replaced(&self) -> u32 {
        self.changes
            .iter()
            .filter(|c| c.replacement)
            .fold(0u32, |sum, c| {
                sum.saturating_add(c.to.saturating_sub(c.from))
            })
    }

    /// The labels the order asked for: the quantity without its extras and replacements.
    pub fn ordered(&self) -> u32 {
        self.quantity
            .saturating_sub(self.extras())
            .saturating_sub(self.replaced())
    }

    /// The variant quantity this proof describes. A proof that continues a run in another
    /// mode covers only the rest of it, and keeps the whole run's quantity separately.
    pub(crate) fn order_quantity(&self) -> u32 {
        self.variant_quantity.unwrap_or_else(|| self.ordered())
    }

    /// The fewest labels this run can be changed to: everything already sent to a printer,
    /// and every roll segment it has reserved.
    pub fn least_quantity(&self) -> u32 {
        self.segments
            .iter()
            .map(|s| s.reserved)
            .fold(self.sent, u32::max)
            .max(1)
    }

    pub(super) fn validate_changes(&self) -> Result<(), String> {
        let invalid = || -> String { super::INVALID_TOTALS.into() };
        if self.changes.len() > MAX_CHANGES {
            return Err(invalid());
        }
        let mut previous: Option<u32> = None;
        for change in &self.changes {
            if !crate::units::QUANTITY.contains(&change.from)
                || !crate::units::QUANTITY.contains(&change.to)
                || change.from == change.to
                || ((change.extra || change.replacement) && change.to < change.from)
                || (change.extra && change.replacement)
                || previous.is_some_and(|to| to != change.from)
            {
                return Err(invalid());
            }
            previous = Some(change.to);
        }
        if previous.is_some_and(|to| to != self.quantity)
            || u64::from(self.extras()) + u64::from(self.replaced()) >= u64::from(self.quantity)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn record_change(&mut self, to: u32, change: Change, by: ApprovalOrigin) {
        self.changes.push(QuantityChange {
            at: chrono::Utc::now(),
            from: self.quantity,
            to,
            extra: change == Change::Extra,
            replacement: change == Change::Replacement,
            by: Some(by),
        });
        self.quantity = to;
    }
}

/// Why an in-place change can't go ahead, in English for the library's callers.
fn below_printed(proof: &Approval) -> String {
    format!(
        "{} labels of approval #{} are already printed or reserved. Enter at least {}.",
        proof.least_quantity(),
        proof.id,
        proof.least_quantity()
    )
}

impl Project {
    /// When `candidate` freezes exactly the dots, finish and print mode of variant `index`'s
    /// latest approval and differs only in its quantity, changes that approval's quantity in
    /// place and returns its number. The run must be unprinted or partly printed, with every
    /// sent label counted. `None` means the proof differs and is approved anew.
    pub(super) fn requantify(
        &mut self,
        index: usize,
        candidate: &Approval,
        by: ApprovalOrigin,
    ) -> Result<Option<u64>, String> {
        let Some(id) = self.latest_approval(index).map(|a| a.id) else {
            return Ok(None);
        };
        let whole = candidate.order_quantity();
        let proof = self.approval_mut(id)?;
        if !proof.same_frozen_proof(candidate)
            || proof.reprint.is_some()
            || proof.extra_of.is_some()
            || proof.confirmed >= proof.quantity
            || proof.sent != proof.confirmed
            || proof.order_quantity() == whole
        {
            return Ok(None);
        }
        let quantity =
            i64::from(proof.quantity) + i64::from(whole) - i64::from(proof.order_quantity());
        let quantity = u32::try_from(quantity)
            .ok()
            .filter(|q| crate::units::QUANTITY.contains(q))
            .ok_or_else(|| below_printed(proof))?;
        if quantity < proof.least_quantity() {
            return Err(below_printed(proof));
        }
        if proof.variant_quantity.is_some() {
            proof.variant_quantity = Some(whole);
        }
        proof.record_change(quantity, Change::Order, by);
        Ok(Some(id))
    }

    /// Adds `copies` extra labels to the row of current original proof `original`, as a
    /// recorded addition. Its frozen dots and counts stay as they are.
    pub(super) fn add_extras(
        &mut self,
        original: u64,
        copies: u32,
        by: ApprovalOrigin,
    ) -> Result<u64, String> {
        let proof = self.approval_mut(original)?;
        let quantity = proof
            .quantity
            .checked_add(copies)
            .filter(|q| crate::units::QUANTITY.contains(q))
            .ok_or("Choose a valid extra copy count.")?;
        proof.record_change(quantity, Change::Extra, by);
        Ok(original)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printed(project: &mut Project, id: u64, count: u32) {
        project.record_sent(id, count).unwrap();
        project.record_confirmed(id, count).unwrap();
    }

    #[test]
    fn a_new_quantity_for_the_same_dots_changes_the_approval_in_place() {
        let mut p = Project::demo();
        p.variants[0].quantity = 100;
        let id = p.approve(0).unwrap();
        printed(&mut p, id, 40);
        let frozen = p.approvals[0].clone();
        p.variants[0].quantity = 120;
        assert!(!p.is_current(&p.approvals[0]));
        assert_eq!(p.approve(0).unwrap(), id);
        assert_eq!(p.approvals.len(), 1);
        let a = &p.approvals[0];
        assert!(p.is_current(a));
        assert_eq!((a.quantity, a.sent, a.confirmed), (120, 40, 40));
        // The frozen dots and the printed record are the same ones.
        assert_eq!(a.mask, frozen.mask);
        assert_eq!(a.segments, frozen.segments);
        assert_eq!(a.approved_at, frozen.approved_at);
        assert!(a.same_frozen_proof(&frozen));
        assert_eq!(a.changes.len(), 1);
        assert_eq!((a.changes[0].from, a.changes[0].to), (100, 120));
        assert!(!a.changes[0].extra);
        p.validate().unwrap();

        // Down to what's printed, never below it.
        p.variants[0].quantity = 39;
        let refused = p.approve(0).unwrap_err();
        assert!(refused.contains("40 labels"), "{refused}");
        assert_eq!(p.approvals[0].quantity, 120);
        p.variants[0].quantity = 40;
        assert_eq!(p.approve(0).unwrap(), id);
        assert_eq!(p.approvals[0].quantity, 40);
        p.validate().unwrap();
    }

    #[test]
    fn changed_dots_finished_runs_and_uncounted_labels_still_approve_anew() {
        let mut p = Project::demo();
        let id = p.approve(0).unwrap();
        p.variants[0].quantity += 5;
        p.variants[0].detail = "Another lot".into();
        assert_ne!(p.approve(0).unwrap(), id);

        let mut p = Project::demo();
        let id = p.approve(0).unwrap();
        p.record_sent(id, 1).unwrap();
        p.variants[0].quantity += 5;
        assert_ne!(
            p.approve(0).unwrap(),
            id,
            "a sent label waits for its count"
        );

        let mut p = Project::demo();
        let id = p.approve(0).unwrap();
        let all = p.approvals[0].quantity;
        printed(&mut p, id, all);
        p.variants[0].quantity += 5;
        assert_ne!(
            p.approve(0).unwrap(),
            id,
            "a finished run is repeated, not reopened"
        );
    }

    #[test]
    fn extras_add_to_the_row_and_stay_distinguishable() {
        let mut p = Project::demo();
        p.variants[0].quantity = 10;
        let id = p.approve(0).unwrap();
        printed(&mut p, id, 10);
        let frozen = p.approvals[0].clone();
        assert_eq!(p.extra_run(id, 2, false).unwrap(), id);
        assert_eq!(p.extra_run(id, 1, false).unwrap(), id);
        assert_eq!(p.approvals.len(), 1);
        let a = &p.approvals[0];
        assert_eq!((a.quantity, a.ordered(), a.extras()), (13, 10, 3));
        assert_eq!(a.remaining(), 3);
        assert_eq!(a.mask, frozen.mask);
        assert_eq!((a.sent, a.confirmed), (10, 10));
        assert!(p.is_current(a), "extras don't supersede the order quantity");
        p.validate().unwrap();

        // A later order change keeps the extras on top.
        printed(&mut p, id, 1);
        p.variants[0].quantity = 12;
        assert_eq!(p.approve(0).unwrap(), id);
        let a = &p.approvals[0];
        assert_eq!((a.quantity, a.ordered(), a.extras()), (15, 12, 3));
        p.validate().unwrap();

        let saved: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(saved.approvals[0].changes, p.approvals[0].changes);
    }

    #[test]
    fn damaged_quantity_records_are_refused() {
        let mut p = Project::demo();
        let id = p.approve(0).unwrap();
        p.extra_run(id, 2, false).unwrap();
        p.validate().unwrap();
        let mut broken = p.clone();
        broken.approvals[0].quantity += 1;
        assert!(broken.validate().is_err());
        let mut broken = p.clone();
        broken.approvals[0].changes[0].to = broken.approvals[0].changes[0].from;
        assert!(broken.validate().is_err());
        let mut broken = p;
        let mut gap = broken.approvals[0].changes[0].clone();
        gap.from += 1;
        gap.to += 2;
        broken.approvals[0].quantity = gap.to;
        broken.approvals[0].changes.push(gap);
        assert!(
            broken.validate().is_err(),
            "each change starts where the last ended"
        );
    }
}
