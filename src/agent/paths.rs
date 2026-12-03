//! File arguments stay within the configured working folders. The filesystem root and the
//! home folder itself are never one, and the server's current folder is one only on request.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the folder the server started in is a working folder.
static CURRENT_FOLDER: AtomicBool = AtomicBool::new(false);

/// Lets the tools use the folder the server was started in, as `--current-folder` asks.
pub fn allow_current_folder() {
    CURRENT_FOLDER.store(true, Ordering::Relaxed);
}

pub(super) const PICTURES: &[&str] = &crate::image_prep::EXTENSIONS;

pub(super) fn typed(path: PathBuf, extensions: &[&str]) -> Result<PathBuf, String> {
    if extensions.iter().any(|ext| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    }) {
        Ok(path)
    } else {
        Err(format!("Choose a .{} file.", extensions.join(", .")))
    }
}

pub(super) fn confined(path: &Path) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // A new design may create its parent folders. Resolve the existing prefix and
    // accept only ordinary directory names in the portion that does not exist yet.
    let absolute = std::path::absolute(parent).map_err(|e| e.to_string())?;
    let mut existing = absolute.as_path();
    let mut suffix = Vec::new();
    let mut folder = loop {
        match existing.canonicalize() {
            Ok(folder) if folder.is_dir() => break folder,
            Ok(_) => return Err("The target folder is not a directory.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !existing.is_symlink() => {
                suffix.push(existing.file_name().ok_or("Invalid target folder.")?);
                existing = existing.parent().ok_or("Missing target folder.")?;
            }
            Err(e) => return Err(format!("Cannot access the target folder: {e}")),
        }
    };
    folder.extend(suffix.into_iter().rev());
    let name = path
        .file_name()
        .ok_or("Choose a file in a working folder.")?;
    let candidate = folder.join(name);
    match std::fs::symlink_metadata(&candidate) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("Choose the file directly instead of a symbolic link.".into());
        }
        Ok(meta) if !meta.is_file() => return Err("Choose a regular file.".into()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    let home = crate::dirs::home_dir().and_then(|home| home.canonicalize().ok());
    let allowed = |root: &Path| permits(&folder, root, home.as_deref());
    #[cfg(test)]
    if allowed(&crate::dirs::test_home().join("Labels")) {
        return Ok(candidate);
    }
    let current = if CURRENT_FOLDER.load(Ordering::Relaxed) {
        Some(std::env::current_dir().map_err(|e| e.to_string())?)
    } else {
        None
    };
    if current.as_deref().is_some_and(allowed)
        || std::env::var_os("PEELWELL_MCP_ROOTS")
            .is_some_and(|s| std::env::split_paths(&s).any(|p| p.is_absolute() && allowed(&p)))
    {
        return Ok(candidate);
    }
    if let Some(config) = crate::dirs::config_dir()
        && let Ok(Some(settings)) = crate::preferences::read(&config.join("settings.json"))
        && settings
            .design_folder
            .as_deref()
            .is_some_and(|p| p.is_absolute() && allowed(p))
    {
        return Ok(candidate);
    }
    if let Some(file) = crate::dirs::state_dir().map(|p| p.join("catalogue.json"))
        && let Ok(bytes) = crate::dirs::read_limited(&file)
        && let Ok(catalogue) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && catalogue["projects"].as_array().is_some_and(|rows| {
            rows.iter()
                .filter_map(|r| Path::new(r["path"].as_str()?).parent())
                .any(|p| p.is_absolute() && allowed(p))
        })
    {
        return Ok(candidate);
    }
    Err(super::DocumentRefusal::OutsideWorkspace.message().into())
}

/// Whether `root` lets the tools use `folder`. A root that is the filesystem root or the home
/// folder itself would cover every file the person has, so it never counts.
fn permits(folder: &Path, root: &Path, home: Option<&Path>) -> bool {
    root.canonicalize().is_ok_and(|root| {
        root.parent().is_some() && Some(root.as_path()) != home && folder.starts_with(&root)
    })
}

/// Checks a path again just before it is written: it must still resolve, through the same
/// real folders, to the file [`confined`] approved, and still not be a symbolic link. This
/// narrows the time in which a swapped folder or a new link could redirect the write to the
/// moment of the write itself.
pub(crate) fn recheck(path: &Path) -> Result<(), String> {
    recheck_resolved(path, path)
}

pub(super) fn recheck_resolved(path: &Path, resolved: &Path) -> Result<(), String> {
    checked_destination(path, resolved, false)?;
    if confined(path)? != path {
        return Err(
            "The target folder changed while the file was being prepared. Try again.".into(),
        );
    }
    Ok(())
}

pub(super) fn checked_destination(
    path: &Path,
    resolved: &Path,
    existing: bool,
) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing target folder.")?;
    if path != resolved
        || !path.is_absolute()
        || parent.canonicalize().map_err(|e| e.to_string())? != parent
    {
        return Err(
            "The chosen destination changed. Check the file and working folder again.".into(),
        );
    }
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(()),
        Err(e) if !existing && e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("The chosen destination changed. Check the file and working folder again.".into()),
    }
}

#[cfg(test)]
#[test]
fn neither_the_filesystem_root_nor_the_home_folder_is_a_working_folder() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let labels = home.join("Labels");
    std::fs::create_dir(&labels).unwrap();
    let root = Path::new(std::path::MAIN_SEPARATOR_STR);
    assert!(!permits(&labels, root, Some(&home)));
    assert!(!permits(&labels, &home, Some(&home)));
    assert!(!permits(&home, &home, Some(&home)));
    assert!(permits(&labels, &labels, Some(&home)));
    assert!(permits(&labels.join("jars"), &labels, Some(&home)));
    assert!(!permits(&home.join("other"), &labels, Some(&home)));
    // A root that doesn't exist allows nothing.
    assert!(!permits(&labels, &home.join("missing"), Some(&home)));
    // The home folder reached through a symbolic link is still the home folder.
    #[cfg(unix)]
    {
        let link = labels.join("home");
        std::os::unix::fs::symlink(&home, &link).unwrap();
        assert!(!permits(&labels, &link, Some(&home)));
    }
}

#[cfg(all(test, unix))]
#[test]
fn a_write_is_refused_when_its_target_became_a_link_after_the_check() {
    let dir = crate::agent::paths::fixture_folder();
    let path = confined(&dir.path().join("jar.peelwell")).unwrap();
    recheck(&path).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("elsewhere.peelwell");
    std::fs::write(&target, b"kept").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(recheck(&path).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"kept");
}

#[cfg(all(test, unix))]
#[test]
fn a_changed_parent_invalidates_a_prepared_destination() {
    let dir = crate::agent::paths::fixture_folder();
    let parent = dir.path().join("drafts");
    let renamed = dir.path().join("archive");
    std::fs::create_dir(&parent).unwrap();
    let approved = confined(&parent.join("labels.pdf")).unwrap();
    std::fs::rename(&parent, &renamed).unwrap();
    std::os::unix::fs::symlink(&renamed, &parent).unwrap();
    assert!(recheck(&approved).is_err());
    assert!(recheck_resolved(&approved, &renamed.join("labels.pdf")).is_err());
    assert!(!renamed.join("labels.pdf").exists());
}

#[cfg(test)]
#[test]
fn file_types_are_checked_case_insensitively() {
    for name in ["label.JPEG", "label.svg", "label.SVGZ"] {
        assert!(typed(name.into(), PICTURES).is_ok());
    }
    for name in ["label", "label.svg.txt", ".svg"] {
        assert!(typed(name.into(), PICTURES).is_err());
    }
}

#[cfg(test)]
pub(super) fn fixture_folder() -> tempfile::TempDir {
    let root = crate::dirs::test_home().join("Labels");
    std::fs::create_dir_all(&root).unwrap();
    tempfile::tempdir_in(root).unwrap()
}
