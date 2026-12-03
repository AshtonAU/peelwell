//! Portable library snapshots. Archived paths are logical names. Only the current
//! catalogue can supply an existing local design path during a restore.
use super::{Catalogue, read_catalogue};
use peelwell::{Project, dirs};
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_FILE: u64 = 128 << 20;
const MAX_TOTAL: u64 = 2 << 30;
const MAX_FILES: usize = 30_000;

pub struct Folders {
    pub config: PathBuf,
    pub state: PathBuf,
    pub data: PathBuf,
}

impl Folders {
    pub fn current() -> Result<Self> {
        let missing = || t!("prefs.problem.no_directory");
        Ok(Self {
            config: dirs::config_dir().ok_or_else(missing)?,
            state: dirs::state_dir().ok_or_else(missing)?,
            data: dirs::data_dir().ok_or_else(missing)?,
        })
    }
}

fn flat(name: &str) -> bool {
    !name.is_empty()
        && name.len() < 200
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && !name.starts_with('.')
}

fn destination(name: &str, folders: &Folders) -> Option<PathBuf> {
    match name {
        "catalogue.json" => Some(folders.state.join(name)),
        "settings.json" => Some(folders.config.join(name)),
        "stock.json" => Some(folders.state.join(name)),
        _ => {
            let (dir, file) = name.split_once('/')?;
            if !flat(file) {
                return None;
            }
            match dir {
                "assets" if file.ends_with(".json") || file.ends_with(".peelwell") => {
                    Some(folders.data.join(dir).join(file))
                }
                "media-profiles" if file.ends_with(".json") => {
                    Some(folders.config.join(dir).join(file))
                }
                _ => None,
            }
        }
    }
}

fn optional_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE => {
            let data = dirs::read_bounded(
                dirs::open_regular(path)?,
                MAX_FILE as usize,
                t!("backup.limit"),
            )?;
            Ok(Some(data))
        }
        Ok(_) => Err(format!("{}: {}", path.display(), t!("backup.invalid")).into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn locks(f: &Folders) -> Result<Vec<fs::File>> {
    fs::create_dir_all(&f.state)?;
    Ok(vec![
        crate::settings::lock(&f.config)?,
        super::store::catalogue_lock(&f.state)?,
        peelwell::stock::Stock::lock(&f.state.join("stock.json"))?,
        peelwell::assets::Library::lock_folder(&f.data.join("assets"))?,
    ])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BackupAccess {
    Window,
    ConfinedWorkspace,
}

pub fn save(path: &Path, f: &Folders) -> Result<()> {
    save_archive(path, f, BackupAccess::Window)
}

pub fn save_new(path: &Path, f: &Folders) -> Result<()> {
    save_archive(path, f, BackupAccess::ConfinedWorkspace)
}

fn save_archive(path: &Path, f: &Folders, access: BackupAccess) -> Result<()> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        return Err(t!("backup.invalid").into());
    }
    let _locks = locks(f)?;
    let mut cat = read_catalogue(&f.state)?;
    let mut files = Vec::new();
    let mut settings =
        crate::settings::read_backup(&f.config.join("settings.json"))?.unwrap_or_default();
    let last_path = settings.last_design.take();
    let last = cat
        .designs
        .iter()
        .position(|r| Some(&r.path) == last_path.as_ref());
    for (i, r) in cat.designs.iter_mut().enumerate() {
        let logical = format!("designs/{i}.peelwell");
        if access == BackupAccess::ConfinedWorkspace {
            crate::agent::check_workspace_path(&r.path)?;
        }
        let path = r.path.canonicalize().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                crate::diag!("backup.missing_design", path = r.path.display())
            } else {
                format!("{}: {e}", r.path.display())
            }
        })?;
        files.push((logical.clone(), path));
        r.path = logical.into();
    }

    for (dir, base) in [("assets", &f.data), ("media-profiles", &f.config)] {
        let folder = base.join(dir);
        if !folder.try_exists()? {
            continue;
        }
        for entry in fs::read_dir(folder)? {
            let e = entry?;
            let name = format!("{dir}/{}", e.file_name().to_string_lossy());
            if destination(&name, f).is_some() {
                files.push((name, e.path()));
            }
        }
    }
    if files.len() + 4 > MAX_FILES {
        return Err(t!("backup.limit").into());
    }
    let stage = tempfile::tempdir()?;
    let write_zip = |out: &mut fs::File| -> Result<()> {
        let mut zip = ZipWriter::new(out);
        let mut names = Vec::new();
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("peelwell-backup", opt)?;
        zip.write_all(b"1")?;
        let catalogue = serde_json::to_vec(&cat)?;
        zip.start_file("catalogue.json", opt)?;
        zip.write_all(&catalogue)?;
        settings.last_design = last.map(|i| PathBuf::from(format!("designs/{i}.peelwell")));
        let prefs = serde_json::to_vec(&settings)?;
        zip.start_file("settings.json", opt)?;
        zip.write_all(&prefs)?;
        let stock = peelwell::stock::Stock::read(&f.state.join("stock.json"))?;
        let inventory = serde_json::to_vec(&stock)?;
        zip.start_file("stock.json", opt)?;
        zip.write_all(&inventory)?;
        let mut size = (catalogue.len() + prefs.len() + inventory.len() + 1) as u64;
        for (name, local) in files {
            let bytes = if valid_design_entry(&name) {
                Project::backup_bytes(&local)?
            } else {
                optional_bytes(&local)?
                    .ok_or_else(|| format!("{}: {}", local.display(), t!("backup.invalid")))?
            };
            size += bytes.len() as u64;
            if size > MAX_TOTAL {
                return Err(t!("backup.limit").into());
            }
            let staged = stage.path().join(&name);
            fs::create_dir_all(staged.parent().ok_or(t!("backup.invalid"))?)?;
            fs::write(&staged, &bytes)?;
            if let Some(i) = name
                .strip_prefix("designs/")
                .and_then(|n| n.strip_suffix(".peelwell"))
                .and_then(|n| n.parse::<usize>().ok())
            {
                let doc =
                    Project::load(&staged).map_err(|e| format!("{}: {e}", local.display()))?;
                if doc
                    .identity
                    .as_ref()
                    .is_some_and(|id| id.id != cat.designs[i].id)
                {
                    return Err(format!("{}: {}", local.display(), t!("backup.changed")).into());
                }
            }
            names.push(name.clone());
            zip.start_file(name, opt)?;
            zip.write_all(&bytes)?;
        }
        zip.finish()?;
        validate_files(stage.path(), &names)?;
        Ok(())
    };
    let writer = |out: &mut fs::File| write_zip(out).map_err(|e| io::Error::other(e.to_string()));
    if access == BackupAccess::ConfinedWorkspace {
        crate::agent::check_workspace_path(path)?;
        dirs::atomic_create_new(path, writer)?;
    } else {
        dirs::atomic_export_with(path, writer)?;
    }
    Ok(())
}

fn valid_design_entry(name: &str) -> bool {
    name.strip_prefix("designs/")
        .and_then(|s| s.strip_suffix(".peelwell"))
        .is_some_and(|s| s.parse::<usize>().is_ok_and(|i| i.to_string() == s))
}

fn validate_files(stage: &Path, names: &[String]) -> Result<()> {
    let asset_lib = peelwell::assets::Library::from_dir(Some(stage.join("assets")));
    if names
        .iter()
        .filter(|n| n.starts_with("assets/") && n.ends_with(".json"))
        .count()
        > peelwell::assets::MAX_ASSETS
    {
        return Err(t!("backup.limit").into());
    }
    for asset in asset_lib
        .items
        .iter()
        .filter(|v| v.kind() == peelwell::assets::Kind::Template)
    {
        asset_lib.instantiate(&asset.id)?;
    }
    if !asset_lib.skipped.is_empty() {
        return Err(asset_lib.skipped.join("\n").into());
    }
    for n in names {
        if n.starts_with("media-profiles/") {
            let path = stage.join(n);
            peelwell::profiles::MediaProfile::read_file(&path, fs::File::open(&path)?)?;
        } else if n.ends_with(".peelwell") {
            Project::load(stage.join(n)).map_err(|e| format!("{n}: {e}"))?;
        }
    }
    Ok(())
}

fn extract(path: &Path, stage: &Path, f: &Folders) -> Result<Vec<String>> {
    let mut zip = ZipArchive::new(fs::File::open(path)?).map_err(|e| match e {
        zip::result::ZipError::Io(e) => Box::new(e) as Box<dyn std::error::Error>,
        _ => t!("backup.invalid").into(),
    })?;
    if zip.len() > MAX_FILES {
        return Err(t!("backup.limit").into());
    }
    let mut names = HashSet::new();
    let mut size = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        let n = entry.name()?.into_owned();
        if (n != "peelwell-backup" && !valid_design_entry(&n) && destination(&n, f).is_none())
            || !names.insert(n.clone())
        {
            return Err(t!("backup.invalid").into());
        }
        if entry.size() > MAX_FILE || size + entry.size() > MAX_TOTAL {
            return Err(t!("backup.limit").into());
        }
        let dst = stage.join(n);
        fs::create_dir_all(dst.parent().unwrap())?;
        let expected = entry.size();
        let copied = io::copy(&mut entry.take(expected + 1), &mut fs::File::create(dst)?)?;
        if copied != expected {
            return Err(t!("backup.invalid").into());
        }
        size += copied;
    }
    if !names.contains("peelwell-backup")
        || !names.contains("catalogue.json")
        || fs::read(stage.join("peelwell-backup"))? != b"1"
    {
        return Err(t!("backup.invalid").into());
    }
    Ok(names.into_iter().collect())
}

pub fn restore(path: &Path, f: &Folders) -> Result<()> {
    restore_archive(path, f, BackupAccess::Window)
}

pub fn restore_portable(path: &Path, f: &Folders) -> Result<()> {
    restore_archive(path, f, BackupAccess::ConfinedWorkspace)
}

fn restore_archive(path: &Path, f: &Folders, access: BackupAccess) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let stage = tmp.path();
    let names = extract(path, stage, f)?;
    let mut cat: Catalogue = read_catalogue(stage)?;
    if names.iter().filter(|n| valid_design_entry(n)).count() != cat.designs.len() {
        return Err(t!("backup.invalid").into());
    }
    let mut settings =
        crate::settings::read_backup(&stage.join("settings.json"))?.ok_or(t!("backup.invalid"))?;
    if !names.iter().any(|n| n == "stock.json") {
        return Err(t!("backup.invalid").into());
    }
    peelwell::stock::Stock::read(&stage.join("stock.json"))?;
    let last = settings.last_design.take();
    validate_files(stage, &names)?;
    let _locks = locks(f)?;
    let activity = peelwell::stock::Stock::print_lock(&f.state.join("stock.json"))?;
    activity
        .try_lock()
        .map_err(|_| "Finish printing before restoring a backup.")?;
    let local_settings = crate::settings::read_backup(&f.config.join("settings.json"))?;
    if access == BackupAccess::ConfinedWorkspace {
        // An archive supplied by automation cannot grant access to another directory
        // or enable a hardware setting. Keep this installation's preferences.
        let mut local = local_settings.unwrap_or_default();
        local.labels = std::mem::take(&mut settings.labels);
        local.apply_workspace_preferences(settings);
        settings = local;
    }
    let current = read_catalogue(&f.state)?;
    let mut changes = Vec::new();
    let mut ids = HashSet::new();
    for (i, r) in cat.designs.iter_mut().enumerate() {
        let n = format!("designs/{i}.peelwell");
        if r.path != Path::new(&n) || !ids.insert(r.id.clone()) {
            return Err(t!("backup.invalid").into());
        }
        let src = stage.join(n);
        let doc = Project::load(&src)?;
        if doc.identity.as_ref().is_some_and(|id| id.id != r.id) {
            return Err(t!("backup.invalid").into());
        }
        let local = current
            .designs
            .iter()
            .find(|v| v.id == r.id && v.path.is_file());
        if access == BackupAccess::ConfinedWorkspace
            && let Some(record) = local
        {
            crate::agent::check_workspace_path(&record.path)?;
        }
        let dst = local.map(|v| v.path.clone()).unwrap_or_else(|| {
            f.data.join("restored-designs").join(format!(
                "{}.peelwell",
                blake3::hash(r.id.as_bytes()).to_hex()
            ))
        });
        if dst.try_exists()? {
            if Some(blake3::hash(&Project::backup_bytes(&dst)?)) != doc.saved_digest() {
                return Err(t!("backup.changed").into());
            }
        } else {
            changes.push(Change::create(src, dst.clone()));
        }
        if access == BackupAccess::Window && last.as_ref() == Some(&r.path) {
            settings.last_design = Some(dst.clone());
        }
        r.path = dst;
    }
    dirs::atomic_write(
        &stage.join("settings.json"),
        &serde_json::to_vec(&settings)?,
    )?;
    dirs::atomic_write(&stage.join("catalogue.json"), &serde_json::to_vec(&cat)?)?;
    for n in names.iter().filter(|n| n.as_str() != "catalogue.json") {
        if let Some(dst) = destination(n, f) {
            changes.push(Change::replace(stage.join(n), dst));
        }
    }
    changes.push(Change::replace(
        stage.join("catalogue.json"),
        f.state.join("catalogue.json"),
    ));
    install(stage, changes)
}

struct Change {
    source: PathBuf,
    destination: PathBuf,
    replace: bool,
}

impl Change {
    fn create(source: PathBuf, destination: PathBuf) -> Self {
        Self {
            source,
            destination,
            replace: false,
        }
    }

    fn replace(source: PathBuf, destination: PathBuf) -> Self {
        Self {
            source,
            destination,
            replace: true,
        }
    }
}

fn install(stage: &Path, changes: Vec<Change>) -> Result<()> {
    let mut previous = Vec::new();
    for (i, change) in changes.iter().enumerate() {
        let dst = &change.destination;
        let dir = dst.parent().ok_or(t!("backup.invalid"))?;
        if dir.is_symlink() {
            return Err(t!("backup.invalid").into());
        }
        fs::create_dir_all(dir)?;
        let old = if change.replace {
            optional_bytes(dst)?
        } else {
            None
        };
        let copy = stage.join(format!("previous-{i}"));
        if let Some(bytes) = &old {
            fs::write(&copy, bytes)?
        }
        previous.push(old.map(|_| copy));
    }
    let mut published = Vec::new();
    for (change, old) in changes.iter().zip(&previous) {
        let mut written = None;
        let mut installed = false;
        let action = dirs::atomic_install_with(
            &change.destination,
            old.is_some(),
            |out| {
                io::copy(&mut fs::File::open(&change.source)?, out)?;
                written = Some(out.metadata()?);
                Ok(())
            },
            || installed = true,
        );
        if installed {
            published.push(written.expect("publication follows the completed write"));
        }
        if let Err(error) = action {
            let mut failures = vec![format!("{}: {error}", change.destination.display())];
            for ((change, old), metadata) in changes.iter().zip(&previous).zip(&published).rev() {
                if let Err(recovery) = rollback(change, old.as_deref(), metadata) {
                    failures.push(format!("{}: {recovery}", change.destination.display()));
                }
            }
            return Err(failures.join("\n").into());
        }
    }
    Ok(())
}

fn rollback(change: &Change, old: Option<&Path>, published: &fs::Metadata) -> Result<()> {
    let path = &change.destination;
    // A design can have been opened and saved since it was published. Keep its normal
    // writer lock from the comparison through removal; managed stores are already locked.
    let _design_lock = if change.replace {
        None
    } else {
        let lock = dirs::open_lock(Project::lock_path(path)?)?;
        lock.try_lock()?;
        Some(lock)
    };
    let file = dirs::open_regular(path)?;
    let current = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (current.dev(), current.ino()) != (published.dev(), published.ino()) {
            return Err(crate::diag!("backup.rollback_changed").into());
        }
    }
    if current.len() != published.len() || current.len() > MAX_FILE {
        return Err(crate::diag!("backup.rollback_changed").into());
    }
    let hash = |input: fs::File| -> io::Result<blake3::Hash> {
        let mut hash = blake3::Hasher::new();
        io::copy(&mut input.take(MAX_FILE + 1), &mut hash)?;
        Ok(hash.finalize())
    };
    if hash(file)? != hash(fs::File::open(&change.source)?)? {
        return Err(crate::diag!("backup.rollback_changed").into());
    }
    if let Some(copy) = old {
        dirs::atomic_write_with(path, |out| {
            io::copy(&mut fs::File::open(copy)?, out).map(drop)
        })?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Library, Link};
    fn folders(dir: &Path) -> Folders {
        Folders {
            config: dir.join("preferences"),
            data: dir.join("data"),
            state: dir.join("state"),
        }
    }

    #[test]
    fn restores_portable_designs_and_retains_newer_local_counts() {
        let temp = tempfile::tempdir().unwrap();
        let from = folders(&temp.path().join("original"));
        let dest = folders(&temp.path().join("restored"));
        let path = temp.path().join("labels.peelwell");
        let mut project = Project::demo();
        let proof = project.approve(0).unwrap();
        project.save(&path).unwrap();
        let mut lib = Library::from_dir(Some(from.state.clone()));
        assert!(matches!(
            lib.link(&path, &project, None, None),
            Link::Linked { .. }
        ));
        fs::create_dir_all(&from.config).unwrap();
        fs::write(
            from.config.join("settings.json"),
            br#"{"version":1,"appearance":"dark"}"#,
        )
        .unwrap();
        fs::write(
            from.state.join("stock.json"),
            serde_json::to_vec(&peelwell::stock::Stock::default()).unwrap(),
        )
        .unwrap();
        let zip = temp.path().join("business.zip");
        save(&zip, &from).unwrap();
        fs::create_dir_all(&dest.config).unwrap();
        let preferences = dest.config.join("settings.json");
        for protected in [
            br#"{"version":250}"#.as_slice(),
            br#"{"appearance":"future-theme"}"#,
        ] {
            fs::write(&preferences, protected).unwrap();
            assert!(restore(&zip, &dest).is_err());
            assert_eq!(fs::read(&preferences).unwrap(), protected);
        }
        fs::remove_file(preferences).unwrap();
        restore(&zip, &dest).unwrap();
        let cat = read_catalogue(&dest.state).unwrap();
        assert_eq!(cat.designs.len(), 1);
        let restored = &cat.designs[0].path;
        assert!(restored.starts_with(&dest.data));
        assert_eq!(fs::read(&path).unwrap(), fs::read(restored).unwrap());
        let mut updated = Project::load(restored).unwrap();
        updated
            .reserve_segment(proof, 1, None, Default::default())
            .unwrap();
        updated.save(restored).unwrap();
        let changed = fs::read(restored).unwrap();
        assert!(restore(&zip, &dest).is_err());
        assert_eq!(fs::read(restored).unwrap(), changed);
        assert_eq!(
            fs::read(from.state.join("stock.json")).unwrap(),
            fs::read(dest.state.join("stock.json")).unwrap()
        );
    }

    #[test]
    fn rollback_keeps_a_new_design_changed_after_publication() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("staged");
        let target = dir.path().join("restored.peelwell");
        fs::write(&source, b"archive").unwrap();
        let change = Change::create(source, target.clone());
        fs::write(&target, b"archive").unwrap();
        let published = fs::metadata(&target).unwrap();
        // Preserve the inode and length, as an editor writing in place might.
        fs::write(&target, b"updated").unwrap();
        assert_eq!(
            rollback(&change, None, &published).unwrap_err().to_string(),
            crate::diag!("backup.rollback_changed")
        );
        assert_eq!(fs::read(&target).unwrap(), b"updated");
        #[cfg(unix)]
        {
            // A replacement with identical bytes belongs to its new owner as well.
            dirs::atomic_write(&target, b"archive").unwrap();
            assert_eq!(
                rollback(&change, None, &published).unwrap_err().to_string(),
                crate::diag!("backup.rollback_changed")
            );
            assert_eq!(fs::read(&target).unwrap(), b"archive");
        }
    }

    #[test]
    fn missing_design_identifies_the_source_and_preserves_the_previous_backup() {
        let temp = tempfile::tempdir().unwrap();
        let f = folders(temp.path());
        let source = temp.path().join("stockroom.peelwell");
        let project = Project::demo();
        project.save(&source).unwrap();
        let mut lib = Library::from_dir(Some(f.state.clone()));
        assert!(matches!(
            lib.link(&source, &project, None, None),
            Link::Linked { .. }
        ));
        let archive = temp.path().join("library.zip");
        save(&archive, &f).unwrap();
        let previous = fs::read(&archive).unwrap();
        fs::remove_file(&source).unwrap();
        assert_eq!(
            save(&archive, &f).unwrap_err().to_string(),
            crate::diag!("backup.missing_design", path = source.display())
        );
        assert_eq!(fs::read(&archive).unwrap(), previous);
    }

    #[test]
    fn restore_collision_preserves_the_competing_file_and_rolls_back_earlier_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("staged");
        let first = tmp.path().join("first");
        let collision = tmp.path().join("new.peelwell");
        fs::write(&src, b"archive").unwrap();
        fs::write(&first, b"original").unwrap();
        fs::write(&collision, b"competing").unwrap();
        let changes = vec![
            Change::replace(src.clone(), first.clone()),
            Change::create(src, collision.clone()),
        ];
        let error = install(tmp.path(), changes).unwrap_err();
        assert!(error.to_string().contains(&collision.display().to_string()));
        assert_eq!(fs::read(first).unwrap(), b"original");
        assert_eq!(fs::read(collision).unwrap(), b"competing");
    }

    #[test]
    fn unexpected_archive_entries_leave_the_live_store_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let f = folders(temp.path());
        fs::create_dir_all(&f.config).unwrap();
        fs::write(f.config.join("settings.json"), b"before").unwrap();
        let path = temp.path().join("broken.zip");
        let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
        for (name, bytes) in [
            ("peelwell-backup", "1"),
            ("settings.json", "{}"),
            ("../overwrite", "bad"),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        assert!(restore(&path, &f).is_err());
        assert_eq!(fs::read(f.config.join("settings.json")).unwrap(), b"before");
        assert!(!temp.path().join("overwrite").exists());
    }
}
