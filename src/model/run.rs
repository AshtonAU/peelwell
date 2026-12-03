//! Between reservation and settlement the design stays at its conservative, fully
//! reserved revision. Cooperating writers take the design lock; inventory settlement also
//! checks its owner. Other programs can rename a file without either lock. On open, before
//! exposure and at settlement we check the reservation. Publication parks the actual old
//! entry with a no-replace rename. A mismatch keeps the files and receipt for manual counting.
use super::*;
use crate::device::TransferCounts;
use std::fs::File;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    approval: u64,
    confirmed: u32,
    pending: u32,
}

impl Receipt {
    fn new(approval: u64, counts: TransferCounts) -> Self {
        Self {
            approval,
            confirmed: counts.confirmed,
            pending: counts.pending,
        }
    }

    fn read(path: &Path) -> Result<Option<Self>, String> {
        let Some(file) = if_present(crate::dirs::open_regular(path))? else {
            return Ok(None);
        };
        let bytes =
            crate::dirs::read_bounded(file, 256, INVALID_TOTALS).map_err(|e| e.to_string())?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    }

    pub(super) fn write(self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self).map_err(|e| e.to_string())?;
        crate::dirs::atomic_write_direct(path, &bytes).map_err(|e| e.to_string())
    }

    fn update(
        self,
        project: &mut Project,
        persist: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut revision = project.saved_revision().ok_or(DESTINATION_CHANGED)?;
        if revision.receipt.is_none_or(|r| r.approval != self.approval) {
            return Err(DESTINATION_CHANGED.into());
        }
        project.apply_transfer(
            self.approval,
            TransferCounts {
                confirmed: self.confirmed,
                pending: self.pending,
            },
            persist,
        )?;
        revision.receipt = Some(self);
        *project.file_state.lock() = Some(revision);
        Ok(())
    }

    /// Apply counts observed at the same saved reservation to an open document.
    pub fn apply(self, project: &mut Project) -> Result<(), String> {
        self.update(project, || Ok(()))
    }
}

/// A saved artwork revision or a compact update to the counts in the current one.
#[derive(Debug)]
pub enum DiskChange {
    Design(Box<Project>),
    Counts(Receipt),
}

impl DiskChange {
    /// Classify a full read against the revision visible in the window.
    pub fn load(path: &Path, previous: Option<&Revision>) -> Result<Option<Self>, String> {
        let project = Project::load(path)?;
        let current = project.saved_revision().ok_or(DESTINATION_CHANGED)?;
        if Some(&current) == previous {
            return Ok(None);
        }
        if previous.is_some_and(|r| {
            r.receipt.is_some() && r.path == current.path && r.digest == current.digest
        }) && let Some(receipt) = current.receipt
        {
            return Ok(Some(Self::Counts(receipt)));
        }
        Ok(Some(Self::Design(Box::new(project))))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// The exact saved design and the run counts a reader saw at that revision.
pub struct Revision {
    pub(super) path: PathBuf,
    pub(super) digest: blake3::Hash,
    pub(super) receipt: Option<Receipt>,
}

impl Revision {
    pub(super) fn current(path: &Path) -> Result<Option<Self>, String> {
        match file_digest(path) {
            Ok(Some(digest)) => Self::load(path.to_owned(), digest).map(Some),
            Ok(None) => match Self::displaced(path, None)? {
                Some(message) => Err(message),
                None => Ok(None),
            },
            Err(error) => Err(Self::displaced(path, None)?.unwrap_or(error)),
        }
    }

    pub(super) fn load(path: PathBuf, digest: blake3::Hash) -> Result<Self, String> {
        let mut revision = Self {
            path,
            digest,
            receipt: None,
        };
        revision.receipt = Receipt::read(&revision.receipt_path()?)?;
        if revision.receipt.is_some() {
            let stable = revision.reserve_path()?;
            if file_digest(&stable)? != Some(digest)
                || if_present(stable.with_extension("previous").symlink_metadata())?.is_some()
            {
                return Err(Self::displaced(&revision.path, None)?
                    .unwrap_or_else(|| DESTINATION_CHANGED.into()));
            }
        } else if let Some(message) = Self::displaced(&revision.path, Some(digest))? {
            return Err(message);
        }
        Ok(revision)
    }

    pub(super) fn displaced(
        path: &Path,
        current: Option<blake3::Hash>,
    ) -> Result<Option<String>, String> {
        let sibling = Self::reserve_name(path)?;
        let Some(digest) = file_digest(&sibling)? else {
            return Ok(None);
        };
        let previous = sibling.with_extension("previous");
        let parked = if_present(previous.symlink_metadata())?.is_some();
        if !parked && current == Some(digest) {
            return Ok(None);
        }
        let reserved = Self {
            path: path.to_owned(),
            digest,
            receipt: None,
        };
        let Some(receipt) = Receipt::read(&reserved.receipt_path()?)? else {
            return Ok(None);
        };
        if parked {
            return Ok(Some(format!(
                "{} {}",
                crate::diag!("workflow.print.preserve_file", path = previous.display()),
                reserved.recovery_message(receipt)?
            )));
        }
        if let Some(base) = current
            && reserved.transition_matches(base)?
        {
            return Ok(None);
        }
        reserved.recovery_message(receipt).map(Some)
    }

    pub(super) fn recovery_message(&self, receipt: Receipt) -> Result<String, String> {
        Ok(crate::diag!(
            "workflow.print.displaced_run",
            id = receipt.approval,
            confirmed = receipt.confirmed,
            pending = receipt.pending,
            backup = self.reserve_path()?.display(),
            design = self.path.display()
        ))
    }

    /// A stable location allows an operator opening the replacement to find the
    /// original reservation and serial range even if the printing process died.
    pub(super) fn reserve_path(&self) -> Result<PathBuf, String> {
        Self::reserve_name(&self.path)
    }

    fn reserve_name(path: &Path) -> Result<PathBuf, String> {
        let name = path.file_name().ok_or(DESTINATION_CHANGED)?;
        let key = blake3::hash(name.as_encoded_bytes());
        Ok(path.with_file_name(format!(".peelwell-{key}.reserved")))
    }

    pub(super) fn transition_path(&self) -> Result<PathBuf, String> {
        Ok(self.reserve_path()?.with_extension("commit"))
    }

    pub(super) fn transition_matches(&self, digest: blake3::Hash) -> Result<bool, String> {
        let Some(file) = if_present(crate::dirs::open_regular(&self.transition_path()?))? else {
            return Ok(false);
        };
        let bytes =
            crate::dirs::read_bounded(file, 32, INVALID_TOTALS).map_err(|e| e.to_string())?;
        Ok(bytes == digest.as_bytes())
    }

    pub(super) fn retire_siblings(&self) -> Result<(), String> {
        if file_digest(&self.reserve_path()?)? != Some(self.digest) {
            return Err(DESTINATION_CHANGED.into());
        }
        for file in [
            self.receipt_path()?,
            self.reserve_path()?,
            self.transition_path()?,
        ] {
            if_present(std::fs::remove_file(file))?;
        }
        Ok(())
    }

    /// The window watches the small receipt even when the design's disk stamp is unchanged.
    pub fn read_change(
        &self,
        path: &Path,
        base_changed: bool,
    ) -> Option<Result<DiskChange, String>> {
        if !base_changed {
            let prior = self.receipt?;
            match self.receipt_path().and_then(|p| Receipt::read(&p)) {
                Ok(Some(r)) if r == prior => return None,
                Ok(Some(r)) if r.approval == prior.approval => {
                    return Some(Ok(DiskChange::Counts(r)));
                }
                Ok(Some(_)) => return Some(Err(DESTINATION_CHANGED.into())),
                Err(e) => return Some(Err(e)),
                Ok(None) => {}
            }
        }
        DiskChange::load(path, Some(self)).transpose()
    }

    /// Bind a receipt to both the immutable reservation and the file name, including
    /// non-UTF8 names and identical designs saved in the same directory.
    pub(super) fn receipt_path(&self) -> Result<PathBuf, String> {
        let name = self.path.file_name().ok_or(DESTINATION_CHANGED)?;
        let key = blake3::keyed_hash(self.digest.as_bytes(), name.as_encoded_bytes());
        Ok(self.path.with_file_name(format!(".peelwell-{key}.run")))
    }

    pub(crate) fn check_stock_owner(&self, original: &Path) -> Result<(), String> {
        if self.path != original {
            return Err(crate::diag!(
                "workflow.print.competing_run",
                path = original.display()
            ));
        }
        Ok(())
    }

    pub fn visible_digest(&self) -> blake3::Hash {
        let Some(r) = self.receipt else {
            return self.digest;
        };
        let mut hash = blake3::Hasher::new_keyed(self.digest.as_bytes());
        hash.update(&r.approval.to_le_bytes());
        hash.update(&r.confirmed.to_le_bytes());
        hash.update(&r.pending.to_le_bytes());
        hash.finalize()
    }
}

/// Metadata from the opened file. Both the object identity and change time must
/// match before a writer can skip hashing its immutable reservation.
#[derive(Debug, PartialEq, Eq)]
struct ChangeStamp {
    volume: u64,
    file: u64,
    changed: i64,
    nanos: i64,
    length: u64,
    modified: std::time::SystemTime,
}

impl ChangeStamp {
    fn read(file: &File) -> std::io::Result<Self> {
        let meta = file.metadata()?;
        #[cfg(unix)]
        let (volume, id, changed, nanos) = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
        };
        #[cfg(windows)]
        let (volume, id, changed, nanos) = {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::*;
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            let mut times = FILE_BASIC_INFO::default();
            // Both calls fill fixed-size native structures for this still-open file.
            let ok = unsafe {
                GetFileInformationByHandle(file.as_raw_handle(), &mut info) != 0
                    && GetFileInformationByHandleEx(
                        file.as_raw_handle(),
                        FileBasicInfo,
                        (&raw mut times).cast(),
                        std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                    ) != 0
            };
            if !ok {
                return Err(std::io::Error::last_os_error());
            }
            (
                u64::from(info.dwVolumeSerialNumber),
                (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
                times.ChangeTime,
                0,
            )
        };
        Ok(Self {
            volume,
            file: id,
            changed,
            nanos,
            length: meta.len(),
            modified: meta.modified()?,
        })
    }
}

#[derive(Debug)]
pub struct TransferWriter {
    // Older releases take this same lock to edit the design or reconcile its counts.
    lock: File,
    stamp: Option<ChangeStamp>,
    opened: PathBuf,
    path: PathBuf,
    approval: u64,
}

impl TransferWriter {
    /// Consolidate the final counts before another window can acquire the design lock.
    pub fn finish(self, project: &Project) -> Result<(), String> {
        let (revision, _) = self.live_revision(project)?;
        project
            .write_project(&revision.path, |_| Ok(()), None, Some(self.lock))
            .map(drop)
    }

    fn live_revision(&self, snapshot: &Project) -> Result<(Revision, Receipt), String> {
        let revision = snapshot.saved_revision().ok_or(DESTINATION_CHANGED)?;
        let prior = revision
            .receipt
            .filter(|r| r.approval == self.approval)
            .ok_or(DESTINATION_CHANGED)?;
        if revision.receipt_path()? != self.path || Receipt::read(&self.path)? != Some(prior) {
            return Err(DESTINATION_CHANGED.into());
        }
        Ok((revision, prior))
    }

    fn verify_base(&mut self, revision: &Revision, prior: Receipt) -> Result<(), String> {
        let checked = || -> Result<(File, ChangeStamp), String> {
            let file = crate::dirs::open_regular(&revision.path).map_err(|e| e.to_string())?;
            let stamp = ChangeStamp::read(&file).map_err(|e| e.to_string())?;
            Ok((file, stamp))
        };
        let mut check = || -> Result<(), String> {
            if document_path(&self.opened)? != revision.path {
                return Err(DESTINATION_CHANGED.into());
            }
            let (file, stamp) = checked()?;
            if self.stamp.as_ref() != Some(&stamp)
                && (digest_reader(&file)? != revision.digest || checked()?.1 != stamp)
            {
                return Err(DESTINATION_CHANGED.into());
            }
            self.stamp = Some(stamp);
            Ok(())
        };
        if let Err(error) = check() {
            return Err(format!("{} {error}", revision.recovery_message(prior)?));
        }
        Ok(())
    }

    /// Check the reserved design before another independent job opens or acquires stock.
    pub fn check_design(&mut self, snapshot: &Project) -> Result<(), String> {
        let (revision, prior) = self.live_revision(snapshot)?;
        self.verify_base(&revision, prior)
    }

    /// Record exactly the transfer the caller is about to dispatch or has settled.
    pub fn checkpoint(
        &mut self,
        snapshot: &mut Project,
        counts: TransferCounts,
    ) -> Result<(), String> {
        let (revision, prior) = self.live_revision(snapshot)?;
        if counts.pending > prior.pending {
            self.verify_base(&revision, prior)?;
        }
        let record = Receipt::new(self.approval, counts);
        // First validate the arithmetic. A failed write leaves the previous in-memory
        // revision and counts available for recovery.
        record.update(snapshot, || record.write(&self.path))
    }
}

impl Project {
    /// A portable backup of an abandoned checkpoint includes its exact recoverable counts.
    /// During a live run the base design reserves the full range in case more copies print.
    pub fn backup_bytes(path: &Path) -> Result<Vec<u8>, String> {
        let base = crate::dirs::read_document_bytes(
            crate::dirs::open_regular(path).map_err(|e| e.to_string())?,
        )?;
        let path = document_path(path)?;
        let project = Self::from_file_bytes(path.clone(), &base)?;
        if !project.has_transfer_receipt() {
            return Ok(base);
        }
        let lock = crate::dirs::open_lock(Self::lock_path(&path)?).map_err(|e| e.to_string())?;
        match lock.try_lock_shared() {
            Ok(()) => {
                project.check_saved_revision()?;
                let mut bytes = serde_json::to_vec(&project).map_err(|e| e.to_string())?;
                bytes.push(b'\n');
                Ok(bytes)
            }
            Err(std::fs::TryLockError::WouldBlock) => Ok(base),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn saved_revision(&self) -> Option<Revision> {
        self.file_state.lock().clone()
    }

    /// Whether this revision's exposure came from an independently saved transfer receipt.
    pub fn has_transfer_receipt(&self) -> bool {
        self.file_state
            .lock()
            .as_ref()
            .is_some_and(|r| r.receipt.is_some())
    }

    fn apply_transfer(
        &mut self,
        approval: u64,
        counts: TransferCounts,
        persist: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let proof = self
            .approvals
            .iter_mut()
            .find(|p| p.id == approval)
            .ok_or(INVALID_TOTALS)?;
        let segment = proof.segments.last_mut().ok_or(INVALID_TOTALS)?;
        let exposed = counts
            .confirmed
            .checked_add(counts.pending)
            .filter(|&n| n <= segment.reserved && counts.confirmed >= segment.confirmed)
            .ok_or(INVALID_TOTALS)?;
        let sent = proof
            .sent
            .checked_sub(segment.reserved - segment.released)
            .and_then(|n| n.checked_add(exposed))
            .filter(|n| *n <= proof.quantity)
            .ok_or(INVALID_TOTALS)?;
        let confirmed = proof.confirmed + (counts.confirmed - segment.confirmed);
        let released = segment.reserved - exposed;
        persist()?;
        proof.sent = sent;
        proof.confirmed = confirmed;
        segment.released = released;
        segment.confirmed = counts.confirmed;
        Ok(())
    }

    pub fn settle_transfer(&mut self, approval: u64, counts: TransferCounts) -> Result<(), String> {
        self.apply_transfer(approval, counts, || Ok(()))
    }

    /// Publish the conservative reservation and its zero-exposure receipt before identification.
    pub fn save_for_dispatch(
        &mut self,
        path: &Path,
        approval: u64,
    ) -> Result<TransferWriter, String> {
        let counts = TransferCounts::default();
        if !self
            .approvals
            .iter()
            .find(|p| p.id == approval)
            .and_then(|p| p.segments.last())
            .is_some_and(|s| s.confirmed == 0 && s.released == 0 && s.reserved > 0)
        {
            return Err(INVALID_TOTALS.into());
        }
        let record = Receipt::new(approval, counts);
        let lock = self.write_project(path, |_| Ok(()), Some(record), None)?;
        record.apply(self)?;
        let state = self.file_state.lock();
        let receipt_path = state.as_ref().ok_or(DESTINATION_CHANGED)?.receipt_path()?;
        Ok(TransferWriter {
            lock,
            stamp: None,
            opened: path.to_owned(),
            path: receipt_path,
            approval,
        })
    }
}
