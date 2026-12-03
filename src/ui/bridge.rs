//! The window's side of agent control. Other local programs, such as `peelwell-mcp`, change
//! design files and ask the window what it shows through the control socket. The window
//! follows changes to the open design on disk while it has no unsaved edits, so a person
//! watches an agent's work appear.

use std::path::Path;
use std::time::{Duration, SystemTime};

#[cfg(unix)]
use peelwell::control::{self, Reply, Request, Status, View};
use peelwell::{DiskChange, Project};
use rune::AppHandle;

#[cfg(unix)]
use super::Tab;
use super::{Studio, Tone};

/// How often the window looks at the open file.
const DISK_CHECK: Duration = Duration::from_millis(700);

/// The open file's modification time and length, the cheap check made before hashing it.
pub type DiskStamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> DiskStamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Starts following the open file and serving the control socket.
pub fn start(handle: &AppHandle<Studio>) {
    if rune::tooling::is_headless()
        && !(std::env::var_os("PEELWELL_CONTROL_SOCKET").is_some()
            && peelwell::device::simulation().is_some()
            && std::env::var_os("PEELWELL_HEADLESS_CONTROL").as_deref()
                == Some(std::ffi::OsStr::new("1")))
    {
        return;
    }
    let watcher = handle.clone();
    let spawned = std::thread::Builder::new()
        .name("peelwell-disk".into())
        .spawn(move || {
            let paths = [
                peelwell::dirs::state_dir().map(|p| p.join("catalogue.json")),
                peelwell::dirs::state_dir().map(|p| p.join("stock.json")),
                peelwell::dirs::config_dir().map(|p| p.join("settings.json")),
                peelwell::dirs::data_dir().map(|p| p.join("assets")),
            ];
            let mut previous = [None; 4];
            loop {
                let current = paths.each_ref().map(|p| p.as_deref().and_then(stamp));
                if current != previous {
                    let changed = std::array::from_fn(|i| current[i] != previous[i]);
                    watcher.update_if(move |s: &mut Studio, _| {
                        s.refresh_stores(changed);
                        true
                    });
                    previous = current;
                }
                std::thread::sleep(DISK_CHECK);
                check_disk(&watcher);
            }
        });
    if let Err(e) = spawned {
        eprintln!("Peelwell won't follow changes made on disk: {e}");
    }
    #[cfg(unix)]
    serve(handle.clone());
}

/// The watcher owns the filesystem read. Both before and after it, the window
/// supplies its current document revision and decides whether a reload is safe.
fn check_disk(watcher: &AppHandle<Studio>) {
    let (tx, rx) = std::sync::mpsc::channel();
    watcher.update_if(move |s: &mut Studio, _| {
        let watched = s.may_reload().then(|| {
            (
                s.path.clone(),
                s.generation,
                s.project.saved_revision(),
                s.disk_stamp,
                s.conflicts.clone(),
            )
        });
        let _ = tx.send(watched);
        false
    });
    let Ok(Some((Some(path), generation, revision, previous, previous_conflicts))) =
        rx.recv_timeout(DISK_CHECK)
    else {
        return;
    };
    let now = stamp(&path);
    let mut conflicts = previous_conflicts.clone();
    // A directory may be temporarily inaccessible while a sync client replaces it.
    // Keep the last successful snapshot and try again on the next poll.
    let added = conflicts.newly_seen(&path).ok().flatten();
    let digest = revision.as_ref().map(|r| r.visible_digest());
    let changed = match revision {
        Some(revision) => revision.read_change(&path, now != previous),
        None if now != previous && now.is_some() => DiskChange::load(&path, None).transpose(),
        None => None,
    };
    if changed.is_none() && now == previous && conflicts == previous_conflicts {
        return;
    }
    watcher.update_if(move |s: &mut Studio, _| {
        if !s.may_reload()
            || s.generation != generation
            || s.path.as_ref() != Some(&path)
            || s.project.saved_digest() != digest
            || s.disk_stamp != previous
            || s.conflicts != previous_conflicts
        {
            return false;
        }
        s.disk_stamp = now;
        s.conflicts = conflicts;
        let reloaded = changed.is_some();
        if let Err(error) = changed
            .transpose()
            .and_then(|c| s.apply_disk_change(&path, c))
        {
            s.say(Tone::Bad, t!("workflow.disk.unreadable", error = error));
        }
        if let Some(name) = added {
            s.warn_sync_copy(&name);
            true
        } else {
            reloaded
        }
    });
}

/// The most control requests handled at once; others wait to be accepted.
#[cfg(unix)]
const MAX_CLIENTS: usize = 4;

/// How long a client has to send its request, in total.
#[cfg(unix)]
const REQUEST_TIME: Duration = Duration::from_secs(5);

/// How long the window's thread has to act on a request. After this the request is dropped
/// unanswered, never carried out late.
#[cfg(unix)]
const ANSWER_TIME: Duration = Duration::from_secs(8);

#[cfg(unix)]
fn serve(handle: AppHandle<Studio>) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = match control::listen() {
        Ok(Some(listener)) => listener,
        Ok(None) => return,
        Err(e) => return eprintln!("Peelwell's control socket isn't available: {e}"),
    };
    let busy = Arc::new(AtomicUsize::new(0));
    let spawned = std::thread::Builder::new()
        .name("peelwell-control".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let stream = match stream {
                    Ok(stream) => stream,
                    Err(e) => {
                        eprintln!("Control socket accept failed: {e}");
                        std::thread::sleep(Duration::from_millis(250));
                        continue;
                    }
                };
                while busy.load(Ordering::Acquire) >= MAX_CLIENTS {
                    std::thread::sleep(Duration::from_millis(50));
                }
                busy.fetch_add(1, Ordering::AcqRel);
                let (client_handle, client_busy) = (handle.clone(), busy.clone());
                let spawned = std::thread::Builder::new()
                    .name("peelwell-client".into())
                    .spawn(move || {
                        serve_client(&client_handle, &stream);
                        client_busy.fetch_sub(1, Ordering::AcqRel);
                    });
                if spawned.is_err() {
                    busy.fetch_sub(1, Ordering::AcqRel);
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("Peelwell's control socket couldn't start: {e}");
    }
}

/// Reads a stream until a deadline for the whole request, however slowly it arrives.
#[cfg(unix)]
struct Deadline<'a> {
    stream: &'a std::os::unix::net::UnixStream,
    until: std::time::Instant,
}

#[cfg(unix)]
impl std::io::Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self
            .until
            .saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        std::io::Read::read(&mut self.stream, buf)
    }
}

#[cfg(unix)]
fn serve_client(handle: &AppHandle<Studio>, stream: &std::os::unix::net::UnixStream) {
    let _ = stream.set_write_timeout(Some(REQUEST_TIME));
    let reader = Deadline {
        stream,
        until: std::time::Instant::now() + REQUEST_TIME,
    };
    let reply = match control::read_message::<Request>(reader) {
        Ok(request) => crate::i18n::english_diagnostics(|| answer(handle, request)),
        Err(e) => Reply {
            ok: false,
            error: Some(e),
            status: None,
        },
    };
    let _ = control::write_message(stream, &reply);
}

/// Runs a request on the window's thread and waits for its reply. A request the window
/// reaches after the client has been told it timed out is dropped, not carried out.
#[cfg(unix)]
fn answer(handle: &AppHandle<Studio>, request: Request) -> Reply {
    let until = std::time::Instant::now() + ANSWER_TIME;
    let review_order = matches!(request, Request::ReviewOrder { .. });
    match request {
        Request::ReviewOrder { path } | Request::QueueAll { path } => {
            dispatch(handle, until, true, move |s| {
                s.control_review_order(path, review_order)
            })
        }
        Request::ReplaceOrder {
            path,
            digest,
            rows,
            find,
            replacement,
        } => dispatch(handle, until, true, move |s| {
            let result = s.replace_order_text(&path, &digest, &rows, [find, replacement]);
            match result {
                Ok(()) => Reply::status(s.control_status()),
                Err(e) => Reply::refused(e, s.control_status()),
            }
        }),
        Request::QueueRemove { index, expected } => dispatch(handle, until, true, move |s| {
            if s.queue_busy() {
                return Reply::refused(
                    "Finish the active operation before removing a queued proof.",
                    s.control_status(),
                );
            }
            if s.queue.entries.get(index).map(|e| &e.row) != Some(&expected) {
                return Reply::refused(
                    "The queue changed. Inspect the current row and try again.",
                    s.control_status(),
                );
            }
            match s.queue.remove(index) {
                Ok(()) => Reply::status(s.control_status()),
                Err(e) => Reply::refused(e, s.control_status()),
            }
        }),
        Request::QueueAdd {
            path,
            approval,
            copies,
        } => {
            let entry = Project::load(&path).and_then(|project| {
                super::queue::Entry::new(&path, &project, approval, copies)
                    .map(|entry| (entry, project))
            });
            dispatch(handle, until, true, move |s| s.control_enqueue(entry))
        }
        Request::Open { path, variant } => {
            let project = Project::load(&path);
            dispatch(handle, until, true, move |s| {
                s.control_open(&path, variant, project)
            })
        }
        Request::Canvas {
            path,
            digest,
            action,
        } => dispatch(handle, until, true, move |s| {
            match s.apply_canvas_request(&path, &digest, action) {
                Ok(()) => Reply::status(s.control_status()),
                Err(e) => Reply::refused(e, s.control_status()),
            }
        }),
        Request::ShowProject { project, collapsed } => dispatch(handle, until, true, move |s| {
            let shown = s.control_show(View::Library, None, None);
            if !shown.ok {
                return shown;
            }
            let filter = match project {
                Some(id) => {
                    if let Err(e) = s.library.set_collapsed(&id, collapsed) {
                        return Reply::refused(e, s.control_status());
                    }
                    crate::library::Filter::Group(id)
                }
                None => crate::library::Filter::Unfiled,
            };
            crate::library_view::go(s, filter);
            Reply::status(s.control_status())
        }),
        Request::ResolveIdentity {
            path,
            original,
            choice,
        } => dispatch(handle, until, true, move |s| {
            use peelwell::control::IdentityChoice;
            let Some(super::Prompt::IdentityConflict { id, original: held }) = &s.prompt else {
                return Reply::refused(
                    "Open the conflicting file with app_open first.",
                    s.control_status(),
                );
            };
            if !s.is_open_file(&path)
                || crate::library::canonical(held) != crate::library::canonical(&original)
                || s.job.is_some()
                || s.dirty()
            {
                return Reply::refused(
                    "Check the open file and its original. Save any edits and finish printing first.",
                    s.control_status(),
                );
            }
            let id = id.clone();
            match choice {
                IdentityChoice::RegisterCopy => s.register_copy(id),
                IdentityChoice::ClaimOriginal => s.claim_original(id),
                IdentityChoice::LeaveUnlinked => {
                    s.prompt = None;
                    s.say(Tone::Info, t!("library.conflict.unlinked"));
                }
            }
            if choice != IdentityChoice::LeaveUnlinked && s.doc_id.is_none() {
                return Reply::refused(
                    s.notice
                        .as_ref()
                        .map_or("The file could not be linked.", |n| &n.text),
                    s.control_status(),
                );
            }
            Reply::status(s.control_status())
        }),
        Request::Diagnostics => dispatch(handle, until, false, |s| {
            let mut status = s.control_status();
            status.diagnostics = Some(
                crate::settings_view::diagnostics(s, crate::settings_view::Words::English)
                    .into_iter()
                    .map(|(label, value)| (label.to_owned(), value))
                    .collect(),
            );
            Reply::status(status)
        }),
        Request::WindowDocument {
            revision,
            path,
            action,
        } => dispatch(handle, until, true, move |s| {
            match s.apply_document_action(&revision, path.as_deref(), action) {
                Ok(()) => Reply::status(s.control_status()),
                Err(e) => Reply::refused(e, s.control_status()),
            }
        }),
        Request::DiscardRecovery { path } => dispatch(handle, until, true, move |s| {
            match s.discard_recovery_of(&path) {
                Ok(()) => Reply::status(s.control_status()),
                Err(e) => Reply::refused(e, s.control_status()),
            }
        }),
        Request::Refresh => dispatch(handle, until, true, |s| {
            s.refresh_stores([true; 4]);
            Reply::status(s.control_status())
        }),
        Request::SelectVariant { variant } => dispatch(handle, until, true, move |s| {
            if !s.may_reload()
                || (s.library_open && !s.library.has_workspace)
                || variant >= s.project.variants.len()
            {
                return Reply::refused(
                    "Open a design, finish any active operation and choose a valid variant.",
                    s.control_status(),
                );
            }
            s.select_variant(variant);
            Reply::status(s.control_status())
        }),
        Request::SetView { view } => dispatch(handle, until, true, move |s| {
            let reply = s.control_show(View::Design, None, None);
            if !reply.ok {
                return reply;
            }
            s.set_proof_view(view.into());
            if let Some(e) = &s.prefs.problem {
                return Reply::refused(e, s.control_status());
            }
            Reply::status(s.control_status())
        }),
        Request::SettingsPage { page } => dispatch(handle, until, true, move |s| {
            let reply = s.control_show(View::Settings, None, None);
            if !reply.ok {
                return reply;
            }
            s.settings_page = page;
            Reply::status(s.control_status())
        }),
        Request::Status => dispatch(handle, until, false, |s| Reply::status(s.control_status())),
        Request::QueueOrder { collated } => {
            dispatch(handle, until, true, move |s| s.control_order(collated))
        }
        Request::Show {
            view,
            variant,
            approval,
        } => dispatch(handle, until, true, move |s| {
            s.control_show(view, variant, approval)
        }),
    }
}

#[cfg(unix)]
fn dispatch(
    handle: &AppHandle<Studio>,
    until: std::time::Instant,
    changes: bool,
    apply: impl FnOnce(&mut Studio) -> Reply + Send + 'static,
) -> Reply {
    let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let active = started.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    handle.update_if(move |s: &mut Studio, _| {
        if std::time::Instant::now() >= until {
            return false;
        }
        if active.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return false;
        }
        let _ = tx.send(crate::i18n::english_diagnostics(|| apply(s)));
        changes
    });
    rx.recv_timeout(
        until.saturating_duration_since(std::time::Instant::now()) + Duration::from_millis(500),
    )
    .unwrap_or_else(|_| Reply {
        ok: false,
        error: Some(if started.swap(true, std::sync::atomic::Ordering::AcqRel) {
            "The request started but its outcome is unknown. Check the current state before trying again."
        } else {
            "The Peelwell window didn't answer."
        }.into()),
        status: None,
    })
}

impl Studio {
    #[cfg(unix)]
    pub(super) fn is_open_file(&self, path: &Path) -> bool {
        self.path
            .as_deref()
            .is_some_and(|open| crate::library::canonical(open) == crate::library::canonical(path))
    }

    #[cfg(unix)]
    fn queue_busy(&self) -> bool {
        self.job.is_some()
            || self.queue.loading
            || self.prompt.is_some()
            || self.queue.pending_segment.is_some()
    }

    #[cfg(unix)]
    fn control_review_order(&mut self, path: std::path::PathBuf, review_order: bool) -> Reply {
        if self
            .path
            .as_ref()
            .and_then(|p| p.canonicalize().ok())
            .as_ref()
            != Some(&path)
        {
            return Reply::refused(
                "The open design changed before the request arrived.",
                self.control_status(),
            );
        }
        if self.job.is_some()
            || self.prompt.is_some()
            || self.queue.loading
            || self.queue.pending_segment.is_some()
            || self.dirty()
            || self.has_invalid_fields()
        {
            return Reply::refused(
                "Open and save the design, then finish the current dialog or run.",
                self.control_status(),
            );
        }
        // The request can immediately follow an external save, before the disk
        // watcher sees it. Queue or review the revision actually stored on disk.
        let refresh = DiskChange::load(&path, self.project.saved_revision().as_ref());
        if let Err(e) = refresh.and_then(|change| self.apply_disk_change(&path, change)) {
            return Reply::refused(e, self.control_status());
        }
        if review_order {
            self.library_open = false;
            self.settings_open = false;
            self.switch_tab(Tab::Press, false);
            self.review_saved_order();
            if !matches!(self.prompt, Some(super::Prompt::ApproveOrder(_))) {
                return Reply::refused(
                    self.notice
                        .as_ref()
                        .map_or("Review unavailable.", |n| &n.text),
                    self.control_status(),
                );
            }
        } else if let Err(e) = self.queue.add_all(&path, &self.project) {
            return Reply::refused(e, self.control_status());
        }
        Reply::status(self.control_status())
    }

    fn refresh_stores(&mut self, [library, stock, preferences, assets]: [bool; 4]) {
        if library {
            self.library.refresh();
        }
        if stock {
            self.stock_ui.refresh();
        }
        if assets {
            self.assets.reload();
        }
        if preferences {
            let prefs = crate::settings::Store::load();
            if prefs.settings != self.prefs.settings || prefs.problem != self.prefs.problem {
                self.prefs = prefs;
                crate::i18n::apply(self.prefs.settings.language.as_deref());
                self.sf = crate::settings_view::Fields::from(&self.prefs.settings);
                crate::settings_view::controls::after_change(self);
            }
        }
    }

    #[cfg(unix)]
    pub fn control_status(&self) -> Status {
        let view = if self.settings_open {
            View::Settings
        } else if self.library_open && self.library.filter == crate::library::Filter::Assets {
            View::Assets
        } else if self.library_open && self.library.filter == crate::library::Filter::Stock {
            View::Stock
        } else if self.library_open {
            View::Library
        } else {
            match self.tab {
                Tab::Artwork => View::Design,
                Tab::Press => View::Press,
                Tab::Order => View::Orders,
                Tab::History => View::History,
            }
        };
        let has_design = !self.library_open || self.library.has_workspace;
        Status {
            document_revision: self.document_revision(),
            recovery_offered: self.recovery_identity().is_some(),
            view,
            diagnostics: None,
            canvas_view: Some(self.proof_view().into()),
            canvas: has_design.then(|| control::CanvasStatus {
                selected_layers: self.canvas.selected.clone(),
                zoom_percent: self.canvas.zoom,
                pan: self.canvas.pan,
                grid_mm: self.canvas.grid_mm(),
                rulers: self.canvas.rulers,
            }),
            settings_page: self.settings_open.then_some(self.settings_page),
            printer_state: Some(
                match self.link {
                    _ if self.job.is_some() => "printing",
                    super::Link::Checking => "checking",
                    super::Link::Failed { .. } => "failed",
                    super::Link::Verified { .. } => "verified",
                    super::Link::Unchecked => "unchecked",
                }
                .into(),
            ),
            path: self.path.as_deref().map(crate::library::canonical),
            title: self.project.title.clone(),
            unsaved: self.dirty(),
            variant: has_design.then_some(self.selected),
            variant_name: has_design
                .then(|| self.project.variants.get(self.selected))
                .flatten()
                .map(|v| v.name.clone()),
            approval: self.selected_approval,
            printing: self.job.is_some(),
            printer_id: self.printer.clone(),
            verified_printer: match &self.link {
                super::Link::Verified { info, .. } => info.clone(),
                _ => None,
            },
            labels_left: self.labels_left(),
            queue: self.queue.entries.iter().map(|e| e.row.clone()).collect(),
            collated: self.queue.collated,
            notice: self.notice.as_ref().map(|n| n.text.clone()),
        }
    }

    /// Does what a control request asks, within the same rules as the window's own controls.
    #[cfg(unix)]
    fn control_order(&mut self, collated: bool) -> Reply {
        if self.queue_busy() {
            return Reply::refused(
                "Finish the active job before changing collation.",
                self.control_status(),
            );
        }
        if let Err(e) = self.queue.set_collated(collated) {
            return Reply::refused(e, self.control_status());
        }
        Reply::status(self.control_status())
    }

    #[cfg(unix)]
    fn control_enqueue(&mut self, entry: Result<(super::queue::Entry, Project), String>) -> Reply {
        if self.queue_append_blocked() {
            return Reply::refused(
                "Finish the open dialog or run before changing the queue.",
                self.control_status(),
            );
        }
        let result = entry.and_then(|(entry, project)| {
            let proof = project
                .approvals
                .iter()
                .find(|a| a.id == entry.row.approval)
                .ok_or("Unknown proof.")?;
            // Currentness and the frozen fingerprint were checked when the file was loaded.
            let supplies = self.supplies().map_err(|e| e.to_string())?;
            // A run for another roll or ribbon may wait in the queue; it stops there for the change.
            match peelwell::device::plan_run(
                &project,
                proof,
                true,
                entry.row.copies,
                supplies,
                true,
            ) {
                Err(why) if !super::supply_change::swappable(&why) => return Err(why.to_string()),
                _ => {}
            }
            self.queue.append(entry)
        });
        match result {
            Ok(()) => Reply::status(self.control_status()),
            Err(e) => Reply::refused(e, self.control_status()),
        }
    }

    #[cfg(unix)]
    fn control_open(
        &mut self,
        path: &Path,
        variant: Option<usize>,
        project: Result<Project, String>,
    ) -> Reply {
        if self.job.is_some() {
            return Reply::refused(
                "Peelwell is printing. Wait for the run to finish.",
                self.control_status(),
            );
        }
        let same = self.is_open_file(path);
        if self.dirty() {
            return Reply::refused(
                if same {
                    "This design is open with unsaved edits. Ask the person to save or discard them."
                } else {
                    "The open design has unsaved edits. Ask the person to save or discard them first."
                },
                self.control_status(),
            );
        }
        if self.has_invalid_fields() {
            return Reply::refused(
                "A size or quantity field is being edited. Ask the person to finish it first.",
                self.control_status(),
            );
        }
        if !self.may_reload() {
            return Reply::refused("Finish the active operation first.", self.control_status());
        }
        // Agents read the reason in English; the window's notice is in the person's language.
        let failure = project
            .as_ref()
            .err()
            .map(|e| format!("Couldn't open {}: {e}", super::file_stem(path)));
        if let (Some(index), Ok(project)) = (variant, &project)
            && index >= project.variants.len()
        {
            return Reply::refused(
                format!("There is no variant {index}."),
                self.control_status(),
            );
        }
        self.notice = None;
        self.open_loaded(path, None, project);
        if let Some(n) = self.notice.as_ref().filter(|n| n.tone == Tone::Bad) {
            let error = failure.unwrap_or_else(|| n.text.clone());
            return Reply::refused(error, self.control_status());
        }
        self.settings_open = false;
        if let Some(index) = variant {
            self.select_variant(index);
        }
        self.disk_stamp = None;
        if let Some(handle) = &self.handle {
            handle.show();
        }
        Reply::status(self.control_status())
    }

    #[cfg(unix)]
    fn control_show(&mut self, view: View, variant: Option<usize>, approval: Option<u64>) -> Reply {
        if !self.may_reload() {
            return Reply::refused("Finish the active operation first.", self.control_status());
        }
        if (view == View::Orders && !self.features().order)
            || (view == View::History && !self.features().history)
        {
            return Reply::refused(
                "Enable this workspace in Settings first.",
                self.control_status(),
            );
        }
        let needs_design = !matches!(
            view,
            View::Library | View::Stock | View::Assets | View::Settings
        );
        if needs_design && self.library_open && !self.library.has_workspace {
            return Reply::refused(
                "No design is open. Use app_open first.",
                self.control_status(),
            );
        }
        if let Some(index) = variant.filter(|i| *i >= self.project.variants.len()) {
            return Reply::refused(
                format!("There is no variant {index}."),
                self.control_status(),
            );
        }
        if let Some(id) = approval.filter(|id| !self.project.approvals.iter().any(|a| a.id == *id))
        {
            return Reply::refused(format!("There is no approval {id}."), self.control_status());
        }
        match view {
            View::Assets => {
                if !self.features().assets {
                    return Reply::refused(
                        "Enable Assets in Settings first.",
                        self.control_status(),
                    );
                }
                self.settings_open = false;
                self.open_assets();
            }
            View::Library => {
                self.settings_open = false;
                self.show_library();
                if matches!(
                    self.library.filter,
                    crate::library::Filter::Stock | crate::library::Filter::Assets
                ) {
                    crate::library_view::go(self, crate::library::Filter::Home);
                }
            }
            View::Stock => {
                self.settings_open = false;
                self.open_stock();
            }
            View::Settings => {
                self.sf = crate::settings_view::Fields::from(&self.prefs.settings);
                self.settings_open = true;
            }
            View::Design => self.open_tab(Tab::Artwork),
            View::Press => self.switch_tab(Tab::Press, false),
            View::Orders => self.open_tab(Tab::Order),
            View::History => self.open_tab(Tab::History),
        }
        if let Some(index) = variant {
            self.select_variant(index);
        }
        if let Some(id) = approval {
            self.select_approval(id);
        }
        Reply::status(self.control_status())
    }

    #[cfg(unix)]
    fn replace_order_text(
        &mut self,
        path: &Path,
        digest: &str,
        rows: &std::collections::BTreeSet<usize>,
        replace: [String; 2],
    ) -> Result<(), String> {
        if !self.may_reload()
            || self.dirty()
            || self.queue.pending_segment.is_some()
            || !self.is_open_file(path)
            || self
                .project
                .saved_digest()
                .map(|d| d.to_string())
                .as_deref()
                != Some(digest)
        {
            return Err(
                "The order changed or is busy. Save it and preview the replacement again.".into(),
            );
        }
        let mut next = self.project.clone();
        next.edit_order_rows(
            rows,
            &peelwell::order::BulkEdit {
                replace: Some(replace),
                ..Default::default()
            },
        )?;
        peelwell::agent::save_window_order(&next, path)?;
        self.project = next;
        self.load_fields();
        self.touch();
        self.saved_rev = self.history.id();
        self.refresh_statuses();
        Ok(())
    }

    pub(super) fn may_reload(&self) -> bool {
        self.job.is_none()
            && !self.canvas.active_edit()
            && !self.has_invalid_fields()
            && self.prompt.is_none()
            && self.csv_import.is_none()
            && !self.queue.loading
    }

    fn apply_disk_change(&mut self, path: &Path, change: Option<DiskChange>) -> Result<(), String> {
        let project = match change {
            None => return Ok(()),
            Some(DiskChange::Counts(r)) => {
                r.apply(&mut self.project)?;
                self.refresh_stock_usage();
                return Ok(());
            }
            Some(DiskChange::Design(_)) if self.dirty() => {
                self.say(Tone::Warn, t!("workflow.disk.changed_with_edits"));
                return Ok(());
            }
            Some(DiskChange::Design(p)) => *p,
        };
        self.show_saved(path, project);
        self.say(Tone::Info, t!("workflow.disk.reloaded"));
        Ok(())
    }

    /// Shows `project`, just read from `path`, in place of the open document, keeping the
    /// view, the selected variant and approval.
    pub(super) fn show_saved(&mut self, path: &Path, project: Project) {
        let (selected, tab, library, settings, scope, approval) = (
            self.selected,
            self.tab,
            self.library_open,
            self.settings_open,
            self.master_inspector,
            self.selected_approval,
        );
        self.replace_project(project, Some(path.to_path_buf()), false);
        self.link_document(path, None, None);
        self.tab = tab;
        self.library_open = library;
        self.settings_open = settings;
        self.master_inspector = scope;
        self.select_variant(selected.min(self.project.variants.len().saturating_sub(1)));
        if let Some(id) = approval.filter(|id| self.project.approvals.iter().any(|a| a.id == *id)) {
            self.select_approval(id);
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn navigation_requests_wait_for_active_work() {
    if !crate::ui::in_studio_sandbox() {
        return;
    }
    let mut studio = Studio::boot();
    studio.queue.loading = true;
    let path = std::path::Path::new("pending.peelwell");
    assert!(!studio.control_show(View::Library, None, None).ok);
    assert!(!studio.control_open(path, None, Ok(Project::demo())).ok);
    assert!(studio.queue.loading);
}

#[cfg(all(test, unix))]
#[test]
fn navigation_during_order_import_preserves_the_open_review() {
    let dir = tempfile::tempdir().unwrap();
    let orders = dir.path().join("orders.csv");
    std::fs::write(&orders, "name,quantity\nRice,2\n").unwrap();
    let app = rune::App::new(rune::AppSpec::new(
        "Orders",
        (1100.0, 720.0),
        Studio::boot,
        crate::ui_view::view,
    ));
    if !crate::ui::in_studio_sandbox() {
        return;
    }
    let mut studio = Studio::boot();
    studio.csv_import = Some(
        crate::order_view::CsvImport::open(
            orders.clone(),
            None,
            0,
            studio.project.variants.len(),
            app.handle(),
        )
        .unwrap(),
    );
    let path = dir.path().join("another.peelwell");
    for reply in [
        studio.control_open(&path, None, Ok(Project::demo())),
        studio.control_show(View::Library, None, None),
    ] {
        assert_eq!(
            reply.error.as_deref(),
            Some("Finish the active operation first.")
        );
    }
    assert_eq!(studio.csv_import.as_ref().unwrap().file, orders);
}

#[cfg(all(test, unix))]
#[test]
fn window_order_replacement_is_one_saved_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .canonicalize()
        .unwrap()
        .join("replacement.peelwell");
    let mut p = Project::demo();
    for v in &mut p.variants {
        v.detail = "Lot A".into();
    }
    p.save(&path).unwrap();
    if !crate::ui::in_studio_sandbox() {
        return;
    }
    let mut studio = Studio::boot();
    studio.replace_project(Project::load(&path).unwrap(), Some(path.clone()), false);
    let digest = studio.project.saved_digest().unwrap().to_string();
    let rows = (0..p.variants.len()).collect();
    studio
        .replace_order_text(&path, &digest, &rows, ["Lot A".into(), "Lot B".into()])
        .unwrap();
    assert!(!studio.dirty());
    assert!(
        Project::load(&path)
            .unwrap()
            .variants
            .iter()
            .all(|v| v.detail == "Lot B")
    );
    studio.history_step(false);
    assert!(studio.dirty());
    assert!(studio.project.variants.iter().all(|v| v.detail == "Lot A"));
}

#[cfg(test)]
#[test]
fn open_press_observes_a_receipt_only_exposure_when_the_worker_exits() {
    observe_receipt_after_exit(1);
}

#[cfg(test)]
#[test]
fn the_surviving_window_settles_a_confirmed_receipt_against_stock_once() {
    observe_receipt_after_exit(0);
}

#[cfg(test)]
fn observe_receipt_after_exit(final_pending: u32) {
    if !super::in_studio_sandbox() {
        return;
    }
    use std::io::{BufRead, Read, Write};
    use std::process::{Command, Stdio};
    let path = std::path::PathBuf::from(std::env::var_os("PEELWELL_STUDIO_HOME").unwrap())
        .join("press.peelwell");
    if std::env::var_os("PEELWELL_RECEIPT_WRITER").is_some() {
        let mut project = Project::demo();
        let model = project.master.printer_model().unwrap();
        (project.master.width_mm, project.master.height_mm) =
            peelwell::labels::design_size(&model, 50., 30.);
        project.variants[0].stock = peelwell::Stock::White;
        let approval = project.approve(0).unwrap();
        use peelwell::stock::Stock;
        let token = Stock::update(|stock| {
            let roll = stock.add_rolls("m2-white-50x30", 1, "")?[0];
            stock.set_loaded_roll("press", Some(roll))?;
            stock.bind_run(
                "press",
                &project.approvals[0],
                2,
                None,
                stock.assignment("press"),
                None,
            )
        })
        .unwrap()
        .unwrap();
        let _active = Stock::hold_loaded_stock().unwrap();
        project.record_sent(approval, 2).unwrap();
        project.approvals[0].segments[0].stock_usage = Some(token);
        let mut writer = project.save_for_dispatch(&path, approval).unwrap();
        for confirmed in 0..2 {
            println!("checkpoint-ready");
            std::io::stdout().flush().unwrap();
            std::io::stdin().read_exact(&mut [0; 1]).unwrap();
            writer
                .checkpoint(
                    &mut project,
                    peelwell::device::TransferCounts {
                        confirmed,
                        pending: if confirmed == 0 { 1 } else { final_pending },
                    },
                )
                .unwrap();
        }
        println!("checkpoint-ready");
        std::io::stdout().flush().unwrap();
        std::process::exit(73);
    }
    let mut writer = Command::new(std::env::current_exe().unwrap())
        .args([
            "--nocapture",
            "--exact",
            std::thread::current().name().unwrap(),
        ])
        .env("PEELWELL_RECEIPT_WRITER", "1")
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(writer.stdout.take().unwrap()).lines();
    assert!(
        lines
            .by_ref()
            .any(|s| s.unwrap().ends_with("checkpoint-ready"))
    );
    let mut second = Studio::boot();
    second.replace_project(Project::load(&path).unwrap(), Some(path.clone()), false);
    second.open_tab(super::Tab::Press);
    second.canvas.pan = [43., 19.];
    second.layer_panel = true;
    super::reset(&mut second.f.copies, "11");
    let generation = second.generation;
    let before = stamp(&path);
    let approval = second.project.approvals[0].id;
    let token = second.project.approvals[0].segments[0]
        .stock_usage
        .clone()
        .unwrap();
    let starting_stock = peelwell::stock::Stock::load().unwrap().rolls[0].remaining;
    for confirmed in 0..2 {
        if confirmed == 1 {
            second.project.title = "Edit during the run".into();
            second.touch();
            assert!(second.dirty());
        }
        let watched = second.project.saved_revision().unwrap();
        assert!(watched.read_change(&path, false).is_none());
        writer.stdin.as_mut().unwrap().write_all(b"1").unwrap();
        assert!(
            lines
                .by_ref()
                .any(|s| s.unwrap().ends_with("checkpoint-ready"))
        );
        if confirmed == 1 {
            assert_eq!(writer.wait().unwrap().code(), Some(73));
        }
        assert_eq!(stamp(&path), before);
        // A receipt-only poll needs no access to the large design after observing its stamp.
        let hidden = path.with_extension("away");
        std::fs::rename(&path, &hidden).unwrap();
        let change = watched.read_change(&path, false).unwrap();
        std::fs::rename(hidden, &path).unwrap();
        second
            .apply_disk_change(&path, Some(change.unwrap()))
            .unwrap();
        assert_eq!(second.project.approvals[0].confirmed, confirmed);
        assert_eq!(
            second.project.approvals[0].unconfirmed(),
            if confirmed == 0 { 1 } else { final_pending }
        );
        assert_eq!(second.canvas.pan, [43., 19.]);
        assert!(second.layer_panel);
        assert_eq!(second.f.copies.text, "11");
        assert_eq!(second.generation, generation);
    }
    assert_eq!(writer.wait().unwrap().code(), Some(73));
    assert!(matches!(second.tab, super::Tab::Press));
    assert_eq!(second.project.approvals[0].unconfirmed(), final_pending);
    let stock = peelwell::stock::Stock::load().unwrap();
    assert_eq!(stock.rolls[0].remaining, starting_stock - 1);
    assert_eq!(stock.reservation(&token).is_some(), final_pending != 0);
    second.refresh_stock_usage();
    assert_eq!(
        peelwell::stock::Stock::load().unwrap().rolls[0].remaining,
        starting_stock - 1
    );
    assert_eq!(second.project.title, "Edit during the run");
    second.history_step(false);
    assert!(!second.dirty());
    assert_eq!(second.project.approvals[0].confirmed, 1);
    if final_pending != 0 {
        super::reset(&mut second.f.reconcile, "0");
        second.confirm_reconcile(approval);
    }
    assert_eq!(Project::load(&path).unwrap().approvals[0].unconfirmed(), 0);
}

#[cfg(all(test, unix))]
#[test]
fn queue_all_applies_receipt_counts_without_resetting_the_window() {
    if !super::in_studio_sandbox() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap().join("order.peelwell");
    let mut project = Project::demo();
    let original_title = project.title.clone();
    project.variants[0].quantity = 3;
    let approval = project.approve(0).unwrap();
    project.save(&path).unwrap();
    let mut second = Studio::boot();
    second.replace_project(Project::load(&path).unwrap(), Some(path.clone()), false);
    second.project.title = "Edited title".into();
    second.touch();
    second.project.record_sent(approval, 1).unwrap();
    let mut writer = second.project.save_for_dispatch(&path, approval).unwrap();
    second.saved_rev = second.history.id();
    let mut first = Project::load(&path).unwrap();
    writer
        .checkpoint(
            &mut first,
            peelwell::device::TransferCounts {
                confirmed: 0,
                pending: 1,
            },
        )
        .unwrap();
    writer
        .checkpoint(
            &mut first,
            peelwell::device::TransferCounts {
                confirmed: 1,
                pending: 0,
            },
        )
        .unwrap();
    drop(writer);
    second.canvas.pan = [81., 32.];
    let generation = second.generation;
    let reply = second.control_review_order(path, false);
    assert!(reply.ok, "{:?}", reply.error);
    assert_eq!(second.queue.entries.front().unwrap().row.copies, 2);
    assert_eq!(second.project.approvals[0].confirmed, 1);
    assert_eq!(second.generation, generation);
    assert_eq!(second.canvas.pan, [81., 32.]);
    second.history_step(false);
    assert_eq!(second.project.title, original_title);
    assert_eq!(second.project.approvals[0].confirmed, 1);
}
