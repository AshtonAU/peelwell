//! The window's Unix lease ends with the process. A short-lived writer takes the legacy
//! file-description lock for the compare and rename. It never forks or waits for the
//! window while locked, so no window child can inherit that lock or delay another writer.
use super::QUEUE_BYTES;
#[cfg(unix)]
use super::Queue;
use std::{io, path::Path};

fn compare_and_write(
    path: &Path,
    expected: Option<blake3::Hash>,
    bytes: &[u8],
) -> io::Result<bool> {
    let lock = peelwell::dirs::open_lock(path.with_extension("lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(false),
        Err(std::fs::TryLockError::Error(error)) => return Err(error),
    }
    #[cfg(all(unix, test))]
    tests::pause("legacy");
    let before = crate::library::read_bounded(path, QUEUE_BYTES)?.map(|old| blake3::hash(&old));
    if before != expected {
        return Ok(false);
    }
    peelwell::dirs::atomic_write(path, bytes)?;
    Ok(true)
}

#[cfg(not(unix))]
pub(super) fn write(
    path: &Path,
    expected: Option<blake3::Hash>,
    bytes: &[u8],
) -> Result<(), String> {
    match compare_and_write(path, expected, bytes).map_err(|e| e.to_string())? {
        true => Ok(()),
        false => Err(diag!("workflow.queue.changed_elsewhere").into()),
    }
}

// An ordinary executable or a test harness with zero matching cases can exit 0.
#[cfg(unix)]
const COMMITTED: i32 = 42;

#[cfg(unix)]
pub(super) fn write(
    path: &Path,
    expected: Option<blake3::Hash>,
    bytes: &[u8],
) -> Result<(), String> {
    use std::{
        io::{Seek, Write},
        process::{Command, Stdio},
    };
    let io = |e: io::Error| e.to_string();
    let dir = path
        .parent()
        .ok_or("Missing queue directory.")?
        .canonicalize()
        .map_err(io)?;
    let _owner = peelwell::dirs::Ownership::process(&dir.join("queue.transaction"), |p| {
        let file = peelwell::dirs::open_lock(p)?;
        #[cfg(test)]
        tests::inherit_before_lock(&file);
        Ok(file)
    })
    .map_err(io)?
    .ok_or(diag!("workflow.queue.changed_elsewhere"))?;
    #[cfg(test)]
    tests::pause("window");
    let mut input = tempfile::tempfile_in(&dir).map_err(io)?;
    input
        .write_all(&[u8::from(expected.is_some())])
        .map_err(io)?;
    if let Some(hash) = expected {
        input.write_all(hash.as_bytes()).map_err(io)?;
    }
    input.write_all(bytes).map_err(io)?;
    input.rewind().map_err(io)?;

    let mut child = Command::new(std::env::current_exe().map_err(io)?);
    #[cfg(not(test))]
    {
        if Some(path)
            != peelwell::dirs::state_dir()
                .as_ref()
                .map(|dir| dir.join("queue.json"))
                .as_deref()
        {
            return Err(diag!("workflow.queue.ledger_mismatch").into());
        }
        child.arg("--commit-queue");
    }
    #[cfg(test)]
    child
        .args(["--exact", tests::INTEROP])
        .env(tests::STORE, path);
    let output = child
        .stdin(input)
        .stdout(Stdio::null())
        .output()
        .map_err(io)?;
    match output.status.code() {
        Some(COMMITTED) => Ok(()),
        Some(2) => Err(diag!("workflow.queue.changed_elsewhere").into()),
        _ => Err(format!(
            "{} {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

#[cfg(unix)]
fn commit_from_stdin(path: &Path) -> io::Result<bool> {
    use std::io::Read;
    let mut input = io::stdin().lock();
    let mut present = [0];
    input.read_exact(&mut present)?;
    let expected = match present {
        [0] => None,
        [1] => {
            let mut hash = [0; 32];
            input.read_exact(&mut hash)?;
            Some(blake3::Hash::from_bytes(hash))
        }
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let bytes =
        peelwell::dirs::read_bounded(input, QUEUE_BYTES as usize, "Queue exceeds its size limit.")?;
    Queue::decode(&bytes).map_err(io::Error::other)?;
    compare_and_write(path, expected, &bytes)
}

#[cfg(unix)]
pub(crate) fn run_commit() -> ! {
    #[cfg(test)]
    let path = std::env::var_os(tests::STORE).map(std::path::PathBuf::from);
    #[cfg(not(test))]
    let path = peelwell::dirs::state_dir().map(|dir| dir.join("queue.json"));
    let result = path
        .ok_or_else(|| io::Error::other("Missing queue directory."))
        .and_then(|path| commit_from_stdin(&path));
    std::process::exit(match result {
        Ok(true) => COMMITTED,
        Ok(false) => 2,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        fs::File,
        io::{Read, Write},
        os::unix::net::{UnixListener, UnixStream},
        process::{Child, Command, Stdio},
        time::Duration,
    };

    pub(super) const STORE: &str = "PEELWELL_QUEUE_COMMIT_TEST";
    pub(super) const INTEROP: &str =
        "ui::queue::transaction::tests::legacy_and_process_locks_exclude_other_queue_writers";
    const PAUSE: &str = "PEELWELL_QUEUE_LOCK_PAUSE";
    const WRITER: &str = "PEELWELL_QUEUE_TEST_WRITER";
    const HOLDER: &str = "PEELWELL_QUEUE_TEST_HOLDER";

    fn command() -> Command {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", INTEROP]).stdout(Stdio::null());
        cmd
    }

    pub(super) fn inherit_before_lock(fd: &File) {
        if std::env::var(PAUSE).as_deref() == Ok("window") {
            // Stdio closes its duplicate in the writer after spawning. POSIX would
            // release an already-acquired process lock when that duplicate closed.
            let child = command()
                .env(HOLDER, "1")
                .stdin(fd.try_clone().unwrap())
                .spawn()
                .unwrap();
            drop(child); // The coordinator kills its parent and signals the child over its socket.
        }
    }

    pub(super) fn pause(stage: &str) {
        if std::env::var(PAUSE).as_deref() != Ok(stage) {
            return;
        }
        let path = std::env::var_os(WRITER).unwrap();
        let mut peer = UnixStream::connect(Path::new(&path).with_extension(stage)).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        peer.write_all(b"R").unwrap();
        let mut end = [0];
        peer.read_exact(&mut end)
            .expect("coordinator kills the writer at this point");
        panic!("unexpected continuation");
    }

    fn waiting(listener: &UnixListener) -> UnixStream {
        rustix::net::sockopt::set_socket_timeout(
            listener,
            rustix::net::sockopt::Timeout::Recv,
            Some(Duration::from_secs(15)),
        )
        .unwrap();
        let (mut conn, _) = listener.accept().unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        let mut ready = [0];
        conn.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"R");
        conn
    }

    fn kill(child: &mut Child) {
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn legacy_and_process_locks_exclude_other_queue_writers() {
        if std::env::var_os(HOLDER).is_some() {
            let path = std::env::var_os(WRITER).unwrap();
            let mut peer = UnixStream::connect(Path::new(&path).with_extension("holder")).unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(15)))
                .unwrap();
            peer.write_all(b"R").unwrap();
            let mut command = [0];
            peer.read_exact(&mut command).unwrap();
            assert_eq!(&command, b"Q");
            // stdin still refers to the parent's process-lock inode.
            assert!(rustix::fs::fstat(io::stdin()).is_ok());
            peer.write_all(b"D").unwrap();
            return;
        }
        if std::env::var_os(STORE).is_some() {
            run_commit();
        }
        if let Some(path) = std::env::var_os(WRITER) {
            Queue::restore(path.into())
                .unwrap()
                .set_collated(true)
                .unwrap();
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue.json");
        let mut queue = Queue::restore(path.clone()).unwrap();
        queue.persist().unwrap();
        let original = std::fs::read(&path).unwrap();

        let old = peelwell::dirs::open_lock(path.with_extension("lock")).unwrap();
        old.try_lock().unwrap();
        assert_eq!(
            queue.set_collated(true),
            Err(diag!("workflow.queue.changed_elsewhere").into())
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        old.unlock().unwrap();

        let window = UnixListener::bind(path.with_extension("window")).unwrap();
        let holder = UnixListener::bind(path.with_extension("holder")).unwrap();
        let mut writer = command()
            .env(WRITER, &path)
            .env(PAUSE, "window")
            .spawn()
            .unwrap();
        let _paused = waiting(&window);
        let mut held = waiting(&holder);
        assert!(queue.set_collated(true).is_err());
        kill(&mut writer);
        queue.set_collated(true).unwrap();
        let mut stale = Queue::unread(path.clone());
        assert_eq!(
            stale.set_collated(false),
            Err(diag!("workflow.queue.changed_elsewhere").into())
        );
        held.write_all(b"Q").unwrap();
        let mut done = [0];
        held.read_exact(&mut done).unwrap();
        assert_eq!(&done, b"D");
        assert!(Queue::restore(path.clone()).unwrap().collated);

        // Pin a commit just after acquiring the legacy lock. Killing this writer
        // leaves the previous complete snapshot intact and releases the old lock.
        let legacy = UnixListener::bind(path.with_extension("legacy")).unwrap();
        let before = std::fs::read(&path).unwrap();
        let mut input = tempfile::tempfile().unwrap();
        input.write_all(&[1]).unwrap();
        input.write_all(blake3::hash(&before).as_bytes()).unwrap();
        input.write_all(&original).unwrap();
        std::io::Seek::rewind(&mut input).unwrap();
        let mut child = command()
            .env(STORE, &path)
            .env(WRITER, &path)
            .env(PAUSE, "legacy")
            .stdin(input)
            .spawn()
            .unwrap();
        let _paused = waiting(&legacy);
        assert!(old.try_lock().is_err());
        kill(&mut child);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        old.try_lock().unwrap();
        old.unlock().unwrap();
        queue.set_collated(false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut stale = Queue::unread(path.clone());
        assert_eq!(
            stale.set_collated(true),
            Err(diag!("workflow.queue.changed_elsewhere").into())
        );
        old.try_lock().unwrap();
    }
}
