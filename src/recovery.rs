//! Recovery copies: the unsaved artwork a window keeps beside a design while it is being
//! edited, so a crash loses nothing. Each copy is a file in the state folder's `recovery`
//! directory, named after the design it belongs to, with a lock file its writer holds. A
//! copy whose writer has gone can be claimed by the next window that opens the design, or
//! discarded.
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::dirs::Ownership;
use crate::units::MAX_DOCUMENT_BYTES;

/// One recovery copy, held exclusively for as long as this value lives.
pub struct Slot {
    pub path: PathBuf,
    owner: Ownership,
}

fn claim_slot(
    path: &Path,
    open: impl FnOnce(&Path) -> io::Result<File>,
) -> io::Result<Option<Ownership>> {
    let lock = path.with_extension("lock");
    #[cfg(unix)]
    if path
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"process-"))
    {
        return Ownership::process(&lock, open);
    }
    Ownership::legacy(open(&lock)?)
}

/// Every copy of one design starts with the hash of its canonical path; copies of designs
/// never saved start with `untitled`.
fn prefix(document: Option<&Path>) -> String {
    document.map_or_else(
        || "untitled".into(),
        |p| {
            blake3::hash(crate::library::canonical(p).as_os_str().as_encoded_bytes())
                .to_hex()
                .to_string()
        },
    )
}

/// The folder recovery copies live in.
pub fn directory() -> io::Result<PathBuf> {
    crate::dirs::state_dir()
        .map(|dir| dir.join("recovery"))
        .ok_or_else(|| io::Error::other("No state directory"))
}

impl Slot {
    /// A new, empty copy for `document`, owned by this process.
    pub fn create(dir: &Path, document: Option<&Path>) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let namespace = if cfg!(unix) { "process-" } else { "" };
        let dir = dir.canonicalize()?;
        let path = dir.join(format!(
            "{namespace}{}-{}.json",
            prefix(document),
            crate::new_id()
        ));
        let owner =
            claim_slot(&path, |p| File::create_new(p))?.ok_or(io::ErrorKind::AlreadyExists)?;
        Ok(Self { path, owner })
    }

    /// Every copy of `document` on disk, oldest first.
    fn matching(dir: &Path, document: Option<&Path>) -> io::Result<Vec<PathBuf>> {
        let dir = match dir.canonicalize() {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let prefix = format!("{}-", prefix(document));
        let process_prefix = format!("process-{prefix}");
        let mut paths = Vec::new();
        for file in fs::read_dir(dir)? {
            let file = file?;
            let name = file.file_name();
            if name.to_str().is_some_and(|n| {
                (n.starts_with(&prefix) || cfg!(unix) && n.starts_with(&process_prefix))
                    && n.ends_with(".json")
            }) && file.file_type()?.is_file()
            {
                paths.push((file.metadata()?.modified()?, file.path()));
            }
        }
        paths.sort_unstable();
        Ok(paths.into_iter().map(|(_, path)| path).collect())
    }

    /// Claims each of `paths` no live writer holds, in the order given.
    fn claim_all(paths: Vec<PathBuf>) -> io::Result<Vec<Self>> {
        let mut slots = Vec::new();
        for path in paths {
            if let Some(owner) = claim_slot(&path, |p| crate::dirs::open_lock(p))?
                && path.is_file()
            {
                slots.push(Self { path, owner });
            }
        }
        Ok(slots)
    }

    /// The newest copy of `document` no live writer holds.
    pub fn find(dir: &Path, document: Option<&Path>) -> io::Result<Option<Self>> {
        for path in Self::matching(dir, document)?.into_iter().rev() {
            if let Some(slot) = Self::claim_all(vec![path])?.pop() {
                return Ok(Some(slot));
            }
        }
        Ok(None)
    }

    /// The artwork the copy holds.
    pub fn artwork(&self) -> Result<crate::DesignVersion, String> {
        let bytes = crate::dirs::open_regular(&self.path)
            .and_then(|file| {
                crate::dirs::read_bounded(
                    file,
                    MAX_DOCUMENT_BYTES as usize,
                    "Artwork exceeds the design size limit.",
                )
            })
            .map_err(|e| e.to_string())?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }

    /// Deletes the copy and its lock.
    pub fn remove(self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        drop(self.owner);
        fs::remove_file(self.path.with_extension("lock"))
    }
}

/// What [`discard`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Discarded {
    /// Copies deleted.
    pub removed: usize,
    /// Copies a running window is still writing, left in place.
    pub in_use: usize,
}

/// Deletes every recovery copy of the saved design at `document` that no open window is
/// writing. The design itself, and copies of any other design, are never touched.
pub fn discard(document: &Path) -> io::Result<Discarded> {
    let dir = directory()?;
    let found = Slot::matching(&dir, Some(document))?;
    let total = found.len();
    let slots = Slot::claim_all(found)?;
    let removed = slots.len();
    for slot in slots {
        slot.remove()?;
    }
    Ok(Discarded {
        removed,
        in_use: total - removed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_crashed_writers_inherited_descriptor_cannot_hide_its_snapshot() {
        use std::io::{Read, Write};
        use std::os::fd::{AsFd, OwnedFd};
        use std::os::unix::net::UnixStream;
        use std::process::{Command, Stdio};
        use std::time::Duration;

        const SLOT: &str = "PEELWELL_RECOVERY_TEST_SLOT";
        if let Some(path) = std::env::var_os(SLOT) {
            // The parent keeps a copy of this same open file description, as a
            // spawning thread's child does between fork and exec.
            let _owner = claim_slot(Path::new(&path), |_| {
                Ok(File::from(io::stdin().as_fd().try_clone_to_owned()?))
            })
            .unwrap()
            .unwrap();
            let mut peer = UnixStream::from(io::stderr().as_fd().try_clone_to_owned().unwrap());
            peer.write_all(b"R").unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(15)))
                .unwrap();
            let mut signal = [0];
            peer.read_exact(&mut signal)
                .expect("writer should be killed while locked");
            panic!("unexpected response to writer");
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("process-untitled-inheritance.json");
        fs::write(&path, b"editing").unwrap();
        let inherited = File::create_new(path.with_extension("lock")).unwrap();
        let (mut parent, child) = UnixStream::pair().unwrap();
        parent
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        let mut writer = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(SLOT, &path)
            .stdin(Stdio::from(inherited.try_clone().unwrap()))
            .stdout(Stdio::null())
            .stderr(Stdio::from(OwnedFd::from(child)))
            .spawn()
            .unwrap();
        let mut ready = [0];
        parent.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"R");
        assert!(Slot::find(dir.path(), None).unwrap().is_none());
        writer.kill().unwrap();
        assert!(!writer.wait().unwrap().success());
        let found = Slot::find(dir.path(), None).unwrap().unwrap();
        assert_eq!(fs::read(&found.path).unwrap(), b"editing");
        drop(inherited);
        found.remove().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_snapshot_from_an_older_window_keeps_its_original_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("untitled-original.json");
        fs::write(&path, b"earlier edits").unwrap();
        let writer = File::create_new(path.with_extension("lock")).unwrap();
        writer.lock().unwrap();
        assert!(Slot::find(dir.path(), None).unwrap().is_none());
        writer.unlock().unwrap();
        let found = Slot::find(dir.path(), None).unwrap().unwrap();
        assert_eq!(fs::read(&found.path).unwrap(), b"earlier edits");
        found.remove().unwrap();
    }

    #[test]
    fn recovery_survives_process_exit_but_a_live_writer_owns_its_copy() {
        let dir = tempfile::tempdir().unwrap();
        let design = dir.path().join("vials.peelwell");
        let slot = Slot::create(dir.path(), Some(&design)).unwrap();
        let mut project = crate::Project::demo();
        let original = project.clone();
        project.title = "Unsaved vials".into();
        project.variants[0].name.clear();
        fs::write(
            &slot.path,
            serde_json::to_vec(&project.artwork_version()).unwrap(),
        )
        .unwrap();
        assert!(Slot::find(dir.path(), Some(&design)).unwrap().is_none());
        drop(slot);
        let found = Slot::find(dir.path(), Some(&design)).unwrap().unwrap();
        let copy = original.recovered_copy(found.artwork().unwrap()).unwrap();
        assert_eq!(copy.title, "Unsaved vials");
        assert!(copy.approvals.is_empty());
        assert!(copy.variants[0].name.is_empty());
        assert!(
            copy.validate().is_err(),
            "The incomplete artwork still needs a name before saving or approval"
        );
        found.remove().unwrap();
        assert!(Slot::find(dir.path(), Some(&design)).unwrap().is_none());
    }

    #[test]
    fn discarding_by_path_removes_only_that_designs_unheld_copies() {
        let dir = directory().unwrap();
        let labels = tempfile::tempdir().unwrap();
        let design = labels.path().join("vials.peelwell");
        let other = labels.path().join("jars.peelwell");
        crate::Project::demo().save(&design).unwrap();
        let saved = fs::read(&design).unwrap();
        let mut stale = Vec::new();
        for _ in 0..2 {
            let slot = Slot::create(&dir, Some(&design)).unwrap();
            fs::write(&slot.path, b"{}").unwrap();
            stale.push(slot.path.clone());
        }
        let held = Slot::create(&dir, Some(&design)).unwrap();
        fs::write(&held.path, b"{}").unwrap();
        let elsewhere = Slot::create(&dir, Some(&other)).unwrap();
        fs::write(&elsewhere.path, b"{}").unwrap();
        let elsewhere_path = elsewhere.path.clone();
        drop(elsewhere);
        let untitled = Slot::create(&dir, None).unwrap();
        fs::write(&untitled.path, b"{}").unwrap();
        let untitled_path = untitled.path.clone();
        drop(untitled);
        // The two stale copies were released when their slots dropped; this one is still
        // being written.
        assert_eq!(
            discard(&design).unwrap(),
            Discarded {
                removed: 2,
                in_use: 1
            }
        );
        assert!(stale.iter().all(|p| !p.exists()));
        assert!(held.path.exists());
        assert!(elsewhere_path.exists() && untitled_path.exists());
        assert_eq!(fs::read(&design).unwrap(), saved);
        assert_eq!(discard(&design).unwrap().removed, 0);
        held.remove().unwrap();
        for path in [elsewhere_path, untitled_path] {
            fs::remove_file(path.with_extension("lock")).unwrap();
            fs::remove_file(path).unwrap();
        }
    }
}
