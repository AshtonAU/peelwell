//! The catalogue file: reading it within size limits, writing it atomically, and every update
//! merged under a lock shared by all Peelwell windows.

use super::*;

pub(super) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

pub fn read_bounded(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if file.metadata()?.len() > limit {
        return Err(invalid(t!("catalogue.too_large")));
    }
    let limit = usize::try_from(limit).map_err(|_| invalid(t!("catalogue.too_large")))?;
    peelwell::dirs::read_bounded(file, limit, t!("catalogue.too_large")).map(Some)
}

pub(super) fn read_catalogue(dir: &Path) -> io::Result<Catalogue> {
    let Some(data) = read_bounded(&dir.join("catalogue.json"), CATALOGUE_SIZE_LIMIT)? else {
        return Ok(Catalogue::default());
    };
    let catalogue: Catalogue = match serde_json::from_slice::<Catalogue>(&data) {
        Ok(catalogue) if catalogue.designs.iter().all(valid_preview) => catalogue,
        _ => recover_records(dir, &data)?,
    };
    if !(2..=CATALOGUE_VERSION).contains(&catalogue.version)
        || catalogue.designs.len() > MAX_DESIGNS
        || catalogue.customers.len() > MAX_CUSTOMERS
        || catalogue.projects.len() > MAX_PROJECTS
    {
        return Err(invalid(t!("catalogue.unsupported")));
    }
    Ok(catalogue)
}

fn valid_preview(row: &Record) -> bool {
    row.preview.as_ref().is_none_or(|p| {
        p.mask.width <= MAX_THUMB_W && p.mask.height <= MAX_THUMB_H && p.mask.validate().is_ok()
    })
}

/// Preserve the complete original before dropping a single row. An invalid container
/// or unknown version still prevents all writes.
fn recover_records(dir: &Path, data: &[u8]) -> io::Result<Catalogue> {
    let mut document: serde_json::Value = serde_json::from_slice(data)?;
    let mut skipped = 0;
    for (field, limit) in [
        ("projects", MAX_DESIGNS),
        ("groups", MAX_PROJECTS),
        ("customers", MAX_CUSTOMERS),
    ] {
        if let Some(value) = document.get_mut(field) {
            let rows = value
                .as_array_mut()
                .ok_or_else(|| invalid(t!("catalogue.unsupported")))?;
            if rows.len() > limit {
                return Err(invalid(t!("catalogue.unsupported")));
            }
            rows.retain(|v| {
                let valid = match field {
                    "projects" => {
                        serde_json::from_value::<Record>(v.clone()).is_ok_and(|r| valid_preview(&r))
                    }
                    "groups" => serde_json::from_value::<Group>(v.clone()).is_ok(),
                    _ => serde_json::from_value::<Customer>(v.clone()).is_ok(),
                };
                if !valid {
                    skipped += 1;
                }
                valid
            });
        }
    }
    let mut catalogue: Catalogue = serde_json::from_value(document)?;
    if !(2..=CATALOGUE_VERSION).contains(&catalogue.version) || skipped == 0 {
        return Err(invalid(t!("catalogue.unsupported")));
    }
    let mut name = "catalogue-skipped.json".to_string();
    for n in 2u32.. {
        match peelwell::dirs::atomic_create_new(&dir.join(&name), |file| {
            std::io::Write::write_all(file, data)
        }) {
            Ok(()) => break,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                name = format!("catalogue-skipped-{n}.json")
            }
            Err(e) => return Err(e),
        }
    }
    catalogue.warning = Some(tn!("catalogue.skipped", skipped, file = name));
    Ok(catalogue)
}

pub fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(super) fn write_catalogue(dir: &Path, catalogue: &Catalogue) -> io::Result<()> {
    if let Some(previous) = read_bounded(&dir.join("catalogue.json"), CATALOGUE_SIZE_LIMIT)? {
        peelwell::dirs::atomic_write(&dir.join("catalogue.previous.json"), &previous)?;
    }
    peelwell::dirs::atomic_write_with(&dir.join("catalogue.json"), |file| {
        serde_json::to_writer(&mut *file, catalogue).map_err(io::Error::other)?;
        if file.metadata()?.len() > CATALOGUE_SIZE_LIMIT {
            return Err(invalid(t!("catalogue.too_large")));
        }
        Ok(())
    })
}

pub(super) fn catalogue_lock(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let lock = peelwell::dirs::open_lock(dir.join("library.lock"))?;
    lock.lock()?;
    Ok(lock)
}

pub(super) fn rebuild(dir: &Path) -> io::Result<()> {
    let _guard = catalogue_lock(dir)?;
    let original = dir.join("catalogue.json");
    let Some(bytes) = read_bounded(&original, CATALOGUE_SIZE_LIMIT)? else {
        return Ok(());
    };
    // A different window may have fixed the file. A newer schema remains protected.
    if serde_json::from_slice::<serde_json::Value>(&bytes).is_ok() {
        return Err(invalid(t!("catalogue.unsupported")));
    }
    let catalogue = match read_bounded(&dir.join("catalogue.previous.json"), CATALOGUE_SIZE_LIMIT)?
    {
        Some(data) => serde_json::from_slice::<Catalogue>(&data)?,
        None => Catalogue::default(),
    };
    if !(2..=CATALOGUE_VERSION).contains(&catalogue.version)
        || catalogue.designs.len() > MAX_DESIGNS
        || catalogue.customers.len() > MAX_CUSTOMERS
        || catalogue.projects.len() > MAX_PROJECTS
    {
        return Err(invalid(t!("catalogue.unsupported")));
    }
    let backup = dir.join(format!("catalogue-unreadable-{}.json", peelwell::new_id()));
    peelwell::dirs::atomic_create_new(&backup, |file| std::io::Write::write_all(file, &bytes))?;
    // Leave the prior good backup untouched.
    peelwell::dirs::atomic_write_with(&original, |file| {
        serde_json::to_writer(file, &catalogue).map_err(io::Error::other)
    })
}

/// Reads, merges and optionally changes the catalogue under the cross-window lock. A
/// catalogue that can't be read is never overwritten.
pub(super) fn update<T>(
    dir: &Path,
    change: impl FnOnce(&mut Catalogue) -> Result<(T, bool), String>,
) -> io::Result<(Catalogue, Result<T, String>)> {
    let _guard = catalogue_lock(dir)?;
    let mut catalogue = read_catalogue(dir)?;
    let migrated = migrate_groups(&mut catalogue, dir)?;
    let mut changed = migrated
        | catalogue.warning.is_some()
        | match merge_legacy(&mut catalogue, dir) {
            Ok(changed) => changed,
            Err(e) => {
                catalogue.warning = Some(t!("catalogue.update_failed", error = e));
                false
            }
        };
    let result = match change(&mut catalogue) {
        Ok((value, wrote)) => {
            changed |= wrote;
            Ok(value)
        }
        Err(e) => Err(e),
    };
    if catalogue.designs.len() > MAX_DESIGNS {
        return Err(invalid(&tn!("catalogue.limit.designs", MAX_DESIGNS)));
    }
    if changed {
        write_catalogue(dir, &catalogue)?;
    }
    Ok((catalogue, result))
}

/// After a record moves to `path`, any other record for the same location is a stale entry
/// for the same file. Fold its pin and project into the survivor.
pub(super) fn dedupe_path(catalogue: &mut Catalogue, keep: &str) {
    let Some(path) = catalogue
        .designs
        .iter()
        .find(|r| r.id == keep)
        .map(|r| r.path.clone())
    else {
        return;
    };
    let (mut pinned, mut group) = (false, None);
    catalogue.designs.retain(|r| {
        if r.id != keep && r.path == path {
            pinned |= r.pinned;
            group = group.take().or_else(|| r.group.clone());
            false
        } else {
            true
        }
    });
    if let Some(r) = catalogue.designs.iter_mut().find(|r| r.id == keep) {
        r.pinned |= pinned;
        if r.group.is_none() {
            r.group = group;
        }
    }
}

pub(super) fn link_record(
    catalogue: &mut Catalogue,
    path: PathBuf,
    project: &Project,
    relocate: Option<&str>,
    group: Option<Option<String>>,
) -> Result<(Link, bool), String> {
    let position = |c: &Catalogue, id: &str| c.designs.iter().position(|r| r.id == id);
    let mut moved_from = None;
    let index = match project.identity.as_ref().map(|i| i.id.as_str()) {
        Some(id) => match position(catalogue, id) {
            Some(i) => {
                let held = catalogue.designs[i].path.clone();
                if held != path && held.is_file() && relocate != Some(id) {
                    // A copy registered from this location keeps working before its new
                    // identity has been saved into the file.
                    match catalogue
                        .designs
                        .iter()
                        .position(|r| r.path == path && r.source.as_deref() == Some(id))
                    {
                        Some(j) => j,
                        None => {
                            return Ok((
                                Link::Conflict {
                                    id: id.to_string(),
                                    original: held,
                                },
                                false,
                            ));
                        }
                    }
                } else {
                    if held != path {
                        moved_from = Some(held);
                    }
                    i
                }
            }
            None => {
                // The same catalogue slot now carries an embedded identity: a relocated
                // older file, or one saved at a location the catalogue already knew.
                let slot = relocate
                    .and_then(|r| position(catalogue, r))
                    .or_else(|| catalogue.designs.iter().position(|r| r.path == path));
                match slot {
                    Some(j) => {
                        let previous = &mut catalogue.designs[j];
                        if previous.path != path {
                            moved_from = Some(previous.path.clone());
                        }
                        previous.id = id.to_string();
                        j
                    }
                    None => {
                        if catalogue.designs.len() >= MAX_DESIGNS {
                            return Err(tn!("catalogue.limit.designs", MAX_DESIGNS));
                        }
                        catalogue
                            .designs
                            .push(Record::new(id.to_string(), path.clone(), project));
                        catalogue.designs.len() - 1
                    }
                }
            }
        },
        None => {
            let slot = relocate
                .and_then(|r| position(catalogue, r))
                .or_else(|| catalogue.designs.iter().position(|r| r.path == path));
            match slot {
                Some(j) => {
                    if catalogue.designs[j].path != path {
                        moved_from = Some(catalogue.designs[j].path.clone());
                    }
                    j
                }
                None => {
                    if catalogue.designs.len() >= MAX_DESIGNS {
                        return Err(tn!("catalogue.limit.designs", MAX_DESIGNS));
                    }
                    catalogue
                        .designs
                        .push(Record::new(new_id(), path.clone(), project));
                    catalogue.designs.len() - 1
                }
            }
        }
    };
    let record = &mut catalogue.designs[index];
    record.path = path;
    record.describe(project);
    if let Some(group) = group {
        // A project deleted in another window leaves the design unfiled rather than lost.
        record.group = group.filter(|g| catalogue.projects.iter().any(|x| &x.id == g));
    }
    let record = &catalogue.designs[index];
    let id = record.id.clone();
    dedupe_path(catalogue, &id);
    Ok((Link::Linked { id, moved_from }, true))
}
