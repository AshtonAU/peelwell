//! Each window owns a recovery slot while editing. The slot contains editable artwork
//! only. A second window can claim it after the first process releases its file lock.
use super::*;
use std::fs;
use std::io;
use std::thread::JoinHandle;
use std::time::Duration;

const QUIET: f64 = 5.0;
use peelwell::units::MAX_DOCUMENT_BYTES;

use peelwell::recovery::{Slot, directory};

#[derive(Default)]
pub(super) struct Recovery {
    slot: Option<Slot>,
    offered: Option<Slot>,
    revision: Option<(u64, f64)>,
    saved: Option<u64>,
    writer: Option<JoinHandle<io::Result<()>>>,
}

impl Recovery {
    fn finish_write(&mut self) -> io::Result<()> {
        if let Some(writer) = self.writer.take() {
            writer
                .join()
                .map_err(|_| io::Error::other("Recovery writer stopped"))??;
        }
        Ok(())
    }
}

impl Studio {
    fn recovery_error(&mut self, error: impl std::fmt::Display) {
        self.say(Tone::Warn, t!("recovery.failed", error = error));
    }

    pub fn clear_recovery(&mut self) {
        if let Err(e) = self.recovery.finish_write() {
            self.recovery_error(e);
        }
        if let Some(slot) = self.recovery.slot.take()
            && let Err(e) = slot.remove()
        {
            self.recovery_error(e);
        }
        self.recovery = Recovery::default();
    }

    pub fn offer_recovery(&mut self) {
        if self.prompt.is_some() {
            return;
        }
        match directory().and_then(|dir| Slot::find(&dir, self.path.as_deref())) {
            Ok(Some(slot)) => {
                let when = match fs::metadata(&slot.path).and_then(|meta| meta.modified()) {
                    Ok(time) => crate::i18n::local_time(time.into()),
                    Err(e) => return self.recovery_error(e),
                };
                let name = self
                    .path
                    .as_deref()
                    .map(file_stem)
                    .unwrap_or_else(|| t!("library.untitled_design").into());
                self.recovery.offered = Some(slot);
                self.prompt = Some(Prompt::RestoreArtwork { name, when });
            }
            Ok(None) => (),
            Err(e) => self.recovery_error(e),
        }
    }

    pub fn discard_offered_artwork(&mut self) {
        if let Err(e) = self.discard_offered() {
            self.recovery_error(e);
        }
    }

    pub(super) fn discard_offered(&mut self) -> Result<(), String> {
        let slot = self
            .recovery
            .offered
            .take()
            .ok_or("There is no offered recovery snapshot.")?;
        self.prompt = None;
        slot.remove().map_err(|e| e.to_string())
    }

    /// Discards every recovery copy of the saved design at `path`, as the window's Discard
    /// does for the one it offers. With the design open here, an offered copy is dropped, and
    /// unsaved edits are dropped by showing the saved file again. Copies other closed windows
    /// left behind are deleted too. The saved design is only read.
    #[cfg(unix)]
    pub(super) fn discard_recovery_of(&mut self, path: &Path) -> Result<(), String> {
        if self.is_open_file(path) {
            if self.job.is_some()
                || self.csv_import.is_some()
                || self.queue.loading
                || self.queue.pending_segment.is_some()
                || self.canvas.active_edit()
            {
                return Err(
                    "Finish the active edit, import or run before discarding its recovery copy."
                        .into(),
                );
            }
            match &self.prompt {
                Some(Prompt::RestoreArtwork { .. }) => self.discard_offered()?,
                Some(_) => return Err("Close the open dialog in the window first.".into()),
                None => {}
            }
            if self.dirty() || self.recovery.slot.is_some() {
                // Read the saved design before letting go of the edits.
                let saved = Project::load(path)?;
                self.clear_recovery();
                peelwell::recovery::discard(path).map_err(|e| e.to_string())?;
                self.show_saved(path, saved);
                self.say(Tone::Info, t!("recovery.discarded"));
                return Ok(());
            }
        }
        peelwell::recovery::discard(path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn restore_artwork(&mut self) {
        if let Err(e) = self.recover_offered() {
            self.recovery_error(e);
        }
    }

    pub(super) fn recover_offered(&mut self) -> Result<(), String> {
        let slot = self
            .recovery
            .offered
            .as_ref()
            .ok_or("There is no offered recovery snapshot.")?;
        let copy = self.project.recovered_copy(slot.artwork()?)?;
        let keep = self.recovery.offered.take();
        self.replace_project(copy, None, true);
        // Keep the recovered snapshot until the restored copy is explicitly saved.
        self.recovery.slot = keep;
        Ok(())
    }

    #[cfg(unix)]
    pub(super) fn recovery_identity(&self) -> Option<&std::ffi::OsStr> {
        self.recovery
            .offered
            .as_ref()
            .and_then(|s| s.path.file_name())
    }

    pub fn poll_recovery(&mut self, clock: f64, tx: &mut rune::Tx) -> bool {
        if let Some(worker) = &self.recovery.writer {
            if !worker.is_finished() {
                tx.wake_after(Duration::from_millis(200));
                return false;
            }
            if let Err(e) = self.recovery.finish_write() {
                self.recovery.saved = None;
                self.recovery.revision = Some((self.rev, clock));
                self.recovery_error(e);
                tx.wake_after(Duration::from_secs(5));
                return true;
            }
        }
        if !self.dirty() {
            if self.recovery.slot.is_some() {
                self.clear_recovery();
            }
            return false;
        }
        if self.recovery.saved == Some(self.rev) {
            return false;
        }
        let (rev, since) = *self.recovery.revision.get_or_insert((self.rev, clock));
        if rev != self.rev {
            self.recovery.revision = Some((self.rev, clock));
            tx.wake_at(clock + QUIET);
            return false;
        }
        if clock < since + QUIET {
            tx.wake_at(since + QUIET);
            return false;
        }
        if self.recovery.slot.is_none() {
            match directory().and_then(|dir| Slot::create(&dir, self.path.as_deref())) {
                Ok(slot) => self.recovery.slot = Some(slot),
                Err(e) => {
                    self.recovery.revision = Some((self.rev, clock));
                    tx.wake_at(clock + QUIET);
                    self.recovery_error(e);
                    return true;
                }
            }
        }
        let Some(slot) = &self.recovery.slot else {
            return false;
        };
        let path = slot.path.clone();
        let artwork = self.project.artwork_version();
        self.recovery.writer = Some(std::thread::spawn(move || {
            let bytes = serde_json::to_vec(&artwork)?;
            if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
                return Err(io::Error::other("Artwork exceeds the design size limit."));
            }
            peelwell::dirs::atomic_write(&path, &bytes)
        }));
        self.recovery.saved = Some(self.rev);
        tx.wake_after(Duration::from_millis(200));
        false
    }
}

/// Keep the most recent panic for a desktop launch, even when stderr has no listener.
/// Dynamic panic payloads can contain label text. Keep only a static message and stack
/// symbols, omitting source paths from the support file.
pub(crate) fn install_panic_report() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let result = (|| -> io::Result<()> {
            let dir = peelwell::print_log::directory()
                .ok_or_else(|| io::Error::other("No state directory"))?;
            fs::create_dir_all(&dir)?;
            let message = info
                .payload()
                .downcast_ref::<&'static str>()
                .copied()
                .unwrap_or("An operation panicked.");
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            let mut report = format!(
                "{}\n{}\n",
                chrono::Utc::now().to_rfc3339(),
                message.chars().take(512).collect::<String>()
            );
            for line in trace
                .lines()
                .map(str::trim)
                .filter(|line| line.starts_with(|c: char| c.is_ascii_digit()))
                .take(64)
            {
                report.extend(line.chars().take(256));
                report.push('\n');
            }
            peelwell::dirs::atomic_write(&dir.join("last-panic.log"), report.as_bytes())
        })();
        if let Err(error) = result {
            eprintln!("Could not save the panic report: {error}");
        }
        previous(info);
    }));
}
