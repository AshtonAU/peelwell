//! Showing files and folders in the desktop's file manager. The commands run on a background
//! thread, so a slow file manager never freezes the window, and each one is waited for, so
//! none is left behind as a finished process.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ui::{Studio, Tone};

/// Runs `work` off the window's thread and reports a failure back to it.
fn in_background(s: &mut Studio, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let handle = s.handle.clone();
    let spawned = std::thread::Builder::new()
        .name("peelwell-desktop".into())
        .spawn(move || {
            if let (Err(e), Some(handle)) = (work(), handle) {
                handle.update(move |s: &mut Studio, _| s.say(Tone::Bad, e));
            }
        });
    if let Err(e) = spawned {
        s.say(Tone::Bad, t!("desktop.manager_start_failed", error = e));
    }
}

fn run_manager(mut command: Command, target: &Path) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|e| t!("desktop.open_failed", path = target.display(), error = e))?;
    // Explorer can return 1 after handing a request to the running shell.
    if status.success() || cfg!(windows) && status.code() == Some(1) {
        Ok(())
    } else {
        Err(t!(
            "desktop.manager_refused",
            path = target.display(),
            status = status
        ))
    }
}

fn open_path(dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(not(any(windows, target_os = "macos")))]
    let program = "xdg-open";
    let mut command = Command::new(program);
    #[cfg(windows)]
    let dir = explorer_path(dir)?;
    #[cfg(windows)]
    let dir = dir.as_path();
    command.arg(dir);
    run_manager(command, dir)
}

/// Opens the newest saved dispatch transcript in the desktop's file viewer.
pub fn open_last_print_log(s: &mut Studio) {
    match peelwell::print_log::latest_path() {
        Ok(Some(path)) => {
            s.say(Tone::Info, t!("desktop.opening", path = shown(&path)));
            in_background(s, move || open_path(&path));
        }
        Ok(None) => s.say(Tone::Warn, t!("settings.about.no_log")),
        Err(error) => s.say(Tone::Bad, t!("settings.about.log_error", error = error)),
    }
}

/// Opens a folder in the file manager.
pub fn open_folder(s: &mut Studio, dir: Option<PathBuf>) {
    let Some(dir) = dir.filter(|d| d.is_dir()) else {
        return s.say(Tone::Warn, t!("desktop.folder_missing"));
    };
    s.say(Tone::Info, t!("desktop.opening", path = dir.display()));
    in_background(s, move || open_path(&dir));
}

/// Shows a file selected in its folder where the file manager supports it, else opens the
/// folder.
pub fn reveal(s: &mut Studio, path: &Path) {
    let Some(dir) = path.parent().filter(|d| d.is_dir()).map(Path::to_path_buf) else {
        return s.say(Tone::Warn, t!("desktop.folder_unavailable"));
    };
    s.say(Tone::Info, t!("desktop.revealing", path = path.display()));
    let path = path.to_owned();
    in_background(s, move || select_file(&path).or_else(|_| open_path(&dir)));
}

#[cfg(target_os = "macos")]
fn select_file(path: &Path) -> Result<(), String> {
    let mut command = Command::new("open");
    command.arg("-R").arg(path);
    run_manager(command, path)
}

/// Explorer takes shell paths, while the catalogue stores canonical verbatim paths.
#[cfg(windows)]
fn explorer_path(path: &Path) -> Result<PathBuf, String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Component, Prefix};

    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Ok(path);
    };
    let (head, skip) = match prefix.kind() {
        Prefix::VerbatimDisk(_) => ("", 4),      // Drop \\?\
        Prefix::VerbatimUNC(_, _) => (r"\\", 8), // \\?\UNC\ becomes \\
        _ => return Ok(path),
    };
    let wide: Vec<_> = head
        .encode_utf16()
        .chain(path.as_os_str().encode_wide().skip(skip))
        .collect();
    Ok(PathBuf::from(OsString::from_wide(&wide)))
}

#[cfg(all(test, windows))]
#[test]
fn explorer_accepts_canonical_local_and_network_paths() {
    for (input, expected) in [
        (r"\\?\C:\Labels\Jar 1", r"C:\Labels\Jar 1"),
        (r"\\?\UNC\server\share\Jar 1", r"\\server\share\Jar 1"),
        (r"C:\Labels\Jar 1", r"C:\Labels\Jar 1"),
    ] {
        assert_eq!(
            explorer_path(Path::new(input)).unwrap(),
            Path::new(expected)
        );
    }
}

#[cfg(windows)]
fn select_file(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let path = explorer_path(path)?;
    if path.as_os_str().as_encoded_bytes().contains(&b'"') {
        return Err(t!("desktop.quote_in_name").into());
    }
    let mut select = std::ffi::OsString::from("/select,\"");
    select.push(&path);
    select.push("\"");
    let mut command = Command::new("explorer.exe");
    command.raw_arg(select);
    run_manager(command, &path)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn select_file(path: &Path) -> Result<(), String> {
    let mut command = Command::new("dbus-send");
    command
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=2000",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("array:string:{}", file_uri(path)))
        .arg("string:");
    run_manager(command, path)
}

/// A path as people read it: the home folder shown as `~`.
pub fn shown(path: &Path) -> String {
    match peelwell::dirs::home_dir() {
        Some(home) if home.is_absolute() => match path.strip_prefix(&home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        },
        _ => path.display().to_string(),
    }
}

/// A `file://` URI with every byte outside the unreserved set percent-encoded.
#[cfg(not(any(windows, target_os = "macos")))]
fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
