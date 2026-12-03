//! File leases for windows and printer connections.
#[cfg(unix)]
use std::path::PathBuf;
use std::{fs::File, io, path::Path};

/// Exclusive ownership for the lifetime of a transaction, connection or recovery slot.
pub struct Ownership {
    // Fields drop in order: close the fd before admitting another thread for this inode.
    _file: File,
    #[cfg(unix)]
    _registration: Option<Registration>,
}

#[cfg(unix)]
struct Registration(PathBuf);

#[cfg(unix)]
static OWNED: std::sync::Mutex<std::collections::BTreeSet<PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

#[cfg(unix)]
impl Drop for Registration {
    fn drop(&mut self) {
        OWNED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

impl Ownership {
    #[cfg(unix)]
    pub fn process(
        lock: &Path,
        open: impl FnOnce(&Path) -> io::Result<File>,
    ) -> io::Result<Option<Self>> {
        use rustix::fs::{FlockOperation, fcntl_lock};
        let mut owned = OWNED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // F_SETLK distinguishes processes. Avoid opening an already-owned inode
        // in this process, even temporarily, since closing it would release the lock.
        if owned.contains(lock) {
            return Ok(None);
        }
        let file = open(lock)?;
        match fcntl_lock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {
                owned.insert(lock.to_owned());
                Ok(Some(Self {
                    _file: file,
                    _registration: Some(Registration(lock.to_owned())),
                }))
            }
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::AGAIN) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    #[cfg(not(unix))]
    pub fn process(
        lock: &Path,
        open: impl FnOnce(&Path) -> io::Result<File>,
    ) -> io::Result<Option<Self>> {
        Self::legacy(open(lock)?)
    }

    /// Keep file-description locks interoperable with original recovery snapshots.
    pub fn legacy(file: File) -> io::Result<Option<Self>> {
        match file.try_lock() {
            Ok(()) => Ok(Some(Self {
                _file: file,
                #[cfg(unix)]
                _registration: None,
            })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }
}
