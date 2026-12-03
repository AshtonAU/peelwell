use super::*;

#[test]
fn preferences_and_archives_use_the_settings_store() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    assert_eq!(
        server.tool_json("read_settings", json!({}))["appearance"],
        "system"
    );
    let prefs = server.tool_json(
        "update_settings",
        json!({"changes":{"appearance":"dark","label":{"brand":"Workshop"}}}),
    );
    assert_eq!(prefs["label"]["brand"], "Workshop");
    for changes in [
        json!({"design_folder":"/"}),
        json!({"experimental":true}),
        json!({"features":{"sample_step":false}}),
        json!({"size_step_mm":42}),
    ] {
        server.tool("update_settings", json!({"changes":changes}), false);
    }
    server.tool_json(
        "save_label_size",
        json!({"name":"Shelf","across_mm":40,"along_mm":20}),
    );
    server.tool("remove_label_size", json!({"name":"Shelf"}), false);
    server.tool_json("remove_label_size", json!({"name":"Shelf","confirm":true}));
    assert!(server.tool_json("read_print_log", json!({}))["log"].is_null());
    let zip = home.path().join("Labels/business.zip");
    server.tool_json("backup_library", json!({"path":zip}));
    server.tool("backup_library", json!({"path":zip}), false);
    server.tool("restore_backup", json!({"path":zip}), false);
    server.tool("reset_workspace_settings", json!({}), false);
    assert_eq!(
        server.tool_json("reset_workspace_settings", json!({"confirm":true}))["appearance"],
        "system"
    );
    server.tool_json("restore_backup", json!({"path":zip,"confirm":true}));
    assert_eq!(
        server.tool_json("read_settings", json!({}))["appearance"],
        "dark"
    );

    {
        let config = settings_path(home.path());
        std::fs::write(&config, b"broken").unwrap();
        server.tool(
            "update_settings",
            json!({"changes":{"appearance":"light"}}),
            false,
        );
        assert_eq!(std::fs::read(&config).unwrap(), b"broken");
    }
}
