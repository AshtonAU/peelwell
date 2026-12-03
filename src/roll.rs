//! The loaded roll observed during identification and the counts reserved against it.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollStatus {
    pub tag: [u8; 8],
    pub used: u16,
    pub total: u16,
}

impl RollStatus {
    pub(crate) fn from_tag(tag: [u8; 8], label_type: u8, used: u16, total: u16) -> Option<Self> {
        (label_type != 0 && total != 0 && used <= total).then_some(Self { tag, used, total })
    }

    pub fn left(self) -> u32 {
        u32::from(self.total.saturating_sub(self.used))
    }
}

/// The roll a print expects to find: the one its confirmation showed. The tag identifies
/// the roll, and its used count can only grow while it stays loaded, however the printer
/// chooses to count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedRoll {
    /// The tag's unique ID; all zeros when the tag has none.
    pub tag: [u8; 8],
    /// The roll's barcode, when its tag carries one.
    pub code: Option<String>,
    pub label_type: u8,
    /// Zero when the tag identified the roll without a usable balance.
    pub total: u16,
    /// The used count the printer last reported. Anything Peelwell printed since is on top.
    pub reported_used: u16,
}

/// Why the roll the printer reports isn't the one a print expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollChange {
    /// Another roll: a different tag ID, barcode, label type or size of roll.
    Different,
    /// The same tag reports fewer labels used than before, which no roll can do.
    WentBack { from: u16, to: u16 },
}

impl std::fmt::Display for RollChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Different => f.write_str(crate::diag!("workflow.print.blocker.roll_changed")),
            Self::WentBack { from, to } => f.write_str(&crate::diag!(
                "workflow.print.blocker.roll_went_back",
                from = from,
                to = to
            )),
        }
    }
}

impl ExpectedRoll {
    /// Whether the roll the printer reports now is this one. A tag ID names the roll; a tag
    /// without one is known by its barcode and label type. The used count may have grown by
    /// any amount up to the roll's total, since labels printed elsewhere count too and the
    /// printer, not this estimate, checks the balance before printing. It may never fall.
    pub fn check(
        &self,
        tag: [u8; 8],
        code: &str,
        label_type: u8,
        used: u16,
        total: u16,
    ) -> Result<(), RollChange> {
        let has_id = |tag: &[u8; 8]| tag.iter().any(|&b| b != 0);
        let code = Some(code).filter(|c| !c.is_empty());
        if ((has_id(&self.tag) || has_id(&tag)) && self.tag != tag)
            || self.code.as_deref() != code
            || self.label_type != label_type
            || (self.total != 0 && (self.total != total || used > total))
        {
            return Err(RollChange::Different);
        }
        if used < self.reported_used {
            return Err(RollChange::WentBack {
                from: self.reported_used,
                to: used,
            });
        }
        Ok(())
    }
}

/// One durable reservation. Released copies were positively counted as unprinted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunSegment {
    /// Local consumables used for this segment. Older files omit this receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_usage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll: Option<RollStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serials: Option<crate::numbering::SerialRange>,
    pub reserved: u32,
    pub confirmed: u32,
    pub released: u32,
    #[serde(
        default,
        skip_serializing_if = "crate::profiles::AppliedProfile::is_default"
    )]
    pub settings: crate::profiles::AppliedProfile,
    /// The run stopped here because the labels ran out or didn't feed, so the roll needs
    /// changing before the rest prints.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ran_out: bool,
}

impl RunSegment {
    /// The worker saved the extent of an independent transfer, before finishing the run.
    pub fn transfer_checkpoint(&self) -> bool {
        self.released > 0 && self.pending() == 0 && self.settled_at.is_none()
    }

    pub fn pending(&self) -> u32 {
        self.reserved
            .saturating_sub(self.confirmed)
            .saturating_sub(self.released)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    #[test]
    fn untracked_segment_round_trips_without_inventory_fields() {
        let mut project = Project::demo();
        let proof = project.approve(0).unwrap();
        project.record_sent(proof, 2).unwrap();
        project.record_confirmed(proof, 2).unwrap();
        let old = serde_json::to_value(&project).unwrap();
        assert!(
            old["approvals"][0]["segments"][0]
                .get("stock_usage")
                .is_none()
        );
        let reopened: Project = serde_json::from_value(old.clone()).unwrap();
        reopened.validate().unwrap();
        assert_eq!(reopened.approvals[0].mask, project.approvals[0].mask);
        assert_eq!(serde_json::to_value(reopened).unwrap(), old);
    }

    #[test]
    fn legacy_counts_and_frozen_dots_survive_partial_segment_reconciliation() {
        let mut original = Project::demo();
        original.variants[0].quantity = 12;
        let id = original.approve(0).unwrap();
        let mask = original.approvals[0].mask.clone();
        let mut old = serde_json::to_value(&original).unwrap();
        let approval = &mut old["approvals"][0];
        assert!(approval.get("segments").is_none());
        approval.as_object_mut().unwrap().remove("approved_at");
        approval.as_object_mut().unwrap().remove("approved_by");
        approval["sent"] = 4.into();
        approval["confirmed"] = 3.into();

        let mut project: Project = serde_json::from_value(old.clone()).unwrap();
        project.validate().unwrap();
        assert_eq!(project.approvals[0].mask, mask);
        assert_eq!(serde_json::to_value(&project).unwrap(), old);
        assert!(project.record_sent(id, 1).is_err());
        project.release_unsuccessful(id, 1).unwrap();
        let roll = RollStatus {
            used: 2,
            total: 8,
            tag: [1; 8],
        };
        assert!(
            project
                .reserve_segment(id, 7, Some(roll), Default::default())
                .is_err()
        );
        project
            .reserve_segment(id, 6, Some(roll), Default::default())
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.peelwell");
        project.save(&path).unwrap();
        let mut reopened = Project::load(&path).unwrap();
        assert!(reopened.record_sent(id, 1).is_err());
        reopened.record_confirmed(id, 4).unwrap();
        reopened.release_unsuccessful(id, 2).unwrap();
        reopened.validate().unwrap();
        let a = &reopened.approvals[0];
        assert_eq!((a.sent, a.confirmed), (7, 7));
        let segment = &a.segments[0];
        assert_eq!(
            (segment.confirmed, segment.released, segment.pending()),
            (4, 2, 0)
        );
        assert!(segment.started_at.is_some());
        assert!(segment.settled_at >= segment.started_at);
        assert_eq!(a.mask, mask);
    }

    #[test]
    fn a_tag_without_an_id_is_known_by_its_barcode_and_label_type() {
        let expected = ExpectedRoll {
            tag: [0; 8],
            code: Some("NB595".into()),
            label_type: 1,
            total: 200,
            reported_used: 20,
        };
        assert_eq!(expected.check([0; 8], "NB595", 1, 20, 200), Ok(()));
        assert_eq!(expected.check([0; 8], "NB595", 1, 200, 200), Ok(()));
        for (tag, code, label_type, used, total) in [
            ([0; 8], "NB596", 1, 20, 200),
            ([0; 8], "", 1, 20, 200),
            ([0; 8], "NB595", 2, 20, 200),
            ([0; 8], "NB595", 1, 20, 300),
            ([3; 8], "NB595", 1, 20, 200),
            ([0; 8], "NB595", 1, 201, 200),
        ] {
            assert_eq!(
                expected.check(tag, code, label_type, used, total),
                Err(RollChange::Different),
                "{code} {label_type} {used}/{total}"
            );
        }
        assert_eq!(
            expected.check([0; 8], "NB595", 1, 19, 200),
            Err(RollChange::WentBack { from: 20, to: 19 })
        );
    }
}
