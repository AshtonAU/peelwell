//! Save the window's current document or act on its offered recovery snapshot.
use super::{Args, EDIT, Output, REMOVE, path, tool};
use crate::control::{self, Request, WindowDocumentAction};
use serde_json::{Value, json};
use std::path::Path;

/// Reasons a document operation can be refused before it reaches the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentRefusal {
    ConfirmationRequired,
    StaleRevision,
    OutsideWorkspace,
}

impl DocumentRefusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::ConfirmationRequired => {
                "Set confirm to true after checking the window document in app_status."
            }
            Self::StaleRevision => "Read app_status and use the current document_revision.",
            Self::OutsideWorkspace => {
                "Choose a file inside a working folder, or add its folder to PEELWELL_MCP_ROOTS."
            }
        }
    }
}

pub(super) fn schemas() -> Vec<Value> {
    let revision = json!({"type":"string","description":"The document_revision returned by app_status for the exact open document and edits."});
    let confirm = json!({"type":"boolean","const":true,"description":"Confirm this change to the window's document or recovery data."});
    vec![
        tool(
            "app_save",
            "Save window document",
            "Save the displayed revision, including unsaved edits. Supply a new destination to save an independent copy or an untitled design.",
            json!({"revision":revision,"confirm":confirm,"to":path()}),
            &["revision", "confirm"],
            EDIT,
        ),
        tool(
            "app_recover_artwork",
            "Recover window artwork",
            "Open the offered recovery snapshot as a fresh unsaved design. Keeps the original saved file and its print history intact.",
            json!({"revision":revision}),
            &["revision"],
            EDIT,
        ),
        tool(
            "discard_recovery",
            "Discard recovery copies",
            "Delete recovery copies of unsaved artwork. With revision, delete the snapshot the open window offers. With path, delete every recovery copy of that saved design: if the window has it open, the window drops its unsaved edits (or offered snapshot) and shows the saved file again; copies left by closed windows are deleted directly. The saved design file itself is never changed.",
            json!({"revision":revision,"path":path(),"confirm":confirm}),
            &["confirm"],
            REMOVE,
        ),
    ]
}

pub(super) fn call(name: &str, a: &Args) -> Result<Output, String> {
    if name == "discard_recovery" && a.has("path") {
        if a.has("revision") {
            return Err("Pass either revision or path, not both.".into());
        }
        a.confirmed(DocumentRefusal::ConfirmationRequired.message())?;
        return discard_by_path(&a.design_path("path")?);
    }
    let revision = a.str("revision")?;
    if name != "app_recover_artwork" {
        a.confirmed(DocumentRefusal::ConfirmationRequired.message())?;
    }
    let state = control::send(&Request::Status)?
        .status
        .ok_or("The window did not report its document.")?;
    if state.document_revision.as_deref() != Some(revision) {
        return Err(DocumentRefusal::StaleRevision.message().into());
    }
    let path = state.path.map(super::args::design_file).transpose()?;
    let action = match name {
        "app_save" => {
            let to = a
                .opt_path("to")?
                .map(super::args::design_file)
                .transpose()?
                .or_else(|| path.clone())
                .ok_or("Supply to for an untitled design.")?;
            super::paths::recheck(&to)?;
            WindowDocumentAction::Save { to }
        }
        "app_recover_artwork" => WindowDocumentAction::Recover,
        _ => WindowDocumentAction::DiscardRecovery,
    };
    let reply = control::send(&Request::WindowDocument {
        revision: revision.to_owned(),
        path,
        action,
    })?;
    if !reply.ok {
        return Err(reply
            .error
            .unwrap_or_else(|| "The window refused the document change.".into()));
    }
    Ok(Output::json(json!({"status":reply.status})))
}

/// Discards the recovery copies of the saved design at `design`. The window, when it has
/// that design open, does it itself so its unsaved state goes too; otherwise the copies
/// closed windows left are removed here.
fn discard_by_path(design: &Path) -> Result<Output, String> {
    let canonical = crate::library::canonical(design);
    let replies = control::send_where(
        &Request::DiscardRecovery {
            path: canonical.clone(),
        },
        |status| status.path.as_deref() == Some(canonical.as_path()),
    )?;
    if let Some(refused) = replies.iter().find(|reply| !reply.ok) {
        return Err(refused
            .error
            .clone()
            .unwrap_or_else(|| "The window refused to discard the recovery copy.".into()));
    }
    if let Some(reply) = replies.into_iter().last() {
        return Ok(Output::json(json!({
            "path": design,
            "window": true,
            "status": reply.status,
        })));
    }
    let done = crate::recovery::discard(design).map_err(|e| e.to_string())?;
    let mut out = json!({"path":design,"window":false,"discarded":done.removed});
    if done.in_use > 0 {
        out["in_use"] = json!(done.in_use);
        out["note"] = json!(
            "A running Peelwell window is still writing a recovery copy of this design. Check app_status: discard through the window that has it open."
        );
    }
    Ok(Output::json(out))
}

/// The server already checked the canonical file against its permitted roots. The window
/// checks that same absolute destination again under the save lock, including new filenames.
pub fn save_window_document(project: &crate::Project, path: &Path) -> Result<(), String> {
    project.save_checked(path, |resolved| {
        super::paths::checked_destination(path, resolved, false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_save_requires_confirmation_before_contacting_the_window() {
        let args = json!({"revision":"shown edits","to":"copy"});
        assert!(
            call("app_save", &Args::new(&args).unwrap())
                .unwrap_err()
                .contains("confirm")
        );
    }

    #[test]
    fn recovery_requires_a_specific_displayed_revision() {
        assert!(
            call("app_recover_artwork", &Args::new(&json!({})).unwrap())
                .unwrap_err()
                .contains("revision")
        );
    }

    #[test]
    fn discard_requires_confirmation_even_with_a_revision() {
        let args = json!({"revision":"offered","confirm":false});
        assert!(
            call("discard_recovery", &Args::new(&args).unwrap())
                .unwrap_err()
                .contains("confirm")
        );
    }

    #[test]
    #[cfg(unix)]
    fn window_save_refuses_a_destination_redirected_after_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("labels");
        std::fs::create_dir(&folder).unwrap();
        let approved = folder.canonicalize().unwrap().join("proof.peelwell");
        let other = tempfile::tempdir().unwrap();
        std::fs::remove_dir(&folder).unwrap();
        std::os::unix::fs::symlink(other.path(), &folder).unwrap();
        assert!(save_window_document(&crate::Project::demo(), &approved).is_err());
        assert!(!other.path().join("proof.peelwell").exists());
    }
}
