//! Approving proofs, and the Press bookkeeping around them: selection, versions and repeats.

use super::*;

/// How far a proof's run has got in usable labels, with extras shown as an addition to the
/// order. Misprints and the copies replacing them are left out of both figures.
pub(crate) fn printed_of(proof: &peelwell::Approval, printed: u32) -> String {
    let printed = crate::i18n::count(printed.saturating_sub(proof.misprinted()));
    let wanted = proof.wanted();
    match proof.extras() {
        0 => t!(
            "press.ready.printed",
            printed = printed,
            total = crate::i18n::count(wanted)
        ),
        extra => t!(
            "press.ready.printed_extra",
            printed = printed,
            ordered = crate::i18n::count(wanted.saturating_sub(extra)),
            extra = crate::i18n::count(extra)
        ),
    }
}

impl Studio {
    /// Approves the selected variant's proof, saving first so the approval belongs to a saved
    /// revision.
    pub fn approve(&mut self, tx: &mut Tx) {
        self.approve_with(tx, false);
    }

    /// Approves the selected variant's proof exactly as [`Studio::approve`] does, then opens the
    /// print confirmation for one sample label from it, as Press's first step would. When no
    /// printer is chosen yet, the printer panel opens and scans first. Nothing prints without
    /// the confirmation, and the ledger is the same as printing the sample by hand.
    pub fn approve_and_sample(&mut self, tx: &mut Tx) {
        self.approve_with(tx, true);
    }

    fn approve_with(&mut self, tx: &mut Tx, sample: bool) {
        self.sample_after_approval = sample;
        self.sample_waiting = None;
        // Never approve a variant that isn't on screen, such as the Design selection hidden
        // behind a CSV review.
        if !self.selected_variant_shown() {
            return;
        }
        if self.has_invalid_fields() {
            return self.say(Tone::Warn, t!("workflow.documents.fix_fields_first"));
        }
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.approval.wait_before_approving"));
        }
        match self.project.numbering_choice_required(self.selected) {
            Ok(true) => return self.open_series_choice(),
            Err(error) => return self.say(Tone::Warn, error),
            Ok(false) => {}
        }
        if let Some(why) = self.approval_blocker() {
            return self.say(Tone::Warn, why);
        }
        if let Some(e) = &self.proof_error {
            let e = e.clone();
            self.say(
                Tone::Bad,
                t!("workflow.approval.fix_artwork", error = e.to_string()),
            );
            return;
        }
        if self.project.master.layers.iter().any(|l| l.hidden) {
            self.prompt = Some(Prompt::HiddenArtwork);
            return;
        }
        self.approve_visible(tx);
    }

    /// Why the selected variant's proof can't be approved as it stands, in words for the
    /// approve controls: unconverted imported objects, or a label the printer can't take. The
    /// library refuses both too; this says so before anything is saved.
    pub fn approval_blocker(&self) -> Option<String> {
        let unconverted = self.project.master.unconverted().len();
        if unconverted > 0 {
            return Some(tn!("workflow.approval.unconverted", unconverted));
        }
        let mask = self.proof_mask.as_ref()?;
        let model = self
            .project
            .master
            .printer_model()
            .filter(|m| m.has_geometry() && m.dpi == mask.dpi)?;
        let refusal = peelwell::device::check_fit(&model, mask.width, mask.height).err()?;
        Some(match refusal {
            peelwell::device::Refusal::TooWide { .. } if model.direction.sideways() => {
                t!("workflow.approval.too_tall", printer = model.name)
            }
            peelwell::device::Refusal::TooWide { .. } => {
                t!("workflow.approval.too_wide", printer = model.name)
            }
            _ => t!("workflow.approval.too_long", printer = model.name),
        })
    }

    /// Removes unconverted imported objects, one or all, as an edit that Undo restores.
    pub fn remove_unconverted(&mut self, index: Option<usize>) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.approval.wait_before_approving"));
        }
        match self.project.master.remove_unconverted(index) {
            Ok(n) => {
                self.touch();
                self.say(Tone::Info, tn!("workflow.approval.unconverted_removed", n));
            }
            Err(e) => self.say(Tone::Warn, e),
        }
    }

    /// Opens Start a new series for the selected variant, the only way to count from a
    /// lower number or to number a copy that inherited a counter.
    pub fn open_series_choice(&mut self) {
        let counter = &self.project.variants[self.selected].counter;
        reset(&mut self.f.series_prefix, &counter.prefix);
        reset(&mut self.f.series_suffix, &counter.suffix);
        reset(&mut self.f.series_start, "1");
        self.prompt = Some(Prompt::ChooseSeries { error: None });
    }

    pub fn confirm_series_choice(&mut self) {
        let result = (|| {
            if self.job.is_some() || self.has_invalid_fields() {
                return Err(t!("workflow.approval.series_busy").into());
            }
            let mut next = self.project.clone();
            let start = self
                .f
                .series_start
                .text
                .trim()
                .parse()
                .map_err(|_| t!("workflow.approval.series_start_invalid"))?;
            next.start_numbering_series(
                self.selected,
                self.f.series_prefix.text.clone(),
                self.f.series_suffix.text.clone(),
                start,
            )?;
            next.validate()?;
            if let Some(path) = &self.path {
                next.save(path)?;
            }
            Ok(next)
        })();
        match result {
            Err(error) => self.prompt = Some(Prompt::ChooseSeries { error: Some(error) }),
            Ok(next) => {
                self.project = next;
                self.touch();
                if self.path.is_some() {
                    self.saved_rev = self.history.id();
                }
                self.refresh_statuses();
                self.prompt = None;
                self.say(Tone::Good, t!("workflow.approval.series_started"));
            }
        }
    }

    pub fn approve_visible(&mut self, tx: &mut Tx) {
        if self.dirty() || self.path.is_none() {
            self.save(tx, AfterSave::Approve);
        } else {
            self.approve_saved();
            self.after_approval(tx);
        }
    }

    /// Once an approval asked for by "Approve and print sample" is saved, goes on to the sample.
    pub(super) fn after_approval(&mut self, tx: &mut Tx) {
        if !std::mem::take(&mut self.sample_after_approval) || self.job.is_some() {
            return;
        }
        let Some(id) = self.proof_approval else {
            return;
        };
        self.select_approval(id);
        self.open_tab(Tab::Press);
        if self.selected_printer().is_some() {
            return self.ask_sample();
        }
        self.sample_waiting = Some(id);
        self.menu = Some(Menu::Printer);
        tx.focus_when_shown(crate::ui_view::printer_panel_first(self), true);
        self.scan();
        self.continue_sample();
    }

    /// The sample waiting for a printer, once the open printer panel has one chosen.
    pub(super) fn continue_sample(&mut self) {
        let Some(id) = self.sample_waiting else {
            return;
        };
        if self.menu != Some(Menu::Printer)
            || self.tab != Tab::Press
            || self.selected_approval != Some(id)
            || self.job.is_some()
        {
            self.sample_waiting = None;
            return;
        }
        if self.selected_printer().is_some() && !self.scanning {
            self.sample_waiting = None;
            self.menu = None;
            self.ask_sample();
        }
    }

    pub(super) fn approve_saved(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if self.dirty() {
            return;
        }
        let Some(shown) = self.proof_context else {
            return self.say(Tone::Warn, t!("workflow.approval.no_valid_proof"));
        };
        let variant = &self.project.variants[self.selected];
        let now = peelwell::fields::Context::now(variant);
        match self
            .project
            .preview_date_matches(self.selected, &shown, &now)
        {
            Ok(true) => {}
            Ok(false) => {
                self.refresh_proof();
                return self.say(Tone::Warn, t!("workflow.approval.date_changed"));
            }
            Err(e) => return self.say(Tone::Bad, e),
        }
        if let Some(id) = self.proof_approval
            && self
                .approval_ix(id)
                .is_some_and(|i| self.project.approvals[i].date_blocker().is_none())
        {
            self.selected_approval = Some(id);
            self.reset_copies();
            return self.say(
                Tone::Info,
                t!("workflow.approval.already_approved", id = id),
            );
        }
        let mut next = self.project.clone();
        let before = next.approvals.len();
        let id = match next.approve_at(self.selected, shown) {
            Ok(id) => id,
            Err(e) => {
                return self.say(
                    Tone::Bad,
                    t!("workflow.approval.approve_failed", error = e.to_string()),
                );
            }
        };
        let approved = next.approvals.iter().find(|a| a.id == id);
        if approved.map(|a| &a.mask) != self.proof_mask.as_ref() {
            self.refresh_proof();
            return self.say(Tone::Warn, t!("workflow.approval.artwork_changed"));
        }
        if let Err(e) = next.save(&path) {
            return self.say(
                Tone::Bad,
                t!("workflow.approval.save_failed", error = e.to_string()),
            );
        }
        let quantity = approved.map_or(0, |a| a.quantity);
        self.project = next;
        self.selected_approval = Some(id);
        self.refresh_proof();
        self.refresh_statuses();
        self.reset_copies();
        if self.project.approvals.len() == before {
            // Only the quantity changed: the same approval now covers the new count.
            self.follow_queue();
            self.say(
                Tone::Good,
                t!(
                    "workflow.approval.quantity_updated",
                    id = id,
                    quantity = crate::i18n::count(quantity)
                ),
            );
        } else {
            self.say(Tone::Good, t!("workflow.approval.approved", id = id));
        }
    }

    // ---- Press -------------------------------------------------------------------------------

    /// Whether the selected proof can be approved again in another print mode now: it's the
    /// current proof of a saved design, its count is settled and labels remain to print.
    pub fn can_change_mode(&self, proof: &peelwell::Approval) -> bool {
        self.tab == Tab::Press
            && self.selected_approval == Some(proof.id)
            && self.path.is_some()
            && !self.dirty()
            && !self.has_invalid_fields()
            && self.job.is_none()
            && !self.scanning
            && self.link != Link::Checking
            && proof.original_id() == proof.id
            && proof.calibration_density.is_none()
            && proof.sent == proof.confirmed
            && proof.sent < proof.quantity
            && self.status_of(proof.id) == ApprovalStatus::Current
    }

    /// The verified printer is this model and lists high speed, with experimental printing on.
    pub fn verified_speed(&self, model: &str) -> bool {
        self.experimental()
            && matches!(&self.link, Link::Verified { info: Some(info), .. }
                if info.model == model && info.high_speed)
    }

    /// Approves the selected proof's remaining labels in `mode`, after the confirmation.
    pub fn confirm_mode(&mut self, id: u64, mode: peelwell::PrintMode) {
        let shown = matches!(self.prompt.take(), Some(Prompt::ApprovePrintMode { approval, mode: m })
            if (approval, m) == (id, mode));
        let Some(proof) = self.approval_ix(id).map(|i| &self.project.approvals[i]) else {
            return;
        };
        if !shown
            || !self.can_change_mode(proof)
            || mode == proof.print_mode
            || (mode == peelwell::PrintMode::Speed && !self.verified_speed(proof.printer_name()))
        {
            return self.say(Tone::Warn, t!("workflow.approval.mode_changed"));
        }
        let (Some(index), Some(path)) = (self.project.variant_of(proof), self.path.clone()) else {
            return;
        };
        let mut next = self.project.clone();
        let result = next
            .approve_with_mode(index, mode, self.experimental())
            .and_then(|id| next.save(&path).map(|()| id));
        match result {
            Ok(new_id) => {
                self.project = next;
                self.refresh_statuses();
                self.select_approval(new_id);
                self.refresh_proof();
                self.say(
                    Tone::Good,
                    match mode {
                        peelwell::PrintMode::Quality => {
                            t!("workflow.approval.approved_for_quality", id = new_id)
                        }
                        peelwell::PrintMode::Speed => {
                            t!("workflow.approval.approved_for_speed", id = new_id)
                        }
                    },
                );
            }
            Err(e) => self.say(
                Tone::Bad,
                t!("workflow.approval.approve_failed", error = e.to_string()),
            ),
        }
    }

    pub fn select_approval(&mut self, id: u64) {
        if self.selected_approval != Some(id) {
            self.selected_approval = Some(id);
            self.reset_copies();
        }
    }

    pub fn reset_copies(&mut self) {
        let one = self.prefs.settings.run_copies == crate::settings::RunCopies::One;
        let copies = self.selected_approval.map_or(1, |id| {
            if one {
                1
            } else {
                self.remaining_of(id)
                    .clamp(1, *peelwell::units::COPIES.end())
            }
        });
        reset(&mut self.f.copies, &copies.to_string());
        self.errors.copies = None;
    }

    pub(super) fn save_version(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let mut project = self.project.clone();
        if let Err(e) = project.capture_version().and_then(|_| project.save(&path)) {
            return self.say(Tone::Warn, e);
        }
        self.project = project;
        self.say(
            Tone::Good,
            t!(
                "workflow.approval.version_saved",
                number = self.project.versions.len()
            ),
        );
    }

    pub fn ask_extra(&mut self, original: u64) {
        reset(&mut self.f.reconcile, "1");
        self.errors.reconcile = None;
        self.prompt = Some(Prompt::ExtraRun(original));
    }

    pub fn review_extra(&mut self, original: u64) {
        if self.job.is_some() || self.selected_approval != Some(original) {
            return;
        }
        let Some(copies) =
            parse_count(&self.f.reconcile.text).filter(|n| peelwell::units::COPIES.contains(n))
        else {
            self.errors.reconcile = Some(t!("workflow.print.blocker.invalid_copies").into());
            return;
        };
        let experimental = self.experimental();
        let mut id = 0;
        if let Err(error) = self.persist_ledger(|p| {
            id = p.extra_run(original, copies, experimental)?;
            Ok(())
        }) {
            self.errors.reconcile = Some(error);
            return;
        }
        self.prompt = None;
        self.refresh_statuses();
        self.follow_queue();
        self.select_approval(id);
        reset(&mut self.f.copies, &copies.to_string());
        self.ask_print();
    }

    pub fn prepare_numbered_reprint(&mut self, original: u64) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.approval.wait_before_reprint"));
        }
        let Ok(number) = self.f.reprint_number.text.trim().parse() else {
            return self.say(Tone::Warn, t!("workflow.approval.reprint_number_invalid"));
        };
        let mut id = 0;
        if let Err(error) = self.persist_ledger_with(
            |p| {
                id = p.prepare_reprint(original, number)?;
                Ok(())
            },
            std::convert::identity,
        ) {
            return self.say(Tone::Warn, error);
        }
        self.refresh_statuses();
        self.select_approval(id);
        self.say(
            Tone::Good,
            t!("workflow.approval.reprint_prepared", number = number),
        );
    }

    pub fn prepare_repeat(&mut self, original: u64) {
        if self.dirty() || self.job.is_some() || self.status_of(original) != ApprovalStatus::Current
        {
            return self.say(Tone::Warn, t!("workflow.approval.repeat_needs_current"));
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        let mut candidate = self.project.clone();
        match candidate
            .repeat_approval(original, self.experimental())
            .and_then(|id| candidate.save(&path).map(|_| id))
        {
            Ok(id) => {
                self.project = candidate;
                self.refresh_statuses();
                self.select_approval(id);
                self.refresh_proof();
                self.open_tab(Tab::Press);
                self.say(Tone::Good, t!("workflow.approval.repeat_prepared"));
            }
            Err(e) => self.say(Tone::Bad, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparing_a_reprint_during_another_run_preserves_the_dispatch_file() {
        if !crate::ui::in_studio_sandbox() {
            return;
        }
        let mut s = Studio::boot();
        s.project.master.dynamic_fields = true;
        s.project.master.layers.push(peelwell::Layer {
            name: "Serial".into(),
            x: 8.,
            y: 8.,
            width: 245.,
            height: 44.,
            rotation: 0.,
            locked: false,
            hidden: false,
            group: None,
            kind: peelwell::LayerKind::text("{serial}", 20., true, "left"),
        });
        let prior = s.project.approve(0).unwrap();
        s.project.record_sent(prior, 1).unwrap();
        s.project.record_confirmed(prior, 1).unwrap();
        let active = s.project.approve(1).unwrap();
        s.project.record_sent(active, 1).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("running.peelwell");
        s.project.save(&path).unwrap();
        s.path = Some(path.clone());
        let mut dispatched = s.project.clone();
        s.job = Some(Job {
            _stock_print_guard: tempfile::tempfile().unwrap(),
            control: None,
            observed: Default::default(),
            started: std::time::Instant::now(),
            remainder: 0,
            approval: active,
            copies: 1,
            printer: "M3".into(),
            endpoint: "simulated-usb".into(),
            queued: false,
            saved_at_dispatch: std::sync::Arc::new(std::sync::Mutex::new(
                super::print::DispatchSnapshot {
                    project: dispatched.clone(),
                    writer: None,
                },
            )),
            test: false,
        });
        reset(&mut s.f.reprint_number, "1");
        s.prepare_numbered_reprint(prior);
        let notice = s.notice.as_ref().unwrap();
        assert!(matches!(notice.tone, Tone::Warn));
        assert_eq!(notice.text, t!("workflow.approval.wait_before_reprint"));
        assert_eq!(Project::load(&path).unwrap().approvals.len(), 2);
        dispatched.record_confirmed(active, 1).unwrap();
        dispatched.save(&path).unwrap();
    }
}
