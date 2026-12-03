//! Launch children against a private home, socket and simulated printer.
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

pub const TIMEOUT: Duration = Duration::from_secs(90);

pub fn config_dir(home: &Path) -> PathBuf {
    let base = if cfg!(windows) {
        "AppData/Roaming"
    } else if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".config"
    };
    home.join(base).join("peelwell")
}

pub fn state_dir(home: &Path) -> PathBuf {
    let base = if cfg!(windows) {
        "AppData/Local"
    } else if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/state"
    };
    home.join(base).join("peelwell")
}

pub fn welcome_seen(home: &Path) {
    let dir = config_dir(home);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        br#"{"version":1,"welcome_seen":true}"#,
    )
    .unwrap();
}

#[cfg(unix)]
pub fn wait_for_socket(child: &mut Child, path: &Path) -> std::os::unix::net::UnixStream {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match std::os::unix::net::UnixStream::connect(path) {
            Ok(stream) => return stream,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(e) => panic!("Cannot connect to test socket: {e}"),
        }
        assert!(
            child.try_wait().unwrap().is_none() && Instant::now() < deadline,
            "window failed to open its socket"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn command(exe: &str, home: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.env("PEELWELL_TEST_HOME", home)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("AppData/Roaming"))
        .env("LOCALAPPDATA", home.join("AppData/Local"))
        .env_remove("XDG_STATE_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env("XDG_RUNTIME_DIR", home)
        .env("PEELWELL_CONTROL_SOCKET", home.join("control.sock"))
        .env("PEELWELL_SIMULATED_PRINTER", "ok")
        .env_remove("PEELWELL_HEADLESS_CONTROL")
        .env_remove("PEELWELL_MCP_ROOTS");
    cmd
}

pub fn wait(child: &mut Child) -> io::Result<ExitStatus> {
    wait_for(child, TIMEOUT)
}

pub fn wait_for(child: &mut Child, timeout: Duration) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            // A launcher can leave a descendant holding its stdout and stderr pipes.
            #[cfg(unix)]
            {
                use rustix::process::{Pid, Signal, kill_process_group};
                let id = i32::try_from(child.id())
                    .ok()
                    .and_then(Pid::from_raw)
                    .ok_or_else(|| io::Error::other("invalid child process group"))?;
                match kill_process_group(id, Signal::KILL) {
                    Ok(()) | Err(rustix::io::Errno::SRCH) => {}
                    Err(error) => return Err(error.into()),
                }
            }
            #[cfg(not(unix))]
            child.kill()?;
            child.wait()?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the child process timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Wait for the named elements to appear in Rune's frame trace, then close the headless
/// window. The script's end mark is only an upper bound on its lifetime.
#[cfg(unix)]
pub fn wait_for_elements(child: &mut Child, trace: &Path, keys: &[String]) {
    let mut seen = vec![false; keys.len()];
    wait_for_frame(child, trace, &format!("{keys:?}"), |frame| {
        for element in frame["m"].as_array().into_iter().flatten() {
            if let Some(name) = element["nm"].as_str() {
                for (index, key) in keys.iter().enumerate() {
                    seen[index] |= name.split('/').any(|part| part == key);
                }
            }
        }
        seen.iter().all(|v| *v)
    });
    child.kill().unwrap();
    child.wait().unwrap();
}

/// Leaves the window running at the observed frame so a caller can also read its status.
pub fn wait_for_frame(
    child: &mut Child,
    trace: &Path,
    expected: &str,
    mut matches: impl FnMut(&serde_json::Value) -> bool,
) {
    use std::io::{BufRead, BufReader};
    let deadline = Instant::now() + TIMEOUT;
    let mut reader = None;
    let mut line = String::new();
    while Instant::now() < deadline {
        if reader.is_none() {
            match std::fs::File::open(trace) {
                Ok(file) => reader = Some(BufReader::new(file)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => panic!("Cannot read frame trace: {e}"),
            }
        }
        if let Some(reader) = &mut reader {
            while reader.read_line(&mut line).unwrap() > 0 && line.ends_with('\n') {
                let frame = serde_json::from_str(&line).unwrap();
                if matches(&frame) {
                    return;
                }
                line.clear();
            }
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "Window closed before showing {expected}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    panic!("Window failed to show {expected} before the deadline");
}
