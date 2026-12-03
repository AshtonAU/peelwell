//! A session queue binds each row to a saved file and a frozen proof. Dispatch still uses
//! the regular Press confirmation and the source document's ledger.
//!
//! A row follows its approval's count: labels printed by any route, the queue, Press or a
//! sample, come off the row, and a row with nothing left leaves the queue. The row a run
//! has pinned stays exactly as it is until its ledger settles, and other windows may only
//! change the rows after it.
use super::*;
use peelwell::Approval;
use peelwell::control::QueueRow;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub row: QueueRow,
    identity: Option<Identity>,
    proof: [u8; 32],
    sent: u32,
    /// How `proof` was made: rows saved by 0.5.1 and earlier fingerprinted the quantity too.
    #[serde(default)]
    scheme: u8,
    /// Added for everything left to print, so the row follows the approval's remaining count
    /// up as well as down.
    #[serde(default)]
    whole: bool,
}

/// The fingerprint that leaves out the quantity, which can change in place.
const SCHEME: u8 = 1;

fn fingerprint(a: &Approval, scheme: u8) -> Result<[u8; 32], String> {
    // Only immutable proof fields belong here. Counts and dispatch history change per job,
    // and the quantity can change in place without new dots.
    let target = a.target_model()?;
    let fixed = (
        a.id,
        a.variant_id,
        &a.name,
        &a.mask,
        (a.stock, &a.stock_product),
        a.ribbon,
        a.width_mm,
        a.height_mm,
        a.dpi,
    );
    let rest = (
        a.printer_name(),
        a.media(),
        (target.vendor, target.head_dots, a.print_mode),
        (&a.numbered, &a.date, a.reprint),
    );
    let bytes = if scheme == 0 {
        serde_json::to_vec(&(
            fixed.0, fixed.1, fixed.2, fixed.3, fixed.4, fixed.5, fixed.6, fixed.7, fixed.8,
            a.quantity, rest.0, rest.1, rest.2, rest.3,
        ))
    } else {
        serde_json::to_vec(&(fixed, rest))
    }
    .map_err(|e| e.to_string())?;
    let mut hash = blake3::Hasher::new();
    hash.update(&bytes);
    if let Some(id) = a.extra_of {
        hash.update(&id.to_le_bytes());
    }
    Ok(*hash.finalize().as_bytes())
}

/// Why a proof can't join the queue. Agents read the reason in English through the control
/// socket; the window shows it in the person's language.
pub(super) enum Refusal {
    Message(rune_i18n::Key),
    /// Already worded, such as a library error, which stays English.
    Text(String),
}

impl Refusal {
    fn shown(self) -> String {
        match self {
            Refusal::Message(key) => crate::i18n::diagnostic(key).into(),
            Refusal::Text(text) => text,
        }
    }
}

impl From<String> for Refusal {
    fn from(text: String) -> Self {
        Refusal::Text(text)
    }
}

impl Entry {
    /// A queue row for approval `id`, refused in English for agents.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) fn new(
        path: &Path,
        project: &Project,
        id: u64,
        copies: u32,
    ) -> Result<Self, String> {
        Self::checked(path, project, id, copies).map_err(Refusal::shown)
    }

    fn checked(path: &Path, project: &Project, id: u64, copies: u32) -> Result<Self, Refusal> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let a = project
            .approvals
            .iter()
            .find(|a| a.id == id)
            .ok_or(Refusal::Message(k!("workflow.queue.refused.no_proof")))?;
        peelwell::device::ready(project, a, project.is_current(a), copies).map_err(|reason| {
            match reason {
                peelwell::device::Readiness::Superseded
                | peelwell::device::Readiness::Unconfirmed => {
                    Refusal::Message(k!("workflow.queue.refused.not_current"))
                }
                peelwell::device::Readiness::Copies => {
                    Refusal::Message(k!("workflow.queue.refused.copies"))
                }
                reason => Refusal::Text(reason.to_string()),
            }
        })?;
        Ok(Self {
            row: QueueRow {
                path,
                approval: id,
                design: project.title.clone(),
                name: a.name.clone(),
                copies,
            },
            identity: project.identity.clone(),
            proof: fingerprint(a, SCHEME)?,
            sent: a.sent,
            scheme: SCHEME,
            whole: copies >= a.remaining(),
        })
    }

    /// Whether `a` in `project` is still exactly the proof this row was made for.
    fn same_proof(&self, project: &Project, a: &Approval) -> bool {
        project.identity == self.identity
            && fingerprint(a, self.scheme).is_ok_and(|proof| proof == self.proof)
    }

    /// Takes labels printed since the row was last counted off the row, by whatever route
    /// printed them. A row for everything left follows the remaining count either way.
    fn follow(&mut self, a: &Approval) -> Result<(), String> {
        if self.scheme != SCHEME {
            // An older row covered the whole run when it asked for everything left then.
            self.whole |= self.row.copies >= a.quantity.saturating_sub(self.sent);
            self.proof = fingerprint(a, SCHEME)?;
            self.scheme = SCHEME;
        }
        self.row.copies = if self.whole {
            a.remaining()
        } else {
            self.row
                .copies
                .saturating_sub(a.sent.saturating_sub(self.sent))
                .min(a.remaining())
        };
        self.sent = a.sent;
        Ok(())
    }

    #[cfg(test)]
    fn load_current(&self) -> Result<Project, String> {
        let project = Project::load(&self.row.path)?;
        self.check(&project)?;
        Ok(project)
    }

    /// The checks a row passes before its run is reviewed: the same proof, the counts it was
    /// last reconciled with, and a run Press would allow.
    fn check(&self, project: &Project) -> Result<(), String> {
        let id = self.row.approval;
        let a = project
            .approvals
            .iter()
            .find(|a| a.id == id)
            .ok_or(diag!("workflow.queue.proof_gone"))?;
        if !self.same_proof(project, a) {
            return Err(t!("workflow.queue.proof_changed").into());
        }
        if self.sent != a.sent || self.row.copies > a.remaining() {
            return Err(t!(
                "workflow.queue.counts_changed",
                design = project.title,
                id = id
            ));
        }
        let current = project.is_current(a);
        peelwell::device::ready(
            project,
            a,
            current,
            self.row.copies.min(*peelwell::units::COPIES.end()),
        )
        .map_err(|why| {
            super::print::readiness_text(
                why,
                a,
                if current {
                    ApprovalStatus::Current
                } else {
                    ApprovalStatus::Superseded
                },
            )
        })?;
        Ok(())
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Queue {
    pub entries: VecDeque<Entry>,
    pub collated: bool,
    #[serde(skip)]
    pub visible: bool,
    #[serde(skip)]
    pub loading: bool,
    #[serde(skip)]
    review: Option<(u64, u32)>,
    pub pending_segment: Option<usize>,
    #[serde(skip)]
    store: Option<PathBuf>,
    #[serde(skip)]
    disk: Option<blake3::Hash>,
}

const MAX_ROWS: usize = 128;
const QUEUE_BYTES: u64 = 4 * 1024 * 1024;

mod transaction;
#[cfg(unix)]
pub(crate) use transaction::run_commit;

impl Queue {
    pub(super) fn unread(path: PathBuf) -> Self {
        Self {
            store: Some(path),
            ..Self::default()
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        let q: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if q.entries.len() > MAX_ROWS
            || q.pending_segment.is_some() && q.entries.is_empty()
            || q.entries.iter().any(|entry| {
                !entry.row.path.is_absolute()
                    || !peelwell::units::QUANTITY.contains(&entry.row.copies)
            })
        {
            return Err(diag!("workflow.queue.ledger_mismatch").into());
        }
        Ok(q)
    }
    pub(super) fn restore(path: PathBuf) -> Result<Self, String> {
        let mut q =
            match crate::library::read_bounded(&path, QUEUE_BYTES).map_err(|e| e.to_string())? {
                Some(bytes) => {
                    let mut q = Self::decode(&bytes)?;
                    q.disk = Some(blake3::hash(&bytes));
                    q
                }
                None => Self::default(),
            };
        q.store = Some(path);
        Ok(q)
    }

    fn persist(&mut self) -> Result<(), String> {
        let Some(path) = &self.store else {
            return Ok(());
        };
        let dir = path.parent().ok_or("Missing queue directory.")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > QUEUE_BYTES {
            return Err(diag!("workflow.queue.refused.full").into());
        }
        transaction::write(path, self.disk, &bytes)?;
        self.disk = Some(blake3::hash(&bytes));
        Ok(())
    }

    fn change(&mut self, edit: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<(), String> {
        self.adjust(|q| edit(q).map(|()| true)).map(drop)
    }

    /// Applies `edit` and saves the result when it says something changed. A run's pinned
    /// row first takes in what other windows appended or reconciled behind it.
    fn adjust(
        &mut self,
        edit: impl FnOnce(&mut Self) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if self.pinned() {
            self.catch_up()?;
        }
        let mut next = self.clone();
        if !edit(&mut next)? {
            return Ok(false);
        }
        next.persist()?;
        *self = next;
        Ok(true)
    }

    /// A run owns the first row: one is under review or its ledger is still settling.
    fn pinned(&self) -> bool {
        self.pending_segment.is_some() || self.review.is_some()
    }

    fn read_disk(&self) -> Result<Option<(Self, blake3::Hash)>, String> {
        let Some(path) = &self.store else {
            return Ok(None);
        };
        crate::library::read_bounded(path, QUEUE_BYTES)
            .map_err(|e| e.to_string())?
            .map(|bytes| Ok((Self::decode(&bytes)?, blake3::hash(&bytes))))
            .transpose()
    }

    /// While a run owns the first row, accept another window's rows behind it, but not a
    /// change to the order or to that row.
    fn catch_up(&mut self) -> Result<(), String> {
        let disk = self.read_disk()?;
        if disk.as_ref().map(|(_, hash)| *hash) == self.disk {
            return Ok(());
        }
        let (disk, hash) = match disk {
            Some((queue, hash)) => (queue, Some(hash)),
            None => (Self::default(), None),
        };
        if disk.pending_segment != self.pending_segment
            || disk.collated != self.collated
            || disk.entries.front() != self.entries.front()
        {
            return Err(diag!("workflow.queue.changed_elsewhere").into());
        }
        self.entries = disk.entries;
        self.disk = hash;
        Ok(())
    }

    /// Brings an idle window up to the saved queue, keeping what only this window shows.
    fn sync(&mut self) -> Result<(), String> {
        if self.pinned() {
            return self.catch_up();
        }
        if self.store.is_none() {
            return Ok(());
        }
        match self.read_disk()? {
            Some((disk, hash)) => {
                self.entries = disk.entries;
                self.collated = disk.collated;
                self.pending_segment = disk.pending_segment;
                self.disk = Some(hash);
            }
            None => {
                self.entries.clear();
                self.pending_segment = None;
                self.disk = None;
            }
        }
        Ok(())
    }

    /// Follows the counts of every row from design `path` (canonical), as saved in
    /// `project`. Rows with nothing left to print leave the queue. A run's pinned row, and
    /// a row whose proof changed, stay as they are; reviewing such a row says why.
    fn reconcile(&mut self, path: &Path, project: &Project) -> Result<bool, String> {
        let pinned = self.pinned();
        let mut next = VecDeque::with_capacity(self.entries.len());
        for (i, mut entry) in self.entries.iter().cloned().enumerate() {
            let a = project
                .approvals
                .iter()
                .find(|a| a.id == entry.row.approval);
            if entry.row.path == path
                && !(i == 0 && pinned)
                && let Some(a) = a.filter(|a| entry.same_proof(project, a))
            {
                entry.follow(a)?;
                if entry.row.copies == 0 {
                    continue;
                }
            }
            next.push_back(entry);
        }
        let changed = next != self.entries;
        self.entries = next;
        Ok(changed)
    }

    pub fn set_collated(&mut self, collated: bool) -> Result<(), String> {
        self.change(|q| {
            q.collated = collated;
            Ok(())
        })
    }

    pub fn remove(&mut self, index: usize) -> Result<(), String> {
        self.change(|q| {
            q.entries.remove(index);
            Ok(())
        })
    }

    /// Removes row `index` only while it is still the row `expected` names.
    pub fn remove_row(&mut self, index: usize, expected: &QueueRow) -> Result<(), String> {
        if self.entries.get(index).map(|e| &e.row) != Some(expected)
            || (index == 0 && self.pinned())
        {
            return Err(diag!("workflow.queue.changed_elsewhere").into());
        }
        self.remove(index)
    }

    /// Adds a row at the end. A run in progress keeps its own row and everything before it.
    pub fn add(
        &mut self,
        path: &Path,
        project: &Project,
        id: u64,
        copies: u32,
    ) -> Result<(), String> {
        let entry = Entry::checked(path, project, id, copies).map_err(Refusal::shown)?;
        self.sync()?;
        self.change(|q| q.push(entry).map_err(Refusal::shown))
    }

    /// Adds a row, refused in English for agents.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) fn append(&mut self, entry: Entry) -> Result<(), String> {
        self.sync()?;
        self.change(|q| q.push(entry).map_err(Refusal::shown))
    }

    fn push(&mut self, entry: Entry) -> Result<(), Refusal> {
        if self.entries.len() >= MAX_ROWS {
            return Err(Refusal::Message(k!("workflow.queue.refused.full")));
        }
        if self
            .entries
            .iter()
            .any(|e| e.row.path == entry.row.path && e.row.approval == entry.row.approval)
        {
            return Err(Refusal::Message(k!("workflow.queue.refused.duplicate")));
        }
        self.entries.push_back(entry);
        Ok(())
    }

    pub(super) fn add_all(&mut self, path: &Path, project: &Project) -> Result<(), String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        self.sync()?;
        let mut groups = Vec::<(Option<String>, peelwell::Stock, Vec<Entry>)>::new();
        for id in project.current_approvals().into_iter().flatten() {
            let a = project
                .approvals
                .iter()
                .find(|a| a.id == id)
                .ok_or(diag!("workflow.queue.proof_gone"))?;
            if a.remaining() == 0
                || self
                    .entries
                    .iter()
                    .any(|e| e.row.path == path && e.row.approval == id)
            {
                continue;
            }
            let remaining = a.remaining();
            let mut entry = Entry::checked(
                &path,
                project,
                id,
                remaining.min(*peelwell::units::COPIES.end()),
            )
            .map_err(Refusal::shown)?;
            entry.row.copies = remaining;
            entry.whole = true;
            let product = a.stock_product.as_ref().map(|p| p.id.clone());
            if let Some(group) = groups.iter_mut().find(|g| g.0 == product && g.1 == a.stock) {
                group.2.push(entry);
            } else {
                groups.push((product, a.stock, vec![entry]));
            }
        }
        if groups.is_empty() {
            return Err(diag!("order.queue_none").into());
        }
        self.change(|q| {
            for (_, _, entries) in groups {
                for e in entries {
                    q.push(e).map_err(Refusal::shown)?;
                }
            }
            // A run in progress keeps the order it was reviewed in.
            if !q.pinned() {
                q.collated = false;
            }
            Ok(())
        })
    }

    pub fn review_title(&self) -> Option<String> {
        let (_, copies) = self.review?;
        let row = &self.entries.front()?.row;
        if !self.collated && copies < row.copies {
            Some(tn!(
                "workflow.queue.review_split",
                copies,
                design = row.design
            ))
        } else {
            Some(tn!(
                "workflow.queue.review_print",
                copies,
                design = row.design
            ))
        }
    }

    pub fn cancel_review(&mut self) {
        self.review = None;
    }

    /// Resolve one specific reservation from its source ledger. The front row stays pinned
    /// until the printer answers or the operator counts every uncertain label.
    fn settle(&mut self, project: &Project) -> Result<(), String> {
        let Some(index) = self.pending_segment else {
            return Ok(());
        };
        let entry = self
            .entries
            .front()
            .ok_or(t!("workflow.queue.pending_row_missing"))?;
        let a = project
            .approvals
            .iter()
            .find(|a| a.id == entry.row.approval)
            .ok_or(t!("workflow.queue.pending_proof_missing"))?;
        if !entry.same_proof(project, a) {
            return Err(t!("workflow.queue.restore_source").into());
        }
        let segment = a
            .segments
            .get(index)
            .ok_or(t!("workflow.queue.pending_job_missing"))?;
        if segment.pending() != 0 {
            return Err(t!(
                "workflow.queue.count_interrupted",
                design = entry.row.design,
                id = a.id
            ));
        }
        if project.has_transfer_receipt() || segment.transfer_checkpoint() {
            peelwell::stock::Stock::check_abandoned_checkpoint(project)?;
        }
        if segment.confirmed > entry.row.copies {
            return Err(diag!("workflow.queue.ledger_mismatch").into());
        }
        self.pending_segment = None;
        if segment.confirmed > 0 {
            self.consume(segment.confirmed, true);
        }
        Ok(())
    }

    fn consume(&mut self, copies: u32, counted: bool) {
        let Some(mut entry) = self.entries.pop_front() else {
            return;
        };
        entry.row.copies = entry.row.copies.saturating_sub(copies);
        if entry.row.copies != 0 {
            if counted {
                entry.sent += copies;
            } else {
                // Nothing was counted, so the row no longer stands for the remaining count.
                entry.whole = false;
            }
            if self.collated {
                self.entries.push_back(entry);
            } else {
                self.entries.push_front(entry);
            }
        }
    }
}

impl Studio {
    pub fn show_queue(&mut self) {
        if self.job.is_none()
            && !self.queue.loading
            && self.queue.review.is_none()
            && self.queue.pending_segment.is_none()
            && let Some(path) = self.queue.store.clone()
        {
            match Queue::restore(path) {
                Ok(queue) => self.queue = queue,
                Err(error) => self.say(Tone::Bad, error),
            }
        }
        self.queue.visible = true;
        self.follow_queue_files();
    }

    /// Why a proof can't be added to the end of the queue now. A job that's printing
    /// doesn't stop it: the row it prints from and everything before it stay as they are.
    // Only the Unix control socket appends from outside the window.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn queue_append_blocked(&self) -> bool {
        self.queue.loading || self.prompt.is_some()
    }

    /// Brings the rows of the open design to its saved counts, after anything printed or
    /// was counted here, so no printed label waits in the queue to print again.
    pub(super) fn follow_queue(&mut self) {
        let Some(path) = self.path.as_ref().and_then(|p| p.canonicalize().ok()) else {
            return;
        };
        let project = self.project.clone();
        self.follow_queue_for(&path, &project);
    }

    fn follow_queue_for(&mut self, path: &Path, project: &Project) {
        // A review reads its own row's counts when it finishes loading.
        if self.queue.loading || !self.queue.entries.iter().any(|e| e.row.path == path) {
            return;
        }
        let result = self
            .queue
            .sync()
            .and_then(|()| self.queue.adjust(|q| q.reconcile(path, project)));
        if let Err(error) = result {
            self.say(Tone::Warn, error);
        }
    }

    /// Reads every queued design's saved counts away from the window, then follows them,
    /// so a queue saved earlier, or by 0.5.1, shows what is really left.
    pub(super) fn follow_queue_files(&mut self) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let mut paths: Vec<PathBuf> = self
            .queue
            .entries
            .iter()
            .map(|e| e.row.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        if paths.is_empty() {
            return;
        }
        let spawned = super::file_task("peelwell-queue-follow", false, move || {
            // A design that can't be read stays queued; reviewing its row says why.
            let saved: Vec<(PathBuf, Project)> = paths
                .into_iter()
                .filter_map(|path| Project::load(&path).ok().map(|p| (path, p)))
                .collect();
            handle.update(move |s: &mut Studio, _| {
                for (path, project) in &saved {
                    s.follow_queue_for(path, project);
                }
            });
        });
        if let Err(e) = spawned {
            self.say(
                Tone::Bad,
                t!("workflow.queue.load_failed", error = e.to_string()),
            );
        }
    }

    pub fn enqueue_order(&mut self) {
        if self.queue.loading {
            return;
        }
        let Some(path) = &self.path else {
            return self.say(Tone::Warn, t!("workflow.queue.save_first"));
        };
        if self.dirty() || self.has_invalid_fields() {
            return self.say(Tone::Warn, t!("workflow.queue.save_before_adding"));
        }
        match self.queue.add_all(path, &self.project) {
            Ok(()) => {
                self.open_tab(Tab::Press);
                self.queue.visible = true;
                self.say(Tone::Good, t!("workflow.queue.added"));
            }
            Err(e) => self.say(Tone::Warn, e),
        }
    }

    pub fn enqueue_selected(&mut self) {
        let result = (|| {
            if self.dirty() || self.has_invalid_fields() {
                return Err(t!("workflow.queue.save_before_adding").into());
            }
            if let (Some(id), Some(copies)) = (self.selected_approval, self.copies())
                && let Some(ix) = self.approval_ix(id)
            {
                let a = &self.project.approvals[ix];
                // A run for another roll or ribbon may wait in the queue; it stops there for the change.
                match self.queue_ready(a, copies) {
                    Err(why) if !super::supply_change::swappable(&why) => {
                        return Err(super::print::readiness_text(why, a, self.status_of(id)));
                    }
                    _ => {}
                }
            }
            self.queue.add(
                self.path
                    .as_deref()
                    .ok_or(t!("workflow.queue.save_first"))?,
                &self.project,
                self.selected_approval
                    .ok_or(t!("workflow.queue.select_proof"))?,
                self.copies().ok_or(t!("workflow.queue.invalid_copies"))?,
            )
        })();
        match result {
            Ok(()) => {
                self.queue.visible = true;
                self.say(Tone::Good, t!("workflow.queue.added"));
            }
            Err(e) => self.say(Tone::Warn, e),
        }
    }

    fn may_review_queue(&self) -> bool {
        self.job.is_none()
            && self.queue.visible
            && self.menu.is_none()
            && self.prompt.is_none()
            && !self.dirty()
            && !self.has_invalid_fields()
            && self.tab == Tab::Press
            && !self.library_open
            && !self.settings_open
    }

    pub fn review_next(&mut self) {
        if self.queue.loading {
            return;
        }
        if !self.may_review_queue() {
            return self.say(Tone::Warn, t!("workflow.queue.review_busy"));
        }
        let Some(entry) = self.queue.entries.front().cloned() else {
            return self.say(Tone::Info, t!("workflow.queue.empty"));
        };
        let Some(handle) = self.handle.clone() else {
            return self.say(Tone::Warn, t!("workflow.queue.no_window"));
        };
        let generation = self.generation;
        let revision = self.rev;
        let saved = self.project.saved_digest();
        let segment = self.queue.pending_segment;
        self.queue.loading = true;
        let spawned = super::file_task("peelwell-queue", false, move || {
            let project = super::print::worker(
                || Project::load(&entry.row.path),
                || t!("workflow.print.worker_stopped").into(),
            );
            handle.update(move |s: &mut Studio, _| {
                s.queue.loading = false;
                if !s.may_review_queue()
                    || generation != s.generation
                    || revision != s.rev
                    || s.project.saved_digest() != saved
                    || s.queue.entries.front() != Some(&entry)
                    || s.queue.pending_segment != segment
                {
                    return;
                }
                let result = project.and_then(|project| {
                    if segment.is_some() {
                        s.queue.change(|q| q.settle(&project))?;
                        s.advance_queue(true);
                        return Ok(());
                    }
                    // Whatever printed this proof since it was queued comes off its row.
                    let path = entry.row.path.clone();
                    s.queue.adjust(|q| q.reconcile(&path, &project))?;
                    match s.queue.entries.front() {
                        Some(front)
                            if front.row.path == entry.row.path
                                && front.row.approval == entry.row.approval =>
                        {
                            let front = front.clone();
                            front.check(&project)?;
                            s.prepare_next(project, &front)
                        }
                        _ => {
                            s.say(
                                Tone::Good,
                                t!(
                                    "workflow.queue.already_printed",
                                    name = entry.row.name,
                                    id = entry.row.approval
                                ),
                            );
                            s.advance_queue(true);
                            Ok(())
                        }
                    }
                });
                if let Err(e) = result {
                    s.say(Tone::Warn, e);
                }
            });
        });
        if let Err(e) = spawned {
            self.queue.loading = false;
            self.say(Tone::Bad, t!("workflow.queue.load_failed", error = e));
        }
    }

    fn prepare_next(&mut self, project: Project, entry: &Entry) -> Result<(), String> {
        let path = entry.row.path.clone();
        let id = entry.row.approval;
        let mut copies = if self.queue.collated {
            1
        } else {
            entry.row.copies.min(*peelwell::units::COPIES.end())
        };
        self.replace_project(project, Some(path.clone()), false);
        self.link_document(&path, None, None);
        if self.prompt.is_some() {
            return Err(t!("workflow.queue.identity_conflict").into());
        }
        self.tab = Tab::Press;
        self.select_approval(id);
        let ix = self
            .approval_ix(id)
            .ok_or(diag!("workflow.queue.proof_gone"))?;
        let ready = self.queue_ready(&self.project.approvals[ix], copies);
        copies = match ready {
            Ok(copies) => copies,
            // A different roll or ribbon: the queue stops here and Press asks for the change.
            Err(why) if self.stop_for_supplies(id, &why) => return Ok(()),
            Err(why) => {
                let a = &self.project.approvals[ix];
                return Err(super::print::readiness_text(why, a, self.status_of(id)));
            }
        };
        reset(&mut self.f.copies, &copies.to_string());
        self.ask_print();
        if let Some(Prompt::ConfirmPrint {
            copies: reviewed, ..
        }) = self.prompt
        {
            self.queue.review = Some((id, reviewed));
        }
        Ok(())
    }

    /// Keep a counted job pinned to its reservation until its ledger has settled.
    pub(super) fn take_queue_job(
        &mut self,
        id: u64,
        copies: u32,
        counted: bool,
    ) -> Result<bool, String> {
        let Some(review) = self.queue.review.take() else {
            return Ok(false);
        };
        if review != (id, copies) {
            return Err(t!("workflow.print.run_changed").into());
        }
        let segment = if counted {
            Some(
                self.approval_ix(id)
                    .and_then(|i| self.project.approvals[i].segments.len().checked_sub(1))
                    .ok_or(t!("workflow.queue.pending_job_missing"))?,
            )
        } else {
            None
        };
        self.queue.change(|queue| {
            if let Some(index) = segment {
                queue.pending_segment = Some(index);
            } else {
                queue.consume(copies, false);
            }
            Ok(())
        })?;
        Ok(true)
    }

    pub(super) fn settle_queue(&mut self, queued: bool) -> bool {
        if queued && let Err(e) = self.queue.change(|q| q.settle(&self.project)) {
            self.say(Tone::Warn, e);
            return false;
        }
        queued
    }

    pub(super) fn advance_queue(&mut self, queued: bool) {
        if queued
            && !self.queue.entries.is_empty()
            && self.tab == Tab::Press
            && !self.library_open
            && !self.settings_open
        {
            self.review_next();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queue_save_error_refuses_dispatch_and_preserves_the_reviewed_row() {
        if !crate::ui::in_studio_sandbox() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("order.peelwell");
        let store = temp.path().join("queue.json");
        let mut studio = Studio::boot();
        let id = studio.project.approve(0).unwrap();
        studio.project.save(&path).unwrap();
        studio.queue = Queue::restore(store.clone()).unwrap();
        studio.queue.add(&path, &studio.project, id, 1).unwrap();
        let mut concurrent = Queue::restore(store.clone()).unwrap();
        concurrent.set_collated(true).unwrap();
        studio.queue.review = Some((id, 1));
        assert_eq!(
            studio.take_queue_job(id, 1, false),
            Err(diag!("workflow.queue.changed_elsewhere").into())
        );
        assert_eq!(studio.queue.entries.front().unwrap().row.copies, 1);
        assert!(Queue::restore(store).unwrap().collated);

        studio
            .project
            .reserve_segment(id, 1, None, Default::default())
            .unwrap();
        studio.queue.store = Some(path.join("queue.json"));
        studio.queue.review = Some((id, 1));
        assert!(studio.take_queue_job(id, 1, true).is_err());
        assert!(studio.queue.pending_segment.is_none());
        assert_eq!(studio.queue.entries.front().unwrap().row.copies, 1);
    }

    #[test]
    fn queue_all_groups_stock_in_first_seen_order_and_preserves_copies() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("order.peelwell");
        let mut project = Project::demo();
        project.variants.truncate(3);
        project.variants[0].stock = peelwell::Stock::Gold;
        project.variants[1].stock = peelwell::Stock::White;
        project.variants[2].stock = peelwell::Stock::Gold;
        project.variants[0].quantity = 70_000;
        let ids: Vec<_> = (0..3).map(|i| project.approve(i).unwrap()).collect();
        project.save(&path).unwrap();
        let mut queue = Queue::default();
        queue.add_all(&path, &project).unwrap();
        assert_eq!(
            queue
                .entries
                .iter()
                .map(|e| e.row.approval)
                .collect::<Vec<_>>(),
            [ids[0], ids[2], ids[1]]
        );
        assert_eq!(queue.entries[0].row.copies, 70_000);
        assert!(queue.entries[0].load_current().is_ok());
        assert!(queue.add_all(&path, &project).is_err());
        assert_eq!(queue.entries.len(), 3);
    }

    #[test]
    fn restored_queue_keeps_proof_identity_counts_and_pending_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.peelwell");
        let store = dir.path().join("queue.json");
        let mut project = Project::demo();
        let id = project.approve(0).unwrap();
        project.save(&path).unwrap();
        let mut queue = Queue::restore(store.clone()).unwrap();
        let mut other_window = queue.clone();
        queue.add(&path, &project, id, 3).unwrap();
        assert!(other_window.set_collated(true).is_err());
        queue.set_collated(true).unwrap();
        project.record_sent(id, 1).unwrap();
        project.save(&path).unwrap();
        queue.pending_segment = Some(0);
        queue.persist().unwrap();
        let mut restored = Queue::restore(store.clone()).unwrap();
        assert!(restored.collated);
        assert!(!restored.loading && restored.review.is_none());
        assert!(restored.settle(&project).is_err());
        project.record_confirmed(id, 1).unwrap();
        project.save(&path).unwrap();
        restored.change(|q| q.settle(&project)).unwrap();
        let restored = Queue::restore(store).unwrap();
        assert_eq!(restored.entries[0].row.copies, 2);
        assert!(restored.entries[0].load_current().is_ok());
    }

    #[test]
    fn queue_orders_unequal_copies_and_rejects_stale_or_duplicate_proofs() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::demo();
        let a = p.approve(0).unwrap();
        let b = p.approve(1).unwrap();
        let path = dir.path().join("labels.peelwell");
        p.save(&path).unwrap();
        for collated in [false, true] {
            let mut q = Queue {
                collated,
                ..Default::default()
            };
            q.add(&path, &p, a, 3).unwrap();
            assert!(q.add(&path, &p, a, 1).is_err());
            q.add(&path, &p, b, 2).unwrap();
            let mut emitted = vec![];
            while let Some(e) = q.entries.front() {
                let copies = if collated { 1 } else { e.row.copies };
                emitted.push((e.row.approval, copies));
                q.consume(copies, true);
            }
            assert_eq!(
                emitted,
                if collated {
                    vec![(a, 1), (b, 1), (a, 1), (b, 1), (a, 1)]
                } else {
                    vec![(a, 3), (b, 2)]
                }
            );
        }
        p.record_sent(a, 1).unwrap();
        assert!(Queue::default().add(&path, &p, a, 1).is_err());
        p.variants[1].name = "New label".into();
        assert!(Queue::default().add(&path, &p, b, 1).is_err());
    }
    #[test]
    fn loading_a_queued_row_checks_the_latest_counts_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("counted.peelwell");
        let mut project = Project::demo();
        let id = project.approve(0).unwrap();
        project.save(&path).unwrap();
        let mut queue = Queue::default();
        queue.add(&path, &project, id, 2).unwrap();
        let entry = &queue.entries[0];
        assert!(entry.load_current().is_ok());
        project.record_sent(id, 1).unwrap();
        project.record_confirmed(id, 1).unwrap();
        project.save(&path).unwrap();
        assert_eq!(
            entry.load_current().unwrap_err(),
            t!(
                "workflow.queue.counts_changed",
                design = project.title,
                id = id
            )
        );
    }

    #[test]
    fn queue_waits_for_its_reserved_segment_then_advances_by_the_counted_quantity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("labels.peelwell");
        let mut project = Project::demo();
        let id = project.approve(0).unwrap();
        project.save(&path).unwrap();
        let mut q = Queue::default();
        q.add(&path, &project, id, 4).unwrap();
        project
            .reserve_segment(id, 3, None, Default::default())
            .unwrap();
        project.save(&path).unwrap();
        q.pending_segment = Some(0);
        assert!(q.settle(&project).is_err());
        assert_eq!(q.entries[0].row.copies, 4);
        project.record_confirmed(id, 1).unwrap();
        project.release_unsuccessful(id, 2).unwrap();
        project.save(&path).unwrap();
        q.settle(&project).unwrap();
        assert_eq!(q.entries[0].row.copies, 3);
        assert_eq!(q.entries[0].sent, 1);
        project
            .reserve_segment(id, 3, None, Default::default())
            .unwrap();
        project.release_unsuccessful(id, 3).unwrap();
        project.save(&path).unwrap();
        q.pending_segment = Some(1);
        q.settle(&project).unwrap();
        assert_eq!(q.entries[0].row.copies, 3);
    }

    /// The row fingerprint exactly as 0.5.1 wrote it, quantity included.
    fn fingerprint_0_5_1(a: &Approval) -> [u8; 32] {
        let target = a.target_model().unwrap();
        let bytes = serde_json::to_vec(&(
            a.id,
            a.variant_id,
            &a.name,
            &a.mask,
            (a.stock, &a.stock_product),
            a.ribbon,
            a.width_mm,
            a.height_mm,
            a.dpi,
            a.quantity,
            a.printer_name(),
            a.media(),
            (target.vendor, target.head_dots, a.print_mode),
            (&a.numbered, &a.date, a.reprint),
        ))
        .unwrap();
        let mut hash = blake3::Hasher::new();
        hash.update(&bytes);
        if let Some(id) = a.extra_of {
            hash.update(&id.to_le_bytes());
        }
        *hash.finalize().as_bytes()
    }

    fn printed(project: &mut Project, id: u64, count: u32) {
        project.record_sent(id, count).unwrap();
        project.record_confirmed(id, count).unwrap();
    }

    #[test]
    fn rows_follow_counts_printed_by_any_route_and_leave_when_nothing_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.peelwell");
        let mut project = Project::demo();
        project.variants.truncate(2);
        project.variants[0].quantity = 10;
        project.variants[1].quantity = 10;
        let a = project.approve(0).unwrap();
        let b = project.approve(1).unwrap();
        project.save(&path).unwrap();
        let path = path.canonicalize().unwrap();
        let mut q = Queue::default();
        q.add(&path, &project, a, 10).unwrap();
        q.add(&path, &project, b, 4).unwrap();
        assert!(q.entries[0].whole && !q.entries[1].whole);

        // Printed straight from Press, then a sample: both come off.
        printed(&mut project, a, 3);
        printed(&mut project, b, 1);
        assert!(q.reconcile(&path, &project).unwrap());
        printed(&mut project, a, 1);
        q.reconcile(&path, &project).unwrap();
        assert_eq!(copies(&q), [(a, 6), (b, 3)]);
        assert!(
            !q.reconcile(&path, &project).unwrap(),
            "nothing new to follow"
        );
        for entry in &q.entries {
            entry.check(&project).unwrap();
        }

        // Through the queue: the pinned row waits for its own ledger, then settles.
        project
            .reserve_segment(a, 6, None, Default::default())
            .unwrap();
        q.pending_segment = Some(project.approvals[0].segments.len() - 1);
        q.reconcile(&path, &project).unwrap();
        assert_eq!(copies(&q), [(a, 6), (b, 3)], "a settling row stays pinned");
        project.record_confirmed(a, 4).unwrap();
        project.release_unsuccessful(a, 2).unwrap();
        q.settle(&project).unwrap();
        assert_eq!(copies(&q), [(a, 2), (b, 3)]);
        assert!(!q.reconcile(&path, &project).unwrap());

        // A smaller row only loses what printed beyond its own share of the run.
        printed(&mut project, b, 9);
        printed(&mut project, a, 2);
        q.reconcile(&path, &project).unwrap();
        assert!(q.entries.is_empty(), "a printed job never stays queued");
    }

    fn copies(q: &Queue) -> Vec<(u64, u32)> {
        q.entries
            .iter()
            .map(|e| (e.row.approval, e.row.copies))
            .collect()
    }

    #[test]
    fn a_whole_row_follows_a_quantity_changed_in_place_and_extras() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.peelwell");
        let mut project = Project::demo();
        project.variants[0].quantity = 10;
        let id = project.approve(0).unwrap();
        project.save(&path).unwrap();
        let mut q = Queue::default();
        q.add_all(&path, &project).unwrap();
        let path = path.canonicalize().unwrap();
        printed(&mut project, id, 4);
        project.variants[0].quantity = 12;
        assert_eq!(project.approve(0).unwrap(), id);
        q.reconcile(&path, &project).unwrap();
        assert_eq!(copies(&q)[0], (id, 8));
        project.extra_run(id, 2, false).unwrap();
        q.reconcile(&path, &project).unwrap();
        assert_eq!(copies(&q)[0], (id, 10));
        q.entries[0].check(&project).unwrap();
        // New dots are a different proof: the row stays for its review to explain.
        project.approvals[0].mask.bits[0] ^= 1;
        assert!(!q.reconcile(&path, &project).unwrap());
        assert_eq!(
            q.entries[0].check(&project).unwrap_err(),
            t!("workflow.queue.proof_changed")
        );
    }

    #[test]
    fn a_queue_saved_by_0_5_1_loads_and_follows_its_counts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.peelwell");
        let store = dir.path().join("queue.json");
        let mut project = Project::demo();
        project.variants.truncate(2);
        project.variants[0].quantity = 5;
        project.variants[1].quantity = 5;
        let a = project.approve(0).unwrap();
        let b = project.approve(1).unwrap();
        project.save(&path).unwrap();
        let path = path.canonicalize().unwrap();
        let row = |id: u64, copies: u32| {
            let proof = project.approvals.iter().find(|p| p.id == id).unwrap();
            serde_json::json!({
                "row": {"path": path, "approval": id, "design": project.title, "name": proof.name, "copies": copies},
                "identity": project.identity,
                "proof": fingerprint_0_5_1(proof),
                "sent": 0
            })
        };
        let old = serde_json::json!({
            "entries": [row(a, 5), row(b, 2)],
            "collated": false,
            "pending_segment": null
        });
        std::fs::write(&store, serde_json::to_vec(&old).unwrap()).unwrap();
        // Both printed in Press while that queue sat on disk.
        printed(&mut project, a, 3);
        printed(&mut project, b, 1);
        project.save(&path).unwrap();

        let mut q = Queue::restore(store.clone()).unwrap();
        assert_eq!(q.entries[0].scheme, 0);
        q.adjust(|q| q.reconcile(&path, &project)).unwrap();
        assert_eq!(copies(&q), [(a, 2), (b, 1)]);
        assert!(q.entries.iter().all(|e| e.scheme == SCHEME));
        assert!(q.entries[0].whole && !q.entries[1].whole);
        let restored = Queue::restore(store).unwrap();
        assert_eq!(copies(&restored), [(a, 2), (b, 1)]);
        for entry in &restored.entries {
            entry.load_current().unwrap();
        }
    }

    #[test]
    fn rows_join_the_end_while_a_run_prints_and_its_own_row_stays_put() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.peelwell");
        let store = dir.path().join("queue.json");
        let mut project = Project::demo();
        project.variants.truncate(3);
        let ids: Vec<_> = (0..3).map(|i| project.approve(i).unwrap()).collect();
        project.save(&path).unwrap();
        let mut running = Queue::restore(store.clone()).unwrap();
        running.add(&path, &project, ids[0], 2).unwrap();
        project
            .reserve_segment(ids[0], 2, None, Default::default())
            .unwrap();
        running
            .change(|q| {
                q.pending_segment = Some(0);
                Ok(())
            })
            .unwrap();
        let pinned = running.entries[0].clone();

        // The running window adds behind its own job.
        running.add(&path, &project, ids[1], 1).unwrap();
        // Another window, which last read the queue before either change, adds too.
        let mut other = Queue::unread(store.clone());
        other.add(&path, &project, ids[2], 1).unwrap();
        assert_eq!(other.entries.len(), 3);
        assert!(other.remove_row(0, &pinned.row).is_err(), "the run's row");
        assert!(running.remove_row(0, &pinned.row).is_err());

        // The run settles on top of both additions.
        project.record_confirmed(ids[0], 2).unwrap();
        running.change(|q| q.settle(&project)).unwrap();
        assert_eq!(
            copies(&running),
            [(ids[1], 1), (ids[2], 1)],
            "the settled row left; both added rows stayed"
        );
        assert_eq!(
            copies(&Queue::restore(store.clone()).unwrap()),
            copies(&running)
        );

        // A change to the order under a pinned row is still refused.
        let mut running = Queue::restore(store.clone()).unwrap();
        running.pending_segment = Some(0);
        running.persist().unwrap();
        let mut other = Queue::restore(store.clone()).unwrap();
        other.pending_segment = None;
        other.collated = true;
        other.persist().unwrap();
        assert_eq!(
            running.set_collated(false),
            Err(diag!("workflow.queue.changed_elsewhere").into())
        );
    }

    #[test]
    fn press_and_sample_prints_take_their_labels_off_the_queue() {
        if !crate::ui::in_studio_sandbox() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.peelwell");
        let store = dir.path().join("queue.json");
        let mut studio = Studio::boot();
        let mut project = Project::demo();
        project.variants.truncate(1);
        project.variants[0].quantity = 4;
        let id = project.approve(0).unwrap();
        project.save(&path).unwrap();
        studio.replace_project(project, Some(path.clone()), false);
        studio.queue = Queue::restore(store.clone()).unwrap();
        studio.queue.add_all(&path, &studio.project).unwrap();
        let model = studio.job_model();
        let print = |studio: &mut Studio, copies: u32| {
            let mut next = studio.project.clone();
            next.record_sent(id, copies).unwrap();
            next.save(&path).unwrap();
            studio.project = next;
            studio.job = Some(Job {
                _stock_print_guard: peelwell::stock::Stock::hold_loaded_stock().unwrap(),
                observed: Default::default(),
                control: None,
                started: std::time::Instant::now(),
                remainder: 0,
                approval: id,
                copies,
                printer: model.name.into(),
                endpoint: "simulated".into(),
                queued: false,
                saved_at_dispatch: std::sync::Arc::new(std::sync::Mutex::new(
                    super::super::print::DispatchSnapshot {
                        project: studio.project.clone(),
                        writer: None,
                    },
                )),
                test: false,
            });
            let info = super::super::printer::sim_verified(&model, 1);
            studio.finish_print(id, copies, Ok(info));
        };
        print(&mut studio, 1); // "Print one sample…"
        assert_eq!(copies(&studio.queue), [(id, 3)]);
        print(&mut studio, 2); // Press
        assert_eq!(copies(&studio.queue), [(id, 1)]);
        assert_eq!(copies(&Queue::restore(store.clone()).unwrap()), [(id, 1)]);
        print(&mut studio, 1);
        assert!(
            studio.queue.entries.is_empty(),
            "{:?}",
            studio.notice.as_ref().map(|n| &n.text)
        );
        assert!(Queue::restore(store).unwrap().entries.is_empty());
    }
}
