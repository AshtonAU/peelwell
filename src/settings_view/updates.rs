//! Settings ▸ About ▸ Updates: a check for a newer release the owner asks for, its notes, and
//! for a copy installed with `install.sh`, installing it and restarting into it.
//!
//! The work runs off the window's thread (`file_task`, inline in headless runs) and reports
//! back through the app handle; a newer check or install makes an older answer stale.

use std::path::PathBuf;
use std::sync::Mutex;

use peelwell::update::{
    self, Channel, CheckError, Installed, Outcome, Release, Session, Stage, Version, fixture::Hold,
};

use super::*;

/// The update screen's state.
pub enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available(Box<Release>),
    CheckFailed(CheckError),
    Installing(Box<Release>, Stage),
    InstallFailed(Box<Release>, String),
    Installed(Installed),
}

pub struct Updates {
    pub phase: Phase,
    /// The version checks compare against: this build's, or a fixture's.
    current: Version,
    /// How this copy was installed, learned with the first check.
    channel: Option<Channel>,
    /// Counts checks and installs, so a late answer from an earlier one is dropped.
    run: u64,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            phase: Phase::Idle,
            current: Version::running(),
            channel: None,
            run: 0,
        }
    }
}

impl Updates {
    fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Installing(..))
    }

    fn self_updates(&self) -> bool {
        self.channel.as_ref().is_some_and(Channel::self_updates)
    }

    /// The release the screen is about, when there is one.
    fn release(&self) -> Option<&Release> {
        match &self.phase {
            Phase::Available(r) | Phase::Installing(r, _) | Phase::InstallFailed(r, _) => Some(r),
            _ => None,
        }
    }
}

/// The installed update a restart starts, set only once the owner's Restart has passed the
/// quit's own questions about unsaved work and running prints.
static RESTART_INTO: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Runs `job` off the window's thread (inline in a headless run).
fn spawn(job: impl FnOnce() + Send + 'static) -> Result<(), String> {
    crate::ui::file_task("peelwell-update", false, job).map_err(|e| e.to_string())
}

/// Looks for a newer release once at launch, when the owner turned that on. It only tells,
/// quietly; a failure says nothing.
pub(crate) fn check_updates_on_launch(s: &mut Studio) {
    if s.prefs.settings.check_updates_on_launch {
        start_check(s, true);
    }
}

fn start_check(s: &mut Studio, quiet: bool) {
    if s.updates.busy() {
        return;
    }
    let session = Session::open(rune::tooling::is_headless());
    s.updates.run += 1;
    let run = s.updates.run;
    s.updates.current = session.current.clone();
    s.updates.channel = Some(session.channel.clone());
    s.updates.phase = Phase::Checking;
    let handle = s.handle.clone();
    let started = spawn(move || {
        if session.holds(Hold::Check) {
            return;
        }
        let result = session.check();
        if let Some(handle) = handle {
            handle.update(move |s: &mut Studio, _| finish_check(s, run, result, quiet));
        }
    });
    if let Err(e) = started {
        finish_check(s, run, Err(CheckError::Failed(e)), quiet);
    }
}

fn finish_check(s: &mut Studio, run: u64, result: Result<Outcome, CheckError>, quiet: bool) {
    if run != s.updates.run {
        return;
    }
    s.updates.phase = match result {
        Ok(Outcome::UpToDate) => Phase::UpToDate,
        Ok(Outcome::Available(release)) => {
            if quiet {
                s.say(
                    Tone::Info,
                    t!("settings.updates.launch_notice", version = release.version),
                );
            }
            Phase::Available(release)
        }
        Err(_) if quiet => Phase::Idle,
        Err(e) => Phase::CheckFailed(e),
    };
}

fn start_install(s: &mut Studio) {
    let Some(release) = s.updates.release().cloned() else {
        return;
    };
    if s.updates.busy() || !s.updates.self_updates() {
        return;
    }
    let session = Session::open(rune::tooling::is_headless());
    s.updates.run += 1;
    let run = s.updates.run;
    s.updates.phase = Phase::Installing(Box::new(release.clone()), Stage::Downloading);
    let handle = s.handle.clone();
    let shown = release.clone();
    let started = spawn(move || {
        let report = |stage: Stage| {
            if let Some(handle) = &handle {
                handle.update(move |s: &mut Studio, _| {
                    if run == s.updates.run
                        && let Phase::Installing(_, at) = &mut s.updates.phase
                    {
                        *at = stage;
                    }
                });
            }
        };
        if session.holds(Hold::Install) {
            return report(Stage::Downloading);
        }
        let result = session.install(&release, &report);
        if let Some(handle) = &handle {
            handle.update(move |s: &mut Studio, _| {
                if run != s.updates.run {
                    return;
                }
                s.updates.phase = match result {
                    Ok(installed) => Phase::Installed(installed),
                    Err(e) => Phase::InstallFailed(Box::new(release), e.message()),
                };
            });
        }
    });
    if let Err(e) = started {
        s.updates.phase = Phase::InstallFailed(
            Box::new(shown),
            update::install::InstallError::Io(e).message(),
        );
    }
}

/// Called by the quit that the Restart button asked for, once unsaved work and running prints
/// have been dealt with: the installed program starts after this process ends.
pub(crate) fn restart_after_quit(s: &Studio) {
    if let Phase::Installed(installed) = &s.updates.phase
        && !rune::tooling::is_headless()
    {
        *RESTART_INTO.lock().unwrap_or_else(|e| e.into_inner()) = Some(installed.binary.clone());
    }
}

/// The app's last step as it exits (`rune::fast_exit`): starts the installed update when a
/// Restart asked for it. The new process waits for this one to end before it opens a window.
pub(crate) fn start_installed_update() {
    let Some(binary) = RESTART_INTO
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    else {
        return;
    };
    let started = std::process::Command::new(&binary)
        .env("RUNE_RELAUNCH_AFTER", std::process::id().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(e) = started {
        eprintln!("Could not start {}: {e}", binary.display());
    }
}

/// The status line's words and their colour.
fn status(s: &Studio, p: Pal) -> (String, String, Color) {
    let u = &s.updates;
    match &u.phase {
        Phase::Idle => (
            t!("settings.updates.idle.title", version = u.current),
            t!("settings.updates.idle.detail").into(),
            p.ink2,
        ),
        Phase::Checking => (
            t!("settings.updates.checking.title").into(),
            t!("settings.updates.checking.detail").into(),
            p.ink2,
        ),
        Phase::UpToDate => (
            t!("settings.updates.current.title", version = u.current),
            t!("settings.updates.current.detail").into(),
            p.ok,
        ),
        Phase::Available(release) => {
            let detail = match &u.channel {
                Some(Channel::User { bindir }) => t!(
                    "settings.updates.available.detail",
                    current = u.current,
                    folder = crate::desktop::shown(bindir)
                ),
                Some(channel) => channel.advice(&release.version),
                None => Channel::OtherSystem.advice(&release.version),
            };
            (
                t!(
                    "settings.updates.available.title",
                    version = release.version
                ),
                detail,
                p.ink2,
            )
        }
        Phase::CheckFailed(e) => (
            e.title().into(),
            e.message(),
            match e {
                CheckError::SignIn { .. } | CheckError::Offline | CheckError::NoClient => p.warn,
                _ => p.bad,
            },
        ),
        Phase::Installing(release, stage) => (
            match stage {
                Stage::Downloading => {
                    t!("settings.updates.downloading", version = release.version)
                }
                Stage::Verifying => t!("settings.updates.verifying").into(),
                Stage::Installing => t!("settings.updates.installing", version = release.version),
            },
            t!("settings.updates.working.detail").into(),
            p.ink2,
        ),
        Phase::InstallFailed(release, message) => (
            t!("settings.updates.install_failed", version = release.version),
            message.clone(),
            p.bad,
        ),
        Phase::Installed(installed) => (
            t!("settings.updates.installed.title").into(),
            t!(
                "settings.updates.installed.detail",
                version = installed.version
            ),
            p.ok,
        ),
    }
}

fn release_page_button(p: Pal, page: &str, kind: Kind) -> El {
    let page = page.to_string();
    button(
        p,
        "release-page",
        t!("settings.updates.release_page"),
        kind,
        true,
        move |s, tx| {
            if let Err(e) = tx.open_url(&page) {
                s.say(
                    Tone::Bad,
                    t!("settings.updates.release_page_failed", error = e),
                );
            }
        },
    )
}

/// The buttons in the status line's lane: at most one primary action.
fn actions(s: &Studio, p: Pal) -> El {
    let u = &s.updates;
    let check = |label: &str| {
        button(p, "check-updates", label, Kind::Secondary, true, |s, _| {
            start_check(s, false)
        })
    };
    let install = |label: &str| {
        button(p, "install-update", label, Kind::Primary, true, |s, _| {
            start_install(s)
        })
    };
    let lane = row().key("update-actions").gap(8.0).center_y();
    match &u.phase {
        Phase::Idle => lane.child(check(t!("settings.updates.check"))),
        Phase::Checking => lane.child(button(
            p,
            "check-updates",
            t!("settings.updates.checking.button"),
            Kind::Secondary,
            false,
            |_, _| {},
        )),
        Phase::UpToDate => lane.child(check(t!("settings.updates.check_again"))),
        Phase::CheckFailed(_) => lane.child(check(t!("settings.updates.try_again"))),
        Phase::Available(release) if u.self_updates() => lane
            .child(release_page_button(p, &release.page, Kind::Quiet))
            .child(install(t!("settings.updates.install"))),
        Phase::Available(release) => {
            lane.child(release_page_button(p, &release.page, Kind::Secondary))
        }
        Phase::Installing(..) => lane.child(button(
            p,
            "install-update",
            t!("settings.updates.working.button"),
            Kind::Primary,
            false,
            |_, _| {},
        )),
        Phase::InstallFailed(release, _) => lane
            .child(release_page_button(p, &release.page, Kind::Quiet))
            .child(install(t!("settings.updates.try_again"))),
        Phase::Installed(_) => lane.child(button(
            p,
            "restart-update",
            t!("settings.updates.restart"),
            Kind::Primary,
            true,
            |s, tx| s.request(crate::ui::Action::Restart, tx),
        )),
    }
}

/// Release notes as written in Markdown, shown plainly: headings in bold, list items with a
/// bullet, emphasis marks and link targets dropped.
fn notes(p: Pal, release: &Release) -> El {
    let mut body = col()
        .key("notes-body")
        .w_full()
        .gap(4.0)
        .max_h(240.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(16.0);
    let plain = |line: &str| -> String {
        let mut out = line.replace("**", "").replace("__", "");
        // `[words](address)` keeps its words.
        while let (Some(open), Some(mid)) = (out.find('['), out.find("](")) {
            let Some(close) = out[mid..].find(')').map(|c| mid + c) else {
                break;
            };
            if open > mid {
                break;
            }
            let words = out[open + 1..mid].to_string();
            out.replace_range(open..=close, &words);
        }
        out
    };
    let title = t!("settings.updates.notes", version = release.version);
    let version = release.version.to_string();
    let mut shown = 0;
    for (i, line) in release.notes.lines().enumerate().take(400) {
        let line = line.trim_end();
        let key = format!("line-{i}");
        if line.trim().is_empty() {
            continue;
        }
        // A first heading naming the release repeats the panel's own title.
        if shown == 0
            && let Some(heading) = line.trim_start().strip_prefix('#')
        {
            let heading = plain(heading.trim_start_matches('#').trim());
            if heading.contains(&version) || heading.eq_ignore_ascii_case(&title) {
                continue;
            }
        }
        shown += 1;
        let trimmed = line.trim_start();
        if let Some(heading) = trimmed.strip_prefix('#') {
            body = body.child(
                text(plain(heading.trim_start_matches('#').trim()))
                    .key(key)
                    .pt(if shown == 1 { 0.0 } else { 8.0 })
                    .font(ty::BODY_BOLD)
                    .color(p.ink)
                    .wrap(),
            );
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            body = body.child(
                row()
                    .key(key)
                    .w_full()
                    .gap(8.0)
                    .items_start()
                    .child(text("•").key("bullet").w(8.0).font(ty::META).color(p.ink3))
                    .child(
                        text(plain(item))
                            .key("text")
                            .grow(1.0)
                            .min_w(0.0)
                            .font(ty::META)
                            .color(p.ink2)
                            .wrap(),
                    ),
            );
        } else {
            body = body.child(
                text(plain(trimmed))
                    .key(key)
                    .w_full()
                    .font(ty::META)
                    .color(p.ink2)
                    .wrap(),
            );
        }
    }
    if shown == 0 {
        body = body.child(
            text(t!("settings.updates.no_notes"))
                .key("empty")
                .font(ty::META)
                .color(p.ink3),
        );
    }
    col()
        .key("release-notes")
        .role("region")
        .label(title.clone())
        .w_full()
        .px(16.0)
        .py(16.0)
        .gap(12.0)
        .radius(crate::ui_theme::R_ROW)
        .fill(p.card)
        .child(
            text(title)
                .key("notes-title")
                .font(ty::BODY_BOLD)
                .color(p.ink),
        )
        .child(body)
}

/// The Updates group at the top of Settings ▸ About.
pub(super) fn section(s: &Studio, p: Pal) -> El {
    let (title, detail, tone) = status(s, p);
    let line = row()
        .key("update-status")
        .w_full()
        .gap(32.0)
        .center_y()
        .child(
            col()
                .key("words")
                .role("status")
                .label(format!("{title}. {detail}"))
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(title)
                        .key("title")
                        .font(ty::BODY_BOLD)
                        .color(p.ink)
                        .wrap(),
                )
                .child(text(detail).key("detail").font(ty::META).color(tone).wrap()),
        )
        .child(
            col()
                .key("control")
                .w(LANE)
                .shrink()
                .min_w(0.0)
                .items_end()
                .child(actions(s, p)),
        );
    let mut children = vec![line];
    if let Some(release) = s.updates.release() {
        children.push(notes(p, release));
    }
    children.push(toggle_then(
        p,
        "check-updates-on-launch",
        t!("settings.updates.on_launch.title"),
        t!("settings.updates.on_launch.detail"),
        s.prefs.settings.check_updates_on_launch,
        |st, on| st.check_updates_on_launch = on,
        preference_only,
    ));
    group(p, "updates", t!("settings.updates.group"), children)
}
