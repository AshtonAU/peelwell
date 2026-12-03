use super::*;

fn library(dir: &Path) -> Library {
    Library::from_dir(Some(dir.to_path_buf()))
}

fn project(title: &str, variants: &[&str]) -> Project {
    let mut p = Project::demo();
    p.title = title.into();
    p.variants.truncate(1);
    p.variants[0].name = variants[0].into();
    for v in &variants[1..] {
        p.add_variant((*v).into()).unwrap();
    }
    p
}

fn linked_id(link: Link) -> String {
    match link {
        Link::Linked { id, .. } => id,
        other => panic!("expected a link, got {other:?}"),
    }
}

fn save_and_link(lib: &mut Library, dir: &Path, file: &str, p: &Project) -> String {
    let path = dir.join(file);
    p.save(&path).unwrap();
    linked_id(lib.link(&path, p, None, None))
}

#[test]
fn a_design_remembers_its_printer_model_across_restart() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let mut p = project("Cable tags", &["HDMI"]);
    p.master
        .retarget(&peelwell::printers::named("D11").unwrap())
        .unwrap();
    let id = save_and_link(&mut lib, files.path(), "tags.peelwell", &p);
    let lib = library(state.path());
    assert_eq!(lib.record(&id).unwrap().printer.as_deref(), Some("D11"));
}

#[test]
fn concurrent_windows_keep_every_update() {
    let dir = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for n in 0..8 {
            let dir = dir.path();
            scope.spawn(move || {
                update(dir, |c| {
                    c.projects.push(Group {
                        id: new_id(),
                        name: format!("Project {n}"),
                        customer: None,
                        pinned: false,
                        collapsed: false,
                        created: 0,
                    });
                    Ok(((), true))
                })
                .unwrap()
                .1
                .unwrap();
            });
        }
    });
    assert_eq!(read_catalogue(dir.path()).unwrap().projects.len(), 8);
}

#[test]
fn two_ordinary_projects_store_designs_and_variants_across_restart() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let group = lib.create_group("Corner Bakery").unwrap();
    let mut p = project("Vial labels", &["Elderflower", "Lemon curd"]);
    p.variants[0].detail = "5 mg".into();
    p.identity = Some(peelwell::Identity::new(None));
    let vials = save_and_link(&mut lib, files.path(), "vials.peelwell", &p);
    lib.move_design(&vials, Some(&group)).unwrap();
    let boxes = save_and_link(
        &mut lib,
        files.path(),
        "boxes.peelwell",
        &project("Box labels", &["Retail"]),
    );
    lib.move_design(&boxes, Some(&group)).unwrap();
    save_and_link(
        &mut lib,
        files.path(),
        "walk-in.peelwell",
        &project("Walk-in shelf tags", &["Oak"]),
    );

    let lib = library(state.path());
    let g = lib.group(&group).unwrap();
    assert!(g.customer.is_none());
    assert_eq!(lib.designs(Some(&group)).len(), 2);
    assert_eq!(lib.unfiled_count(), 1);
    let find = |query: &str| -> Vec<String> {
        let mut t: Vec<String> = lib
            .designs
            .iter()
            .filter(|r| lib.matches(r, query))
            .map(|r| r.title.clone())
            .collect();
        t.sort();
        t
    };
    assert_eq!(find("corner bakery"), ["Box labels", "Vial labels"]);
    assert_eq!(find("lemon curd"), ["Vial labels"]);
    assert_eq!(find("5 mg"), ["Vial labels"]);
    assert_eq!(find("walk-in"), ["Walk-in shelf tags"]);
}

#[test]
fn older_designs_stay_after_more_than_48_others() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let oldest_id = save_and_link(
        &mut lib,
        files.path(),
        "oldest.peelwell",
        &project("Oldest order", &["First"]),
    );
    update(state.path(), |c| {
        c.designs[0].last_used = now() - 86_400;
        Ok(((), true))
    })
    .unwrap()
    .1
    .unwrap();
    for n in 0..60 {
        let q = project(&format!("Order {n}"), &["Row"]);
        save_and_link(&mut lib, files.path(), &format!("order-{n}.peelwell"), &q);
    }
    let lib = library(state.path());
    assert_eq!(lib.designs.len(), 61);
    assert!(lib.recent().all(|r| r.id != oldest_id));
    assert!(
        lib.designs
            .iter()
            .any(|r| r.id == oldest_id && lib.matches(r, "oldest"))
    );
}

#[test]
fn moved_file_keeps_its_project_pin_and_artwork() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let group = lib.create_group("Corner Bakery").unwrap();
    let old = files.path().join("old.peelwell");
    let new = files.path().join("moved").join("new.peelwell");
    fs::create_dir_all(new.parent().unwrap()).unwrap();
    let mut p = Project::demo();
    p.identity = Some(peelwell::Identity::new(None));
    p.approve(0).unwrap();
    p.save(&old).unwrap();
    let id = linked_id(lib.link(&old, &p, None, None));
    lib.move_design(&id, Some(&group)).unwrap();
    lib.pin(&id, true).unwrap();
    assert_eq!(lib.record(&id).unwrap().proofs, 1);
    fs::rename(&old, &new).unwrap();
    lib.refresh();
    lib.unavailable = lib.availability.take().unwrap().recv().unwrap();
    assert!(lib.unavailable.contains(&id));

    let reopened = Project::load(&new).unwrap();
    assert_eq!(
        lib.link(&new, &reopened, None, None),
        Link::Linked {
            id: id.clone(),
            moved_from: Some(canonical(files.path()).join("old.peelwell"))
        }
    );
    let mut lib = library(state.path());
    assert_eq!(lib.designs.len(), 1);
    let r = &lib.designs[0];
    assert_eq!(r.path, canonical(&new));
    assert!(r.pinned && r.group.as_deref() == Some(group.as_str()));
    lib.unavailable = lib.availability.take().unwrap().recv().unwrap();
    assert!(lib.unavailable.is_empty());
    assert!(lib.preview(&id).is_some());
}

#[test]
fn located_older_file_keeps_its_slot() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let group = lib.create_group("Corner Store").unwrap();
    let old = files.path().join("legacy.peelwell");
    let p = Project::demo();
    p.save(&old).unwrap();
    let id = linked_id(lib.link(&old, &p, None, None));
    lib.move_design(&id, Some(&group)).unwrap();
    let new = files.path().join("found.peelwell");
    fs::rename(&old, &new).unwrap();
    let reopened = Project::load(&new).unwrap();
    assert!(reopened.identity.is_none());
    assert_eq!(linked_id(lib.link(&new, &reopened, Some(&id), None)), id);
    assert_eq!(lib.designs.len(), 1);
    assert_eq!(lib.designs[0].group.as_deref(), Some(group.as_str()));
}

#[test]
fn operating_system_copy_needs_a_decision() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let original = files.path().join("a.peelwell");
    let copy = files.path().join("b.peelwell");
    let mut p = Project::demo();
    p.identity = Some(peelwell::Identity::new(None));
    p.save(&original).unwrap();
    lib.link(&original, &p, None, None);
    fs::copy(&original, &copy).unwrap();
    let opened = Project::load(&copy).unwrap();
    assert!(matches!(
        lib.link(&copy, &opened, None, None),
        Link::Conflict { .. }
    ));
    assert_eq!(lib.designs.len(), 1);
    assert_eq!(lib.designs[0].path, canonical(&original));

    let mut registered = opened.clone();
    registered.identity = Some(peelwell::Identity::new(Some(
        p.identity.as_ref().unwrap().id.clone(),
    )));
    registered.save(&copy).unwrap();
    let copy_id = linked_id(lib.link(&copy, &registered, None, None));
    assert_eq!(lib.designs.len(), 2);
    assert_eq!(
        lib.record(&copy_id).unwrap().source,
        p.identity.as_ref().map(|i| i.id.clone())
    );
}

#[test]
fn version_2_customers_become_projects_by_identity() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    // Two different customers who share a display name, each with their own design, and
    // a customer with no designs.
    let make = |file: &str, title: &str| {
        let path = files.path().join(file);
        project(title, &["Row"]).save(&path).unwrap();
        path
    };
    let a = make("a.peelwell", "Vials for A");
    let b = make("b.peelwell", "Vials for B");
    let c = make("c.peelwell", "Walk-in");
    let record = |id: &str, path: &Path, customer: Option<&str>| {
        serde_json::json!({
            "id": id, "path": path, "title": "t", "width_mm": 40.0, "height_mm": 20.0,
            "variant_count": 1, "last_used": 1, "pinned": id == "r1",
            "customer": customer
        })
    };
    let v2 = serde_json::json!({
        "version": 2,
        "projects": [
            record("r1", &a, Some("c1")),
            record("r2", &b, Some("c2")),
            record("r3", &c, None)
        ],
        "customers": [
            {"id": "c1", "name": "Corner Bakery", "email": "a@example.test", "created": 1},
            {"id": "c2", "name": "Corner Bakery", "email": "b@example.test", "created": 2},
            {"id": "c3", "name": "Quiet customer", "created": 3}
        ]
    });
    let bytes = serde_json::to_vec(&v2).unwrap();
    fs::write(state.path().join("catalogue.json"), &bytes).unwrap();

    let lib = library(state.path());
    assert!(lib.warning.is_none(), "{:?}", lib.warning);
    assert_eq!(lib.projects.len(), 3);
    let group_of = |rid: &str| lib.group_of(lib.record(rid).unwrap()).unwrap().clone();
    let (ga, gb) = (group_of("r1"), group_of("r2"));
    assert_ne!(ga.id, gb.id, "same display name, different projects");
    assert_eq!(ga.name, gb.name);
    assert_eq!(ga.customer.as_deref(), Some("c1"));
    assert_eq!(gb.customer.as_deref(), Some("c2"));
    assert!(lib.record("r3").unwrap().group.is_none());
    assert!(lib.record("r1").unwrap().pinned);
    assert_eq!(lib.group_hint(&ga).as_deref(), Some("t · 1 design"));
    // The earlier customer records stay on disk exactly, though nothing shows them.
    let on_disk: serde_json::Value =
        serde_json::from_slice(&fs::read(state.path().join("catalogue.json")).unwrap()).unwrap();
    assert_eq!(on_disk["customers"], v2["customers"]);
    assert_eq!(
        fs::read(state.path().join("catalogue.v2.json")).unwrap(),
        bytes
    );

    // A second start migrates nothing further.
    let again = library(state.path());
    assert_eq!(again.projects.len(), 3);
    assert_eq!(
        read_catalogue(state.path()).unwrap().version,
        CATALOGUE_VERSION
    );
}

#[test]
fn legacy_customer_links_survive_project_edits() {
    let state = tempfile::tempdir().unwrap();
    let v2 = serde_json::json!({
        "version": 2,
        "projects": [],
        "customers": [
            {"id": "c1", "name": "Pantry", "email": "kept@example.test", "notes": "n", "created": 1}
        ]
    });
    fs::write(
        state.path().join("catalogue.json"),
        serde_json::to_vec(&v2).unwrap(),
    )
    .unwrap();
    let mut lib = library(state.path());
    let id = lib.projects[0].id.clone();
    lib.rename_group(&id, "Pantry shelves").unwrap();
    lib.pin_group(&id, true).unwrap();
    lib.create_group("Warehouse").unwrap();
    assert!(lib.group_matches(lib.group(&id).unwrap(), "shelves"));
    assert!(
        !lib.group_matches(lib.group(&id).unwrap(), "kept@example"),
        "no customer search"
    );
    let on_disk: serde_json::Value =
        serde_json::from_slice(&fs::read(state.path().join("catalogue.json")).unwrap()).unwrap();
    assert_eq!(on_disk["customers"], v2["customers"]);
    let group = on_disk["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == id.as_str())
        .unwrap();
    assert_eq!(group["customer"], "c1", "the earlier link is preserved");
    assert!(lib.create_group("   ").is_err());
}

#[test]
fn pin_and_rename_persist_while_collapse_stays_in_memory() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let old = lib.create_group("Older").unwrap();
    let busy = lib.create_group("Busy").unwrap();
    let id = save_and_link(&mut lib, files.path(), "x.peelwell", &Project::demo());
    lib.move_design(&id, Some(&busy)).unwrap();
    assert_eq!(lib.projects[0].id, busy, "latest activity first");
    lib.pin_group(&old, true).unwrap();
    lib.rename_group(&old, "Renamed").unwrap();
    let before = fs::read(state.path().join("catalogue.json")).unwrap();
    lib.set_collapsed(&busy, true).unwrap();
    assert_eq!(
        before,
        fs::read(state.path().join("catalogue.json")).unwrap()
    );
    lib.refresh();
    assert!(lib.group(&busy).unwrap().collapsed);
    lib.delete_group(&busy).unwrap();
    assert!(lib.record(&id).unwrap().group.is_none());
    let lib = library(state.path());
    assert_eq!(lib.projects[0].id, old);
    assert_eq!(lib.projects[0].name, "Renamed");
    assert!(lib.projects[0].pinned);
    assert!(files.path().join("x.peelwell").is_file());
}

#[test]
fn earlier_library_is_imported_once_and_never_rewritten() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("from-older-build.peelwell");
    let p = project("Older build order", &["Sandstone", "Basalt"]);
    p.save(&path).unwrap();
    let legacy = serde_json::json!({
        "version": 1,
        "entries": [{
            "path": path, "title": "Older build order", "width_mm": 40.0,
            "height_mm": 20.0, "variants": 2, "last_used": 5, "pinned": true
        }]
    });
    let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
    fs::write(state.path().join("library.json"), &legacy_bytes).unwrap();
    let mut lib = library(state.path());
    assert_eq!(lib.designs.len(), 1);
    assert!(lib.designs[0].pinned);
    assert!(lib.matches(&lib.designs[0], "basalt"));
    let id = lib.designs[0].id.clone();
    lib.remove(&id).unwrap();
    let lib = library(state.path());
    assert!(lib.designs.is_empty(), "a removed entry must not return");
    assert_eq!(
        fs::read(state.path().join("library.json")).unwrap(),
        legacy_bytes
    );
}

#[test]
fn corrupt_catalogue_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalogue.json");
    fs::write(&path, b"partial write").unwrap();
    let mut lib = library(dir.path());
    assert!(lib.warning.is_some());
    assert!(lib.create_group("Anyone").is_err());
    assert_eq!(fs::read(&path).unwrap(), b"partial write");
    assert!(lib.can_rebuild);
    lib.rebuild_catalogue();
    assert!(lib.warning.is_none());
    let backup = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("catalogue-unreadable-")
        })
        .unwrap();
    assert_eq!(fs::read(backup.path()).unwrap(), b"partial write");
    assert!(lib.create_group("New project").is_ok());
}

#[cfg(unix)]
#[test]
fn paths_with_undecodable_bytes_round_trip() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let mut r = Record::new(
        new_id(),
        PathBuf::from(OsString::from_vec(b"/tmp/\xff.peelwell".to_vec())),
        &Project::demo(),
    );
    r.preview = None;
    let data = serde_json::to_vec(&r).unwrap();
    let recovered: Record = serde_json::from_slice(&data).unwrap();
    assert_eq!(r.path, recovered.path);
}

#[test]
fn undo_leaves_a_later_move_in_another_window_intact() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut first = library(state.path());
    let design = save_and_link(&mut first, files.path(), "label.peelwell", &Project::demo());
    let pantry = first.create_group("Pantry").unwrap();
    let workshop = first.create_group("Workshop").unwrap();
    let change = first.move_design(&design, Some(&pantry)).unwrap().unwrap();
    let mut second = library(state.path());
    second.move_design(&design, Some(&workshop)).unwrap();
    assert!(first.undo_filing(&change).is_err());
    assert_eq!(
        library(state.path())
            .record(&design)
            .unwrap()
            .group
            .as_deref(),
        Some(workshop.as_str())
    );
}

#[test]
fn damaged_row_keeps_other_rows_editable_and_the_original_recoverable() {
    let state = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let mut lib = library(state.path());
    let id = save_and_link(&mut lib, files.path(), "valid.peelwell", &Project::demo());
    let path = state.path().join("catalogue.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    json["projects"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"invalid":true}));
    let damaged = serde_json::to_vec(&json).unwrap();
    fs::write(&path, &damaged).unwrap();
    lib.refresh();
    assert!(lib.warning.is_some());
    lib.pin(&id, true).unwrap();
    assert!(lib.record(&id).unwrap().pinned);
    let backup = "catalogue-skipped.json";
    assert_eq!(fs::read(state.path().join(backup)).unwrap(), damaged);
}
