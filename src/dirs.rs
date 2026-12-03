//! Where Peelwell keeps things, and the one way it writes a file so a crash never leaves it
//! half-written.

mod ownership;
pub use ownership::Ownership;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Platform home, also used when expanding a user-entered `~`.
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(test)]
    return Some(test_home());
    #[cfg(not(test))]
    std::env::home_dir().filter(|p| p.is_absolute())
}

#[cfg(test)]
pub(crate) fn test_home() -> PathBuf {
    thread_local! {
        static HOME: tempfile::TempDir = {
            // Unix also sets the permissions; elsewhere the builder is used as made.
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = tempfile::Builder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(std::fs::Permissions::from_mode(0o700));
            }
            builder.tempdir().expect("create isolated test home")
        };
    }
    HOME.with(|dir| dir.path().to_path_buf())
}

#[cfg(not(test))]
fn absolute_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(all(not(test), not(windows)))]
fn base(xdg: &str, under_home: &str) -> Option<PathBuf> {
    absolute_env(xdg).or_else(|| home_dir().map(|home| home.join(under_home)))
}

/// The folder name inside each platform base folder.
const APP_DIR: &str = "peelwell";
/// The design file extension.
pub const DESIGN_EXT: &str = "peelwell";

pub fn config_dir() -> Option<PathBuf> {
    #[cfg(test)]
    let dir = Some(test_home().join("config"));
    #[cfg(all(not(test), windows))]
    let dir = absolute_env("APPDATA");
    #[cfg(all(not(test), target_os = "macos"))]
    let dir = base("XDG_CONFIG_HOME", "Library/Application Support");
    #[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
    let dir = base("XDG_CONFIG_HOME", ".config");
    dir.map(|d| d.join(APP_DIR))
}

pub fn state_dir() -> Option<PathBuf> {
    #[cfg(test)]
    let dir = Some(test_home().join("state"));
    #[cfg(all(not(test), windows))]
    let dir = absolute_env("LOCALAPPDATA");
    #[cfg(all(not(test), target_os = "macos"))]
    let dir = base("XDG_STATE_HOME", "Library/Application Support");
    #[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
    let dir = base("XDG_STATE_HOME", ".local/state");
    dir.map(|d| d.join(APP_DIR))
}

pub fn data_dir() -> Option<PathBuf> {
    #[cfg(test)]
    let dir = Some(test_home().join("data"));
    #[cfg(all(not(test), windows))]
    let dir = absolute_env("LOCALAPPDATA");
    #[cfg(all(not(test), target_os = "macos"))]
    let dir = base("XDG_DATA_HOME", "Library/Application Support");
    #[cfg(all(not(test), not(any(windows, target_os = "macos"))))]
    let dir = base("XDG_DATA_HOME", ".local/share");
    dir.map(|d| d.join(APP_DIR))
}

/// Verify a subprocess launched by the test harness before it opens any application store.
pub fn check_test_home() -> bool {
    let Some(home) = std::env::var_os("PEELWELL_TEST_HOME").map(PathBuf::from) else {
        return false;
    };
    assert_eq!(
        home_dir().as_ref(),
        Some(&home),
        "test HOME escaped its sandbox"
    );
    for folder in [config_dir(), state_dir(), data_dir()] {
        assert!(
            folder.is_some_and(|p| p.starts_with(&home)),
            "test storage escaped its sandbox"
        );
    }
    #[cfg(unix)]
    assert!(
        crate::control::socket_path().is_some_and(|p| p.starts_with(&home)),
        "test control socket escaped its sandbox"
    );
    true
}

/// Open the stable file beside a store before taking its lock.
pub fn open_lock(path: impl AsRef<Path>) -> io::Result<std::fs::File> {
    let mut options = std::fs::File::options();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(
            (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
        );
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular lock file.",
        ));
    }
    Ok(file)
}

/// Read a bounded stream without relying on the size reported by its source.
pub(crate) fn read_limited(path: &Path) -> Result<Vec<u8>, String> {
    let file =
        std::fs::File::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    read_document_bytes(file)
}

pub(crate) fn read_document_bytes(file: std::fs::File) -> Result<Vec<u8>, String> {
    read_bounded(
        file,
        crate::units::MAX_DOCUMENT_BYTES as usize,
        "File exceeds the 64 MiB limit.",
    )
    .map_err(|e| e.to_string())
}

/// Read through a fixed byte limit, including streams with no reliable length.
pub fn read_bounded(reader: impl io::Read, limit: usize, too_large: &str) -> io::Result<Vec<u8>> {
    use io::Read;
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            too_large.to_string(),
        ));
    }
    Ok(bytes)
}

/// Open a managed regular file without following its final symbolic link.
pub fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    #[cfg(unix)]
    let file = {
        use rustix::fs::{Mode, OFlags, open};
        std::fs::File::from(open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?)
    };
    #[cfg(not(unix))]
    let file = {
        if !path.symlink_metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a regular file.",
            ));
        }
        std::fs::File::open(path)?
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular file.",
        ));
    }
    Ok(file)
}

/// A portable suggested stem for saved artwork and proofs.
pub fn safe_file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .take(crate::units::FILE_STEM_CHARS)
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if stem.trim_matches('_').is_empty() {
        "labels".into()
    } else {
        stem
    }
}

/// Replaces `path` with `data` atomically: the bytes go to a temporary file in the same
/// folder, reach the disk, and only then take the file's name. The folder is flushed too, so
/// the new name survives a power cut.
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    atomic_write_with(path, |file| file.write_all(data))
}

/// Replace a private state file or an already-resolved design path without following a new symlink.
pub(crate) fn atomic_write_direct(path: &Path, data: &[u8]) -> io::Result<()> {
    persist(
        path,
        WriteMode::Direct,
        |file| file.write_all(data),
        || Ok(()),
        || {},
    )
}

/// Keep the directory entry selected by the rename, including a racing replacement.
pub(crate) fn move_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
        std::fs::File::open(to.parent().unwrap_or(Path::new(".")))?.sync_all()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        // Both paths are terminated UTF-16 strings. Omitting REPLACE_EXISTING protects the destination.
        if unsafe {
            MoveFileExW(
                wide(from).as_ptr(),
                wide(to).as_ptr(),
                MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    Err(io::ErrorKind::Unsupported.into())
}

pub fn atomic_write_with(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    atomic_install_with(path, true, write, || {})
}

pub fn atomic_create_new(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    atomic_install_with(path, false, write, || {})
}

/// Refuse design files and aliases of the open design before exporting.
pub fn guard_export(path: &Path, source: Option<&Path>) -> io::Result<()> {
    let is_design = |p: &Path| {
        p.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case(DESIGN_EXT) || e.eq_ignore_ascii_case("dotspool")
        })
    };
    let target = match path.canonicalize() {
        Ok(p) => Some(p),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    #[cfg(unix)]
    let same_inode = if let (Some(source), Some(target)) = (source, target.as_ref()) {
        use std::os::unix::fs::MetadataExt;
        let target = target.metadata()?;
        match source.metadata() {
            Ok(source) => (target.dev(), target.ino()) == (source.dev(), source.ino()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        }
    } else {
        false
    };
    #[cfg(not(unix))]
    let same_inode = false;
    if same_inode
        || is_design(path)
        || target.as_deref().is_some_and(is_design)
        || source.is_some_and(|s| {
            s == path
                || target
                    .as_ref()
                    .is_some_and(|p| s.canonicalize().is_ok_and(|s| s == *p))
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose an output separate from the design.",
        ));
    }
    Ok(())
}

pub fn atomic_export(path: &Path, data: &[u8]) -> Result<(), String> {
    atomic_export_with(path, |file| file.write_all(data))
        .map_err(|e| format!("Cannot save {}: {e}", path.display()))
}

pub fn atomic_export_with(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    guard_export(path, None)?;
    persist(path, WriteMode::Export, write, || Ok(()), || {})
}

pub fn create_export_with(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    guard_export(path, None)?;
    persist(path, WriteMode::CreateExport, write, || Ok(()), || {})
}

#[derive(PartialEq)]
enum WriteMode {
    CreateExport,
    Create,
    Replace,
    Direct,
    Export,
}

/// Notify a multi-file transaction once the name is installed, even if the directory flush fails.
pub fn atomic_install_with(
    path: &Path,
    replace: bool,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
    published: impl FnOnce(),
) -> io::Result<()> {
    persist(
        path,
        if replace {
            WriteMode::Replace
        } else {
            WriteMode::Create
        },
        write,
        || Ok(()),
        published,
    )
}

/// Sync the successor before the reservation moves its predecessor out of the way.
pub(crate) fn create_after(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
    prepare: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    persist(path, WriteMode::Create, write, prepare, || {})
}

fn persist(
    path: &Path,
    mode: WriteMode,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
    prepare: impl FnOnce() -> io::Result<()>,
    published: impl FnOnce(),
) -> io::Result<()> {
    let resolved;
    let mut permissions = None;
    let replace = matches!(
        mode,
        WriteMode::Replace | WriteMode::Export | WriteMode::Direct
    );
    let path = if replace {
        match std::fs::symlink_metadata(path) {
            Ok(meta) => {
                if mode != WriteMode::Replace && meta.is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Choose an output file directly instead of a symbolic link.",
                    ));
                }
                resolved = if meta.is_symlink() {
                    path.canonicalize()?
                } else {
                    path.to_owned()
                };
                permissions = Some(std::fs::metadata(&resolved)?.permissions());
                resolved.as_path()
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => path,
            Err(e) => return Err(e),
        }
    } else {
        path
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    if matches!(mode, WriteMode::Export | WriteMode::CreateExport) && permissions.is_none() {
        // Exported files follow the user's umask. Private application state stays owner-only.
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut temp = builder.tempfile_in(dir)?;
    write(temp.as_file_mut())?;
    if let Some(mode) = permissions {
        temp.as_file().set_permissions(mode)?;
    }
    temp.as_file().sync_all()?;
    prepare()?;
    if replace {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    published();
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn new_exports_observe_the_same_umask_as_regular_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let reference = dir.path().join("reference");
        let mode = std::fs::File::create(&reference)
            .unwrap()
            .metadata()
            .unwrap()
            .permissions()
            .mode();
        for create in [false, true] {
            let path = dir.path().join(format!("output-{create}.pdf"));
            if create {
                create_export_with(&path, |_| Ok(())).unwrap();
            } else {
                atomic_export(&path, b"pages").unwrap();
            }
            assert_eq!(path.metadata().unwrap().permissions().mode(), mode);
        }
    }

    #[test]
    fn exports_protect_design_extensions_and_source_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let design = dir.path().join("draft.PEELWELL");
        std::fs::write(&design, b"design").unwrap();
        assert_eq!(
            guard_export(&design, None).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let png = dir.path().join("preview.png");
        #[cfg(unix)]
        {
            let alias = dir.path().join("other-name.png");
            std::fs::hard_link(&design, &alias).unwrap();
            assert_eq!(
                guard_export(&alias, Some(&design)).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
            std::os::unix::fs::symlink(&design, &png).unwrap();
            assert!(atomic_export(&png, b"image").is_err());
            assert_eq!(std::fs::read(&design).unwrap(), b"design");
            std::fs::remove_file(&png).unwrap();
        }
        atomic_export(&png, b"image").unwrap();
        assert_eq!(
            guard_export(&png, Some(&png)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn writes_replace_whole_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        atomic_write(&path, b"first").unwrap();
        atomic_write(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "no temporary file left"
        );
    }
}

#[cfg(all(test, unix))]
#[test]
fn replacement_preserves_permissions_links_and_failed_outputs() {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original");
    let link = dir.path().join("link");
    fs::write(&original, b"first").unwrap();
    fs::set_permissions(&original, fs::Permissions::from_mode(0o640)).unwrap();
    symlink(&original, &link).unwrap();
    atomic_write(&link, b"second").unwrap();
    assert!(link.is_symlink());
    assert_eq!(fs::read(&original).unwrap(), b"second");
    assert_eq!(
        fs::metadata(&original).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(atomic_create_new(&original, |file| file.write_all(b"third")).is_err());
    let missing = dir.path().join("missing");
    assert!(
        atomic_create_new(&missing, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("full"))
        })
        .is_err()
    );
    assert!(!missing.exists());
}
