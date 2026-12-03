//! All-variant proof analysis, requested only while its inspector is open.
use super::Studio;
use peelwell::refine::Report;
use rune::Tx;
use std::thread::JoinHandle;

type Stamp = (u64, u64, u64);
type Analysis = Result<Report, String>;

#[derive(Default)]
pub struct Refinement {
    pub open: bool,
    pub measuring: bool,
    pub issues_page: usize,
    pub dots_page: usize,
    pub quality_page: usize,
    pub expanded: Option<usize>,
    result: Option<(Stamp, Analysis)>,
    running: Option<(Stamp, JoinHandle<Analysis>)>,
}

impl Studio {
    pub fn refinement_result(&self) -> Option<&Analysis> {
        self.refinement
            .result
            .as_ref()
            .filter(|(stamp, _)| *stamp == (self.generation, self.rev, self.proof_revision))
            .map(|(_, r)| r)
    }
    pub fn apply_refinement(&mut self, index: usize) {
        if self.job.is_some() {
            return;
        }
        let Some((stamp, Ok(report))) = &self.refinement.result else {
            return;
        };
        if *stamp != (self.generation, self.rev, self.proof_revision) {
            return;
        }
        let Some(fix) = report
            .issues
            .get(index)
            .and_then(|issue| issue.fix.as_ref())
        else {
            return;
        };
        match fix.apply(&mut self.project) {
            Ok(()) => self.finish_canvas_edit(),
            Err(e) => self.say(super::Tone::Warn, e),
        }
    }
    pub fn poll_refinement(&mut self, tx: &mut Tx) -> bool {
        if !self.refinement.open || !self.design_shown() || self.refinement_result().is_some() {
            return false;
        }
        let stamp = (self.generation, self.rev, self.proof_revision);
        if self.refinement.running.is_none() {
            let project = self.project.clone();
            let profile = self.media_profile.clone();
            match std::thread::Builder::new()
                .name("peelwell-layout".into())
                .spawn(move || {
                    peelwell::refine::refine_with_profiles(
                        &project,
                        peelwell::refine::DEFAULT_CLEARANCE,
                        profile.as_slice(),
                    )
                }) {
                Ok(handle) => self.refinement.running = Some((stamp, handle)),
                Err(e) => {
                    self.refinement.result = Some((stamp, Err(e.to_string())));
                    return true;
                }
            }
        }
        if self
            .refinement
            .running
            .as_ref()
            .is_some_and(|(_, h)| !h.is_finished())
            && !rune::tooling::is_headless()
        {
            tx.wake_after(std::time::Duration::from_millis(32));
            return false;
        }
        if let Some((source, handle)) = self.refinement.running.take() {
            self.refinement.result = Some((
                source,
                handle
                    .join()
                    .unwrap_or_else(|_| Err(t!("refine.failed").into())),
            ));
            if source != stamp {
                tx.wake_after(std::time::Duration::from_millis(1));
            }
        }
        true
    }
}
