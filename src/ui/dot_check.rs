//! The dot check of the proof on the canvas. Like the variant thumbnails it runs off the
//! typing path: the poll hook waits until edits have been quiet for a moment, then checks the
//! selected variant's proof once. Until then the last result stays in the status line and its
//! markers hide, since the dots under them may have moved.

use peelwell::dotcheck::Report;
use rune::Tx;

use super::Studio;

/// How long edits must be quiet before the dot check runs, in seconds.
const QUIET: f64 = 0.3;

/// What a check was made from: the document's generation and revision, and the variant.
type Stamp = (u64, u64, usize);

#[derive(Default)]
pub struct DotCheck {
    /// The last finished check, including a failed calculation.
    result: Option<(Stamp, Result<Report, String>)>,
    pending: Option<(Stamp, std::thread::JoinHandle<Result<Report, String>>)>,
    /// The proof last seen and the clock when it was first seen.
    seen: Option<(Stamp, f64)>,
    /// The finding the pointer rests on in the dot check list.
    pub hovered: Option<usize>,
}

impl DotCheck {
    fn finish(
        &mut self,
        current: Stamp,
        drawn: Stamp,
        work: std::thread::JoinHandle<Result<Report, String>>,
    ) -> bool {
        let report = work
            .join()
            .unwrap_or_else(|_| Err(t!("dots.stopped").into()));
        if current != drawn {
            return false;
        }
        self.result = Some((drawn, report));
        true
    }

    /// The latest result, current or not.
    pub fn report(&self) -> Option<&Report> {
        self.result.as_ref().and_then(|(_, r)| r.as_ref().ok())
    }
}

impl Studio {
    pub fn dot_check_error(&self) -> Option<&str> {
        self.dot_check
            .result
            .as_ref()
            .filter(|(stamp, _)| *stamp == self.dot_stamp())
            .and_then(|(_, r)| r.as_ref().err())
            .map(String::as_str)
    }

    pub fn retry_dot_check(&mut self) {
        self.dot_check.result = None;
        self.dot_check.seen = None;
    }

    fn dot_stamp(&self) -> Stamp {
        (self.generation, self.proof_revision, self.selected)
    }

    /// The dot check, if it matches the proof on screen now.
    pub fn current_dot_check(&self) -> Option<&Report> {
        self.dot_check
            .result
            .as_ref()
            .filter(|(stamp, _)| *stamp == self.dot_stamp() && self.proof_mask.is_some())
            .and_then(|(_, r)| r.as_ref().ok())
    }

    /// Warnings in the current dot check, for the approval card. Zero until it has run.
    pub fn dot_warnings(&self) -> usize {
        self.current_dot_check().map_or(0, Report::warnings)
    }

    /// Barcode advisories in the current dot check, for the approval card.
    pub fn dot_advisories(&self) -> usize {
        self.current_dot_check().map_or(0, Report::advisories)
    }

    /// Checks the proof's dots once edits have been quiet. Called at the start of every frame;
    /// true when the view needs rebuilding.
    pub fn poll_dot_check(&mut self, clock: f64, tx: &mut Tx) -> bool {
        if self.proof_mask.is_none() || !self.design_shown() {
            return false;
        }
        let stamp = self.dot_stamp();
        if self
            .dot_check
            .result
            .as_ref()
            .is_some_and(|(s, _)| *s == stamp)
        {
            return false;
        }
        let since = match self.dot_check.seen {
            Some((s, at)) if s == stamp => at,
            _ => {
                self.dot_check.seen = Some((stamp, clock));
                clock
            }
        };
        if clock - since < QUIET {
            tx.wake_at(since + QUIET);
            return false;
        }
        if self.dot_check.pending.is_none() {
            let Some(variant) = self.project.variants.get(self.selected).cloned() else {
                return false;
            };
            let context = self
                .proof_context
                .unwrap_or_else(|| peelwell::fields::Context::now(&variant));
            let master = self.project.fitted_master(&context).map(|m| m.into_owned());
            let profile = self.design_profile().cloned();
            match std::thread::Builder::new()
                .name("peelwell-dot-check".into())
                .spawn(move || {
                    peelwell::dotcheck::check_with_profile(
                        &master?,
                        &variant,
                        &context,
                        profile.as_ref(),
                    )
                }) {
                Ok(work) => self.dot_check.pending = Some((stamp, work)),
                Err(error) => {
                    self.dot_check.result = Some((stamp, Err(error.to_string())));
                    return true;
                }
            }
        }
        if self
            .dot_check
            .pending
            .as_ref()
            .is_some_and(|(_, work)| !work.is_finished())
            && !rune::tooling::is_headless()
        {
            tx.wake_after(std::time::Duration::from_millis(16));
            return false;
        }
        if let Some((drawn, work)) = self.dot_check.pending.take()
            && !self.dot_check.finish(stamp, drawn, work)
        {
            tx.wake_after(std::time::Duration::from_millis(1));
            return false;
        }
        if self
            .dot_check
            .hovered
            .is_some_and(|i| i >= self.current_dot_check().map_or(0, |r| r.findings.len()))
        {
            self.dot_check.hovered = None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dot_check_discards_an_earlier_proof_or_variant() {
        let mut check = DotCheck::default();
        for current in [(2, 1, 0), (1, 2, 0), (1, 1, 1)] {
            assert!(!check.finish(
                current,
                (1, 1, 0),
                std::thread::spawn(|| Err("failed".into()))
            ));
            assert!(check.result.is_none());
        }
        assert!(check.finish(
            (1, 1, 0),
            (1, 1, 0),
            std::thread::spawn(|| Err("failed".into()))
        ));
        assert!(check.result.is_some());
    }
}
