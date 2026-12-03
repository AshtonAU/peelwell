//! The running app's control socket: how another local program, such as an agent's tool
//! server, asks the open Peelwell window what it is showing and tells it what to show.
//!
//! One JSON request per connection, one JSON reply. The socket lives in the user's runtime
//! directory, readable only by them. It never carries print commands: printing stays a
//! person's choice in Press.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
#[cfg(unix)]
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The largest request or reply, in bytes.
pub const MAX_MESSAGE: u64 = 1024 * 1024;

/// What a client may ask the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// What the window shows now.
    Status,
    Diagnostics,
    Refresh,
    WindowDocument {
        revision: String,
        path: Option<PathBuf>,
        action: WindowDocumentAction,
    },
    ShowProject {
        project: Option<String>,
        collapsed: bool,
    },
    ResolveIdentity {
        path: PathBuf,
        original: PathBuf,
        choice: IdentityChoice,
    },

    Canvas {
        path: PathBuf,
        digest: String,
        action: CanvasAction,
    },
    SelectVariant {
        variant: usize,
    },
    SetView {
        view: CanvasView,
    },
    SettingsPage {
        page: SettingsPage,
    },

    /// Review all variants of the open saved design.
    ReviewOrder {
        path: PathBuf,
    },
    /// Add the remaining current proofs of the open design in roll order.
    QueueAll {
        path: PathBuf,
    },
    /// Apply one undoable literal replacement to the specified revision of the open order.
    ReplaceOrder {
        path: PathBuf,
        digest: String,
        rows: std::collections::BTreeSet<usize>,
        find: String,
        replacement: String,
    },
    /// Remove the reviewed row only if it still occupies that position.
    QueueRemove {
        index: usize,
        expected: QueueRow,
    },
    /// Set the order for the remaining queue.
    QueueOrder {
        collated: bool,
    },
    /// Add a saved proof to the preparation queue.
    QueueAdd {
        path: PathBuf,
        approval: u64,
        copies: u32,
    },
    /// Open a design file, optionally selecting a variant by index. Refused while the open
    /// design has unsaved edits or a print is running.
    Open {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<usize>,
    },
    /// Discard the recovery copies of the saved design at `path`. When the window has it
    /// open, it drops its unsaved edits to it (or the recovery copy it offers) and shows the
    /// saved file again; copies left behind by closed windows are deleted. The saved design is
    /// never written.
    DiscardRecovery {
        path: PathBuf,
    },
    /// Switch the window to a view, optionally selecting a variant or an approval.
    Show {
        view: View,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<u64>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CanvasAction {
    Select {
        layers: Vec<usize>,
    },
    Set {
        zoom: Option<u32>,
        fit: bool,
        pan: Option<[f32; 2]>,
        grid_mm: Option<u32>,
        rulers: Option<bool>,
    },
    Undo,
    Redo,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasStatus {
    pub selected_layers: Vec<usize>,
    pub zoom_percent: Option<u32>,
    pub pan: [f32; 2],
    pub grid_mm: f32,
    pub rulers: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityChoice {
    RegisterCopy,
    ClaimOriginal,
    LeaveUnlinked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum WindowDocumentAction {
    Save { to: PathBuf },
    Recover,
    DiscardRecovery,
}

/// The window's main views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Library,
    Design,
    Press,
    #[serde(alias = "order")]
    Orders,
    Stock,
    Assets,
    History,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanvasView {
    Artwork,
    Print,
    Dots,
}

impl From<crate::preferences::ProofView> for CanvasView {
    fn from(view: crate::preferences::ProofView) -> Self {
        use crate::preferences::ProofView::*;
        match view {
            Artwork => Self::Artwork,
            Finish => Self::Print,
            Plain => Self::Dots,
        }
    }
}

impl From<CanvasView> for crate::preferences::ProofView {
    fn from(view: CanvasView) -> Self {
        match view {
            CanvasView::Artwork => Self::Artwork,
            CanvasView::Print => Self::Finish,
            CanvasView::Dots => Self::Plain,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsPage {
    #[default]
    Appearance,
    Library,
    Labels,
    Workspace,
    Features,
    Files,
    Printing,
    Models,
    About,
}

/// A proof still waiting in the window's print queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueueRow {
    pub path: PathBuf,
    pub approval: u64,
    pub design: String,
    pub name: String,
    pub copies: u32,
}

/// What the window shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Identifies the open document, its in-memory revision and any offered recovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_revision: Option<String>,
    #[serde(default)]
    pub recovery_offered: bool,
    pub view: View,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Vec<(String, String)>>,
    #[serde(default)]
    pub canvas_view: Option<CanvasView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<CanvasStatus>,
    #[serde(default)]
    pub settings_page: Option<SettingsPage>,
    #[serde(default)]
    pub printer_state: Option<String>,
    /// The open design's file; `None` for a design that hasn't been saved yet.
    pub path: Option<PathBuf>,
    pub title: String,
    /// The open design has edits that aren't saved.
    pub unsaved: bool,
    pub variant: Option<usize>,
    pub variant_name: Option<String>,
    pub approval: Option<u64>,
    /// A print job is running.
    pub printing: bool,
    /// The selected endpoint and its last successful read-only check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_printer: Option<crate::device::Verified>,
    /// Balance from the selected printer's latest identification, less completed copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels_left: Option<u32>,
    #[serde(default)]
    pub queue: Vec<QueueRow>,
    #[serde(default)]
    pub collated: bool,
    /// The latest message the window showed.
    pub notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
}

impl Reply {
    pub fn status(status: Status) -> Reply {
        Reply {
            ok: true,
            error: None,
            status: Some(status),
        }
    }

    pub fn refused(error: impl Into<String>, status: Status) -> Reply {
        Reply {
            ok: false,
            error: Some(error.into()),
            status: Some(status),
        }
    }
}

/// `$XDG_RUNTIME_DIR/peelwell.sock`, or `None` where there's no private runtime directory.
/// `PEELWELL_CONTROL_SOCKET` names another absolute path, for tests and separate sessions.
pub fn socket_path() -> Option<PathBuf> {
    #[cfg(test)]
    return Some(crate::dirs::test_home().join("control.sock"));
    #[cfg(not(test))]
    session_socket_path()
}

#[cfg(not(test))]
fn session_socket_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PEELWELL_CONTROL_SOCKET").map(PathBuf::from) {
        return path.is_absolute().then_some(path);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    #[cfg(target_os = "macos")]
    let runtime = runtime.or_else(|| std::env::var_os("TMPDIR"));
    runtime
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .map(|p| p.join("peelwell.sock"))
}

/// Reads one newline-terminated JSON message of at most [`MAX_MESSAGE`] bytes.
pub fn read_message<T: for<'de> Deserialize<'de>>(stream: impl std::io::Read) -> Result<T, String> {
    let mut line = String::new();
    BufReader::new(stream.take(MAX_MESSAGE))
        .read_line(&mut line)
        .map_err(|e| format!("Couldn't read the message: {e}"))?;
    if !line.ends_with('\n') {
        return Err("The control message is incomplete or too large.".into());
    }
    serde_json::from_str(line.trim()).map_err(|e| format!("Malformed message: {e}"))
}

/// Writes one newline-terminated JSON message.
pub fn write_message<T: Serialize>(mut stream: impl Write, message: &T) -> Result<(), String> {
    let mut data = serde_json::to_vec(message).map_err(|e| e.to_string())?;
    if data.len() as u64 >= MAX_MESSAGE {
        return Err("The control message is too large.".into());
    }
    data.push(b'\n');
    stream
        .write_all(&data)
        .and_then(|()| stream.flush())
        .map_err(|e| format!("Couldn't send the message: {e}"))
}

/// Why a request didn't get a reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// No window is listening.
    NotRunning(String),
    /// A window is listening but didn't answer in time, or the exchange failed.
    NoAnswer(String),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SendError::NotRunning(why) | SendError::NoAnswer(why) => f.write_str(why),
        }
    }
}

impl From<SendError> for String {
    fn from(e: SendError) -> String {
        e.to_string()
    }
}

/// Why connecting failed. Nothing listening, or a path no window could listen on (such as
/// one longer than a socket path may be), means no window is running; anything else means
/// one may be there but couldn't be reached.
#[cfg(unix)]
fn connect_error(kind: std::io::ErrorKind, e: &dyn std::fmt::Display) -> SendError {
    use std::io::ErrorKind;
    match kind {
        ErrorKind::NotFound | ErrorKind::ConnectionRefused | ErrorKind::InvalidInput => {
            SendError::NotRunning("Peelwell isn't running.".into())
        }
        _ => SendError::NoAnswer(format!("Peelwell couldn't be reached: {e}")),
    }
}

#[cfg(unix)]
pub fn private_socket_folder(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    path.parent()
        .and_then(|parent| parent.metadata().ok())
        .is_some_and(|m| {
            m.is_dir() && m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0
        })
}

/// Bind one socket per window. Reuse abandoned slots under a lock so another
/// window cannot bind a stale name between the probe and the unlink.
#[cfg(unix)]
pub fn listen() -> std::io::Result<Option<std::os::unix::net::UnixListener>> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    let Some(base) = socket_path() else {
        return Ok(None);
    };
    if !private_socket_folder(&base) {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "The control socket needs a private folder.",
        ));
    }
    let lock = crate::dirs::open_lock(base.with_added_extension("lock"))?;
    lock.lock()?;
    for index in 0u32.. {
        let path = if index == 0 {
            base.clone()
        } else {
            base.with_added_extension(index.to_string())
        };
        let listener = match UnixListener::bind(&path) {
            Ok(listener) => listener,
            Err(e) if e.kind() == ErrorKind::AddrInUse => {
                let meta = path.symlink_metadata()?;
                if !meta.file_type().is_socket()
                    || meta.uid() != rustix::process::geteuid().as_raw()
                {
                    return Err(e);
                }
                match UnixStream::connect(&path) {
                    Ok(_) => continue,
                    Err(e) if e.kind() == ErrorKind::ConnectionRefused => {
                        std::fs::remove_file(&path)?
                    }
                    Err(e) => return Err(e),
                }
                UnixListener::bind(&path)?
            }
            Err(e) => return Err(e),
        };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        return Ok(Some(listener));
    }
    Err(Error::other("No window socket is available."))
}

#[cfg(unix)]
fn window_paths() -> Result<Vec<PathBuf>, SendError> {
    let Some(base) = socket_path() else {
        return Ok(Vec::new());
    };
    let mut paths = vec![base.clone()];
    let Some(dir) = base.parent() else {
        return Ok(paths);
    };
    let entries = match dir.read_dir() {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(paths),
        Err(e) => return Err(SendError::NoAnswer(e.to_string())),
    };
    for entry in entries {
        let path = entry
            .map_err(|e| SendError::NoAnswer(e.to_string()))?
            .path();
        if path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.parse::<u32>().is_ok())
            && path.with_extension("") == base
        {
            paths.push(path);
        }
    }
    paths[1..].sort();
    Ok(paths)
}

#[cfg(unix)]
pub fn window_statuses() -> Result<Vec<Status>, SendError> {
    let mut statuses = Vec::new();
    for path in window_paths()? {
        match send_to(&path, &Request::Status) {
            Ok(reply) if reply.ok => statuses.push(reply.status.ok_or_else(|| {
                SendError::NoAnswer("The window did not report its status.".into())
            })?),
            Ok(reply) => {
                return Err(SendError::NoAnswer(
                    reply
                        .error
                        .unwrap_or_else(|| "Cannot read window status.".into()),
                ));
            }
            Err(SendError::NotRunning(_)) => (),
            Err(e) => return Err(e),
        }
    }
    Ok(statuses)
}

/// Sends `request` to each running window whose status `pick` accepts, and returns their
/// replies in turn.
#[cfg(unix)]
pub fn send_where(
    request: &Request,
    pick: impl Fn(&Status) -> bool,
) -> Result<Vec<Reply>, SendError> {
    let mut replies = Vec::new();
    for path in window_paths()? {
        match send_to(&path, &Request::Status) {
            Ok(Reply {
                ok: true,
                status: Some(status),
                ..
            }) if pick(&status) => replies.push(send_to(&path, request)?),
            Ok(_) | Err(SendError::NotRunning(_)) => (),
            Err(e) => return Err(e),
        }
    }
    Ok(replies)
}

/// Windows has no window-control listener, so no window is ever asked.
#[cfg(not(unix))]
pub fn send_where(
    _request: &Request,
    _pick: impl Fn(&Status) -> bool,
) -> Result<Vec<Reply>, SendError> {
    Ok(Vec::new())
}

/// Send to the first available window, including one that outlived the original window.
#[cfg(unix)]
pub fn send(request: &Request) -> Result<Reply, SendError> {
    for path in window_paths()? {
        match send_to(&path, request) {
            Err(SendError::NotRunning(_)) => (),
            result => return result,
        }
    }
    Err(SendError::NotRunning("Peelwell isn't running.".into()))
}

#[cfg(unix)]
fn send_to(path: &std::path::Path, request: &Request) -> Result<Reply, SendError> {
    use std::os::unix::net::UnixStream;
    match path.symlink_metadata() {
        Err(e) => return Err(connect_error(e.kind(), &e)),
        Ok(meta) => {
            use std::os::unix::fs::{FileTypeExt, MetadataExt};
            if !private_socket_folder(path)
                || !meta.file_type().is_socket()
                || meta.uid() != rustix::process::geteuid().as_raw()
            {
                return Err(SendError::NoAnswer(
                    "The control socket needs a private folder and must belong to this user."
                        .into(),
                ));
            }
        }
    }
    let stream = UnixStream::connect(path).map_err(|e| connect_error(e.kind(), &e))?;
    #[cfg(target_os = "linux")]
    let uid = rustix::net::sockopt::socket_peercred(&stream)
        .map_err(|e| SendError::NoAnswer(e.to_string()))?
        .uid
        .as_raw();
    #[cfg(target_os = "macos")]
    let uid = {
        use std::os::fd::AsRawFd;
        unsafe extern "C" {
            fn getpeereid(socket: std::ffi::c_int, uid: *mut u32, gid: *mut u32)
            -> std::ffi::c_int;
        }
        let (mut uid, mut gid) = (0, 0);
        // The stream owns the file descriptor and both output pointers outlive this call.
        if unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
            return Err(SendError::NoAnswer(
                std::io::Error::last_os_error().to_string(),
            ));
        }
        uid
    };
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if uid != rustix::process::geteuid().as_raw() {
        return Err(SendError::NoAnswer(
            "The window belongs to a different user.".into(),
        ));
    }
    let no_answer = |e: String| SendError::NoAnswer(format!("Peelwell didn't answer: {e}"));
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(5))))
        .map_err(|e| no_answer(e.to_string()))?;
    write_message(&stream, request).map_err(no_answer)?;
    read_message(&stream).map_err(|e| {
        SendError::NoAnswer(format!(
            "The window did not confirm the outcome: {e}. Read its status before retrying."
        ))
    })
}

#[cfg(not(unix))]
pub fn send(_request: &Request) -> Result<Reply, SendError> {
    Err(SendError::NoAnswer(
        "Window control is unavailable on Windows. Open the design from Peelwell.".into(),
    ))
}

/// Windows has no window-control listener. Each open window holds a shared lock;
/// an external editor must acquire the exclusive lock before saving a design.
#[cfg(windows)]
fn open_lock(name: &str) -> std::io::Result<std::fs::File> {
    let dir = crate::dirs::state_dir().ok_or_else(|| {
        std::io::Error::other("The local application data folder is unavailable.")
    })?;
    std::fs::create_dir_all(&dir)?;
    crate::dirs::open_lock(dir.join(name))
}

#[cfg(windows)]
pub fn mark_open_window() -> std::io::Result<std::fs::File> {
    let file = open_lock("windows.lock")?;
    file.lock_shared()?;
    Ok(file)
}

#[cfg(windows)]
pub(crate) fn guard_external_save() -> Result<(std::fs::File, std::fs::File), String> {
    // Serialise writers so another save never looks like an open window.
    let writer = open_lock("writers.lock").map_err(|e| e.to_string())?;
    writer.lock().map_err(|e| e.to_string())?;
    let windows = open_lock("windows.lock").map_err(|e| e.to_string())?;
    windows.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => {
            "Close the Peelwell windows before editing a design on Windows.".to_string()
        }
        std::fs::TryLockError::Error(e) => format!("Could not check for open designs: {e}"),
    })?;
    // Release the window lock before allowing the next writer through.
    Ok((windows, writer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_read_as_documented() {
        let open: Request =
            serde_json::from_str(r#"{"cmd":"open","path":"/tmp/a.peelwell","variant":2}"#).unwrap();
        assert_eq!(
            open,
            Request::Open {
                path: "/tmp/a.peelwell".into(),
                variant: Some(2)
            }
        );
        let show: Request = serde_json::from_str(r#"{"cmd":"show","view":"press"}"#).unwrap();
        assert_eq!(
            show,
            Request::Show {
                view: View::Press,
                variant: None,
                approval: None
            }
        );
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"print"}"#).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn only_a_reachable_listener_blocks_edits() {
        use std::io::ErrorKind;
        for absent in [
            ErrorKind::NotFound,
            ErrorKind::ConnectionRefused,
            ErrorKind::InvalidInput,
        ] {
            assert!(matches!(
                connect_error(absent, &"x"),
                SendError::NotRunning(_)
            ));
        }
        assert!(matches!(
            connect_error(ErrorKind::PermissionDenied, &"x"),
            SendError::NoAnswer(_)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn status_queries_visit_each_window_including_secondary_windows() {
        let base = socket_path().unwrap();
        let first = listen().unwrap().unwrap();
        let second = listen().unwrap().unwrap();
        assert_eq!(
            window_paths().unwrap(),
            [base.clone(), base.with_added_extension("1")]
        );
        // Registering the second window probes the existing listener.
        drop(first.accept().unwrap());
        for (listener, dirty) in [(first, false), (second, true)] {
            std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                assert_eq!(read_message::<Request>(&stream).unwrap(), Request::Status);
                write_message(
                    &stream,
                    &serde_json::json!({"ok":true, "status":{
                        "title":"Draft","view":"design","printing":false,"unsaved":dirty
                    }}),
                )
                .unwrap();
            });
        }
        let all = window_statuses().unwrap();
        assert_eq!(
            all.iter().map(|s| s.unsaved).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn frames_must_end_with_a_newline_inside_the_budget() {
        let exact = "x".repeat(MAX_MESSAGE as usize - 3);
        let mut bytes = Vec::new();
        write_message(&mut bytes, &exact).unwrap();
        assert_eq!(read_message::<String>(&bytes[..]).unwrap(), exact);
        bytes.pop();
        assert!(read_message::<String>(&bytes[..]).is_err());
        bytes.extend_from_slice(b" \n");
        assert!(read_message::<String>(&bytes[..]).is_err());
        assert!(write_message(Vec::new(), &(exact + "x")).is_err());
    }

    #[test]
    fn messages_round_trip_over_a_stream() {
        let mut wire = Vec::new();
        write_message(&mut wire, &Request::Status).unwrap();
        assert_eq!(wire.last(), Some(&b'\n'));
        let back: Request = read_message(&wire[..]).unwrap();
        assert_eq!(back, Request::Status);
    }
}
