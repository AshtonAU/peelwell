//! Bringing older catalogues forward: the first library index and customer-era records become
//! ordinary projects, matched by identity and never merged by name.

use super::*;

/// Version 2 assigned designs straight to customers. Each customer becomes a project of the
/// same name linked to that customer record, by identity, so customers who share a display
/// name stay separate. A copy of the version 2 file is kept beside it.
pub(super) fn migrate_groups(catalogue: &mut Catalogue, dir: &Path) -> io::Result<bool> {
    if catalogue.version >= CATALOGUE_VERSION {
        return Ok(false);
    }
    let original = dir.join("catalogue.json");
    let backup = dir.join("catalogue.v2.json");
    if original.is_file() && !backup.exists() {
        peelwell::dirs::atomic_create_new(&backup, |out| {
            io::copy(&mut File::open(&original)?, out).map(|_| ())
        })?;
    }
    for customer in &catalogue.customers {
        let id = new_id();
        for record in &mut catalogue.designs {
            if record.customer.as_deref() == Some(customer.id.as_str()) {
                record.group = Some(id.clone());
            }
        }
        catalogue.projects.push(Group {
            id,
            name: customer.name.clone(),
            customer: Some(customer.id.clone()),
            pinned: false,
            collapsed: false,
            created: customer.created,
        });
    }
    for record in &mut catalogue.designs {
        record.customer = None;
        // Version 2 kept no production totals. Read them once from reachable files; the
        // files themselves aren't changed.
        if let Ok(project) = Project::load(&record.path) {
            record.count_production(&project);
        }
    }
    catalogue.version = CATALOGUE_VERSION;
    Ok(true)
}

/// Adds projects an earlier build listed in `library.json`. Returns whether anything changed.
pub(super) fn merge_legacy(catalogue: &mut Catalogue, dir: &Path) -> io::Result<bool> {
    let Some(data) = read_bounded(&dir.join("library.json"), LEGACY_SIZE_LIMIT)? else {
        return Ok(false);
    };
    let digest = blake3::hash(&data).to_hex().to_string();
    if catalogue.legacy_digest.as_deref() == Some(digest.as_str())
        || catalogue.rejected_legacy_digest.as_deref() == Some(digest.as_str())
    {
        return Ok(false);
    }
    let index = match serde_json::from_slice::<LegacyIndex>(&data) {
        Ok(index) if index.version == 1 => index,
        result => {
            let reason = result
                .err()
                .map_or_else(|| t!("catalogue.unsupported").into(), |e| e.to_string());
            catalogue.warning = Some(t!("catalogue.update_failed", error = reason));
            catalogue.rejected_legacy_digest = Some(digest);
            return Ok(true);
        }
    };
    catalogue.rejected_legacy_digest = None;
    let first = catalogue.legacy_digest.is_none();
    for entry in index.entries {
        if let Some(record) = catalogue.designs.iter_mut().find(|r| r.path == entry.path) {
            record.last_used = record.last_used.max(entry.last_used);
            if first {
                record.pinned |= entry.pinned;
            }
            continue;
        }
        // Read the file where possible: it may already carry an identity, and its variant
        // names make it searchable.
        let project = Project::load(&entry.path).ok();
        let embedded = project
            .as_ref()
            .and_then(|p| p.identity.as_ref())
            .map(|i| i.id.clone())
            .filter(|id| !catalogue.designs.iter().any(|r| &r.id == id));
        let mut record = match &project {
            Some(project) => {
                Record::new(embedded.unwrap_or_else(new_id), entry.path.clone(), project)
            }
            None => Record {
                job: None,
                id: new_id(),
                path: entry.path.clone(),
                title: entry.title.clone(),
                width_mm: entry.width_mm,
                height_mm: entry.height_mm,
                variants: Vec::new(),
                variant_count: entry.variants,
                last_used: 0,
                pinned: false,
                group: None,
                customer: None,
                source: None,
                proofs: 0,
                ordered: 0,
                printed: 0,
                unconfirmed: 0,
                printer: None,
                preview: entry.preview.clone(),
            },
        };
        record.last_used = entry.last_used;
        record.pinned =
            entry.pinned && catalogue.designs.iter().filter(|r| r.pinned).count() < MAX_PINS;
        if catalogue.designs.len() < MAX_DESIGNS {
            catalogue.designs.push(record);
        }
    }
    catalogue.legacy_digest = Some(digest);
    Ok(true)
}
