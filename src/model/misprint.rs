//! Labels that printed but can't be used: a test label printed after loading a new roll, or
//! labels the owner found crooked. They stay counted as printed, so a confirmed count never
//! falls. Each is recorded here as a misprint, and replacements add that many copies to the
//! same approval's quantity, printed from the same frozen dots.
use super::quantity::{Change, MAX_CHANGES};
use super::{Approval, ApprovalOrigin, Project};
use serde::{Deserialize, Serialize};

/// Printed labels of an approval that can't be used, recorded at one time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Misprint {
    pub at: chrono::DateTime<chrono::Utc>,
    pub count: u32,
    /// One test label printed after a roll change. Its replacement was added with it, so the
    /// labels still to print stayed the same.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
}

/// More records than anyone makes by hand; the bound keeps a damaged file from growing.
const MAX_MISPRINTS: usize = 1024;

impl Approval {
    /// Printed labels recorded as misprints, test labels included.
    pub fn misprinted(&self) -> u32 {
        self.misprints
            .iter()
            .fold(0u32, |sum, m| sum.saturating_add(m.count))
    }

    /// Test labels printed after roll changes.
    pub fn test_labels(&self) -> u32 {
        self.misprints
            .iter()
            .filter(|m| m.test)
            .fold(0u32, |sum, m| sum.saturating_add(m.count))
    }

    /// Misprints that no replacement has been added for yet.
    pub fn unreplaced(&self) -> u32 {
        self.misprinted().saturating_sub(self.replaced())
    }

    /// Labels confirmed printed that are usable: the confirmed count less the misprints.
    pub fn good(&self) -> u32 {
        self.confirmed.saturating_sub(self.misprinted())
    }

    /// The usable labels this run is for: the quantity without the replacement copies.
    pub fn wanted(&self) -> u32 {
        self.quantity.saturating_sub(self.replaced())
    }

    pub(super) fn validate_misprints(&self) -> Result<(), String> {
        let invalid = || -> String { super::INVALID_TOTALS.into() };
        if self.misprints.len() > MAX_MISPRINTS
            || self
                .misprints
                .iter()
                .any(|m| !crate::units::QUANTITY.contains(&m.count) || (m.test && m.count != 1))
        {
            return Err(invalid());
        }
        let misprinted: u64 = self.misprints.iter().map(|m| u64::from(m.count)).sum();
        if misprinted > u64::from(self.confirmed) || u64::from(self.replaced()) > misprinted {
            return Err(invalid());
        }
        Ok(())
    }

    /// Numbered labels carry their own serials; a misprinted one is reprinted by its serial.
    fn check_unnumbered(&self) -> Result<(), String> {
        if self.reserves_numbers() {
            return Err("Reprint a numbered label by its serial instead.".into());
        }
        Ok(())
    }
}

impl Project {
    /// Records `count` labels of approval `id` that printed crooked or unusable. They stay
    /// counted as printed; the record says they can't be used, and
    /// [`Project::add_replacements`] then adds the copies to print in their place.
    pub fn record_misprints(&mut self, id: u64, count: u32) -> Result<(), String> {
        let proof = self.approval_mut(id)?;
        proof.check_unnumbered()?;
        let good = proof.good();
        if count == 0 || count > good {
            return Err(format!(
                "Approval #{id} has {good} usable labels counted as printed. Enter 1 to {good}."
            ));
        }
        if proof.misprints.len() >= MAX_MISPRINTS {
            return Err(super::INVALID_TOTALS.into());
        }
        proof.misprints.push(Misprint {
            at: chrono::Utc::now(),
            count,
            test: false,
        });
        Ok(())
    }

    /// Adds `count` copies to approval `id` in place of recorded misprints, with the same frozen
    /// dots. The labels still to print rise by `count`; nothing already counted changes.
    pub fn add_replacements(
        &mut self,
        id: u64,
        count: u32,
        by: ApprovalOrigin,
    ) -> Result<(), String> {
        let current = self
            .approvals
            .iter()
            .find(|a| a.id == id)
            .is_some_and(|a| self.is_current(a));
        let proof = self.approval_mut(id)?;
        proof.check_unnumbered()?;
        if !current {
            return Err("Select the current proof.".into());
        }
        let open = proof.unreplaced();
        if count == 0 || count > open {
            return Err(format!(
                "Approval #{id} has {open} misprints without a replacement."
            ));
        }
        let quantity = proof
            .quantity
            .checked_add(count)
            .filter(|q| crate::units::QUANTITY.contains(q))
            .ok_or("Choose a valid number of replacements.")?;
        if proof.changes.len() >= MAX_CHANGES {
            return Err(super::INVALID_TOTALS.into());
        }
        proof.record_change(quantity, Change::Replacement, by);
        Ok(())
    }

    /// Records the label just printed for approval `id` as a test label after a roll change,
    /// and adds its replacement, so the labels still to print are what they were before it.
    /// The label stays counted as printed and comes off the roll like any other.
    pub fn record_test_label(&mut self, id: u64) -> Result<(), String> {
        let proof = self.approval_mut(id)?;
        proof.check_unnumbered()?;
        let single = proof
            .segments
            .last()
            .is_some_and(|s| s.reserved - s.released == 1 && s.confirmed == 1);
        if !single || proof.good() == 0 || proof.unconfirmed() != 0 {
            return Err("The test label isn't counted as printed.".into());
        }
        let quantity = proof
            .quantity
            .checked_add(1)
            .filter(|q| crate::units::QUANTITY.contains(q))
            .ok_or("Choose a valid number of replacements.")?;
        if proof.misprints.len() >= MAX_MISPRINTS || proof.changes.len() >= MAX_CHANGES {
            return Err(super::INVALID_TOTALS.into());
        }
        proof.misprints.push(Misprint {
            at: chrono::Utc::now(),
            count: 1,
            test: true,
        });
        proof.record_change(quantity, Change::Replacement, ApprovalOrigin::Person);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approved(quantity: u32) -> (Project, u64) {
        let mut p = Project::demo();
        p.variants[0].quantity = quantity;
        let id = p.approve(0).unwrap();
        (p, id)
    }

    fn printed(p: &mut Project, id: u64, count: u32) {
        p.record_sent(id, count).unwrap();
        p.record_confirmed(id, count).unwrap();
    }

    /// A run that ran out partway resumes on the same approval: no new approval row, the
    /// remaining count is what's left, and the new roll gets its own segment.
    #[test]
    fn a_run_resumes_on_the_same_approval_with_a_new_roll_segment() {
        let (mut p, id) = approved(50);
        let first = crate::roll::RollStatus {
            tag: [1; 8],
            used: 14,
            total: 200,
        };
        p.reserve_segment(id, 50, Some(first), Default::default())
            .unwrap();
        // 31 counted, one held as the roll ran out, the rest released.
        p.settle_transfer(
            id,
            crate::device::TransferCounts {
                confirmed: 31,
                pending: 1,
            },
        )
        .unwrap();
        p.approvals[0].segments[0].ran_out = true;
        assert_eq!(p.approvals[0].remaining(), 18);
        // The held label came out whole.
        p.record_confirmed(id, 1).unwrap();
        let a = &p.approvals[0];
        assert_eq!((a.remaining(), a.good(), a.wanted()), (18, 32, 50));

        let second = crate::roll::RollStatus {
            tag: [3; 8],
            used: 0,
            total: 200,
        };
        let remaining = p.approvals[0].remaining();
        p.reserve_segment(id, remaining, Some(second), Default::default())
            .unwrap();
        // Nothing more than the remaining count can be reserved.
        assert!(p.reserve_segment(id, 1, None, Default::default()).is_err());
        p.record_confirmed(id, remaining).unwrap();
        p.validate().unwrap();
        assert_eq!(p.approvals.len(), 1);
        let a = &p.approvals[0];
        assert_eq!(
            (a.quantity, a.sent, a.confirmed, a.remaining()),
            (50, 50, 50, 0)
        );
        assert_eq!(a.segments.len(), 2);
        assert!(a.segments[0].ran_out && !a.segments[1].ran_out);
        assert_eq!(a.segments[1].roll.map(|r| r.tag), Some([3; 8]));
        assert_eq!(a.segments[1].reserved, 18);
    }

    #[test]
    fn a_test_label_is_a_misprint_and_leaves_the_remaining_count() {
        let (mut p, id) = approved(10);
        printed(&mut p, id, 3);
        assert_eq!(p.approvals[0].remaining(), 7);
        // Not a test label: the last segment printed three.
        assert!(p.record_test_label(id).is_err());
        printed(&mut p, id, 1);
        p.record_test_label(id).unwrap();
        p.validate().unwrap();
        let a = &p.approvals[0];
        // Counted as printed, so it came off the roll; recorded as a test, so not a good label.
        assert_eq!(
            (a.confirmed, a.good(), a.misprinted(), a.test_labels()),
            (4, 3, 1, 1)
        );
        assert_eq!((a.remaining(), a.wanted(), a.ordered()), (7, 10, 10));
        assert_eq!((a.replaced(), a.unreplaced()), (1, 0));
        // A second test label replaces itself too.
        printed(&mut p, id, 1);
        p.record_test_label(id).unwrap();
        assert_eq!(p.approvals[0].remaining(), 7);
        assert_eq!(p.approvals[0].misprinted(), 2);
        p.validate().unwrap();
    }

    #[test]
    fn crooked_labels_are_misprints_and_their_replacements_raise_what_prints() {
        let (mut p, id) = approved(20);
        printed(&mut p, id, 20);
        assert_eq!(p.approvals[0].remaining(), 0);
        assert!(p.record_misprints(id, 0).is_err());
        assert!(p.record_misprints(id, 21).is_err());
        p.record_misprints(id, 2).unwrap();
        p.validate().unwrap();
        let a = &p.approvals[0];
        // The confirmed count stays; the misprints are a number of their own.
        assert_eq!(
            (a.confirmed, a.good(), a.misprinted(), a.unreplaced()),
            (20, 18, 2, 2)
        );
        assert_eq!(a.remaining(), 0);

        assert!(p.add_replacements(id, 3, ApprovalOrigin::Person).is_err());
        p.add_replacements(id, 2, ApprovalOrigin::Person).unwrap();
        p.validate().unwrap();
        let a = &p.approvals[0];
        assert_eq!((a.quantity, a.remaining(), a.unreplaced()), (22, 2, 0));
        assert_eq!(
            (a.ordered(), a.extras(), a.replaced(), a.wanted()),
            (20, 0, 2, 20)
        );
        assert!(a.changes.last().unwrap().replacement);
        assert!(p.add_replacements(id, 1, ApprovalOrigin::Person).is_err());

        printed(&mut p, id, 2);
        let a = &p.approvals[0];
        assert_eq!(
            (a.confirmed, a.good(), a.wanted(), a.remaining()),
            (22, 20, 20, 0)
        );
        assert_eq!(p.approvals.len(), 1);
        p.validate().unwrap();
    }

    #[test]
    fn misprints_never_exceed_the_printed_count_and_numbered_runs_reprint_by_serial() {
        let (mut p, id) = approved(5);
        printed(&mut p, id, 2);
        p.record_misprints(id, 2).unwrap();
        assert!(p.record_misprints(id, 1).is_err(), "no usable labels left");
        let mut damaged = p.clone();
        damaged.approvals[0].misprints[0].count = 3;
        assert!(damaged.validate().is_err());
        let mut damaged = p.clone();
        damaged.approvals[0].misprints[0].test = true;
        assert!(damaged.validate().is_err(), "a test record is one label");

        let mut numbered = p.clone();
        numbered.approvals[0].reprint = Some(crate::numbering::Reprint {
            proof: id,
            number: 1,
        });
        assert!(numbered.record_misprints(id, 1).is_err());
        assert!(
            numbered
                .add_replacements(id, 1, ApprovalOrigin::Person)
                .is_err()
        );
    }

    #[test]
    fn files_without_misprints_load_and_save_unchanged() {
        let (mut p, id) = approved(8);
        printed(&mut p, id, 8);
        let old = serde_json::to_value(&p).unwrap();
        let approval = &old["approvals"][0];
        assert!(approval.get("misprints").is_none());
        assert!(approval["segments"][0].get("ran_out").is_none());
        let reopened: Project = serde_json::from_value(old.clone()).unwrap();
        reopened.validate().unwrap();
        assert_eq!(reopened.approvals[0].misprinted(), 0);
        assert_eq!(serde_json::to_value(&reopened).unwrap(), old);

        // A file with misprints and a run-out keeps them through a save and load.
        p.record_misprints(id, 1).unwrap();
        p.add_replacements(id, 1, ApprovalOrigin::Person).unwrap();
        p.approvals[0].segments[0].ran_out = true;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("misprints.peelwell");
        p.save(&path).unwrap();
        let loaded = Project::load(&path).unwrap();
        let a = &loaded.approvals[0];
        assert_eq!((a.misprinted(), a.replaced(), a.remaining()), (1, 1, 1));
        assert!(a.segments[0].ran_out);
    }
}
