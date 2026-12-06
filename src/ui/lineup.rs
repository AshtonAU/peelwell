//! Line-up labels. The first labels on a new roll can print crooked. Instead of a test label of
//! the job, Press can print one of the owner's own designs, listed in Settings ▸ Printers and
//! connections, to line the roll up: a promotional label to keep rather than a wasted copy.
//!
//! The job's counts never change. The line-up design is opened in the job's place for its
//! print confirmation and run, so its label goes through every check any print does and is
//! counted on the line-up design's own approval. Then the job's design opens again and Press
//! asks whether the label printed straight, as it does after a test label.

use super::*;
use roll_change::TestCheck;

/// A line-up design from Settings, as it was on disk when Press last read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub path: PathBuf,
    /// The design's title.
    pub name: String,
    /// The printer model and label size, width then height in millimetres, of each current
    /// approved proof that can print.
    proofs: Vec<(String, f32, f32)>,
}

/// A line-up label on its way. The line-up design is open; the job's design waits to be
/// opened again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trip {
    job: PathBuf,
    approval: u64,
    design: PathBuf,
    proof: u64,
    name: String,
    /// The line-up proof's confirmed count before its label was sent.
    confirmed: u32,
}

/// Sizes within this many millimetres are the same label.
const SAME_SIZE_MM: f32 = 0.05;

/// A current, approved proof of `project` that may print now, as far as its own design says.
fn printable(project: &Project, proof: &peelwell::Approval) -> bool {
    proof.original_id() == proof.id && project.is_current(proof) && proof.date_blocker().is_none()
}

/// Whether `proof` is laid out for the printer model `model` on labels `width` × `height` mm.
fn fits(proof: &peelwell::Approval, model: &str, width: f32, height: f32) -> bool {
    proof.printer_name() == model
        && (proof.width_mm - width).abs() < SAME_SIZE_MM
        && (proof.height_mm - height).abs() < SAME_SIZE_MM
}

impl Candidate {
    fn read(path: &Path) -> Option<Self> {
        let project = Project::load(path).ok()?;
        let proofs = project
            .approvals
            .iter()
            .filter(|a| printable(&project, a))
            .map(|a| (a.printer_name().to_owned(), a.width_mm, a.height_mm))
            .collect();
        Some(Candidate {
            path: path.to_path_buf(),
            name: project.title.clone(),
            proofs,
        })
    }

    fn fits(&self, model: &str, width: f32, height: f32) -> bool {
        self.proofs.iter().any(|(m, w, h)| {
            m == model && (w - width).abs() < SAME_SIZE_MM && (h - height).abs() < SAME_SIZE_MM
        })
    }
}

impl Studio {
    /// Reads the line-up designs listed in Settings again.
    pub(super) fn refresh_lineup(&mut self) {
        self.lineup_designs = self
            .prefs
            .settings
            .lineup_designs
            .iter()
            .filter_map(|path| Candidate::read(path))
            .collect();
    }

    /// The line-up design Press offers for the selected proof: the first in Settings with a
    /// current proof for the same printer model and label size. `None` while a job prints.
    pub fn lineup_design(&self) -> Option<&Candidate> {
        if self.job.is_some() || self.lineup.is_some() {
            return None;
        }
        let proof = self.selected_proof()?;
        let job = self.path.as_deref();
        self.lineup_designs.iter().find(|c| {
            Some(c.path.as_path()) != job
                && c.fits(proof.printer_name(), proof.width_mm, proof.height_mm)
        })
    }

    /// One label of the matching line-up design on the loaded roll. The line-up design opens
    /// in the job's place for the normal print confirmation; once that closes, printed or
    /// not, the job's design opens again.
    pub fn ask_lineup_label(&mut self) {
        if self.job.is_some() || self.lineup.is_some() {
            return;
        }
        let Some((approval, model, width, height)) = self
            .selected_proof()
            .map(|p| (p.id, p.printer_name().to_owned(), p.width_mm, p.height_mm))
        else {
            return;
        };
        let Some(job) = self.path.clone().filter(|_| !self.dirty()) else {
            return self.say(Tone::Warn, t!("workflow.print.blocker.save_first"));
        };
        // Read the list again, so a line-up design approved or changed since is used as it is.
        self.refresh_lineup();
        let Some(design) = self.lineup_design().map(|c| c.path.clone()) else {
            return self.say(Tone::Warn, t!("workflow.lineup.no_match"));
        };
        let mut project = match Project::load(&design) {
            Ok(project) => project,
            Err(error) => {
                return self.say(Tone::Warn, t!("workflow.lineup.open_failed", error = error));
            }
        };
        let Some(ix) = project
            .approvals
            .iter()
            .position(|a| printable(&project, a) && fits(a, &model, width, height))
        else {
            return self.say(Tone::Warn, t!("workflow.lineup.no_match"));
        };
        let proof = project.approvals[ix].id;
        // A line-up design prints for as long as it's wanted: once its run is used up, each
        // line-up label is one extra copy of the same proof.
        if project.approvals[ix].remaining() == 0
            && let Err(error) = project
                .extra_run(proof, 1, self.experimental())
                .and_then(|_| project.save(&design))
        {
            return self.say(Tone::Warn, t!("workflow.lineup.open_failed", error = error));
        }
        let confirmed = project.approvals[ix].confirmed;
        let name = project.title.clone();
        // A roll or ribbon change the person has just confirmed is answered by this label.
        self.supply_change = None;
        self.test_check = None;
        self.replace_project(project, Some(design.clone()), false);
        self.link_document(&design, None, None);
        self.tab = Tab::Press;
        let trip = Trip {
            job,
            approval,
            design,
            proof,
            name,
            confirmed,
        };
        if self.prompt.is_some() {
            // The line-up design's identity conflicts with another design: open the job again.
            self.prompt = None;
            self.return_to_job(trip, false);
            return self.say(Tone::Warn, t!("workflow.queue.identity_conflict"));
        }
        self.lineup = Some(trip);
        self.select_approval(proof);
        self.ask_print_of(Some(1));
        if !matches!(self.prompt, Some(Prompt::ConfirmPrint { .. })) {
            // It can't print now; the reason stays on screen over the job's design.
            if let Some(trip) = self.lineup.take() {
                self.return_to_job(trip, false);
            }
        }
    }

    /// The print confirmation under review is for a line-up label.
    pub fn lineup_label_pending(&self) -> bool {
        self.lineup.as_ref().is_some_and(|trip| {
            self.path.as_deref() == Some(trip.design.as_path())
                && self
                    .pending_send
                    .as_ref()
                    .is_some_and(|r| r.approval == trip.proof)
        })
    }

    /// Opens the job's design again once the line-up label's confirmation has closed and any
    /// job it started has finished. Returns whether anything changed.
    pub fn poll_lineup(&mut self) -> bool {
        if self.lineup.is_none() || self.job.is_some() || self.prompt.is_some() {
            return false;
        }
        let Some(trip) = self.lineup.take() else {
            return false;
        };
        // Something else was opened meanwhile: that's where the person is now.
        if self.path.as_deref() != Some(trip.design.as_path()) {
            return true;
        }
        let proof = self
            .approval_ix(trip.proof)
            .map(|ix| &self.project.approvals[ix]);
        // A label that may or may not have printed is counted here first, like any other.
        if proof.is_some_and(|p| p.unconfirmed() > 0) {
            let job = trip
                .job
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            self.say(Tone::Warn, t!("workflow.lineup.count_first", design = job));
            return true;
        }
        let printed = proof.is_some_and(|p| p.confirmed > trip.confirmed);
        self.return_to_job(trip, printed);
        true
    }

    fn return_to_job(&mut self, trip: Trip, printed: bool) {
        match Project::load(&trip.job) {
            Ok(project) => {
                self.replace_project(project, Some(trip.job.clone()), false);
                self.link_document(&trip.job, None, None);
                self.tab = Tab::Press;
                if self.approval_ix(trip.approval).is_some() {
                    self.select_approval(trip.approval);
                }
                if printed {
                    self.test_check = Some(TestCheck::lineup(trip.job, trip.approval));
                    self.say(Tone::Good, t!("workflow.lineup.printed", name = trip.name));
                }
                self.refresh_lineup();
            }
            Err(error) => self.say(
                Tone::Bad,
                t!("workflow.lineup.reopen_failed", error = error),
            ),
        }
    }

    /// Adds a line-up design to Settings.
    pub fn add_lineup_design(&mut self, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if self.prefs.settings.lineup_designs.contains(&path) {
            return;
        }
        if self.prefs.settings.lineup_designs.len() >= peelwell::units::MAX_LINEUP_DESIGNS {
            return self.say(Tone::Warn, t!("workflow.lineup.limit"));
        }
        self.change_settings(|s| s.lineup_designs.push(path));
        self.refresh_lineup();
    }

    /// Removes the line-up design at `index` from Settings. The design file stays.
    pub fn remove_lineup_design(&mut self, index: usize) {
        self.change_settings(|s| {
            if index < s.lineup_designs.len() {
                s.lineup_designs.remove(index);
            }
        });
        self.refresh_lineup();
    }
}
