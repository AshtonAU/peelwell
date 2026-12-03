//! Only editable artwork goes on the undo stack. Saved approvals and production counts
//! always belong to the current document.
use super::*;
use peelwell::DesignVersion;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

struct Revision {
    id: u64,
    artwork: DesignVersion,
    card: Option<peelwell::order::JobCard>,
}

impl Revision {
    fn same_content(&self, other: &Revision) -> bool {
        self.artwork == other.artwork && self.card == other.card
    }

    fn apply(&self, project: &mut Project) {
        project.job_card.clone_from(&self.card);
        project.master.clone_from(&self.artwork.master);
        project.title.clone_from(&self.artwork.title);
        project.variants.clone_from(&self.artwork.variants);
    }
}

pub(super) struct History {
    current: Revision,
    undo: VecDeque<Revision>,
    redo: Vec<Revision>,
    focus: Option<String>,
    typing: Option<(String, usize, Instant)>,
    pub(super) master_revision: u64,
    /// The last answer to [`History::differs`]: the current and saved revision ids and
    /// whether their artwork differs. A revision's artwork never changes once recorded.
    compared: std::cell::Cell<Option<(u64, u64, bool)>>,
}

impl History {
    pub(super) fn new(project: &Project) -> Self {
        Self {
            current: Revision {
                id: 0,
                artwork: project.artwork_version(),
                card: project.job_card.clone(),
            },
            undo: VecDeque::new(),
            redo: Vec::new(),
            focus: None,
            typing: None,
            master_revision: 0,
            compared: Default::default(),
        }
    }
    pub(super) fn id(&self) -> u64 {
        self.current.id
    }

    /// Whether the current artwork differs from the revision saved as `saved`. Editing back
    /// to the saved artwork, by hand or with Undo, leaves nothing unsaved. A saved revision
    /// no longer in the history (or `u64::MAX`, for a design never saved as shown) differs.
    pub(super) fn differs(&self, saved: u64) -> bool {
        let id = self.current.id;
        if id == saved {
            return false;
        }
        if let Some((at, against, differs)) = self.compared.get()
            && (at, against) == (id, saved)
        {
            return differs;
        }
        let differs = self
            .undo
            .iter()
            .chain(&self.redo)
            .find(|r| r.id == saved)
            .is_none_or(|r| !r.same_content(&self.current));
        self.compared.set(Some((id, saved, differs)));
        differs
    }

    /// Whether `project`'s artwork is still the current revision's: false while a gesture on
    /// the canvas has moved something it hasn't recorded yet.
    pub(super) fn holds(&self, project: &Project) -> bool {
        project.master == self.current.artwork.master
    }
    pub(super) fn end_typing(&mut self) {
        self.typing = None;
    }

    fn observe_focus(&mut self, key: Option<&str>) {
        if self.focus.as_deref() != key {
            self.end_typing();
            self.focus = key.map(str::to_owned);
        }
    }

    pub(super) fn record(
        &mut self,
        project: &Project,
        id: u64,
        typing: Option<(&str, usize, bool)>,
        saved: u64,
        now: Instant,
    ) {
        let next = Revision {
            id,
            artwork: project.artwork_version(),
            card: project.job_card.clone(),
        };
        if next.card != self.current.card || next.artwork != self.current.artwork {
            let merge = self.current.id != saved
                && typing.zip(self.typing.as_ref()).is_some_and(
                    |((field, row, _), (previous, previous_row, at))| {
                        field == previous
                            && row == *previous_row
                            && now.duration_since(*at) < Duration::from_millis(900)
                    },
                );
            self.typing = typing.and_then(|(field, row, boundary)| {
                (!boundary).then(|| (field.to_owned(), row, now))
            });
            if self.current.artwork.master != next.artwork.master {
                self.master_revision += 1;
            }
            let previous = std::mem::replace(&mut self.current, next);
            if !merge {
                if self.undo.len() >= 100 {
                    self.undo.pop_front();
                }
                self.undo.push_back(previous);
            }
            self.redo.clear();
        }
    }
    fn step(&mut self, redo: bool) -> Option<&Revision> {
        self.end_typing();
        self.master_revision += 1;
        if redo {
            let next = self.redo.pop()?;
            self.undo
                .push_back(std::mem::replace(&mut self.current, next));
        } else {
            let prev = self.undo.pop_back()?;
            self.redo.push(std::mem::replace(&mut self.current, prev));
        }
        Some(&self.current)
    }
}

impl Studio {
    pub fn observe_edit_focus(&mut self, key: Option<&str>) {
        self.history.observe_focus(key);
    }

    pub fn history_key(&mut self, ev: &rune::KeyEvent) -> bool {
        if !ev.is_command('z') || self.job.is_some() {
            return false;
        }
        self.history_step(ev.mods.shift);
        true
    }
    #[cfg(unix)]
    pub(super) fn save_history_step(
        &mut self,
        path: &std::path::Path,
        redo: bool,
    ) -> Result<(), String> {
        let revision = if redo {
            self.history.redo.last()
        } else {
            self.history.undo.back()
        }
        .ok_or(if redo {
            "There is nothing to redo."
        } else {
            "There is nothing to undo."
        })?;
        let mut next = self.project.clone();
        revision.apply(&mut next);
        peelwell::agent::save_window_order(&next, path)?;
        self.history_step(redo);
        self.project = next;
        self.saved_rev = self.history.id();
        Ok(())
    }
    pub fn history_step(&mut self, redo: bool) {
        if self.job.is_some() {
            return;
        }
        let Some(revision) = self.history.step(redo) else {
            return;
        };
        revision.apply(&mut self.project);
        self.selected = self
            .selected
            .min(self.project.variants.len().saturating_sub(1));
        self.canvas
            .selected
            .retain(|&i| i < self.project.master.layers.len());
        self.canvas.inline = None;
        self.rev += 1;
        self.errors = Default::default();
        self.load_fields();
        self.refresh_proof();
        self.refresh_statuses();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaving_a_field_ends_its_typing_group() {
        let mut p = Project::demo();
        p.title.clear();
        let mut history = History::new(&p);
        let now = Instant::now();
        history.observe_focus(Some("title"));
        p.title.push('A');
        history.record(&p, 1, Some(("title", 0, false)), 0, now);
        history.observe_focus(Some("name"));
        history.observe_focus(Some("title"));
        p.title.push('B');
        history.record(&p, 2, Some(("title", 0, false)), 0, now);
        assert_eq!(history.step(false).unwrap().artwork.title, "A");
    }

    #[test]
    fn a_pause_of_900ms_starts_a_new_undo_group() {
        let mut project = Project::demo();
        project.title.clear();
        let mut history = History::new(&project);
        let start = Instant::now();
        for (id, elapsed, letter) in [(1, 0, 'A'), (2, 899, 'B'), (3, 1799, 'C')] {
            project.title.push(letter);
            history.record(
                &project,
                id,
                Some(("title", 0, false)),
                0,
                start + Duration::from_millis(elapsed),
            );
        }
        assert_eq!(history.step(false).unwrap().artwork.title, "AB");
        assert_eq!(history.step(false).unwrap().artwork.title, "");
    }

    #[test]
    fn words_and_saves_split_undo_and_a_new_edit_clears_redo() {
        let mut p = Project::demo();
        p.title.clear();
        let mut h = History::new(&p);
        let now = Instant::now();
        for (i, c) in "wax seal".chars().enumerate() {
            p.title.push(c);
            h.record(&p, i as u64 + 1, Some(("title", 0, c == ' ')), 0, now);
        }
        assert_eq!(h.step(false).unwrap().artwork.title, "wax ");
        assert_eq!(h.step(false).unwrap().artwork.title, "");
        assert_eq!(h.step(true).unwrap().artwork.title, "wax ");
        p.title = "wax mark".into();
        h.record(&p, 10, Some(("title", 0, false)), 0, now);
        assert!(h.step(true).is_none());
        let saved = h.id();
        p.title.push('s');
        h.record(&p, 11, Some(("title", 0, false)), saved, now);
        assert_eq!(h.step(false).unwrap().artwork.title, "wax mark");
    }

    #[test]
    fn editing_back_to_the_saved_artwork_leaves_nothing_unsaved() {
        let mut p = Project::demo();
        let saved_title = p.title.clone();
        let mut h = History::new(&p);
        let now = Instant::now();
        assert!(!h.differs(0));
        p.title.push('x');
        h.record(&p, 1, Some(("title", 0, false)), 0, now);
        assert!(h.differs(0));
        p.title = saved_title;
        h.record(&p, 2, None, 0, now);
        assert_ne!(h.id(), 0);
        assert!(!h.differs(0));
        p.variants[0].quantity += 1;
        h.record(&p, 3, None, 0, now);
        assert!(h.differs(0));
        // A design shown but never saved as shown always has unsaved work.
        assert!(h.differs(u64::MAX));
        assert!(h.holds(&p));
        p.master.layers.push(peelwell::Layer::placed(
            "Moving".into(),
            [0., 0., 8., 8.],
            peelwell::LayerKind::shape("rect", 1.),
        ));
        assert!(!h.holds(&p));
    }

    #[test]
    fn edits_share_picture_storage_and_limit_undo_depth() {
        let mut p = Project::demo();
        let logo = peelwell::Logo {
            width: 8,
            height: 1,
            bits: [0xaa].into(),
        };
        p.master.logo_source = Some(peelwell::ImageSource::from_logo(&logo).unwrap());
        p.master.logo = Some(logo);
        let mut h = History::new(&p);
        let now = Instant::now();
        for i in 1..=125 {
            p.title = format!("Edit {i}");
            h.record(&p, i, None, 0, now);
        }
        let original = h.undo.front().unwrap();
        assert_eq!(original.id, 25);
        assert!(std::sync::Arc::ptr_eq(
            &original.artwork.master.logo_source.as_ref().unwrap().png,
            &p.master.logo_source.as_ref().unwrap().png
        ));
        assert!(std::sync::Arc::ptr_eq(
            &original.artwork.master.logo.as_ref().unwrap().bits,
            &p.master.logo.as_ref().unwrap().bits
        ));
    }
}
