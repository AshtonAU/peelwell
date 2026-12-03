//! The printer model, label size and media a design is laid out for, and the media loaded in
//! the printer: what stops a run, the fixes Press offers beside it, and the estimates of what's
//! left on the roll and ribbon.

use super::*;
use peelwell::device::{Readiness, Verified};
use peelwell::stock::supplies::{Estimate, Remedy, Reported, RibbonEstimate, RibbonFix};
use peelwell::stock::usage::RunRefusal;

/// What stops Print or "Print one sample…" now, in the words shown under the button, and the
/// fixes offered beside them. The words are always [`Studio::print_blocker_for`]'s, so the
/// button's state and its explanation can't disagree.
#[derive(Clone, Debug, PartialEq)]
pub struct Blocker {
    pub why: String,
    pub fix: Option<Fix>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// Check the chosen printer again.
    Verify,
    /// Open the printer panel to find a printer.
    ChoosePrinter,
    /// A change to the stock recorded as loaded.
    Stock(Remedy),
}

impl Studio {
    /// Lays the open design out for another printer model. The artwork keeps its size and
    /// orientation on screen; approvals keep their masks and must be approved again.
    pub fn set_printer_model(&mut self, name: &str) {
        let Some(model) = printers::named(name).filter(|m| m.printable(self.experimental())) else {
            return self.say(
                Tone::Warn,
                t!("workflow.media.model_unavailable", model = name),
            );
        };
        self.prompt = None;
        let before = self.project.master.printer_model();
        if before.is_some_and(|b| b.name == model.name) && self.project.master.dpi == model.dpi {
            return;
        }
        if let Err(e) = self.project.master.retarget(&model) {
            return self.say(Tone::Bad, e);
        }
        // Keep the media only if the new printer takes it and it's allowed; otherwise fall back
        // to gap labels, or the printer's own media when it takes no gap labels (C1, EP1C).
        let media = self.project.master.media();
        if !(model.accepts(media) && media.allowed(self.experimental())) {
            let next = if model.accepts(Media::Gap) {
                Media::Gap
            } else {
                model.media().first().copied().unwrap_or(Media::Gap)
            };
            self.project.master.media = next.stored();
        }
        self.touch();
        self.refresh_statuses();
        let turned = before.is_some_and(|b| b.direction != model.direction);
        let (w, h) = (self.project.master.width_mm, self.project.master.height_mm);
        let (across, _) = peelwell::labels::roll_size(&model, w, h);
        let fits = peelwell::labels::fits(&model, across);
        let note = match (turned, fits) {
            (_, false) => t!(
                "workflow.media.retargeted_too_wide",
                model = peelwell::printers::display_name(model.name),
                width = fmt_mm(model.head_mm()),
                unit = unit()
            ),
            (true, true) if model.direction.sideways() => t!(
                "workflow.media.retargeted_sideways",
                model = peelwell::printers::display_name(model.name)
            ),
            (true, true) => t!(
                "workflow.media.retargeted_top_first",
                model = peelwell::printers::display_name(model.name)
            ),
            (false, true) => t!(
                "workflow.media.retargeted",
                model = peelwell::printers::display_name(model.name),
                dpi = model.dpi
            ),
        };
        self.say(if fits { Tone::Info } else { Tone::Warn }, note);
    }

    /// Sets the label size from a roll width and label length, for the design's printer.
    pub fn apply_label_size(&mut self, across_mm: f32, along_mm: f32) {
        let Some(model) = self.project.master.printer_model() else {
            return;
        };
        let (w, h) = peelwell::labels::design_size(&model, across_mm, along_mm);
        let m = &mut self.project.master;
        if (m.width_mm, m.height_mm) != (w, h) {
            if let Err(e) = m.set_size(w, h) {
                return self.say(Tone::Bad, e);
            }
            self.touch();
            self.refresh_statuses();
        }
        self.prompt = None;
        self.errors.width = None;
        self.errors.height = None;
        self.f.width = TextEdit::new(fmt_mm(w));
        self.f.height = TextEdit::new(fmt_mm(h));
        self.say(
            Tone::Info,
            t!(
                "workflow.media.label_size_set",
                size = crate::settings::fmt_size(across_mm, along_mm)
            ),
        );
    }

    /// Saves the open design's label size to the label library.
    pub fn save_label_size(&mut self) {
        let Some(model) = self.project.master.printer_model() else {
            return;
        };
        let m = &self.project.master;
        let (across_mm, along_mm) = peelwell::labels::roll_size(&model, m.width_mm, m.height_mm);
        let typed = self.f.preset_name.text.trim().to_string();
        let name = if typed.is_empty() {
            crate::settings::fmt_size(across_mm, along_mm)
        } else {
            typed
        };
        let custom = peelwell::labels::Custom {
            name: name.clone(),
            across_mm,
            along_mm,
        };
        if let Err(reason) = self.prefs.add_label_size(custom) {
            return self.say(Tone::Warn, reason);
        }
        self.f.preset_name = TextEdit::new("");
        self.say(Tone::Good, t!("workflow.media.size_saved", name = name));
    }

    pub fn remove_label_size(&mut self, index: usize) {
        let Some(name) = self
            .prefs
            .settings
            .labels
            .get(index)
            .map(|c| c.name.clone())
        else {
            return;
        };
        if let Err(reason) = self.prefs.remove_label_size(&name) {
            return self.say(Tone::Warn, reason);
        }
        self.say(Tone::Info, t!("workflow.media.size_removed", name = name));
    }

    pub fn set_media(&mut self, media: Media) {
        if let Some(model) = self.project.master.printer_model()
            && !model.accepts(media)
        {
            return self.say(
                Tone::Warn,
                t!(
                    "workflow.media.media_not_accepted",
                    model = model.name,
                    media = crate::i18n::names::media_in_sentence(media)
                ),
            );
        }
        if !media.allowed(self.experimental()) {
            return self.say(Tone::Warn, t!("workflow.media.media_experimental"));
        }
        if self.project.master.media() != media {
            self.project.master.media = media.stored();
            self.touch();
            self.refresh_statuses();
        }
    }
}

impl Studio {
    /// The approval Press has selected.
    pub fn selected_proof(&self) -> Option<&peelwell::Approval> {
        self.approval_ix(self.selected_approval?)
            .map(|ix| &self.project.approvals[ix])
    }

    /// The chosen physical printer, which stock records supplies against.
    fn supply_printer(&self) -> Option<&str> {
        self.printer.as_deref().filter(|&id| id != VIRTUAL_PRINTER)
    }

    /// What the chosen printer reported when it was last verified.
    fn verified_info(&self) -> Option<&Verified> {
        match &self.link {
            Link::Verified { info, .. } => info.as_ref(),
            _ => None,
        }
    }

    /// Why the batch in the copies field can't print now, and the fix for it, if any.
    pub fn batch_blocker(&self) -> Option<Blocker> {
        let why = self.print_blocker()?;
        let fix = self.fix_for(&why, self.copies());
        Some(Blocker { why, fix })
    }

    /// Why one sample label can't print now, and the fix for it, if any.
    pub fn sample_blocker(&self) -> Option<Blocker> {
        let why = self.print_blocker_for(Some(1))?;
        let fix = self.fix_for(&why, Some(1));
        Some(Blocker { why, fix })
    }

    /// Why a run of `count` labels can't print now, and the fix for it, if any.
    pub fn blocker_for(&self, count: u32) -> Option<Blocker> {
        let why = self.print_blocker_for(Some(count))?;
        let fix = self.fix_for(&why, Some(count));
        Some(Blocker { why, fix })
    }

    /// The fix for the reason `why` that a run of `count` gave. A supply fix is only offered
    /// when `why` is the words for that supply refusal.
    fn fix_for(&self, why: &str, count: Option<u32>) -> Option<Fix> {
        if why == t!("workflow.print.blocker.verify_usb") {
            return Some(Fix::Verify);
        }
        if why == t!("workflow.print.blocker.choose_printer") {
            return Some(Fix::ChoosePrinter);
        }
        let proof = self.selected_proof()?;
        let verify =
            |name: &str| why == t!("workflow.print.blocker.verify_printer", printer = name);
        if self.selected_name().is_some_and(|name| verify(&name)) {
            // Chosen before but not found by a scan since.
            return Some(Fix::ChoosePrinter);
        }
        if verify(proof.printer_name()) {
            return Some(Fix::Verify);
        }
        let refusal = match self.proof_ready(proof, count?) {
            Err(Readiness::Supplies(refusal)) => refusal,
            _ => return None,
        };
        let status = self.status_of(proof.id);
        let shown = match &refusal {
            RunRefusal::RollBalance(left)
                if self.roll_status().is_none() && self.loaded_stock().is_some() =>
            {
                tn!("press.inventory.stock_short", *left)
            }
            _ => print::readiness_text(Readiness::Supplies(refusal.clone()), proof, status),
        };
        if shown != why {
            return None;
        }
        let stock = self.stock_ui.inventory.as_ref()?;
        stock
            .remedy(
                self.supply_printer()?,
                proof,
                self.verified_info(),
                &refusal,
            )
            .map(Fix::Stock)
    }

    /// The roll the verified printer reports, when it suits the selected proof and stock
    /// doesn't record it as loaded.
    pub fn reported_roll(&self) -> Option<Reported> {
        // A NIIMBOT printer of the proof's model reported the roll.
        self.roll_size()?;
        self.stock_ui.inventory.as_ref()?.reported_roll(
            self.supply_printer()?,
            self.selected_proof()?,
            self.verified_info()?,
        )
    }

    /// Records the roll the printer reports as loaded, adding it to stock if it's missing.
    pub fn use_reported_roll(&mut self) {
        let (Some(printer), Some(proof), Some(verified)) = (
            self.supply_printer().map(str::to_owned),
            self.selected_proof().cloned(),
            self.verified_info().cloned(),
        ) else {
            return;
        };
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("inventory.printing"));
        }
        match peelwell::stock::Stock::update(|stock| {
            stock.use_reported_roll(&printer, &proof, &verified)
        }) {
            Ok(reported) => {
                self.stock_ui.refresh();
                self.say(
                    Tone::Good,
                    tn!(
                        "press.fix.roll_loaded",
                        reported.left,
                        name = reported.name.as_str(),
                        size = fmt_size(reported.size.across_mm, reported.size.along_mm)
                    ),
                );
            }
            Err(error) => {
                self.stock_ui.refresh();
                self.say(Tone::Warn, error);
            }
        }
    }

    /// The approved ribbon to record as loaded, when the selected proof's printer takes one and
    /// stock records none in the chosen printer.
    pub fn approved_ribbon(&self) -> Option<RibbonFix> {
        self.stock_ui
            .inventory
            .as_ref()?
            .approved_ribbon(self.supply_printer()?, self.selected_proof()?)
    }

    pub fn use_approved_ribbon(&mut self) {
        let (Some(printer), Some(proof)) = (
            self.supply_printer().map(str::to_owned),
            self.selected_proof().cloned(),
        ) else {
            return;
        };
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("inventory.printing"));
        }
        let result =
            peelwell::stock::Stock::update(|stock| stock.use_approved_ribbon(&printer, &proof));
        self.stock_ui.refresh();
        match result {
            Ok(_) => self.say(
                Tone::Good,
                t!("press.ribbon.recorded", ribbon = ribbon_name(proof.ribbon)),
            ),
            Err(error) => self.say(Tone::Warn, error),
        }
    }

    /// About how many labels are left on the roll in the chosen printer.
    pub fn roll_estimate(&self) -> Option<Estimate> {
        self.stock_ui
            .inventory
            .as_ref()?
            .roll_estimate(self.supply_printer()?, self.verified_info())
    }

    /// The roll estimate in words, for the print confirmation.
    pub fn roll_left_words(&self) -> Option<String> {
        let estimate = self.roll_estimate()?;
        Some(match estimate.source {
            peelwell::stock::supplies::Source::Stock => tn!("press.roll.left", estimate.left),
            _ => tn!("press.roll.about_left", estimate.left),
        })
    }

    /// About how much ribbon is left in the chosen printer, in the selected proof's labels.
    pub fn ribbon_estimate(&self) -> Option<RibbonEstimate> {
        self.stock_ui
            .inventory
            .as_ref()?
            .ribbon_estimate(self.supply_printer()?, self.selected_proof()?)
    }

    /// Opens the owner's count of the roll in the printer, starting from the estimate.
    pub fn open_roll_count(&mut self) {
        let Some(estimate) = self.roll_estimate() else {
            return;
        };
        self.stock_ui.count = TextEdit::new(estimate.left.to_string());
        self.stock_ui.counting = true;
        self.stock_ui.count_error = None;
    }

    pub fn close_roll_count(&mut self) {
        self.stock_ui.counting = false;
        self.stock_ui.count_error = None;
    }

    /// Saves the owner's count of the roll in the printer. Later prints count down from it.
    pub fn save_roll_count(&mut self) -> bool {
        let Some(printer) = self.supply_printer().map(str::to_owned) else {
            return false;
        };
        let Some(left) = parse_count(&self.stock_ui.count.text) else {
            self.stock_ui.count_error = Some(t!("press.roll.count_invalid").into());
            return false;
        };
        if self.job.is_some() {
            self.stock_ui.count_error = Some(t!("inventory.printing").into());
            return false;
        }
        let verified = self.verified_info().cloned();
        let result = peelwell::stock::Stock::update(|stock| {
            stock.count_roll(&printer, verified.as_ref(), left)
        });
        self.stock_ui.refresh();
        match result {
            Ok(()) => {
                self.close_roll_count();
                self.say(Tone::Good, tn!("press.roll.counted", left));
                true
            }
            Err(error) => {
                self.stock_ui.count_error = Some(error);
                false
            }
        }
    }
}
