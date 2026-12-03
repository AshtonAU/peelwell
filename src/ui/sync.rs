//! Recognise conflict copies beside the design without opening or modifying them.
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{Studio, Tone};

const MAX_DIRECTORY_ENTRIES: usize = 10_000;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct ConflictWatch {
    path: PathBuf,
    modified: Option<SystemTime>,
    names: BTreeSet<OsString>,
}

fn is_copy(design: &Path, sibling: &Path) -> bool {
    if design.extension() != sibling.extension() {
        return false;
    }
    let Some(suffix) = design
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| sibling.file_stem()?.to_str()?.strip_prefix(s))
    else {
        return false;
    };
    suffix.starts_with(".sync-conflict-")
        || suffix
            .strip_prefix(" (")
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(|s| s.starts_with("conflicted copy ") || s.contains(" conflicted copy "))
}

impl ConflictWatch {
    pub(super) fn newly_seen(&mut self, path: &Path) -> std::io::Result<Option<OsString>> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let modified = dir.metadata()?.modified().ok();
        if self.path == path && modified.is_some() && modified == self.modified {
            return Ok(None);
        }
        let mut names = BTreeSet::new();
        for (index, entry) in dir.read_dir()?.enumerate() {
            if index == MAX_DIRECTORY_ENTRIES {
                if self.path != path {
                    self.names.clear();
                    self.path = path.into();
                }
                self.modified = modified;
                return Ok(None);
            }
            let entry = entry?;
            if is_copy(path, Path::new(&entry.file_name())) && entry.file_type()?.is_file() {
                names.insert(entry.file_name());
            }
        }
        let added = if self.path == path {
            names.difference(&self.names).next()
        } else {
            names.first()
        }
        .cloned();
        self.path = path.into();
        self.modified = modified;
        self.names = names;
        Ok(added)
    }
}

impl Studio {
    pub(super) fn check_open_conflicts(&mut self, path: &Path) {
        self.conflicts = Default::default();
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let path = path.to_owned();
        let generation = self.generation;
        let spawned = std::thread::Builder::new()
            .name("peelwell-open-check".into())
            .spawn(move || {
                let mut conflicts = ConflictWatch::default();
                let Ok(added) = conflicts.newly_seen(&path) else {
                    return;
                };
                handle.update_if(move |s: &mut Studio, _| {
                    if s.generation != generation
                        || s.path.as_ref() != Some(&path)
                        || s.conflicts != ConflictWatch::default()
                    {
                        return false;
                    }
                    s.conflicts = conflicts;
                    if let Some(name) = added {
                        s.warn_sync_copy(&name);
                        true
                    } else {
                        false
                    }
                });
            });
        if let Err(e) = spawned {
            eprintln!("Could not start the initial sync conflict check: {e}");
        }
    }

    pub(super) fn warn_sync_copy(&mut self, name: &std::ffi::OsStr) {
        let mut message = t!("workflow.sync.conflict", name = name.to_string_lossy());
        if let Some(notice) = &self.notice
            && matches!(notice.tone, Tone::Warn | Tone::Bad)
        {
            message = format!("{} {message}", notice.text);
        }
        self.say(Tone::Warn, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_directory_preserves_the_last_complete_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let design = dir.path().join("Roll.peelwell");
        let old = "Roll.sync-conflict-first.peelwell";
        let new = "Roll.sync-conflict-second.peelwell";
        let mut watch = ConflictWatch::default();
        std::fs::write(dir.path().join(old), []).unwrap();
        assert_eq!(watch.newly_seen(&design).unwrap(), Some(old.into()));

        for i in 0..MAX_DIRECTORY_ENTRIES - 1 {
            std::fs::write(dir.path().join(i.to_string()), []).unwrap();
        }
        std::fs::write(dir.path().join(new), []).unwrap();
        watch.modified = None;
        let complete = watch.names.clone();
        assert_eq!(watch.newly_seen(&design).unwrap(), None);
        assert_eq!(watch.names, complete);
        assert_eq!(
            watch.modified,
            dir.path().metadata().unwrap().modified().ok()
        );
        assert_eq!(watch.newly_seen(&design).unwrap(), None);

        std::fs::remove_file(dir.path().join("0")).unwrap();
        watch.modified = None;
        assert_eq!(watch.newly_seen(&design).unwrap(), Some(new.into()));
    }

    #[test]
    fn conflict_is_reported_once_when_a_sibling_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let design = dir.path().join("Batch 2.peelwell");
        let mut watch = ConflictWatch::default();
        for other in [
            "Batch 20 (conflicted copy yesterday).peelwell",
            "Batch 2.sync-conflict-now.png",
            "Batch 2 (copy).peelwell",
        ] {
            std::fs::write(dir.path().join(other), []).unwrap();
        }
        assert_eq!(watch.newly_seen(&design).unwrap(), None);
        for copy in [
            "Batch 2.sync-conflict-20261119-144500-AAAAAAA.peelwell",
            "Batch 2 (conflicted copy 2026-11-19 144500).peelwell",
            "Batch 2 (laptop's conflicted copy 2026-11-19).peelwell",
        ] {
            std::fs::write(dir.path().join(copy), []).unwrap();
            // Some filesystems store directory timestamps at one-second precision.
            watch.modified = None;
            assert_eq!(watch.newly_seen(&design).unwrap(), Some(copy.into()));
            assert_eq!(watch.newly_seen(&design).unwrap(), None);
        }
    }
}
