//! Carrying a run across a roll change. When the labels run out or stop feeding, Press says
//! how many of the run printed and asks for a new roll. Once the printer reports one, the run
//! resumes on the same approval for exactly the labels it has left, after an optional test
//! label, and labels that came out crooked are recorded as misprints and replaced from the
//! same frozen dots.
//!
//! Nothing here relaxes a print check: every label still goes through the normal
//! confirmation, and the approval's model, printhead, media and roll checks.

use super::*;
use media::Blocker;
use peelwell::stock::supplies::Reported;

/// The run being carried across a roll change in this window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollChange {
    path: Option<PathBuf>,
    approval: u64,
    step: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Change the roll, check the printer, then print a test label or resume.
    Change,
    /// A test label printed on the new roll: did it print straight?
    Tested,
    /// Resume without a test label, or another one.
    Ready,
    /// The rest printed on the new roll.
    Resumed,
}

/// A test label printed for a proof outside a roll change, waiting for the owner's check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestCheck {
    path: Option<PathBuf>,
    approval: u64,
    /// The label was a line-up label from another design, not a test label of this proof.
    lineup: bool,
}

impl TestCheck {
    /// A line-up label printed before the run of `approval` in the design at `path`.
    pub(super) fn lineup(path: PathBuf, approval: u64) -> Self {
        TestCheck {
            path: Some(path),
            approval,
            lineup: true,
        }
    }
}

/// What Press shows for a run carried across a roll change.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Change the roll, then check the printer.
    RanOut,
    /// The printer still reports the roll that ran out.
    SameRoll,
    /// A new roll that stock doesn't record as loaded yet.
    RecordRoll(Box<Reported>),
    /// A new roll: print one test label first, or resume without.
    OfferTest,
    /// Did the test label print straight?
    CheckTest,
    /// Resume the labels left.
    Resume,
    /// The rest printed on the new roll.
    Resumed,
}

/// The run-out panel's figures and what to do next.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub stage: Stage,
    /// Usable labels counted as printed, and the usable labels the run is for.
    pub printed: u32,
    pub wanted: u32,
    /// Labels still to print on this approval.
    pub remaining: u32,
    /// Labels counted as the roll ran out, waiting for the owner's check.
    pub held: u32,
    /// Misprints without a replacement yet.
    pub unreplaced: u32,
    /// Numbered runs reprint by serial, so they get no test label or replacements.
    pub numbered: bool,
    /// What stops the next print, and its fix.
    pub blocker: Option<Blocker>,
}

impl Studio {
    /// The roll change for the selected proof, when its run stopped because the labels ran
    /// out, or it has just resumed on a new roll. `None` while a job prints.
    pub fn roll_change(&self) -> Option<View> {
        if self.job.is_some() {
            return None;
        }
        let proof = self.selected_proof()?;
        let spent = proof.segments.iter().rev().find(|s| s.ran_out);
        let step = match self.roll_change_of(proof.id) {
            Some(change) => change.step,
            None if proof.segments.last().is_some_and(|s| s.ran_out) => Step::Change,
            None => return None,
        };
        let (remaining, held) = (proof.remaining(), proof.unconfirmed());
        if step != Step::Resumed && remaining == 0 && held == 0 {
            return None;
        }
        let numbered = proof.reserves_numbers();
        let checked = matches!(&self.link, Link::Verified { info: Some(_), .. });
        let stage = match step {
            Step::Resumed => Stage::Resumed,
            Step::Tested => Stage::CheckTest,
            Step::Ready => Stage::Resume,
            Step::Change if !checked => Stage::RanOut,
            Step::Change => {
                let reported_tag = self.roll_status().map(|r| r.tag);
                let has_id = |tag: &[u8; 8]| tag.iter().any(|&b| b != 0);
                let same = spent
                    .and_then(|s| s.roll)
                    .is_some_and(|r| has_id(&r.tag) && reported_tag == Some(r.tag));
                if same {
                    Stage::SameRoll
                } else if let Some(reported) = self
                    .reported_roll()
                    .filter(|_| self.loaded_stock().is_some())
                {
                    Stage::RecordRoll(Box::new(reported))
                } else if numbered {
                    Stage::Resume
                } else {
                    Stage::OfferTest
                }
            }
        };
        let blocker = match stage {
            Stage::OfferTest => self.blocker_for(1),
            Stage::CheckTest | Stage::Resume if remaining > 0 => {
                self.blocker_for(resume_copies(remaining))
            }
            _ => None,
        };
        Some(View {
            stage,
            printed: proof.good(),
            wanted: proof.wanted(),
            remaining,
            held,
            unreplaced: proof.unreplaced(),
            numbered,
            blocker,
        })
    }

    fn roll_change_of(&self, approval: u64) -> Option<&RollChange> {
        self.roll_change
            .as_ref()
            .filter(|c| c.approval == approval && c.path == self.path)
    }

    fn set_roll_step(&mut self, approval: u64, step: Step) {
        self.roll_change = Some(RollChange {
            path: self.path.clone(),
            approval,
            step,
        });
    }

    /// The selected proof, when Press may act on its roll change now.
    fn roll_change_proof(&self) -> Option<u64> {
        if self.job.is_some() {
            return None;
        }
        self.selected_approval
            .filter(|&id| self.approval_ix(id).is_some())
    }

    /// One test label of the selected proof on the new roll, through the print confirmation.
    /// Once it prints it's recorded as a misprint, so the labels left stay the same.
    pub fn ask_test_label(&mut self) {
        let Some(approval) = self.roll_change_proof() else {
            return;
        };
        if self.roll_change_of(approval).is_none() {
            self.set_roll_step(approval, Step::Change);
        }
        self.ask_print_of(Some(1));
        if let Some(review) = &mut self.pending_send {
            review.test = true;
        }
    }

    /// Whether one label of `approval` prints as a test label. A numbered run reprints by
    /// serial instead, so its sample counts like any other label.
    pub fn tests_with_label(&self, approval: u64) -> bool {
        self.approval_ix(approval)
            .is_some_and(|ix| !self.project.approvals[ix].reserves_numbers())
    }

    /// The labels the selected proof still has to print, while a test label printed outside
    /// a roll change waits for the owner to say whether it printed straight.
    pub fn test_check(&self) -> Option<u32> {
        if self.job.is_some() {
            return None;
        }
        let check = self.test_check.as_ref()?;
        let approval = self.selected_approval?;
        if check.approval != approval || check.path != self.path {
            return None;
        }
        if self.roll_change_of(approval).is_some() {
            return None;
        }
        Some(self.remaining_of(approval)).filter(|&n| n > 0)
    }

    /// Whether the label waiting for the owner's check was a line-up label.
    pub fn lineup_check(&self) -> bool {
        self.test_check().is_some() && self.test_check.as_ref().is_some_and(|c| c.lineup)
    }

    /// The test label printed straight: print every label the run still has, through the
    /// normal confirmation. A printer's first sample is accepted with it.
    pub fn print_after_test(&mut self) {
        let Some(remaining) = self.test_check() else {
            return;
        };
        self.test_check = None;
        self.accept_sample();
        reset(&mut self.f.copies, &resume_copies(remaining).to_string());
        self.errors.copies = None;
        self.ask_print();
    }

    /// The print confirmation under review is for a test label.
    pub fn test_label_pending(&self) -> bool {
        self.pending_send.as_ref().is_some_and(|r| r.test)
    }

    /// Resumes the selected proof's run for every label it has left, through the print
    /// confirmation: the same approval, with nothing approved or queued again.
    pub fn resume_run(&mut self) {
        let Some(approval) = self.roll_change_proof() else {
            return;
        };
        let remaining = self.remaining_of(approval);
        if remaining == 0 {
            return;
        }
        self.set_roll_step(approval, Step::Ready);
        reset(&mut self.f.copies, &resume_copies(remaining).to_string());
        self.errors.copies = None;
        self.ask_print();
    }

    /// Clears the finished roll change from Press.
    pub fn close_roll_change(&mut self) {
        self.roll_change = None;
    }

    /// Asks how many printed labels of `approval` came out crooked or unusable.
    pub fn ask_misprints(&mut self, approval: u64) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.print.wait_before_reconciling"));
        }
        reset(&mut self.f.reconcile, "");
        self.errors.reconcile = None;
        self.prompt = Some(Prompt::Misprints { approval });
    }

    /// Records the labels the owner counted as crooked as misprints of `approval`. Its
    /// confirmed count stays; the replacements are offered next.
    pub fn confirm_misprints(&mut self, approval: u64) {
        if self.job.is_some() {
            return self.say(Tone::Warn, t!("workflow.print.wait_before_reconciling"));
        }
        let good = self
            .approval_ix(approval)
            .map_or(0, |ix| self.project.approvals[ix].good());
        let count = match parse_count(&self.f.reconcile.text) {
            Some(n) if (1..=good).contains(&n) => n,
            _ => {
                self.errors.reconcile = Some(tn!("workflow.misprints.range", good));
                return;
            }
        };
        match self.persist_ledger(|p| p.record_misprints(approval, count)) {
            Ok(()) => {
                self.prompt = None;
                self.say(
                    Tone::Good,
                    tn!("workflow.misprints.recorded", count, id = approval),
                );
            }
            Err(error) => self.errors.reconcile = Some(error),
        }
    }

    /// Adds a replacement for every unreplaced misprint of the selected proof, then opens the
    /// print confirmation for them. While the run still waits for a new roll, they join the
    /// labels it resumes with.
    pub fn print_replacements(&mut self) {
        let Some(approval) = self.roll_change_proof() else {
            return;
        };
        let Some(count) = self
            .approval_ix(approval)
            .map(|ix| self.project.approvals[ix].unreplaced())
            .filter(|&n| n > 0)
        else {
            return;
        };
        if let Err(error) = self.persist_ledger(|p| {
            p.add_replacements(approval, count, peelwell::ApprovalOrigin::Person)
        }) {
            return self.say(Tone::Warn, error);
        }
        self.follow_queue();
        self.reset_copies();
        let waiting = self
            .roll_change()
            .is_some_and(|v| !matches!(v.stage, Stage::Resumed));
        if waiting {
            return self.say(
                Tone::Good,
                tn!("press.roll_change.replacements_added", count, id = approval),
            );
        }
        let remaining = self.remaining_of(approval);
        reset(&mut self.f.copies, &resume_copies(remaining).to_string());
        self.ask_print();
    }

    /// Follows a finished job of `approval` through the roll change: a run-out starts one, a
    /// test label asks whether it printed straight, and a resumed run finishes it.
    pub(super) fn after_roll_change_print(
        &mut self,
        approval: u64,
        test: bool,
        ran_out: bool,
        printed: bool,
        test_label: Option<Result<(), String>>,
    ) {
        if ran_out {
            return self.set_roll_step(approval, Step::Change);
        }
        if !printed {
            return;
        }
        // Any other label of the proof printing ends the wait for a check of its test label.
        if !test
            && self
                .test_check
                .as_ref()
                .is_some_and(|c| c.approval == approval)
        {
            self.test_check = None;
        }
        let Some(step) = self.roll_change_of(approval).map(|c| c.step) else {
            if test {
                self.after_test_label(approval, test_label);
            }
            return;
        };
        if test {
            match test_label {
                Some(Ok(())) => {
                    self.set_roll_step(approval, Step::Tested);
                    self.say(Tone::Good, t!("workflow.roll_change.test_recorded"));
                }
                Some(Err(error)) => self.say(
                    Tone::Warn,
                    t!("workflow.roll_change.test_not_recorded", error = error),
                ),
                None => {}
            }
        } else if step != Step::Resumed && self.remaining_of(approval) == 0 {
            self.set_roll_step(approval, Step::Resumed);
        }
    }
}

impl Studio {
    /// A test label printed outside a roll change: ask whether it printed straight.
    fn after_test_label(&mut self, approval: u64, recorded: Option<Result<(), String>>) {
        match recorded {
            Some(Ok(())) => {
                self.test_check = Some(TestCheck {
                    path: self.path.clone(),
                    approval,
                    lineup: false,
                });
                self.say(Tone::Good, t!("workflow.roll_change.test_recorded"));
            }
            Some(Err(error)) => self.say(
                Tone::Warn,
                t!("workflow.roll_change.test_not_recorded", error = error),
            ),
            None => {}
        }
    }
}

/// The copies a resume asks for: everything left, within what one job can print.
fn resume_copies(remaining: u32) -> u32 {
    remaining.clamp(1, *peelwell::units::COPIES.end())
}
