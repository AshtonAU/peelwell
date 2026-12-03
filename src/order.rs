//! Business details and edits to the editable variant rows of an order.
use crate::{Project, Ribbon, Stock};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JobCard {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reference: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub due: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub posted: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tracking: String,
}

impl JobCard {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Job reference", &self.reference),
            (crate::diag!("job.tracking"), &self.tracking),
        ] {
            crate::model::validate_text(label, value, None)?;
        }
        if self.notes.len() > crate::units::ORDER_CELL_BYTES
            || self.notes.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err(crate::diag!("job.validation.notes").into());
        }
        for day in [&self.due, &self.posted] {
            if !day.is_empty()
                && (day.len() != 10 || chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err())
            {
                return Err(crate::diag!("job.validation.date").into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Designed,
    Approved,
    Printing,
    Printed,
    Posted,
}

#[derive(Default)]
pub struct BulkEdit {
    pub quantity: Option<u32>,
    pub stock: Option<Stock>,
    pub product: Option<crate::stock::Product>,
    pub ribbon: Option<Ribbon>,
    pub replace: Option<[String; 2]>,
}

impl Project {
    /// Reuse the exact current proof in an order review; create a revision only for changed dots.
    pub fn review_order_row(
        &mut self,
        index: usize,
        context: crate::fields::Context,
        experimental: bool,
    ) -> Result<u64, String> {
        self.review_order_row_as(index, context, experimental, crate::ApprovalOrigin::Person)
    }

    pub(crate) fn review_order_row_as(
        &mut self,
        index: usize,
        context: crate::fields::Context,
        experimental: bool,
        origin: crate::ApprovalOrigin,
    ) -> Result<u64, String> {
        if self.numbering_choice_required(index)? {
            return Err("Choose how to continue this serial series before approving.".into());
        }
        if let Some(proof) =
            self.matching_preview(index, &context, &self.render_at(index, &context)?)
        {
            proof
                .print_mode
                .check(&proof.target_model()?, experimental)?;
            return Ok(proof.id);
        }
        self.approve_as(index, context, crate::PrintMode::Quality, false, origin)
    }

    /// Count the outstanding part of a dispatch; the balance becomes available for a later job.
    pub fn reconcile_count(&mut self, id: u64, printed: u32) -> Result<(), String> {
        let open = self
            .approvals
            .iter()
            .find(|a| a.id == id)
            .ok_or("Choose an existing approval.")?
            .unconfirmed();
        if open == 0 || printed > open {
            return Err(format!(
                "There are {open} labels awaiting a count. Check the approval and enter the number actually printed."
            ));
        }
        if printed > 0 {
            self.record_confirmed(id, printed)?;
        }
        if printed < open {
            self.release_unsuccessful(id, open - printed)?;
        }
        Ok(())
    }

    /// Move an editable row while its approvals stay attached to its stable identity.
    pub fn move_variant(&mut self, from: usize, to: usize) -> Result<(), String> {
        if from >= self.variants.len() || to >= self.variants.len() {
            return Err("Choose two positions in the current order.".into());
        }
        self.assign_variant_ids()?;
        let variant = self.variants.remove(from);
        self.variants.insert(to, variant);
        Ok(())
    }

    pub fn job_status(&self) -> JobStatus {
        self.job_status_for(&self.current_approvals())
    }

    pub fn job_status_for(&self, current: &[Option<u64>]) -> JobStatus {
        if self
            .job_card
            .as_ref()
            .is_some_and(|card| !card.posted.is_empty())
        {
            return JobStatus::Posted;
        }
        if self.approvals.iter().any(|a| a.sent > a.confirmed) {
            return JobStatus::Printing;
        }
        let approved = !current.is_empty() && current.iter().all(Option::is_some);
        if approved {
            let completed: std::collections::HashSet<_> = self
                .approvals
                .iter()
                .filter(|proof| proof.confirmed == proof.quantity)
                .map(|proof| proof.id)
                .collect();
            if current.iter().flatten().all(|id| completed.contains(id)) {
                return JobStatus::Printed;
            }
        }
        if self.approvals.iter().any(|a| a.confirmed > 0) {
            JobStatus::Printing
        } else if approved {
            JobStatus::Approved
        } else {
            JobStatus::Designed
        }
    }

    pub fn edit_order_rows(
        &mut self,
        rows: &BTreeSet<usize>,
        edit: &BulkEdit,
    ) -> Result<(), String> {
        if rows.is_empty() || rows.last().is_some_and(|&v| v >= self.variants.len()) {
            return Err(crate::diag!("job.validation.rows").into());
        }
        if let Some([from, to]) = &edit.replace
            && (from.is_empty()
                || from.len() > crate::units::ORDER_CELL_BYTES
                || to.len() > crate::units::ORDER_CELL_BYTES)
        {
            return Err(crate::diag!("job.validation.find").into());
        }
        if edit
            .product
            .as_ref()
            .is_some_and(|p| edit.stock.is_some() || !p.fits_design(&self.master))
        {
            return Err(crate::diag!("job.validation.product").into());
        }
        let mut variants = self.variants.clone();
        for &row in rows {
            let v = &mut variants[row];
            if let Some(q) = edit.quantity {
                v.quantity = q;
            }
            if let Some(stock) = edit.stock {
                v.stock = stock;
                v.stock_product = None;
            }
            if let Some(product) = &edit.product {
                v.choose_product(product);
            }
            if let Some(ribbon) = edit.ribbon {
                v.ribbon = ribbon;
            }
            if let Some([from, to]) = &edit.replace {
                for value in [&mut v.name, &mut v.detail]
                    .into_iter()
                    .chain(v.fields.values_mut())
                {
                    let count = value.matches(from).count();
                    if count > 0 {
                        if value.len() - from.len() * count + to.len() * count
                            > crate::units::ORDER_CELL_BYTES
                        {
                            return Err(crate::diag!("job.validation.replace").into());
                        }
                        *value = value.replace(from, to);
                    }
                }
            }
        }
        Self::validate_artwork(&self.title, &self.master, &variants, true)?;
        self.variants = variants;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_card_round_trip_preserves_old_wire_and_proof() {
        let mut p = Project::demo();
        let old = serde_json::to_value(&p).unwrap();
        assert!(old.get("job_card").is_none());
        let decoded: Project = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&decoded).unwrap(), old);
        let mask = p.render(0).unwrap();
        p.job_card = Some(JobCard {
            due: "2028-02-29".into(),
            ..Default::default()
        });
        let copy: Project = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!(copy.job_card, p.job_card);
        assert_eq!(mask, copy.render(0).unwrap());
        p.job_card.as_mut().unwrap().due = "2027-02-29".into();
        assert!(p.validate().is_err());
    }
    #[test]
    fn status_requires_every_current_proof_and_observes_unconfirmed_jobs() {
        let mut p = Project::demo();
        let ids: Vec<_> = (0..p.variants.len())
            .map(|i| {
                if i == 1 {
                    assert_eq!(p.job_status(), JobStatus::Designed);
                }
                p.approve(i).unwrap()
            })
            .collect();
        assert_eq!(p.job_status(), JobStatus::Approved);
        for id in ids {
            let q = p.approvals.iter().find(|a| a.id == id).unwrap().quantity;
            p.record_sent(id, q).unwrap();
            assert_eq!(p.job_status(), JobStatus::Printing);
            p.record_confirmed(id, q).unwrap();
        }
        assert_eq!(p.job_status(), JobStatus::Printed);
        p.job_card = Some(JobCard {
            posted: "2027-01-22".into(),
            ..Default::default()
        });
        assert_eq!(p.job_status(), JobStatus::Posted);
    }
    #[test]
    fn bulk_edit_is_atomic_and_keeps_frozen_artwork() {
        let mut p = Project::demo();
        p.variants[0].fields.insert("lot".into(), "B42".into());
        p.approve(0).unwrap();
        let before = p.clone();
        let rows = BTreeSet::from([0, 1]);
        let mut edit = BulkEdit {
            quantity: Some(0),
            replace: Some(["42".into(), "43".into()]),
            ..Default::default()
        };
        assert!(p.edit_order_rows(&rows, &edit).is_err());
        assert_eq!(p, before);
        edit.quantity = Some(42);
        p.edit_order_rows(&rows, &edit).unwrap();
        assert_eq!(p.variants[0].fields["lot"], "B43");
        assert_eq!(p.variants[1].quantity, 42);
        assert_eq!(p.approvals, before.approvals);
    }
}
