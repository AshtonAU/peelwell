//! A queued run that needs a different roll or ribbon from the ones loaded. Rather than refusing
//! it, the queue stops at that row and Press asks in two steps: load these (and say so), then
//! print a test label first or the whole run. Every label still goes through the normal print
//! confirmation and every check; this only records what the person says they loaded.

use super::*;
use peelwell::device::Readiness;
use peelwell::stock::supplies::Swap;
use peelwell::stock::usage::RunRefusal;

/// The queued run waiting on a roll or ribbon change in this window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SupplyChange {
    path: Option<PathBuf>,
    approval: u64,
    /// The person said they loaded the supplies; Press asks how to start.
    loaded: bool,
}

/// What Press shows for the change.
#[derive(Clone, Debug, PartialEq)]
pub struct SupplyView {
    pub name: String,
    pub copies: u32,
    pub swap: Swap,
    pub loaded: bool,
}

/// A refusal that a roll or ribbon change fixes, so the run may still be queued.
pub(crate) fn swappable(why: &Readiness) -> bool {
    matches!(
        why,
        Readiness::Supplies(RunRefusal::Product | RunRefusal::LoadProduct | RunRefusal::Ribbon)
    )
}

impl Studio {
    /// The change the selected queued run is waiting on, while no job prints.
    pub fn supply_change(&self) -> Option<SupplyView> {
        if self.job.is_some() {
            return None;
        }
        let change = self.supply_change.as_ref()?;
        if change.path != self.path || self.selected_approval != Some(change.approval) {
            return None;
        }
        let proof = self.selected_proof()?;
        let inventory = self.stock_ui.inventory.as_ref()?;
        let printer = self
            .printer
            .as_deref()
            .filter(|&id| id != VIRTUAL_PRINTER)?;
        let copies = self
            .queue
            .entries
            .front()
            .filter(|e| e.row.approval == change.approval)
            .map_or_else(|| proof.remaining(), |e| e.row.copies);
        // Once loaded, the swap is what was recorded; before, what stock would load now.
        let swap = if change.loaded {
            Swap {
                roll: None,
                ribbon: None,
                missing_roll: None,
                missing_ribbon: None,
            }
        } else {
            inventory.swap_for(printer, proof)?
        };
        Some(SupplyView {
            name: proof.name.clone(),
            copies,
            swap,
            loaded: change.loaded,
        })
    }

    /// Stops the queue at `approval` when its run needs a roll or ribbon change that stock can
    /// make. Returns whether it stopped.
    pub(super) fn stop_for_supplies(&mut self, approval: u64, why: &Readiness) -> bool {
        if !swappable(why) {
            return false;
        }
        let Some(proof) = self
            .approval_ix(approval)
            .map(|ix| self.project.approvals[ix].clone())
        else {
            return false;
        };
        let Some(printer) = self.printer.clone().filter(|id| id != VIRTUAL_PRINTER) else {
            return false;
        };
        if self
            .stock_ui
            .inventory
            .as_ref()
            .and_then(|inventory| inventory.swap_for(&printer, &proof))
            .is_none()
        {
            return false;
        }
        self.supply_change = Some(SupplyChange {
            path: self.path.clone(),
            approval,
            loaded: false,
        });
        self.say(Tone::Info, t!("workflow.swap.stopped", name = proof.name));
        true
    }

    /// First confirmation: the person loaded the roll and ribbon shown, so stock records them.
    pub fn confirm_supplies_loaded(&mut self) {
        let Some(view) = self.supply_change().filter(|v| !v.loaded) else {
            return;
        };
        let Some(printer) = self.printer.clone().filter(|id| id != VIRTUAL_PRINTER) else {
            return;
        };
        match peelwell::stock::Stock::update(|stock| stock.apply_swap(&printer, &view.swap)) {
            Ok(()) => {
                self.stock_ui.refresh();
                if let Some(change) = &mut self.supply_change {
                    change.loaded = true;
                }
                self.say(Tone::Good, t!("workflow.swap.recorded"));
            }
            Err(error) => {
                self.stock_ui.refresh();
                self.say(Tone::Warn, error);
            }
        }
    }

    /// Second confirmation: start with a test label, which doesn't count, or the whole run
    /// through the queue's own confirmation.
    pub fn print_after_swap(&mut self, test: bool) {
        if !self.supply_change().is_some_and(|v| v.loaded) {
            return;
        }
        self.supply_change = None;
        if test {
            self.ask_sample();
        } else {
            self.review_next();
        }
    }

    /// Leaves the queue stopped at this run without recording anything.
    pub fn cancel_supply_change(&mut self) {
        self.supply_change = None;
    }
}
