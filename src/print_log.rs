//! Diagnostics for a counted dispatch. Each synchronous dispatch owns its current-thread
//! runtime; verify and discovery run independently and do not contribute traffic.
use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const LIMIT: usize = 256 * 1024;
/// Sessions are kept for this long, so a job's logs outlast the job.
const KEEP_FOR: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);
/// The most the log folder may hold; the oldest sessions go first.
const FOLDER_LIMIT: u64 = 50 * 1024 * 1024;

thread_local! {
    static ACTIVE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The job the next recorded session belongs to, set by the window before it dispatches.
static NEXT_JOB: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Name the job the next session prints, so its log can be matched to the design, the
/// variant and the approval afterwards. The line heads that one session only.
pub fn describe_job(design: Option<&Path>, variant: &str, approval: u64, copies: u32) {
    let line = job_line(design, variant, approval, copies);
    *NEXT_JOB.lock().unwrap_or_else(|e| e.into_inner()) = Some(line);
}

fn job_line(design: Option<&Path>, variant: &str, approval: u64, copies: u32) -> String {
    let design = design.map_or_else(|| "unsaved design".into(), |p| p.display().to_string());
    format!(
        "Job: {} · {} · approval #{approval} · {copies} {}",
        short(&design),
        short(variant),
        if copies == 1 { "copy" } else { "copies" }
    )
    .replace(['\n', '\r'], " ")
}

fn header(job: Option<String>, model: &str) -> String {
    let mut head = String::new();
    if let Some(job) = job {
        let _ = writeln!(head, "{job}");
    }
    let _ = writeln!(head, "{} Printer: {model}", chrono::Utc::now().to_rfc3339());
    head
}

pub fn directory() -> Option<PathBuf> {
    crate::dirs::state_dir().map(|p| p.join("logs"))
}

fn session_file(name: &str) -> bool {
    let Some((stamp, id)) = name
        .strip_prefix("print-")
        .and_then(|s| s.strip_suffix(".log"))
        .and_then(|s| s.split_once('-'))
    else {
        return false;
    };
    stamp.len() == 25
        && stamp.bytes().enumerate().all(|(i, b)| match i {
            8 => b == b'T',
            15 => b == b'.',
            _ => b.is_ascii_digit(),
        })
        && id.len() == 32
        && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn short(text: &str) -> &str {
    &text[..text.floor_char_boundary(512.min(text.len()))]
}

fn entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.file_name().to_str().is_some_and(session_file) {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

fn check_directory(dir: &Path) -> io::Result<()> {
    if !std::fs::symlink_metadata(dir)?.is_dir() {
        return Err(io::Error::other("The log folder is not a directory."));
    }
    Ok(())
}

fn latest_in(dir: &Path) -> io::Result<Option<PathBuf>> {
    match check_directory(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    }
    Ok(entries(dir)?.pop())
}

pub fn latest_path() -> io::Result<Option<PathBuf>> {
    let dir = directory().ok_or_else(|| io::Error::other("No state folder."))?;
    latest_in(&dir)
}

pub fn latest() -> io::Result<Option<String>> {
    let Some(path) = latest_path()? else {
        return Ok(None);
    };
    let mut text = String::new();
    std::fs::File::open(path)?
        .take((LIMIT + 2048) as u64)
        .read_to_string(&mut text)?;
    Ok(Some(text))
}

fn save(dir: &Path, text: &str) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    check_directory(dir)?;
    let name = format!(
        "print-{}-{}.log",
        chrono::Utc::now().format("%Y%m%dT%H%M%S%.9f"),
        crate::new_id()
    );
    crate::dirs::atomic_write(&dir.join(name), text.as_bytes())?;
    prune(dir, chrono::Utc::now(), FOLDER_LIMIT)
}

/// When a session file was written, from the stamp in its name.
fn written(path: &Path) -> Option<chrono::DateTime<chrono::Utc>> {
    let stamp = path.file_name()?.to_str()?.get(6..21)?;
    chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%dT%H%M%S")
        .ok()
        .map(|t| t.and_utc())
}

/// Drop sessions older than `KEEP_FOR`, then the oldest until the folder fits `limit`.
/// The newest session always stays.
fn prune(dir: &Path, now: chrono::DateTime<chrono::Utc>, limit: u64) -> io::Result<()> {
    let files = entries(dir)?;
    let oldest_kept = now - KEEP_FOR;
    let mut total = 0u64;
    for (age_rank, path) in files.iter().rev().enumerate() {
        let size = match std::fs::metadata(path) {
            Ok(meta) => meta.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let expired = written(path).is_some_and(|at| at < oldest_kept);
        if age_rank > 0 && (expired || total + size > limit) {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        } else {
            total += size;
        }
    }
    Ok(())
}

pub(crate) fn frame(direction: &str, bytes: &[u8], artwork: bool) {
    ACTIVE.with_borrow_mut(|slot| {
        let Some(log) = slot else { return };
        if log.len() >= LIMIT {
            return;
        }
        let _ = write!(
            log,
            "{} {direction} {} bytes",
            chrono::Utc::now().timestamp_millis(),
            bytes.len()
        );
        if artwork {
            log.push_str(" [image data]");
        } else {
            for b in bytes.iter().take(256) {
                let _ = write!(log, " {b:02X}");
            }
            if bytes.len() > 256 {
                log.push_str(" …");
            }
        }
        log.push('\n');
        if log.len() >= LIMIT {
            log.push_str("[frame limit reached]\n");
        }
    });
}

pub(crate) fn firmware(value: Option<&str>) {
    if let Some(value) = value {
        message("Firmware", value);
    }
}

pub(crate) fn message(label: &str, detail: &str) {
    ACTIVE.with_borrow_mut(|slot| {
        if let Some(log) = slot
            && log.len() < LIMIT
        {
            let _ = writeln!(
                log,
                "{} {label}: {}",
                chrono::Utc::now().timestamp_millis(),
                short(detail)
            );
        }
    });
}

pub fn record(
    model: &str,
    run: impl FnOnce() -> Result<crate::device::Verified, crate::device::PrintFailure>,
) -> Result<crate::device::Verified, crate::device::PrintFailure> {
    struct Finish;
    impl Drop for Finish {
        fn drop(&mut self) {
            if let Some(mut log) = ACTIVE.take() {
                if std::thread::panicking() {
                    log.push_str("Session interrupted by a worker panic.\n");
                }
                if let Err(e) = directory()
                    .ok_or_else(|| io::Error::other("No state folder."))
                    .and_then(|dir| save(&dir, &log))
                {
                    eprintln!("Could not save print diagnostics: {e}");
                }
            }
        }
    }
    let model = short(model);
    let job = NEXT_JOB.lock().unwrap_or_else(|e| e.into_inner()).take();
    ACTIVE.set(Some(header(job, model)));
    let _finish = Finish;
    let result = run();
    ACTIVE.with_borrow_mut(|slot| {
        if let Some(log) = slot {
            match &result {
                Ok(info) => {
                    let _ = writeln!(
                        log,
                        "Completed. Firmware: {}",
                        short(info.firmware.as_deref().unwrap_or("unreported"))
                    );
                }
                Err(e) => {
                    let _ = writeln!(log, "Failed: {}", short(&e.detail));
                }
            }
        }
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn simulated_m3_records_both_wire_directions_and_redacts_artwork() {
        use crate::niimbot::{Session, session::Routine, simulated::SimulatedPrinter};
        let mut project = crate::Project::demo();
        project.approve(0).unwrap();
        let job = project.approvals[0]
            .job(1, None, Default::default(), false)
            .unwrap();
        let mut printer = Session::new(SimulatedPrinter::new("M3", Routine::SelfDescribed));
        ACTIVE.set(Some(String::new()));
        let result = crate::device::print_in_session(&mut printer, &job, None).await;
        let frames = ACTIVE.take().unwrap();
        result.unwrap();
        assert_eq!(printer.into_wire().pages.len(), 1);
        assert!(
            frames
                .lines()
                .any(|line| line.contains(" TX ") && line.contains("55 55"))
        );
        assert!(
            frames
                .lines()
                .any(|line| line.contains(" RX ") && line.contains("55 55"))
        );
        assert!(
            frames
                .lines()
                .any(|line| line.ends_with("bytes [image data]"))
        );
    }

    #[test]
    #[cfg(unix)]
    fn only_opens_regular_session_files_in_the_log_folder() {
        use std::os::unix::fs::symlink;
        let logs = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        save(external.path(), "external session").unwrap();
        let outside = latest_in(external.path()).unwrap().unwrap();
        symlink(&outside, logs.path().join(outside.file_name().unwrap())).unwrap();
        assert_eq!(latest_in(logs.path()).unwrap(), None);
        let redirected = logs.path().join("redirected");
        symlink(external.path(), &redirected).unwrap();
        assert!(latest_in(&redirected).is_err());
        assert!(save(&redirected, "new").is_err());
        save(logs.path(), "local session").unwrap();
        assert_eq!(
            std::fs::read_to_string(latest_in(logs.path()).unwrap().unwrap()).unwrap(),
            "local session"
        );
    }

    #[test]
    fn bounds_frames_and_retains_latest_sessions() {
        ACTIVE.set(Some(String::new()));
        frame("TX", &[0xaa, 0x12], false);
        frame("TX", &[0xfe; 300], true);
        for _ in 0..1000 {
            frame("RX", &[0x34; 160], false);
        }
        let text = ACTIVE.take().unwrap();
        assert!(text.contains("AA 12") && text.contains("300 bytes [image data]"));
        assert!(text.contains("frame limit reached") && text.len() < LIMIT + 1024);
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("print-personal.log");
        std::fs::write(&other, b"keep").unwrap();
        assert!(short(&"猫".repeat(512)).len() <= 512);
        // A customer job is many sessions; none of them rotates the others away.
        for i in 0..60 {
            save(dir.path(), &i.to_string()).unwrap();
        }
        let files = entries(dir.path()).unwrap();
        assert_eq!(files.len(), 60);
        assert!(other.is_file());
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "0");
    }

    #[test]
    fn sessions_leave_by_age_and_then_by_folder_size_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        let now = chrono::Utc::now();
        let session = |days: i64, text: &str| {
            let at = now - chrono::Duration::days(days);
            let path = dir.path().join(format!(
                "print-{}-{}.log",
                at.format("%Y%m%dT%H%M%S%.9f"),
                crate::new_id()
            ));
            std::fs::write(&path, text).unwrap();
            path
        };
        let stale = session(31, "stale");
        let old = session(29, &"o".repeat(600));
        let recent = session(2, &"r".repeat(600));
        let newest = session(0, &"n".repeat(600));
        let other = dir.path().join("print-personal.log");
        std::fs::write(&other, b"keep").unwrap();
        prune(dir.path(), now, FOLDER_LIMIT).unwrap();
        assert!(!stale.exists() && old.is_file() && recent.is_file() && newest.is_file());
        // Over the size cap, the oldest sessions go until the rest fit.
        prune(dir.path(), now, 1300).unwrap();
        assert!(!old.exists() && recent.is_file() && newest.is_file());
        // The newest session stays even when it alone is over the cap.
        prune(dir.path(), now, 10).unwrap();
        assert!(!recent.exists() && newest.is_file() && other.is_file());
    }

    #[test]
    fn a_session_opens_with_the_job_it_printed() {
        let job = job_line(
            Some(Path::new("/designs/Order.peelwell")),
            "Lemon curd\n250 g",
            20,
            5,
        );
        assert_eq!(
            job,
            "Job: /designs/Order.peelwell · Lemon curd 250 g · approval #20 · 5 copies"
        );
        assert!(
            job_line(None, "Rice", 1, 1).ends_with("unsaved design · Rice · approval #1 · 1 copy")
        );
        let head = header(Some(job.clone()), "M3");
        let mut lines = head.lines();
        assert_eq!(lines.next(), Some(job.as_str()));
        assert!(lines.next().unwrap().ends_with("Printer: M3"));
        assert_eq!(header(None, "M3").lines().count(), 1);
    }
}
