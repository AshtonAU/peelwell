//! Confirmed actions on the exact document revision reported by the running window.
use super::{Prompt, Studio};
use peelwell::control::WindowDocumentAction;
use std::{path::Path, sync::LazyLock};

impl Studio {
    pub(super) fn document_revision(&self) -> Option<String> {
        if self.library_open && !self.library.has_workspace && self.recovery_identity().is_none() {
            return None;
        }
        static SESSION: LazyLock<String> = LazyLock::new(peelwell::new_id);
        let mut digest = blake3::Hasher::new();
        digest.update(SESSION.as_bytes());
        digest.update(&self.generation.to_le_bytes());
        digest.update(&self.rev.to_le_bytes());
        digest.update(&self.saved_rev.to_le_bytes());
        if let Some(version) = self.project.saved_digest() {
            digest.update(version.as_bytes());
        }
        if let Some(slot) = self.recovery_identity() {
            digest.update(slot.as_encoded_bytes());
        }
        Some(digest.finalize().to_string())
    }

    pub(super) fn apply_document_action(
        &mut self,
        revision: &str,
        path: Option<&Path>,
        action: WindowDocumentAction,
    ) -> Result<(), String> {
        if self.document_revision().as_deref() != Some(revision)
            || self
                .path
                .as_deref()
                .map(crate::library::canonical)
                .as_deref()
                != path
        {
            return Err(
                "The window document changed. Read app_status and check the new revision first."
                    .into(),
            );
        }
        if self.job.is_some()
            || self.queue.loading
            || self.queue.pending_segment.is_some()
            || self.csv_import.is_some()
            || self.canvas.active_edit()
            || self.has_invalid_fields()
        {
            return Err(
                "Finish the active edit, import or run before changing the window document.".into(),
            );
        }
        match action {
            WindowDocumentAction::Save { to } => {
                if self.prompt.is_some() || self.conflicting_original.is_some() {
                    return Err("Resolve the open dialog or file identity before saving.".into());
                }
                if !self.persist_document(&to, true, peelwell::agent::save_window_document)? {
                    return Err(
                        "The file was saved. Resolve its identity conflict in the window.".into(),
                    );
                }
            }
            WindowDocumentAction::Recover | WindowDocumentAction::DiscardRecovery => {
                if !matches!(self.prompt, Some(Prompt::RestoreArtwork { .. })) {
                    return Err("No recovery snapshot is offered for this document.".into());
                }
                match action {
                    WindowDocumentAction::Recover => self.recover_offered()?,
                    _ => self.discard_offered()?,
                }
            }
        }
        Ok(())
    }
}
