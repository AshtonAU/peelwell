use super::*;
use peelwell::agent::DocumentRefusal;
use std::os::unix::fs::PermissionsExt;

struct Window(Child);
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn recover_save_as_and_discard_follow_the_displayed_document() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let source = home.path().join("Labels/bread.peelwell");
    let mut project = peelwell::Project::demo();
    let id = project.approve(0).unwrap();
    project.record_sent(id, 1).unwrap();
    project.record_confirmed(id, 1).unwrap();
    project.save(&source).unwrap();
    let original = std::fs::read(&source).unwrap();
    let dir = common::state_dir(home.path()).join("recovery");
    common::welcome_seen(home.path());
    let edit = home.path().join("edit.json");
    std::fs::write(&edit, r#"[{"t":1,"key":"field-name"},{"t":1.1,"type":"key","name":"a","cmd":true},{"t":1.2,"type":"type","text":"Night bake"},{"t":8,"type":"mark","name":"end"}]"#).unwrap();
    let mut editing = common::command(env!("CARGO_BIN_EXE_peelwell"), home.path())
        .args(["--script"])
        .arg(&edit)
        .arg("--tree")
        .arg(home.path().join("edit-tree.json"))
        .args(["--at", "mark:end", "--scale", "1"])
        .arg(&source)
        .spawn()
        .unwrap();
    assert!(common::wait(&mut editing).unwrap().success());
    let snapshots: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "json"))
        .collect();
    let [recovery] = snapshots.as_slice() else {
        panic!("expected one recovery snapshot")
    };
    let recovered = std::fs::read(recovery).unwrap();
    let script = home.path().join("script.json");
    std::fs::write(&script, r#"[{"t":120,"type":"mark","name":"end"}]"#).unwrap();
    let socket = home.path().join("control.sock");
    let mut window = Window(
        common::command(env!("CARGO_BIN_EXE_peelwell"), home.path())
            .args(["--realtime", "--fps", "20", "--script"])
            .arg(&script)
            .arg("--tree")
            .arg(home.path().join("tree.json"))
            .args(["--at", "mark:end"])
            .arg(&source)
            .current_dir(home.path())
            .env("PEELWELL_HEADLESS_CONTROL", "1")
            .env("PEELWELL_SIMULATED_PRINTER", "ok")
            .spawn()
            .unwrap(),
    );
    common::wait_for_socket(&mut window.0, &socket);
    let status = server.tool_json("app_status", json!({}))["status"].clone();
    assert_eq!(status["recovery_offered"], true);
    let offered = &status["document_revision"];
    assert_eq!(
        server.refusal("discard_recovery", json!({"revision":offered})),
        DocumentRefusal::ConfirmationRequired.message()
    );
    assert_eq!(std::fs::read(recovery).unwrap(), recovered);
    let restored =
        server.tool_json("app_recover_artwork", json!({"revision":offered}))["status"].clone();
    assert_eq!(restored["unsaved"], true);
    assert_eq!(restored["variant_name"], "Night bake");
    assert!(restored["path"].is_null());
    let revision = &restored["document_revision"];
    assert_eq!(
        server.refusal(
            "app_save",
            json!({"revision":offered,"confirm":true,"to":"stale"}),
        ),
        DocumentRefusal::StaleRevision.message()
    );
    assert!(!home.path().join("Labels/stale.peelwell").exists());
    assert_eq!(
        server.refusal("app_save", json!({"revision":revision,"to":"unconfirmed"}),),
        DocumentRefusal::ConfirmationRequired.message()
    );
    assert!(!home.path().join("Labels/unconfirmed.peelwell").exists());
    assert_eq!(
        server.refusal(
            "app_save",
            json!({"revision":revision,"confirm":true,"to":home.path().join("outside")}),
        ),
        DocumentRefusal::OutsideWorkspace.message()
    );
    assert!(!home.path().join("outside.peelwell").exists());
    assert_eq!(
        &server.tool_json("app_status", json!({}))["status"]["document_revision"],
        revision
    );
    assert_eq!(std::fs::read(recovery).unwrap(), recovered);
    let saved = server.tool_json(
        "app_save",
        json!({"revision":revision,"confirm":true,"to":"night"}),
    );
    assert_eq!(saved["status"]["unsaved"], false);
    assert!(!recovery.exists());
    let replica = peelwell::Project::load(home.path().join("Labels/night.peelwell")).unwrap();
    assert!(replica.approvals.is_empty());
    assert_eq!(replica.variants[0].name, "Night bake");
    std::fs::write(recovery, &recovered).unwrap();
    let reopened = server.tool_json("app_open", json!({"path":source}));
    let revision = &reopened["status"]["document_revision"];
    assert_eq!(reopened["status"]["recovery_offered"], true);
    let discarded = server.tool_json(
        "discard_recovery",
        json!({"revision":revision,"confirm":true}),
    );
    assert_eq!(discarded["status"]["recovery_offered"], false);
    assert!(!recovery.exists());
    assert_eq!(std::fs::read(source).unwrap(), original);
}

#[test]
fn discarding_by_path_drops_stale_copies_and_the_open_windows_edits() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let source = home.path().join("Labels/bread.peelwell");
    let other = home.path().join("Labels/rolls.peelwell");
    peelwell::Project::demo().save(&source).unwrap();
    peelwell::Project::demo().save(&other).unwrap();
    let original = std::fs::read(&source).unwrap();
    let dir = common::state_dir(home.path()).join("recovery");
    common::welcome_seen(home.path());
    let snapshots = || -> Vec<std::path::PathBuf> {
        std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().path())
                    .filter(|p| p.extension().is_some_and(|s| s == "json"))
                    .collect()
            })
            .unwrap_or_default()
    };
    // A window edits each design and closes without saving, leaving a recovery copy of each.
    let edit = home.path().join("edit.json");
    std::fs::write(&edit, r#"[{"t":1,"key":"field-name"},{"t":1.1,"type":"key","name":"a","cmd":true},{"t":1.2,"type":"type","text":"Night bake"},{"t":8,"type":"mark","name":"end"}]"#).unwrap();
    for design in [&source, &other] {
        let mut editing = common::command(env!("CARGO_BIN_EXE_peelwell"), home.path())
            .args(["--script"])
            .arg(&edit)
            .arg("--tree")
            .arg(home.path().join("edit-tree.json"))
            .args(["--at", "mark:end", "--scale", "1"])
            .arg(design)
            .spawn()
            .unwrap();
        assert!(common::wait(&mut editing).unwrap().success());
    }
    assert_eq!(snapshots().len(), 2);
    assert_eq!(
        server.refusal("discard_recovery", json!({"path":source})),
        DocumentRefusal::ConfirmationRequired.message()
    );
    let discarded = server.tool_json("discard_recovery", json!({"path":source,"confirm":true}));
    assert_eq!(discarded["window"], false);
    assert_eq!(discarded["discarded"], 1);
    let left = snapshots();
    assert_eq!(left.len(), 1, "only the other design's copy remains");
    assert_eq!(std::fs::read(&source).unwrap(), original);

    // With the design open and edited in a window, the window lets its edits go.
    let script = home.path().join("script.json");
    std::fs::write(&script, r#"[{"t":1,"key":"field-name"},{"t":1.1,"type":"key","name":"a","cmd":true},{"t":1.2,"type":"type","text":"Night bake"},{"t":120,"type":"mark","name":"end"}]"#).unwrap();
    let socket = home.path().join("control.sock");
    let mut window = Window(
        common::command(env!("CARGO_BIN_EXE_peelwell"), home.path())
            .args(["--realtime", "--fps", "20", "--script"])
            .arg(&script)
            .arg("--tree")
            .arg(home.path().join("tree.json"))
            .args(["--at", "mark:end"])
            .arg(&source)
            .current_dir(home.path())
            .env("PEELWELL_HEADLESS_CONTROL", "1")
            .env("PEELWELL_SIMULATED_PRINTER", "ok")
            .spawn()
            .unwrap(),
    );
    common::wait_for_socket(&mut window.0, &socket);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while snapshots().len() < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "the window never wrote its recovery copy"
        );
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let status = server.tool_json("app_status", json!({}))["status"].clone();
    assert_eq!(status["unsaved"], true);
    assert_eq!(status["variant_name"], "Night bake");
    let discarded = server.tool_json("discard_recovery", json!({"path":source,"confirm":true}));
    assert_eq!(discarded["window"], true);
    assert_eq!(discarded["status"]["unsaved"], false);
    assert_eq!(
        discarded["status"]["variant_name"],
        peelwell::Project::demo().variants[0].name
    );
    assert_eq!(snapshots(), left);
    assert_eq!(std::fs::read(&source).unwrap(), original);
}
