//! Local consumables bound to a durable dispatch. Replaying a saved confirmation after
//! reopening a design only applies the difference from the last recorded count.
use super::{Product, Ribbon, Roll, Stock, text_ok};
use crate::{Approval, Media, Project, labels::Preset, printers::Model};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    roll: Option<u64>,
    ribbon: Option<u64>,
    /// Ribbon length per label: the label and the gap after it.
    pitch_mm: f32,
    confirmed: u32,
    reserved: u32,
    #[serde(default, skip_serializing_if = "none_released")]
    released: u32,
    /// The design whose print ledger holds this run. Older stock files omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<Owner>,
}

/// The design a reservation belongs to, so a run whose file has moved or gone can still be
/// recognised and settled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub path: PathBuf,
    pub title: String,
    /// The design's permanent identity, when its file has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    pub approval: u64,
}

fn none_released(count: &u32) -> bool {
    *count == 0
}

impl Usage {
    fn belongs_to(&self, project: &Project) -> bool {
        self.owner
            .as_ref()
            .and_then(|owner| owner.identity.as_ref())
            .is_none_or(|id| {
                project
                    .identity
                    .as_ref()
                    .is_some_and(|actual| &actual.id == id)
            })
    }

    pub(super) fn valid(&self, stock: &Stock) -> bool {
        self.roll
            .is_none_or(|id| stock.rolls.iter().any(|roll| roll.id == id))
            && self
                .ribbon
                .is_none_or(|id| stock.ribbons.iter().any(|ribbon| ribbon.id == id))
            && self.confirmed <= self.reserved
            && self.released <= self.reserved - self.confirmed
            && self.pitch_mm.is_finite()
            && self.pitch_mm > 0.
            && self.owner.as_ref().is_none_or(|owner| {
                !owner.path.as_os_str().is_empty()
                    && owner.path.as_os_str().len() <= crate::units::PATH_BYTES
                    && owner.title.len() <= crate::units::STOCK_NOTE_BYTES
                    && owner.identity.as_deref().is_none_or(text_ok)
            })
    }
}

/// One outstanding run as Stock shows it.
#[derive(Clone, Copy, Debug)]
pub struct Reservation<'a> {
    pub token: &'a str,
    pub owner: Option<&'a Owner>,
    pub roll: Option<u64>,
    pub ribbon: Option<u64>,
    pub reserved: u32,
    /// Labels already counted against this run's roll and ribbon.
    pub confirmed: u32,
}

impl Reservation<'_> {
    pub fn open(&self) -> u32 {
        self.reserved - self.confirmed
    }
}

/// Ribbon used by one label: its length plus the gap a die-cut roll leaves after it.
pub fn pitch_mm(size: Preset, media: Media) -> f32 {
    size.along_mm
        + match media {
            Media::Gap | Media::Transparent => crate::units::LABEL_GAP_MM,
            Media::Continuous | Media::BlackMark => 0.,
        }
}

fn ribbon_length(pitch_mm: f32, count: u32) -> u32 {
    (f64::from(pitch_mm) * f64::from(count)).round() as u32
}

/// Takes the labels counted since `usage` was last settled off its roll and ribbon.
fn debit(rolls: &mut [Roll], ribbons: &mut [Ribbon], usage: &Usage, confirmed: u32) {
    let delta = confirmed.saturating_sub(usage.confirmed);
    if let Some(item) = rolls.iter_mut().find(|r| Some(r.id) == usage.roll) {
        item.remaining = item.remaining.saturating_sub(delta);
    }
    if let Some(item) = ribbons.iter_mut().find(|r| Some(r.id) == usage.ribbon) {
        let used = ribbon_length(usage.pitch_mm, confirmed)
            .saturating_sub(ribbon_length(usage.pitch_mm, usage.confirmed));
        item.remaining_mm = item.remaining_mm.saturating_sub(used);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunRefusal {
    Printer(String),
    Pending,
    Product,
    LoadProduct,
    RollBalance(u32),
    /// The loaded ribbon isn't the approved colour, or doesn't fit the approved printer.
    Ribbon,
    /// The loaded ribbon's estimated length covers only this many of the run's labels.
    RibbonShort(u32),
}
impl std::fmt::Display for RunRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Printer(message) => message,
            Self::Pending => crate::diag!("inventory.pending"; "Count the outstanding run before using these supplies."),
            Self::Product => crate::diag!("press.inventory.mismatch"),
            Self::LoadProduct => crate::diag!("press.inventory.load"; "Load the approved stock product first."),
            Self::RollBalance(_) => crate::diag!("validation.roll_balance"; "The run exceeds the loaded roll balance."),
            Self::Ribbon => {
                crate::diag!("press.inventory.ribbon")
            }
            Self::RibbonShort(left) => {
                return f.write_str(&crate::diag!("inventory.ribbon_short", left = left));
            }
        })
    }
}

impl Product {
    /// Whether this roll can take the proof. A proof approved for a chosen stock product needs
    /// that product. Without one, only the printer, media and size count: the label colour is
    /// a preview, and older designs carry a default colour nobody chose.
    pub fn matches_proof(
        &self,
        model: &Model,
        media: Media,
        selected: Option<&super::Selection>,
        size: Preset,
    ) -> bool {
        self.fits(model)
            && self.media == media
            && selected
                .is_none_or(|s| s.id == self.id && s.colour.eq_ignore_ascii_case(&self.colour))
            && crate::labels::same_size(
                size,
                Preset {
                    across_mm: self.across_mm,
                    along_mm: self.along_mm,
                },
            )
    }

    /// Whether this product's colour is the preview colour a design shows.
    pub fn shows_colour(&self, colour: crate::Stock) -> bool {
        self.colour.eq_ignore_ascii_case(colour.name())
    }
}

fn reservation<'a>(token: &'a str, usage: &'a Usage) -> Reservation<'a> {
    Reservation {
        token,
        owner: usage.owner.as_ref(),
        roll: usage.roll,
        ribbon: usage.ribbon,
        reserved: usage.reserved - usage.released,
        confirmed: usage.confirmed,
    }
}

impl Stock {
    pub fn assignment(&self, printer: &str) -> (Option<u64>, Option<u64>) {
        (
            self.loaded_roll(printer).map(|(_, roll)| roll.id),
            self.loaded_ribbon(printer).map(|r| r.id),
        )
    }

    /// Captures the physical items while holding the inventory write lock, before dispatch.
    pub fn bind_run(
        &mut self,
        printer: &str,
        proof: &Approval,
        copies: u32,
        tagged_left: Option<u32>,
        expected: (Option<u64>, Option<u64>),
        owner: Option<Owner>,
    ) -> Result<Option<String>, String> {
        if self.assignment(printer) != expected {
            return Err(crate::diag!("inventory.supplies_changed").into());
        }
        let size = self
            .check_run(printer, proof, copies, tagged_left)
            .map_err(|e| e.to_string())?;
        let (roll, ribbon) = expected;
        if roll.is_none() && ribbon.is_none() {
            return Ok(None);
        }
        let usage = Usage {
            roll,
            ribbon,
            pitch_mm: pitch_mm(size, proof.media()),
            confirmed: 0,
            reserved: copies,
            released: 0,
            owner,
        };
        if !usage.valid(self) {
            return Err(
                crate::diag!("inventory.reservation_invalid"; "Invalid stock reservation.").into(),
            );
        }
        let token = crate::new_id();
        self.usage.insert(token.clone(), usage);
        Ok(Some(token))
    }

    /// The outstanding runs holding the selected supply.
    pub fn reservations(&self, id: u64) -> impl Iterator<Item = Reservation<'_>> {
        self.usage
            .iter()
            .filter(move |(_, usage)| usage.roll == Some(id) || usage.ribbon == Some(id))
            .map(|(token, usage)| reservation(token, usage))
    }

    pub fn reservation(&self, token: &str) -> Option<Reservation<'_>> {
        self.usage
            .get_key_value(token)
            .map(|(token, usage)| reservation(token, usage))
    }

    /// Ends a run from Stock with the labels a person counted, for a run whose design can't
    /// settle it. `printed` of the labels not yet counted are taken off the roll and ribbon
    /// once and the reservation is removed, so reopening the design later changes nothing
    /// here.
    pub fn settle_reservation(&mut self, token: &str, printed: u32) -> Result<(), String> {
        self.require_idle()?;
        let usage = self
            .usage
            .get(token)
            .ok_or(crate::diag!("inventory.settle.gone"; "Unknown stock reservation."))?;
        let open = usage.reserved - usage.released - usage.confirmed;
        if printed > open {
            return Err(crate::diag!("inventory.settle.range", open = open));
        }
        debit(
            &mut self.rolls,
            &mut self.ribbons,
            usage,
            usage.confirmed + printed,
        );
        self.usage.remove(token);
        Ok(())
    }

    /// Drops a run without taking anything off its roll or ribbon.
    pub fn discard_reservation(&mut self, token: &str) -> Result<(), String> {
        self.require_idle()?;
        self.usage.remove(token).map(|_| ()).ok_or_else(|| {
            crate::diag!("inventory.settle.gone"; "Unknown stock reservation.").into()
        })
    }

    pub fn has_pending_item(&self, id: u64) -> bool {
        self.usage
            .values()
            .any(|usage| usage.roll == Some(id) || usage.ribbon == Some(id))
    }

    pub fn check_run(
        &self,
        printer: &str,
        proof: &Approval,
        copies: u32,
        tagged_left: Option<u32>,
    ) -> Result<Preset, RunRefusal> {
        let model = proof.target_model().map_err(RunRefusal::Printer)?;
        let size = crate::labels::mask_size(&model, &proof.mask);
        let loaded = self.loaded_roll(printer);
        if let Some((product, roll)) = loaded {
            if self.has_pending_item(roll.id) {
                return Err(RunRefusal::Pending);
            }
            if !product.matches_proof(&model, proof.media(), proof.stock_product.as_ref(), size) {
                return Err(RunRefusal::Product);
            }
        } else if proof.stock_product.is_some() {
            return Err(RunRefusal::LoadProduct);
        }
        if let Some(ribbon) = self.loaded_ribbon(printer) {
            if self.has_pending_item(ribbon.id) {
                return Err(RunRefusal::Pending);
            }
            if !ribbon.fits(model.name)
                || crate::Ribbon::from_name(&ribbon.colour) != Some(proof.ribbon)
            {
                return Err(RunRefusal::Ribbon);
            }
            let pitch = pitch_mm(size, proof.media());
            if ribbon_length(pitch, copies) > ribbon.remaining_mm {
                let covered = (f64::from(ribbon.remaining_mm) / f64::from(pitch)).floor() as u32;
                return Err(RunRefusal::RibbonShort(
                    covered.min(copies.saturating_sub(1)),
                ));
            }
        }
        if let Some(left) = tagged_left.or_else(|| loaded.map(|(_, roll)| roll.remaining))
            && copies > left
        {
            return Err(RunRefusal::RollBalance(left));
        }
        Ok(size)
    }

    pub fn needs_settlement(&self, project: &Project) -> bool {
        project.approvals.iter().flat_map(|a| &a.segments).any(|s| {
            s.stock_usage
                .as_ref()
                .and_then(|id| self.usage.get(id))
                .is_some_and(|usage| {
                    usage.belongs_to(project)
                        && (s.confirmed > usage.confirmed
                            || s.released != usage.released
                            || s.pending() == 0)
                })
        })
    }
    pub fn apply_confirmed(&mut self, project: &Project) -> Result<(), String> {
        for segment in project.approvals.iter().flat_map(|a| &a.segments) {
            let Some(usage) = segment
                .stock_usage
                .as_ref()
                .and_then(|id| self.usage.get_mut(id))
            else {
                continue;
            };
            if !usage.belongs_to(project) {
                continue;
            }
            if let Some(owner) = &usage.owner
                && let Some(saved) = project.saved_revision()
            {
                saved.check_stock_owner(&owner.path)?;
            }
            if usage.reserved != segment.reserved {
                return Err(crate::diag!("inventory.reservation"; "Stock reservation differs from the print ledger.").into());
            }
            if segment.confirmed < usage.confirmed {
                continue;
            }
            if (project.has_transfer_receipt() || segment.transfer_checkpoint()) && !self.printing {
                project.check_saved_revision()?;
            }
            debit(&mut self.rolls, &mut self.ribbons, usage, segment.confirmed);
            usage.confirmed = segment.confirmed;
            // The worker can still expose another label after this checkpoint. Keep the
            // inventory reservation conservative until the design finally releases it.
            if !self.printing || segment.settled_at.is_some() {
                usage.released = segment.released;
                if segment.pending() == 0
                    && let Some(id) = &segment.stock_usage
                {
                    self.usage.remove(id);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::assert_diagnostic;

    fn supplies() -> (Stock, Project, u64) {
        let mut inventory = Stock::default();
        let product = "m2-laser-silver-40x20";
        let roll = inventory.add_rolls(product, 1, "").unwrap()[0];
        inventory.set_loaded_roll("press", Some(roll)).unwrap();
        let ribbon = inventory.add_ribbon("M3", "black").unwrap();
        inventory.set_loaded_ribbon("press", Some(ribbon)).unwrap();
        let mut project = Project::demo();
        let model = project.master.printer_model().unwrap();
        (project.master.width_mm, project.master.height_mm) =
            crate::labels::design_size(&model, 40., 20.);
        project.variants[0].stock = crate::Stock::Silver;
        project.variants[0].ribbon = crate::Ribbon::Black;
        let id = project.approve(0).unwrap();
        (inventory, project, id)
    }

    #[test]
    fn segment_planning_checks_the_verified_printer_and_assigned_roll() {
        use crate::device::{Readiness, Refusal, Supplies, Verified, plan_run};
        let (mut inventory, project, _) = supplies();
        let roll = inventory.assignment("press").0.unwrap();
        inventory.adjust_roll(roll, 2).unwrap();
        let proof = &project.approvals[0];
        let plan = |verified: Option<&Verified>, split| {
            plan_run(
                &project,
                proof,
                true,
                3,
                Some(Supplies {
                    inventory: &inventory,
                    endpoint: "press",
                    verified,
                }),
                split,
            )
        };
        assert!(matches!(
            plan(None, false),
            Err(Readiness::Supplies(RunRefusal::RollBalance(2)))
        ));
        assert_eq!(plan(None, true).unwrap().copies, 2);
        let mut verified = Verified {
            model: "M3".into(),
            model_id: 0,
            protocol: 0,
            high_speed: false,
            usb_identity: None,
            sample_routine: None,
            connection_warning: None,
            firmware: None,
            hardware: None,
            battery: None,
            head_dots: proof.target_model().unwrap().head_dots,
            roll: Some((2, 6)),
            stock_code: None,
            roll_tag: Some([1; 8]),
            roll_type: Some(proof.media().label_type()),
            roll_printed: 0,
            starting_roll: None,
            attempts: 1,
        };
        assert_eq!(plan(Some(&verified), false).unwrap().copies, 3);
        verified.head_dots = 1;
        assert!(matches!(
            plan(Some(&verified), true),
            Err(Readiness::Observed(Refusal::NarrowHead { .. }))
        ));
        verified.model = "D11".into();
        assert!(matches!(
            plan(Some(&verified), true),
            Err(Readiness::Observed(Refusal::WrongModel { .. }))
        ));
    }

    #[test]
    fn a_held_roll_requires_settlement_before_correcting_its_count() {
        let (mut inventory, project, _) = supplies();
        let proof = &project.approvals[0];
        let assignment = inventory.assignment("press");
        inventory.adjust_roll(assignment.0.unwrap(), 1).unwrap();
        inventory
            .bind_run("press", proof, 1, None, assignment, None)
            .unwrap();
        let supplies = crate::device::Supplies {
            inventory: &inventory,
            endpoint: "press",
            verified: None,
        };
        assert!(matches!(
            crate::device::plan_run(&project, proof, true, 2, Some(supplies), false),
            Err(crate::device::Readiness::Supplies(RunRefusal::Pending))
        ));
    }

    #[test]
    fn colours_round_trip_and_match_the_right_cartridge() {
        let (mut inventory, mut project, _) = supplies();
        for colour in crate::Ribbon::ALL {
            let name = colour.name();
            assert_eq!(crate::Ribbon::from_name(name), Some(colour));
            assert_eq!(
                serde_json::from_value::<crate::Ribbon>(serde_json::to_value(colour).unwrap())
                    .unwrap(),
                colour
            );
            inventory.ribbons[0].colour = name.into();
            project.approvals[0].ribbon = colour;
            assert!(
                inventory
                    .check_run("press", &project.approvals[0], 1, None)
                    .is_ok()
            );
        }
        inventory.ribbons[0].printer_family = "M2".into();
        assert!(inventory.ribbons[0].fits("M2_H"));
        assert!(!inventory.ribbons[0].fits("M3"));
        assert!(matches!(
            inventory.check_run("press", &project.approvals[0], 1, None),
            Err(RunRefusal::Ribbon)
        ));
    }

    #[test]
    fn partial_run_debits_only_confirmations_after_reopen() {
        let (mut inventory, mut project, id) = supplies();
        let bound = inventory
            .bind_run(
                "press",
                &project.approvals[0],
                8,
                None,
                inventory.assignment("press"),
                None,
            )
            .unwrap();
        project.record_sent(id, 8).unwrap();
        project.approvals[0].segments[0].stock_usage = bound;
        inventory.apply_confirmed(&project).unwrap();
        assert_eq!(inventory.rolls[0].remaining, 345);
        assert!(matches!(
            inventory.check_run("press", &project.approvals[0], 1, None),
            Err(RunRefusal::Pending)
        ));
        project.record_confirmed(id, 2).unwrap();
        inventory.apply_confirmed(&project).unwrap();
        // 20 mm labels and the 3 mm gap after each.
        assert_eq!(inventory.ribbons[0].remaining_mm, 25954);
        let mut inventory: Stock =
            serde_json::from_slice(&serde_json::to_vec(&inventory).unwrap()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.peelwell");
        project.save(&path).unwrap();
        let mut project = Project::load(&path).unwrap();
        project.record_confirmed(id, 1).unwrap();
        project.release_unsuccessful(id, 5).unwrap();
        inventory.apply_confirmed(&project).unwrap();
        inventory.apply_confirmed(&project).unwrap();
        assert_eq!(inventory.rolls[0].remaining, 342);
        assert_eq!(inventory.ribbons[0].remaining_mm, 25931);
        assert!(inventory.usage.is_empty());
    }

    #[test]
    fn save_as_cannot_settle_the_original_receipt_in_either_open_order() {
        use crate::device::TransferCounts;
        for original_first in [true, false] {
            let (mut stock, mut project, approval) = supplies();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("original.peelwell");
            let other = dir.path().join("fork.peelwell");
            project.identity = Some(crate::Identity::new(None));
            let mut ownership = owner(&path);
            ownership.identity = project.identity.as_ref().map(|i| i.id.clone());
            let binding = stock
                .bind_run(
                    "press",
                    &project.approvals[0],
                    1,
                    None,
                    stock.assignment("press"),
                    Some(ownership),
                )
                .unwrap();
            project.record_sent(approval, 1).unwrap();
            project.approvals[0].segments[0].stock_usage = binding.clone();
            let mut writer = project.save_for_dispatch(&path, approval).unwrap();
            let mut fork = Project::load(&path).unwrap();
            fork.fork_identity(None);
            assert_eq!(fork.approvals[0].segments[0].stock_usage, None);
            // A previous version could save this same fork with the obsolete token still attached.
            fork.approvals[0].segments[0].stock_usage = binding.clone();
            fork.save(&other).unwrap();
            writer
                .checkpoint(
                    &mut project,
                    TransferCounts {
                        confirmed: 0,
                        pending: 1,
                    },
                )
                .unwrap();
            writer
                .checkpoint(
                    &mut project,
                    TransferCounts {
                        confirmed: 1,
                        pending: 0,
                    },
                )
                .unwrap();
            drop(writer);
            let order = if original_first {
                [&path, &other]
            } else {
                [&other, &path]
            };
            for p in order {
                stock.apply_confirmed(&Project::load(p).unwrap()).unwrap();
                if !original_first && p == &other {
                    assert!(stock.reservation(binding.as_ref().unwrap()).is_some());
                    assert_eq!(stock.rolls[0].remaining, 345);
                }
            }
            assert_eq!(stock.rolls[0].remaining, 344);
            assert_eq!(stock.ribbons[0].remaining_mm, 25977);
            assert!(stock.usage.is_empty());
        }
    }

    #[test]
    fn a_stale_copy_cannot_release_stock_while_the_original_checkpoint_survives() {
        use crate::device::TransferCounts;
        let (mut stock, mut project, _) = supplies();
        project.master.set_built_in_layout(false).unwrap();
        project.master.dynamic_fields = true;
        project.master.layers.push(crate::Layer::placed(
            "Serial".into(),
            [8., 8., 180., 48.],
            crate::LayerKind::text("{serial}", 24., false, "left"),
        ));
        project.variants[0].counter.start = 101;
        let approval = project.approve(0).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let original_dir = dir.path().join("original");
        std::fs::create_dir(&original_dir).unwrap();
        let path = original_dir.join("job.peelwell");
        let copy = dir.path().join("copy");
        std::fs::create_dir(&copy).unwrap();
        let mut ownership = owner(&path);
        ownership.identity = None;
        let proof = project.approvals.iter().find(|a| a.id == approval).unwrap();
        let token = stock
            .bind_run(
                "press",
                proof,
                3,
                None,
                stock.assignment("press"),
                Some(ownership),
            )
            .unwrap()
            .unwrap();
        project.record_sent(approval, 3).unwrap();
        project.approvals.last_mut().unwrap().segments[0].stock_usage = Some(token.clone());
        let mut writer = project.save_for_dispatch(&path, approval).unwrap();
        for entry in std::fs::read_dir(&original_dir).unwrap() {
            let e = entry.unwrap();
            if e.path()
                .extension()
                .is_some_and(|ext| ext == "peelwell" || ext == "run" || ext == "reserved")
            {
                std::fs::copy(e.path(), copy.join(e.file_name())).unwrap();
            }
        }
        writer
            .checkpoint(
                &mut project,
                TransferCounts {
                    confirmed: 1,
                    pending: 1,
                },
            )
            .unwrap();
        drop(writer);
        let moved = tempfile::tempdir().unwrap();
        let original_path = moved.path().join("job.peelwell");
        let stale_path = copy.join("job.peelwell");
        // First the main file disappears, then the whole original directory is moved.
        std::fs::rename(&path, &original_path).unwrap();
        let err = stock
            .apply_confirmed(&Project::load(&stale_path).unwrap())
            .unwrap_err();
        assert!(err.contains(&path.display().to_string()), "{err}");
        for e in std::fs::read_dir(&original_dir).unwrap() {
            let entry = e.unwrap();
            if entry.path().is_file() {
                std::fs::rename(entry.path(), moved.path().join(entry.file_name())).unwrap();
            }
        }
        let mut check_both_orders = |other_path: &std::path::Path| {
            for order in [
                [original_path.as_path(), other_path],
                [other_path, original_path.as_path()],
            ] {
                for name in order {
                    let err = stock
                        .apply_confirmed(&Project::load(name).unwrap())
                        .unwrap_err();
                    assert!(err.contains(&path.display().to_string()), "{err}");
                }
                assert_eq!(stock.rolls[0].remaining, 345);
                assert_eq!(stock.reservation(&token).unwrap().open(), 3);
            }
        };
        check_both_orders(&stale_path);
        #[cfg(unix)]
        {
            std::fs::remove_dir(&original_dir).unwrap();
            std::os::unix::fs::symlink(&copy, &original_dir).unwrap();
            check_both_orders(&path);
            std::fs::remove_file(&original_dir).unwrap();
            std::fs::create_dir(&original_dir).unwrap();
        }
        for e in std::fs::read_dir(moved.path()).unwrap() {
            let entry = e.unwrap();
            std::fs::rename(entry.path(), original_dir.join(entry.file_name())).unwrap();
        }
        let original = Project::load(path).unwrap();
        let segment = &original.approvals.last().unwrap().segments[0];
        assert_eq!(segment.serials.unwrap().at(2).unwrap(), 103);
        for _ in 0..2 {
            stock.apply_confirmed(&original).unwrap();
        }
        assert_eq!(stock.rolls[0].remaining, 344);
        assert_eq!(stock.reservation(&token).unwrap().open(), 1);
    }

    #[test]
    fn a_sync_duplicate_waits_for_the_original_and_a_moved_owner_keeps_its_consumables() {
        let (mut stock, mut project, approval) = supplies();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.peelwell");
        let moved = dir.path().join("moved.peelwell");
        let mut ownership = owner(&path);
        project.identity = Some(crate::Identity::new(None));
        ownership.identity = project.identity.as_ref().map(|i| i.id.clone());
        project.record_sent(approval, 1).unwrap();
        project.approvals[0].segments[0].stock_usage = stock
            .bind_run(
                "press",
                &project.approvals[0],
                1,
                None,
                stock.assignment("press"),
                Some(ownership),
            )
            .unwrap();
        project.record_confirmed(approval, 1).unwrap();
        project.save(&path).unwrap();
        std::fs::copy(&path, &moved).unwrap();
        let same_identity = Project::load(&moved).unwrap();
        assert!(
            stock
                .apply_confirmed(&same_identity)
                .unwrap_err()
                .contains(&path.display().to_string())
        );
        assert_eq!(stock.rolls[0].remaining, 345);
        assert_eq!(stock.usage.len(), 1);
        std::fs::remove_file(&path).unwrap();
        assert!(
            stock
                .apply_confirmed(&same_identity)
                .unwrap_err()
                .contains(&path.display().to_string())
        );
        assert_eq!(stock.rolls[0].remaining, 345);
        std::fs::rename(moved, &path).unwrap();
        stock
            .apply_confirmed(&Project::load(&path).unwrap())
            .unwrap();
        assert_eq!(stock.rolls[0].remaining, 344);
        assert!(stock.usage.is_empty());
    }

    #[test]
    fn reserve_rechecks_size_material_identity_and_reported_balance() {
        let (mut inventory, mut project, _) = supplies();
        let proof = &mut project.approvals[0];
        let assignment = inventory.assignment("press");
        let roll = assignment.0.unwrap();
        inventory.adjust_roll(roll, 2).unwrap();
        assert!(inventory.check_run("press", proof, 2, None).is_ok());
        assert!(matches!(
            inventory.check_run("press", proof, 3, None),
            Err(RunRefusal::RollBalance(2))
        ));
        assert!(inventory.check_run("press", proof, 3, Some(4)).is_ok());
        assert!(matches!(
            inventory.check_run("press", proof, 2, Some(1)),
            Err(RunRefusal::RollBalance(1))
        ));

        let ix = inventory
            .products
            .iter()
            .position(|p| p.id == inventory.rolls[0].product)
            .unwrap();
        inventory.products[ix].along_mm = 30.;
        assert_eq!(
            inventory
                .bind_run("press", proof, 1, None, assignment, None)
                .unwrap_err(),
            RunRefusal::Product.to_string()
        );
        inventory.products[ix].along_mm = 20.;
        proof.stock_product = Some(super::super::Selection {
            id: "m2-brushed-silver-40x20".into(),
            name: "Brushed Silver".into(),
            colour: "silver".into(),
        });
        assert_eq!(
            inventory
                .bind_run("press", proof, 1, None, assignment, None)
                .unwrap_err(),
            RunRefusal::Product.to_string()
        );
        assert!(inventory.usage.is_empty());
    }

    #[test]
    fn a_design_without_a_chosen_product_is_not_refused_for_its_colour() {
        let (inventory, mut project, _) = supplies();
        let proof = &mut project.approvals[0];
        // Designs from before stock products defaulted to Gold; the loaded roll is silver.
        proof.stock = crate::Stock::Gold;
        assert!(proof.stock_product.is_none());
        assert!(inventory.check_run("press", proof, 1, None).is_ok());
        let (product, _) = inventory.loaded_roll("press").unwrap();
        assert!(!product.shows_colour(crate::Stock::Gold));
        assert!(product.shows_colour(crate::Stock::Silver));
        // Fit, media and size still count.
        proof.media = Some(Media::Continuous);
        assert!(matches!(
            inventory.check_run("press", proof, 1, None),
            Err(RunRefusal::Product)
        ));
    }

    fn owner(path: &std::path::Path) -> Owner {
        Owner {
            path: path.to_owned(),
            title: "Spice jars".into(),
            identity: Some(crate::new_id()),
            approval: 1,
        }
    }

    /// A run whose design file is gone, recorded against the loaded roll and ribbon.
    fn orphaned() -> (Stock, String, u64, u64) {
        let (mut inventory, mut project, id) = supplies();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jars.peelwell");
        let mut reservation_owner = owner(&path);
        project.identity = Some(crate::Identity::new(None));
        reservation_owner.identity = project.identity.as_ref().map(|i| i.id.clone());
        let token = inventory
            .bind_run(
                "press",
                &project.approvals[0],
                8,
                None,
                inventory.assignment("press"),
                Some(reservation_owner),
            )
            .unwrap()
            .unwrap();
        project.record_sent(id, 8).unwrap();
        project.approvals[0].segments[0].stock_usage = Some(token.clone());
        project.record_confirmed(id, 2).unwrap();
        inventory.apply_confirmed(&project).unwrap();
        let (roll, ribbon) = inventory.assignment("press");
        (inventory, token, roll.unwrap(), ribbon.unwrap())
    }

    #[test]
    fn saved_reservations_must_identify_the_correct_supplies() {
        let (mut stock, token, roll, ribbon) = orphaned();
        let usage = stock.usage.get_mut(&token).unwrap();
        usage.roll = Some(ribbon);
        assert_diagnostic(crate::k!("inventory.reservation_invalid"), || {
            stock.validate()
        });
        let usage = stock.usage.get_mut(&token).unwrap();
        usage.roll = Some(roll);
        usage.ribbon = Some(u64::MAX);
        assert_diagnostic(crate::k!("inventory.reservation_invalid"), || {
            stock.validate()
        });
    }

    #[test]
    fn an_orphaned_reservation_settles_once_from_stock() {
        let (mut inventory, token, roll, ribbon) = orphaned();
        let shown: Vec<_> = inventory.reservations(roll).collect();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].token, token);
        assert_eq!((shown[0].reserved, shown[0].confirmed), (8, 2));
        assert_eq!(shown[0].owner.unwrap().title, "Spice jars");
        assert_eq!(inventory.reservations(ribbon).count(), 1);
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.adjust_roll(roll, 10)
        });
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.remove_ribbon(ribbon)
        });
        // No more than the 6 labels still to count.
        assert_eq!(
            inventory.settle_reservation(&token, 7).unwrap_err(),
            "Enter 0–6 labels."
        );
        inventory.settle_reservation(&token, 3).unwrap();
        // 2 counted when the run was confirmed, then 3 more.
        assert_eq!(inventory.rolls[0].remaining, 340);
        assert_eq!(inventory.ribbons[0].remaining_mm, 26000 - 5 * 23);
        assert!(inventory.usage.is_empty());
        assert_diagnostic(crate::k!("inventory.settle.gone"), || {
            inventory.settle_reservation(&token, 3)
        });
        assert_eq!(inventory.rolls[0].remaining, 340);
        inventory.adjust_roll(roll, 300).unwrap();
        inventory.set_loaded_roll("press", None).unwrap();
    }

    #[test]
    fn reopening_a_design_after_its_run_was_settled_in_stock_changes_nothing() {
        let (mut inventory, mut project, id) = supplies();
        let token = inventory
            .bind_run(
                "press",
                &project.approvals[0],
                4,
                None,
                inventory.assignment("press"),
                None,
            )
            .unwrap();
        project.record_sent(id, 4).unwrap();
        project.approvals[0].segments[0].stock_usage = token.clone();
        inventory
            .settle_reservation(token.as_deref().unwrap(), 3)
            .unwrap();
        let after = (
            inventory.rolls[0].remaining,
            inventory.ribbons[0].remaining_mm,
        );
        assert_eq!(after, (342, 26000 - 3 * 23));
        project.record_confirmed(id, 4).unwrap();
        assert!(!inventory.needs_settlement(&project));
        inventory.apply_confirmed(&project).unwrap();
        assert_eq!(
            (
                inventory.rolls[0].remaining,
                inventory.ribbons[0].remaining_mm
            ),
            after
        );
    }

    #[test]
    fn discarding_a_reservation_frees_its_supplies_without_counting() {
        let (mut inventory, token, roll, ribbon) = orphaned();
        inventory.discard_reservation(&token).unwrap();
        assert_diagnostic(crate::k!("inventory.settle.gone"), || {
            inventory.discard_reservation(&token)
        });
        assert_eq!(inventory.rolls[0].remaining, 343);
        assert_eq!(inventory.ribbons[0].remaining_mm, 26000 - 2 * 23);
        inventory.adjust_roll(roll, 300).unwrap();
        inventory.adjust_ribbon(ribbon, 20000).unwrap();
    }

    #[test]
    fn loaded_supplies_stay_put_while_their_run_is_outstanding() {
        let (mut inventory, token, roll, ribbon) = orphaned();
        let spare = inventory.add_rolls("m2-laser-silver-40x20", 1, "").unwrap()[0];
        let spare_ribbon = inventory.add_ribbon("M3", "black").unwrap();
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.set_loaded_roll("press", Some(spare))
        });
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.set_loaded_roll("press", None)
        });
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.set_loaded_ribbon("press", Some(spare_ribbon))
        });
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.set_loaded_ribbon("press", None)
        });
        // Moving the reserved roll to another printer is a change too.
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.set_loaded_roll("bench", Some(roll))
        });
        assert_diagnostic(crate::k!("inventory.pending"), || {
            inventory.set_loaded_ribbon("bench", Some(ribbon))
        });
        // Loading what is already loaded changes nothing.
        inventory.set_loaded_roll("press", Some(roll)).unwrap();
        inventory.set_loaded_ribbon("press", Some(ribbon)).unwrap();
        assert_eq!(inventory.assignment("press"), (Some(roll), Some(ribbon)));
        inventory.settle_reservation(&token, 6).unwrap();
        inventory.set_loaded_roll("press", Some(spare)).unwrap();
        inventory.set_loaded_ribbon("press", None).unwrap();
        assert_eq!(inventory.assignment("press"), (Some(spare), None));
    }

    #[test]
    fn reservations_from_older_stock_files_read_without_an_owner() {
        let (inventory, _, _, _) = orphaned();
        let mut value = serde_json::to_value(&inventory).unwrap();
        let usage = value["usage"].as_object_mut().unwrap();
        let (_, entry) = usage.iter_mut().next().unwrap();
        assert!(entry.get("owner").is_some());
        entry.as_object_mut().unwrap().remove("owner");
        let old: Stock = serde_json::from_value(value).unwrap();
        old.validate().unwrap();
        let shown = old.reservations(old.rolls[0].id).next().unwrap();
        assert!(shown.owner.is_none());
        assert_eq!(shown.reserved, 8);
        let saved = serde_json::to_value(&old).unwrap();
        assert!(
            saved["usage"]
                .as_object()
                .unwrap()
                .values()
                .all(|u| u.get("owner").is_none())
        );
    }

    #[test]
    fn ribbon_use_includes_the_gap_after_each_die_cut_label() {
        let size = Preset {
            across_mm: 40.,
            along_mm: 20.,
        };
        assert_eq!(pitch_mm(size, Media::Gap), 23.);
        assert_eq!(pitch_mm(size, Media::Transparent), 23.);
        assert_eq!(pitch_mm(size, Media::Continuous), 20.);
        let (mut inventory, project, _) = supplies();
        let ribbon = inventory.assignment("press").1.unwrap();
        inventory.adjust_ribbon(ribbon, 10 * 23).unwrap();
        assert!(
            inventory
                .check_run("press", &project.approvals[0], 10, None)
                .is_ok()
        );
        // Eleven labels' length would fit, but not with their gaps.
        assert!(matches!(
            inventory.check_run("press", &project.approvals[0], 11, None),
            Err(RunRefusal::RibbonShort(10))
        ));
    }
}
