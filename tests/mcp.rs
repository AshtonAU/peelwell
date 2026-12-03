//! `peelwell-mcp` as an MCP client sees it: JSON-RPC over stdio in a sandboxed home, from the
//! handshake to a designed, approved and virtually printed label. A stand-in for the app on
//! the control socket checks that a design open with unsaved edits is left alone.

mod common;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};

use serde_json::{Value, json};

struct Server {
    child: Child,
    stdin: ChildStdin,
    stdout: std::sync::mpsc::Receiver<std::io::Result<String>>,
    next: u64,
}

impl Server {
    /// A server that can't reach real printers: discovery finds none and nothing connects.
    fn start(home: &Path) -> Server {
        Server::simulated(home, "ok")
    }

    /// A server with a simulated printer scenario, which replaces every printer with
    /// simulated ones.
    fn simulated(home: &Path, scenario: &str) -> Server {
        Server::with_env(home, &[("PEELWELL_SIMULATED_PRINTER", scenario)])
    }

    /// A server started in `~/Labels` with `--current-folder`, so that folder is a working
    /// folder. The home folder itself never is.
    fn with_env(home: &Path, extra: &[(&str, &str)]) -> Server {
        let work = home.join("Labels");
        std::fs::create_dir_all(&work).unwrap();
        Server::spawn(home, &work, extra, &["--current-folder"])
    }

    fn spawn(home: &Path, cwd: &Path, extra: &[(&str, &str)], args: &[&str]) -> Server {
        let mut child = common::command(env!("CARGO_BIN_EXE_peelwell-mcp"), home)
            .args(args)
            .envs(extra.iter().copied())
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, stdout) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in reader.lines() {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Server {
            child,
            stdin,
            stdout,
            next: 1,
        }
    }

    fn initialize(&mut self) {
        self.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
        );
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn read(&mut self) -> Value {
        let line = self
            .stdout
            .recv_timeout(common::TIMEOUT)
            .expect("MCP reply within deadline")
            .unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad reply {line:?}: {e}"))
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let reply = self.read();
        assert_eq!(reply["id"], id);
        reply
    }

    /// Calls a tool and returns its content, asserting whether it failed.
    fn tool(&mut self, name: &str, arguments: Value, ok: bool) -> Vec<Value> {
        let reply = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        let result = &reply["result"];
        assert_eq!(result["isError"], !ok, "{name}: {result:#}");
        result["content"].as_array().unwrap().clone()
    }

    fn refusal(&mut self, name: &str, arguments: Value) -> String {
        let content = self.tool(name, arguments, false);
        let [reason] = content.as_slice() else {
            panic!("{name} returned an unexpected refusal: {content:?}")
        };
        assert_eq!(reason["type"], "text");
        reason["text"].as_str().unwrap().to_owned()
    }

    fn tool_json(&mut self, name: &str, arguments: Value) -> Value {
        let content = self.tool(name, arguments, true);
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The settings file the sandboxed server reads.
fn settings_path(home: &Path) -> std::path::PathBuf {
    let dir = common::config_dir(home);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("settings.json")
}

#[test]
fn speed_approval_and_preflight_follow_the_current_experimental_setting() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("Labels/run.peelwell");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut project = peelwell::Project::demo();
    project.master.renderer = peelwell::RendererRevision::Original;
    let id = project.approve(0).unwrap();
    project.record_sent(id, 70).unwrap();
    project.record_confirmed(id, 70).unwrap();
    project.save(&path).unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let args = json!({"path": path, "variant": "Sandstone", "print_mode": "speed"});
    let speed_disabled = peelwell::PrintMode::Speed
        .check(&project.master.printer_model().unwrap(), false)
        .unwrap_err();
    assert_eq!(
        server.refusal("approve_variant", args.clone()),
        speed_disabled
    );
    assert_eq!(
        peelwell::Project::load(&path).unwrap().approvals,
        project.approvals
    );
    let settings = settings_path(home.path());
    std::fs::write(&settings, r#"{"experimental":true}"#).unwrap();
    let approved = server.tool_json("approve_variant", args.clone());
    assert_ne!(approved["approval"], id);
    assert_eq!(approved["print_mode"], "speed");
    assert_eq!(approved["quantity"], 30, "only the labels still to print");
    assert_eq!(
        server.tool_json("approve_variant", args.clone())["already_approved"],
        true
    );
    // Without a mode, approving again keeps the current proof's mode.
    let unchanged = json!({"path": path, "variant": "Sandstone"});
    assert_eq!(
        server.tool_json("approve_variant", unchanged)["already_approved"],
        true
    );
    let read = server.tool_json("read_design", json!({"path": path}));
    assert_eq!(read["approvals"][0]["current"], false);
    assert_eq!(read["approvals"][1]["print_mode"], "speed");
    let check = json!({"path": path, "approval": approved["approval"]});
    let ready = server.tool_json("check_print", check.clone());
    assert_eq!(
        (&ready["ready"], &ready["print_mode"]),
        (&json!(true), &json!("speed"))
    );
    server.tool_json("virtual_print", check.clone());
    std::fs::write(&settings, r#"{"experimental":false}"#).unwrap();
    assert_eq!(server.refusal("approve_variant", args), speed_disabled);
    let blocked = server.tool_json("check_print", check.clone());
    assert_eq!(blocked["ready"], false);
    assert_eq!(blocked["problem"], speed_disabled);
    assert_eq!(server.refusal("virtual_print", check), speed_disabled);
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["version"], 7);
    let project = peelwell::Project::load(&path).unwrap();
    assert_eq!(project.approvals.len(), 2);
    assert_eq!(
        (project.approvals[0].sent, project.approvals[0].confirmed),
        (70, 70)
    );
}

#[test]
fn an_agent_designs_approves_and_virtually_prints_a_label() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Server::start(home.path());

    let early = s.request("tools/list", json!({}));
    assert_eq!(early["error"]["code"], -32002, "nothing before initialize");
    let init = s.request(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "peelwell");
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("millimetres")
    );
    s.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert_eq!(s.request("ping", json!({}))["result"], json!({}));

    let tools = s.request("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for expected in [
        "create_design",
        "add_layers",
        "render_proof",
        "approve_variant",
        "queue_add",
        "queue_all",
        "review_order",
        "queue_order",
        "list_stock",
        "add_stock",
        "set_loaded_roll",
        "adjust_stock",
        "virtual_print",
        "app_open",
    ] {
        assert!(names.contains(&expected), "{expected} missing");
    }
    assert!(
        !names.iter().any(|n| *n == "print"
            || (n.starts_with("print_") && *n != "print_extra")
            || n.contains("feed")),
        "no tool prints to hardware: {names:?}"
    );

    let sizes = s.tool_json("list_label_sizes", json!({"printer": "D110"}));
    let fitting = sizes["built_in"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["fits"] == true && x["roll_width_mm"] == 12.0)
        .unwrap()
        .clone();

    let design = s.tool_json(
        "create_design",
        json!({
            "path": "~/Labels/cables",
            "title": "Cable tags",
            "printer": "D110",
            "width_mm": fitting["width_mm"], "height_mm": fitting["height_mm"],
            "built_in_layout": false,
            "variants": [{"name": "HDMI", "quantity": 3, "stock":"gold","ribbon":"black"}, {"name": "USB-C"}],
        }),
    );
    let path = design["saved"].as_str().unwrap().to_string();
    assert!(
        Path::new(&path).ends_with("Labels/cables.peelwell"),
        "{path}"
    );

    let added = s.tool_json(
        "add_layers",
        json!({"path": path, "layers": [
            {"type": "text", "text": "{name}", "x_mm": 1.5, "y_mm": 1.5, "width_mm": 16, "height_mm": 9, "bold": true},
        ]}),
    );
    assert_eq!(added["proof"]["ok"], true, "{added:#}");

    let proof = s.tool(
        "render_proof",
        json!({"path": path, "variant": "USB-C"}),
        true,
    );
    assert_eq!(proof[1]["type"], "image");
    assert_eq!(proof[1]["mimeType"], "image/png");
    assert!(
        proof[1]["data"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo")
    );

    let approved = s.tool_json("approve_variant", json!({"path": path, "variant": "HDMI"}));
    let id = approved["approval"].as_u64().unwrap();
    let sample = s.tool_json("save_media_profile", json!({"printer":"D110","stock":"gold","ribbon":"black","x":2,"y":-1,"density":2,"note":"Swatch A"}));
    let rejected = s.tool(
        "save_media_profile",
        json!({"printer":"D110","stock":"gold","ribbon":"black","x":65,"y":0,"density":2}),
        false,
    );
    assert!(rejected[0]["text"].as_str().unwrap().contains("-64 to 64"));
    let saved = s.tool_json(
        "read_media_profile",
        json!({"printer":"D110","stock":"gold","ribbon":"black"}),
    );
    assert_eq!(sample["saved"], saved["profile"]);
    let printed = s.tool(
        "virtual_print",
        json!({"path": path, "approval": id,"use_profile":true}),
        true,
    );
    let info: Value = serde_json::from_str(printed[0]["text"].as_str().unwrap()).unwrap();
    let file = Path::new(info["saved"].as_str().unwrap());
    let data = if cfg!(windows) {
        "AppData/Local"
    } else if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/share"
    };
    assert!(file.starts_with(home.path().join(data).join("peelwell/virtual-prints")));
    assert!(file.is_file());
    assert_eq!(info["copies"], 3);
    assert_eq!(info["offset"], json!({"x":2,"y":-1}));
    assert_eq!(info["density"], 2);
    let read = s.tool_json("read_design", json!({"path": path}));
    assert_eq!(
        read["approvals"][0]["sent"], 0,
        "the virtual printer changes no counts"
    );

    // Assets go to the sandbox's data folder and can be placed.
    let asset = s.tool_json(
        "save_asset",
        json!({"name": "Tag code", "kind": "qr", "value": "cable"}),
    );
    let listed = s.tool_json("list_assets", json!({"kind": "code"}));
    assert_eq!(listed["assets"][0]["id"], asset["asset"]);
    let placed = s.tool_json("place_asset", json!({"path": path, "asset": asset["asset"], "x_mm": 18, "y_mm": 1.5, "width_mm": 9, "height_mm": 9}));
    assert_eq!(placed["layer"]["type"], "qr");

    // Mistakes are tool errors the agent can read; protocol mistakes are JSON-RPC errors.
    let bad = s.tool(
        "update_layer",
        json!({"path": path, "layer": "Nope"}),
        false,
    );
    assert!(bad[0]["text"].as_str().unwrap().contains("no layer called"));
    let unknown = s.request("tools/call", json!({"name": "print_now", "arguments": {}}));
    assert_eq!(unknown["error"]["code"], -32602);
    let missing = s.request("resources/read", json!({}));
    assert_eq!(missing["error"]["code"], -32601);
    s.send(&json!("not json-rpc"));
    assert_eq!(s.read()["error"]["code"], -32600);
    s.send(&json!({"id": 99, "method": "ping"}));
    assert_eq!(s.read()["error"]["code"], -32600, "jsonrpc 2.0 is required");
    s.send(&json!([{"jsonrpc": "2.0", "id": 100, "method": "ping"}]));
    assert_eq!(
        s.read()["error"]["code"],
        -32600,
        "no batches in 2025-06-18"
    );
    writeln!(s.stdin, "{{oops").unwrap();
    s.stdin.flush().unwrap();
    assert_eq!(s.read()["error"]["code"], -32700);
    assert_eq!(
        s.request("ping", json!({}))["result"],
        json!({}),
        "the session carries on"
    );
}

#[cfg(unix)]
fn shown_design(path: &Path, unsaved: bool) -> peelwell::control::Status {
    peelwell::control::Status {
        document_revision: None,
        recovery_offered: false,
        view: peelwell::control::View::Design,
        diagnostics: None,
        canvas_view: None,
        canvas: None,
        printer_state: None,
        settings_page: None,
        path: Some(path.to_owned()),
        title: "Draft".into(),
        unsaved,
        variant: Some(0),
        variant_name: Some("Draft".into()),
        approval: None,
        printing: false,
        printer_id: None,
        verified_printer: None,
        labels_left: None,
        queue: vec![],
        collated: false,
        notice: None,
    }
}

#[cfg(unix)]
#[test]
fn order_actions_bind_to_the_permitted_open_design() {
    use peelwell::control::{self, Reply, Request};
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};

    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = UnixListener::bind(home.path().join("control.sock")).unwrap();
    let inside = home
        .path()
        .join("Labels")
        .canonicalize()
        .unwrap()
        .join("order.peelwell");
    let outside = elsewhere.path().join("other.peelwell");
    peelwell::Project::demo().save(&inside).unwrap();
    peelwell::Project::demo().save(&outside).unwrap();

    let app = std::thread::spawn(move || {
        for action in [
            Request::ReviewOrder {
                path: inside.clone(),
            },
            Request::QueueAll {
                path: inside.clone(),
            },
            Request::QueueAll {
                path: inside.clone(),
            },
        ] {
            for path in [&outside, &inside] {
                let (stream, _) = listener.accept().unwrap();
                assert_eq!(
                    control::read_message::<Request>(&stream).unwrap(),
                    Request::Status
                );
                let status = Reply::status(shown_design(path, false));
                control::write_message(&stream, &status).unwrap();
                if path == &inside {
                    let (stream, _) = listener.accept().unwrap();
                    assert_eq!(control::read_message::<Request>(&stream).unwrap(), action);
                    control::write_message(&stream, &status).unwrap();
                }
            }
        }
    });
    for name in ["review_order", "queue_all", "queue_all_approved"] {
        let refused = server.tool(name, json!({}), false);
        assert!(
            refused[0]["text"]
                .as_str()
                .unwrap()
                .contains("inside a working folder")
        );
        server.tool(name, json!({}), true);
    }
    app.join().unwrap();
}

#[cfg(unix)]
#[test]
fn the_tools_use_only_the_folders_they_were_given() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let work = home.join("Labels");
    std::fs::create_dir_all(&work).unwrap();
    let simulated = ("PEELWELL_SIMULATED_PRINTER", "ok");
    let create = |path: &str| json!({"path": path, "title": "Draft", "printer": "M3", "width_mm": 40, "height_mm": 20});
    let refused = |s: &mut Server, path: &str| {
        let text = s.tool("create_design", create(path), false)[0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(text.contains("working folder"), "{path}: {text}");
    };
    // The folder the server starts in counts only with --current-folder.
    let mut s = Server::spawn(home, &work, &[simulated], &[]);
    s.initialize();
    refused(&mut s, "draft");
    drop(s);
    let mut s = Server::spawn(home, &work, &[simulated], &["--current-folder"]);
    s.initialize();
    s.tool_json("create_design", create("draft"));
    drop(s);
    // The home folder itself never counts: not as the current folder, and not listed.
    let mut s = Server::spawn(home, home, &[simulated], &["--current-folder"]);
    s.initialize();
    refused(&mut s, "~/draft");
    refused(&mut s, "~/Labels/other");
    drop(s);
    let listed = home.to_str().unwrap();
    for roots in [listed, "/"] {
        let mut s = Server::spawn(
            home,
            &work,
            &[simulated, ("PEELWELL_MCP_ROOTS", roots)],
            &[],
        );
        s.initialize();
        refused(&mut s, "~/draft");
        refused(&mut s, "~/Labels/other");
    }
    // A folder inside it does.
    let roots = work.to_str().unwrap();
    let mut s = Server::spawn(home, home, &[simulated, ("PEELWELL_MCP_ROOTS", roots)], &[]);
    s.initialize();
    s.tool_json("create_design", create("~/Labels/listed"));
    assert!(work.join("listed.peelwell").is_file());
    assert!(!home.join("draft.peelwell").exists());
}

/// A stand-in for the Peelwell window that answers one status request with `printing`.
#[cfg(unix)]
fn stand_in_app(home: &Path, printing: bool) -> std::thread::JoinHandle<()> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = home.join("control.sock");
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(socket).unwrap();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let request: peelwell::control::Request = peelwell::control::read_message(&stream).unwrap();
        assert_eq!(request, peelwell::control::Request::Status);
        let reply = json!({"ok":true,"status":{
            "view":"press","title":"Jars","unsaved":false,"printing":printing
        }});
        peelwell::control::write_message(&stream, &reply).unwrap();
    })
}

#[cfg(unix)]
#[test]
fn the_loaded_roll_stays_put_while_the_window_prints() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Server::start(home.path());
    s.initialize();
    let rolls = s.tool_json(
        "add_stock",
        json!({"product":"m2-laser-silver-40x20","quantity":2}),
    )["rolls"]
        .clone();
    let load = json!({"printer":"simulated-m3","roll":rolls[0]});
    let app = stand_in_app(home.path(), true);
    let refused = s.tool("set_loaded_roll", load.clone(), false);
    assert!(
        refused[0]["text"].as_str().unwrap().contains("printing"),
        "{refused:?}"
    );
    app.join().unwrap();
    assert!(s.tool_json("list_stock", json!({}))["rolls"][0]["status"] == "sealed");
    let app = stand_in_app(home.path(), false);
    s.tool_json("set_loaded_roll", load);
    app.join().unwrap();
    let rolls = s.tool_json("list_stock", json!({}))["rolls"].clone();
    assert_eq!(rolls[0]["status"], json!({"loaded":"simulated-m3"}));
}

#[cfg(unix)]
#[test]
fn a_design_open_with_unsaved_edits_is_left_alone() {
    use std::os::unix::net::UnixListener;

    let home = tempfile::tempdir().unwrap();
    let mut s = Server::start(home.path());
    s.request("initialize", json!({"protocolVersion": "2025-06-18"}));
    let design = s.tool_json(
        "create_design",
        json!({"path": "draft", "title": "Draft", "printer": "M3", "width_mm": 40, "height_mm": 20}),
    );
    let path = design["saved"].as_str().unwrap().to_string();

    // A stand-in for the Peelwell window, showing this design with unsaved edits.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = UnixListener::bind(home.path().join("control.sock.1")).unwrap();
    let shown = path.clone();
    let app = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let request: peelwell::control::Request = peelwell::control::read_message(&stream).unwrap();
        assert_eq!(request, peelwell::control::Request::Status);
        let status = shown_design(Path::new(&shown), true);
        peelwell::control::write_message(&stream, &peelwell::control::Reply::status(status))
            .unwrap();
    });
    let before = std::fs::read(&path).unwrap();
    let refused = s.tool(
        "update_design",
        json!({"path": path, "brand": "CHANGED"}),
        false,
    );
    assert!(
        refused[0]["text"]
            .as_str()
            .unwrap()
            .contains("unsaved edits")
    );
    app.join().unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "the file is untouched"
    );
}

#[cfg(windows)]
#[test]
fn windows_reports_unavailable_window_control_and_guards_file_edits() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.request("initialize", json!({"protocolVersion": "2025-06-18"}));
    let status = server.tool("app_status", json!({}), false);
    assert!(
        status[0]["text"]
            .as_str()
            .unwrap()
            .contains("Window control is unavailable")
    );
    let path = home.path().join("Labels/example.peelwell");
    peelwell::Project::demo().save(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let state = home.path().join("AppData/Local/peelwell");
    std::fs::create_dir_all(&state).unwrap();
    let window = std::fs::File::create(state.join("windows.lock")).unwrap();
    window.lock_shared().unwrap();
    let args = json!({"path": path, "title": "Changed"});
    let denied = server.tool("update_design", args.clone(), false);
    assert!(
        denied[0]["text"]
            .as_str()
            .unwrap()
            .contains("Close the Peelwell windows")
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    drop(window);
    server.tool("update_design", args, true);
    assert_eq!(peelwell::Project::load(&path).unwrap().title, "Changed");
}

#[test]
fn foreground_edits_use_installed_weights_and_restore_kept_pictures_offline() {
    use peelwell::{ImageSource, Layer, LayerKind, Logo, Project};

    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("Labels/portrait.peelwell");
    let mut server = Server::start(home.path());
    server.request("initialize", json!({"protocolVersion": "2025-06-18"}));
    let black = Logo {
        width: 8,
        height: 8,
        bits: vec![0xff; 8].into(),
    };
    let original = ImageSource::from_logo(&black).unwrap();
    let mut masked = original.clone();
    let half = Logo {
        bits: vec![0xf0; 8].into(),
        ..black.clone()
    };
    masked.mask_png = ImageSource::from_logo(&half).unwrap().png;
    masked.adjust.mask_threshold = 190;
    let (kind, width, height) = peelwell::image_prep::new_image(masked, 8., 8.).unwrap();
    let mut project = Project::demo();
    project.master.layers.push(Layer::placed(
        "Portrait".into(),
        [10., 10., width, height],
        kind,
    ));
    project.save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let read = server.tool_json("read_design", json!({"path":path}));
    assert_eq!(read["layers"][0]["mask_threshold"], 190);

    let failed = server.tool(
        "update_layer",
        json!({"path":path,"layer":"Portrait","foreground":"extract","name":"Changed"}),
        false,
    );
    let expected = if cfg!(feature = "background-removal") {
        "not installed"
    } else {
        "background-removal feature"
    };
    assert!(
        failed[0]["text"].as_str().unwrap().contains(expected),
        "{failed:?}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    server.tool_json(
        "update_layer",
        json!({"path":path,"layer":"Portrait","foreground":"restore"}),
    );
    let read = server.tool_json("read_design", json!({"path":path}));
    assert!(read["layers"][0].get("mask_threshold").is_none());
    assert_eq!(
        Project::load(&path).unwrap().master.layers[0].kind,
        LayerKind::Image {
            logo: black,
            source: Some(original),
            binding: None,
        }
    );
}

#[test]
fn phomemo_discovery_follows_the_target_and_the_saved_opt_in() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::simulated(home.path(), "phomemo");
    server.initialize();
    for args in [
        json!({"printer": "M110"}),
        json!({"printer": "M110", "usb": true}),
    ] {
        let blocked = server.tool("scan_printers", args, false);
        assert!(
            blocked[0]["text"]
                .as_str()
                .unwrap()
                .contains("experimental")
        );
    }
    std::fs::write(
        settings_path(home.path()),
        r#"{"experimental":true,"printer_model":"M110"}"#,
    )
    .unwrap();
    let found = server.tool_json("scan_printers", json!({}));
    let models: Vec<&str> = found["printers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["model"].as_str().unwrap())
        .collect();
    assert!(models.contains(&"M110") && models.contains(&"D30"));
    let usb = server.tool_json("scan_printers", json!({"usb": true}));
    assert!(
        usb["printers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["model"] != "D30"),
        "D-series printers have no USB printer port"
    );
    // A NIIMBOT target never lists Phomemo printers, and simulation never scans the radio.
    assert_eq!(
        server.tool_json("scan_printers", json!({"printer": "M3"}))["printers"],
        json!([])
    );
    let sizes = server.tool_json("list_label_sizes", json!({"printer": "PM-241-BT"}));
    let shipping = sizes["built_in"][0]["roll_width_mm"].as_f64().unwrap();
    assert!((shipping - 101.6).abs() < 0.01, "{shipping}");
    let unknown = server.tool("list_label_sizes", json!({"printer": "M02"}), false);
    assert!(
        unknown[0]["text"]
            .as_str()
            .unwrap()
            .contains("Not supported")
    );
}

#[test]
fn an_agent_checks_a_proof_s_dots() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Server::start(home.path());
    s.initialize();
    let tools = s.request("tools/list", json!({}));
    let check = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "check_dots")
        .expect("check_dots is listed")
        .clone();
    assert_eq!(check["inputSchema"]["required"], json!(["path"]));
    assert_eq!(check["annotations"]["readOnlyHint"], true);

    // A small black picture with a white pixel in its middle and a black one apart from it.
    let picture = home.path().join("Labels/mark.png");
    let mut grey = vec![255u8; 40 * 40];
    for y in 4..30 {
        for x in 4..30 {
            grey[y * 40 + x] = 0;
        }
    }
    grey[17 * 40 + 17] = 255;
    grey[36 * 40 + 36] = 0;
    let file = std::fs::File::create(&picture).unwrap();
    let mut png = png::Encoder::new(file, 40, 40);
    png.set_color(png::ColorType::Grayscale);
    png.write_header().unwrap().write_image_data(&grey).unwrap();
    // 40 dots at 300 dpi, so each picture pixel is one printer dot.
    let side = 40.0 * 25.4 / 300.0;
    let design = s.tool_json(
        "create_design",
        json!({
            "path": "~/Labels/mark",
            "title": "Mark",
            "printer": "M3",
            "width_mm": 30, "height_mm": 15,
            "built_in_layout": false,
            "variants": [{"name": "One"}],
            "layers": [{"type": "image", "name": "Mark", "image_path": picture, "x_mm": 5, "y_mm": 3,
                        "width_mm": side, "height_mm": side, "dither": "threshold"}],
        }),
    );
    let path = design["saved"].as_str().unwrap().to_string();

    let found = s.tool_json("check_dots", json!({"path": path, "variant": "One"}));
    assert_eq!(found["summary"], "2 warnings", "{found:#}");
    let kinds: Vec<&str> = found["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["speck", "pinhole"]);
    let pinhole = &found["findings"][1];
    assert_eq!(pinhole["layer_name"], "Mark");
    assert_eq!(pinhole["severity"], "warning");
    let at = &pinhole["bounds"];
    assert_eq!(
        (at["width_dots"].as_u64(), at["height_dots"].as_u64()),
        (Some(1), Some(1))
    );
    // 5 mm in, plus 17 dots.
    let x = at["x_mm"].as_f64().unwrap();
    assert!((x - (5.0 + 17.0 * 25.4 / 300.0)).abs() < 0.1, "{at}");

    let proof = s.tool("render_proof", json!({"path": path}), true);
    let info: Value = serde_json::from_str(proof[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(info["dot_check"]["warnings"], 2);
    assert_eq!(info["dot_check"]["findings"].as_array().unwrap().len(), 2);

    let missing = s.tool("check_dots", json!({}), false);
    assert!(missing[0]["text"].as_str().unwrap().contains("path"));
}

#[test]
fn stock_is_shared_across_sessions_and_updates_are_atomic() {
    let home = tempfile::tempdir().unwrap();
    let mut s = Server::start(home.path());
    s.initialize();
    let new = json!({
        "id":"custom-gold", "name":"Gold glitter", "material":"PET", "finish":"Glitter",
        "families":["M3"], "colour":"gold", "media":"gap",
        "across_mm":40, "along_mm":20, "labels_per_roll":300
    });
    let added = s.tool_json(
        "add_stock",
        json!({"product": new, "quantity":2,"note":"Shelf 2"}),
    );
    let rolls = added["rolls"].as_array().unwrap();
    assert_eq!(rolls.len(), 2);
    assert_ne!(rolls[0], rolls[1]);
    s.tool("add_stock", json!({"product":new}), false);
    let design = s.tool_json(
        "create_design",
        json!({
            "path":"~/Labels/stock-label.peelwell", "title":"Studio collection", "printer":"M3",
            "width_mm":40,"height_mm":20,"media":"gap",
            "variants":[{"name":"Goldleaf","quantity":3,"stock_product":"custom-gold"}]
        }),
    );
    let path = &design["saved"];
    let approval =
        s.tool_json("approve_variant", json!({"path":path, "variant":0}))["approval"].clone();
    let request = json!({"path":path, "approval":approval, "copies":1,"printer_id":"simulated-m3"});
    assert_eq!(s.tool_json("check_print", request.clone())["ready"], false);
    s.tool_json(
        "set_loaded_roll",
        json!({"printer":"simulated-m3","roll":rolls[0]}),
    );
    assert_eq!(s.tool_json("check_print", request.clone())["ready"], true);
    s.tool_json("adjust_stock", json!({"roll":rolls[0], "remaining":2}));
    let mut split_request = request.clone();
    split_request["copies"] = json!(3);
    let split = s.tool_json("check_print", split_request);
    assert_eq!(split["segment_copies"], 2);
    assert_eq!(split["ready"], false);
    s.tool_json("adjust_stock", json!({"roll":rolls[0], "remaining":0}));
    assert_eq!(s.tool_json("check_print", request)["ready"], false);
    s.tool_json("adjust_stock", json!({"roll":rolls[0], "remaining":300}));
    s.tool(
        "update_variant",
        json!({"path":path, "variant":0,"stock_product":"m2-laser-silver-50x30"}),
        false,
    );
    let proof = s.tool_json("read_design", json!({"path":path}));
    assert_eq!(proof["variants"][0]["stock_product"], "custom-gold");
    assert_eq!(proof["approvals"][0]["stock_product"], "custom-gold");
    s.tool_json(
        "update_variant",
        json!({"path":path, "variant":0,"stock_product":null}),
    );
    let changed = s.tool_json("read_design", json!({"path":path}));
    assert!(changed["variants"][0]["stock_product"].is_null());
    assert_eq!(changed["approvals"][0]["stock_product"], "custom-gold");

    let ribbon = s.tool_json(
        "add_stock",
        json!({"ribbon":{"printer_family":"M3","colour":"black"}}),
    )["ribbon"]
        .clone();
    let loaded = s.tool_json(
        "set_loaded_roll",
        json!({"printer":"simulated-m3","roll":rolls[0],"ribbon":ribbon}),
    );
    assert_eq!(loaded["roll"], rolls[0]);
    assert_eq!(loaded["ribbon"], ribbon);
    s.tool_json("adjust_stock", json!({"roll":rolls[0], "remaining":212}));
    s.tool_json("adjust_stock", json!({"ribbon":ribbon, "remaining":18000}));
    s.tool(
        "adjust_stock",
        json!({"roll":rolls[0], "remaining":301}),
        false,
    );
    s.tool(
        "adjust_stock",
        json!({"ribbon":ribbon, "remaining":26001}),
        false,
    );
    s.tool(
        "set_loaded_roll",
        json!({"printer":"simulated-m3","roll":rolls[1],"ribbon":9999}),
        false,
    );
    drop(s);

    let mut second = Server::start(home.path());
    second.initialize();
    let persisted = second.tool_json("list_stock", json!({}));
    let items = persisted["rolls"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let first = items.iter().find(|r| r["id"] == rolls[0]).unwrap();
    assert_eq!(first["remaining"], 212);
    assert_eq!(first["note"], "Shelf 2");
    assert_eq!(persisted["ribbons"][0]["remaining_mm"], 18000);
    let unloaded = second.tool_json(
        "set_loaded_roll",
        json!({"printer":"simulated-m3","ribbon":null}),
    );
    assert_eq!(
        unloaded["roll"], rolls[0],
        "a failed assignment must keep the original roll"
    );
    assert!(unloaded["ribbon"].is_null());
    assert_eq!(
        second.tool_json("add_stock", json!({"product":"custom-gold"}))["rolls"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn unreadable_preferences_refuse_preflight_instead_of_guessing_calibration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Labels/batch.peelwell");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut project = peelwell::Project::demo();
    let proof = project.approve(0).unwrap();
    project.save(&path).unwrap();
    std::fs::write(settings_path(dir.path()), b"broken").unwrap();
    let mut server = Server::start(dir.path());
    server.initialize();
    let refusal = server.tool(
        "check_print",
        json!({"path": path,"approval": proof}),
        false,
    );
    assert!(
        refusal[0]["text"]
            .as_str()
            .unwrap()
            .contains("settings.json")
    );
}

#[cfg(unix)]
#[test]
fn print_check_uses_only_the_selected_printers_observation() {
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let design = server.tool_json(
        "create_design",
        json!({
            "path":"labels","title":"Labels","printer":"M3","width_mm":40,"height_mm":20,
            "variants":[{"name":"Sample","quantity":3}]
        }),
    );
    let path = &design["saved"];
    let approval = server.tool_json("approve_variant", json!({"path":path,"variant":0}));
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = UnixListener::bind(home.path().join("control.sock")).unwrap();
    let app = std::thread::spawn(move || {
        for _ in 0..2 {
            let (stream, _) = listener.accept().unwrap();
            let req: peelwell::control::Request = peelwell::control::read_message(&stream).unwrap();
            assert_eq!(req, peelwell::control::Request::Status);
            let reply = json!({"ok":true,"status":{
                "view":"press","title":"Labels","unsaved":false,"printing":false,
                "printer_id":"fixture-printer","verified_printer":{
                    "model":"M3","model_id":0,"protocol":1,"high_speed":false,
                    "head_dots":1,"attempts":1
                }
            }});
            peelwell::control::write_message(&stream, &reply).unwrap();
        }
    });
    let mut request = json!({"path":path, "approval":approval["approval"], "copies":3});
    let selected = server.tool_json("check_print", request.clone());
    assert_eq!(selected["ready"], false, "{selected}");
    request["printer_id"] = json!("other-printer");
    let other = server.tool_json("check_print", request);
    assert_eq!(other["ready"], true, "{other}");
    app.join().unwrap();
}

#[test]
fn saved_order_replacements_approvals_extras_and_counts_round_trip() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    let path = home.path().join("Labels/batch.peelwell");
    let mut p = peelwell::Project::demo();
    p.variants.truncate(1);
    p.variants[0].name = "Jar A".into();
    p.variants[0].fields.insert("lot".into(), "A".into());
    p.save(&path).unwrap();
    server.initialize();
    server.tool_json("save_version", json!({"path":path}));
    let version = home.path().join("Labels/version.peelwell");
    server.tool_json(
        "version_copy",
        json!({"path":path,"version":0,"to":version}),
    );
    assert_eq!(
        peelwell::Project::load(version).unwrap().variants,
        p.variants
    );
    let copy = server.tool_json("duplicate_variant", json!({"path":path,"variant":0}));
    assert_eq!(copy["variant"], 1);
    server.tool_json(
        "bulk_update_variants",
        json!({"path":path,"rows":[0,1],"quantity":5}),
    );
    let before = std::fs::read(&path).unwrap();
    let mut change = json!({"path":path,"find":"A","replacement":"B"});
    let preview = server.tool_json("find_replace", change.clone());
    assert_eq!(preview["changes"][0]["fields"]["lot"], "B");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    change["apply"] = true.into();
    let applied = server.tool_json("find_replace", change);
    assert_eq!(applied["changes"], preview["changes"]);
    server.tool_json(
        "set_job_card",
        json!({"path":path,"card":{"reference":"Batch"}}),
    );
    assert_eq!(
        server.tool_json("read_job_card", json!({"path":path}))["job_card"]["reference"],
        "Batch"
    );
    let approvals = server.tool_json("approve_all", json!({"path":path}));
    assert_eq!(approvals["approvals"].as_array().unwrap().len(), 2);
    assert_eq!(
        approvals,
        server.tool_json("approve_all", json!({"path":path}))
    );
    let id = approvals["approvals"][0].as_u64().unwrap();
    server.tool_json(
        "move_variant",
        json!({"path":path,"variant":0,"position":1}),
    );
    assert_eq!(
        server.tool_json("read_history", json!({"path":path}))["approvals"][0]["variant"],
        1
    );
    let before = std::fs::read(&path).unwrap();
    let print = server.tool_json("print_extra", json!({"path":path,"approval":id,"copies":3}));
    let output = Path::new(print["saved"].as_str().unwrap());
    assert!(output.is_file());
    assert_eq!(
        output.parent().unwrap().file_name().unwrap(),
        "virtual-prints"
    );
    server.tool(
        "print_extra",
        json!({"path":path,"approval":id,"copies":3,"printer_id":"physical"}),
        false,
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    p = peelwell::Project::load(&path).unwrap();
    p.record_sent(id, 4).unwrap();
    p.save(&path).unwrap();
    let mut count = json!({"path":path,"approval":id,"printed":3});
    server.tool("reconcile_count", count.clone(), false);
    count["confirm"] = true.into();
    server.tool_json("reconcile_count", count.clone());
    server.tool("reconcile_count", count, false);
    let history = server.tool_json("read_history", json!({"path":path}));
    let proof = &history["approvals"][0];
    assert_eq!(proof["sent"], 3);
    assert_eq!(proof["confirmed"], 3);
    assert!(proof["approved_at"].is_string());
    assert_eq!(proof["approved_by"], "automation");
}

#[path = "mcp/stock_management.rs"]
mod stock_management;

#[test]
fn files_designs_in_projects_and_locates_the_original_without_a_window() {
    let home = tempfile::tempdir().unwrap();
    let mut client = Server::start(home.path());
    client.initialize();
    let group = client.tool_json("create_project", json!({"name":"Bakery"}))["id"].clone();
    let source = home.path().join("Labels/loaf.peelwell");
    peelwell::Project::demo().save(&source).unwrap();
    let id = client.tool_json("add_to_library", json!({"path":source}))["id"].clone();
    client.tool_json("move_design", json!({"id":id,"project":group}));
    client.tool_json("pin_project", json!({"id":group,"pinned":true}));
    client.tool_json("rename_project", json!({"id":group,"name":"Kitchen"}));
    client.tool_json("pin_design", json!({"id":id,"pinned":true}));
    client.tool_json("rename_design", json!({"id":id,"name":"Sourdough"}));
    let copy = home.path().join("Labels/second.peelwell");
    client.tool_json(
        "duplicate_design",
        json!({"path":source,"to":copy,"project":group}),
    );
    let listed = client.tool_json(
        "list_designs",
        json!({"project":group,"query":"Kitchen","status":"designed"}),
    );
    assert_eq!(listed["total"], 2);
    assert!(
        listed["designs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == id && r["pinned"] == true)
    );
    let moved = home.path().join("Labels/moved.peelwell");
    std::fs::rename(&source, &moved).unwrap();
    assert_eq!(
        client.tool_json("list_designs", json!({"status":"missing"}))["total"],
        1
    );
    client.tool_json("locate_design", json!({"id":id,"path":moved}));
    client.tool_json("move_design", json!({"id":id,"project":null}));
    assert_eq!(
        client.tool_json("list_designs", json!({"project":null}))["total"],
        1
    );
    client.tool("delete_project", json!({"id":group}), false);
    let projects = client.tool_json("list_projects", json!({}));
    assert_eq!(projects["projects"][0]["pinned"], true);
    assert_eq!(projects["projects"][0]["designs"], 1);
    client.tool_json("delete_project", json!({"id":group,"confirm":true}));
    let mut next = Server::start(home.path());
    next.initialize();
    assert_eq!(
        next.tool_json("list_designs", json!({"project":null}))["total"],
        2
    );
    next.tool("remove_from_library", json!({"id":id}), false);
    next.tool_json("remove_from_library", json!({"id":id,"confirm":true}));
    assert_eq!(peelwell::Project::load(&moved).unwrap().title, "Sourdough");
    assert!(copy.is_file());
    assert_eq!(next.tool_json("list_designs", json!({}))["total"], 1);
}

#[cfg(unix)]
#[test]
fn the_running_library_shows_a_project_filed_from_another_process() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    common::welcome_seen(home.path());
    let mut client = Server::start(home.path());
    client.initialize();
    let path = home.path().join("Labels/labels.peelwell");
    let mut design = peelwell::Project::demo();
    design.identity = Some(peelwell::Identity::new(None));
    design.save(&path).unwrap();
    let copy = home.path().join("Labels/from-disk.peelwell");
    std::fs::copy(&path, &copy).unwrap();
    let before =
        client.tool_json("create_project", json!({"name":"Work in progress"}))["id"].clone();
    let script = home.path().join("steps.json");
    let trace = home.path().join("library.jsonl");
    std::fs::write(&script, r#"[{"t":120.0,"type":"mark","name":"end"}]"#).unwrap();
    let mut window = common::command(env!("CARGO_BIN_EXE_peelwell"), home.path())
        .args(["--realtime", "--fps", "15", "--script"])
        .arg(&script)
        .arg("--trace")
        .arg(&trace)
        .args(["--at", "mark:end", "--size", "1440x900"])
        .env("LANGUAGE", "en")
        .env("PEELWELL_SIMULATED_PRINTER", "ok")
        .env("PEELWELL_HEADLESS_CONTROL", "1")
        .spawn()
        .unwrap();
    common::wait_for_socket(&mut window, &home.path().join("control.sock"));
    assert!(
        client.tool_json("read_diagnostics", json!({}))["diagnostics"]
            .as_array()
            .unwrap()
            .len()
            > 3
    );
    // File the first design, then let the running window write its own catalogue change.
    client.tool_json("add_to_library", json!({"path":path,"project":before}));
    client.tool_json("app_open", json!({"path":path}));
    assert_eq!(
        client.tool_json("app_select_variant", json!({"variant":1}))["status"]["variant"],
        1
    );
    assert_eq!(
        client.tool_json("app_set_view", json!({"view":"dots"}))["status"]["canvas_view"],
        "dots"
    );
    client.tool_json("approve_all", json!({"path":path}));
    let queued = client.tool_json("queue_all_approved", json!({}));
    let first = &queued["status"]["queue"][0]["approval"];
    let output = client.tool_json(
        "virtual_print",
        json!({"path":path,"approval":first,"copies":1}),
    );
    assert!(Path::new(output["saved"].as_str().unwrap()).is_file());
    let history = client.tool_json("read_history", json!({"path":path}));
    assert_eq!(history["approvals"].as_array().unwrap().len(), 3);
    client.tool_json(
        "update_settings",
        json!({"changes":{"proof_view":"artwork"}}),
    );
    assert_eq!(
        client.tool_json("app_refresh", json!({}))["status"]["canvas_view"],
        "artwork"
    );
    assert_eq!(
        client.tool_json("app_show", json!({"view":"settings","page":"library"}))["status"]["settings_page"],
        "library"
    );
    assert_eq!(
        client.tool_json("app_show", json!({"view":"stock"}))["status"]["view"],
        "stock"
    );
    client.tool_json("app_open", json!({"path":copy}));
    client.tool_json(
        "resolve_design_conflict",
        json!({"path":copy,"original":path,"confirm":true,"choice":"register_copy"}),
    );
    assert_ne!(
        peelwell::Project::load(&copy).unwrap().identity.unwrap().id,
        design.identity.unwrap().id
    );
    client.tool_json(
        "app_show_project",
        json!({"project":before,"collapsed":true}),
    );
    // No further window command asks it to reload. The sidebar must follow disk itself.
    let external =
        client.tool_json("create_project", json!({"name":"Bakery packaging"}))["id"].clone();
    let id =
        client.tool_json("list_designs", json!({"project":before}))["designs"][0]["id"].clone();
    client.tool_json("move_design", json!({"id":id,"project":external}));
    common::wait_for_elements(
        &mut window,
        &trace,
        &[
            format!("g-{}", external.as_str().unwrap()),
            format!("g-{}", before.as_str().unwrap()),
        ],
    );
    let reopened = client.tool_json("list_designs", json!({"project":external}));
    assert_eq!(reopened["designs"][0]["id"], id);
}

#[path = "mcp/workspace.rs"]
mod workspace;

#[cfg(unix)]
#[test]
fn queue_removal_identifies_the_row_before_the_window_changes_it() {
    use peelwell::control::{self, QueueRow, Reply, Request};
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};
    let home = tempfile::tempdir().unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut server = Server::start(home.path());
    let path = home.path().join("Labels/original.peelwell");
    let mut p = peelwell::Project::demo();
    let proof = p.approve(0).unwrap();
    p.save(&path).unwrap();
    let row = QueueRow {
        path: path.clone(),
        approval: proof,
        design: p.title.clone(),
        name: p.approvals[0].name.clone(),
        copies: 1,
    };
    let listener = UnixListener::bind(home.path().join("control.sock")).unwrap();
    let mut status = shown_design(&path, false);
    status.queue.push(row.clone());
    let window = std::thread::spawn(move || {
        for request in [
            Request::Status,
            Request::QueueRemove {
                index: 0,
                expected: row,
            },
        ] {
            let (stream, _) = listener.accept().unwrap();
            assert_eq!(control::read_message::<Request>(&stream).unwrap(), request);
            if matches!(request, Request::QueueRemove { .. }) {
                status.queue.clear();
            }
            control::write_message(&stream, &Reply::status(status.clone())).unwrap();
        }
    });
    server.initialize();
    let mut args = json!({"path":path,"approval":proof,"index":0});
    server.tool("queue_remove", args.clone(), false);
    args["confirm"] = true.into();
    assert_eq!(
        server.tool_json("queue_remove", args)["status"]["queue"],
        json!([])
    );
    window.join().unwrap();
}

#[cfg(unix)]
#[path = "mcp/window_document.rs"]
mod window_document;

#[test]
fn ten_composed_variants_converge_by_applying_the_returned_edit() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let names = [
        "Zinc",
        "Copper",
        "Magnesium bisglycinate",
        "Iron",
        "Calcium",
        "Selenium",
        "Chromium",
        "Manganese",
        "Iodine",
        "Potassium",
    ];
    let variants: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| json!({"name":name, "fields":{"strength":format!("{} mg", i+1)}}))
        .collect();
    let path = "~/Labels/minerals";
    server.tool_json(
        "create_design",
        json!({"path":path,"title":"Minerals","printer":"M3",
        "width_mm":40,"height_mm":20,"built_in_layout":false,"variants":variants}),
    );
    server.tool_json(
        "compose_line",
        json!({"path":path,"x_mm":2,"y_mm":5,"width_mm":36,
        "height_mm":10,"divider":"/","parts":[{"field":"name","font_size_mm":5},
        {"field":"strength","font_size_mm":3}]}),
    );
    server.tool_json(
        "update_layer",
        json!({"path":path,"layer":0,"uniform_size":false}),
    );
    let report = server.tool_json("refine_design", json!({"path":path}));
    let correction = report["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["reason"] == "varying_size")
        .unwrap();
    server.tool_json(
        correction["name"].as_str().unwrap(),
        correction["arguments"].clone(),
    );
    let after = server.tool_json("refine_design", json!({"path":path}));
    assert!(after["issues"].as_array().unwrap().is_empty(), "{after}");
    assert_eq!(after["dot_checks"].as_array().unwrap().len(), names.len());
    let measurements = server.tool_json("measure_layout", json!({"path":path}));
    let views = measurements["variants"].as_array().unwrap();
    assert_eq!(views.len(), names.len());
    let first = views[0]["layers"][0]["text"]["size_dots"].as_f64().unwrap();
    for (i, view) in views.iter().enumerate() {
        let text = &view["layers"][0]["text"];
        assert!((text["size_dots"].as_f64().unwrap() - first).abs() < 0.001);
        assert_eq!(
            text["lines"],
            json!([format!("{} / {} mg", names[i], i + 1)])
        );
        assert_eq!(text["overflow"], false);
    }
}

#[test]
fn a_missing_test_window_never_starts_a_native_window() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let path = home.path().join("Labels/test.peelwell");
    peelwell::Project::demo().save(&path).unwrap();
    assert_eq!(
        server.tool("app_open", json!({"path":path}), false)[0]["text"],
        "No headless test window is listening."
    );
}

#[cfg(unix)]
#[test]
fn test_storage_and_socket_outside_the_private_home_are_refused_at_startup() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    for (variable, expected) in [
        (
            "PEELWELL_CONTROL_SOCKET",
            "test control socket escaped its sandbox",
        ),
        ("XDG_STATE_HOME", "test storage escaped its sandbox"),
        ("XDG_DATA_HOME", "test storage escaped its sandbox"),
        ("XDG_CONFIG_HOME", "test storage escaped its sandbox"),
    ] {
        let mut child = common::command(env!("CARGO_BIN_EXE_peelwell-mcp"), home.path())
            .env(variable, other.path().join("unused"))
            .arg("--help")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        assert!(!common::wait(&mut child).unwrap().success(), "{variable}");
        let mut error = String::new();
        std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut error).unwrap();
        assert!(error.contains(expected), "{variable}: {error}");
    }
}

#[test]
fn a_density_chart_keeps_its_legend_with_a_matching_profile_on_the_virtual_printer() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start(home.path());
    server.initialize();
    let source = home.path().join("Labels/source.peelwell");
    let chart = source.with_file_name("comparison.peelwell");
    let project = peelwell::Project::demo();
    project.save(&source).unwrap();
    let v = &project.variants[0];
    let profile = json!({"printer":"M3","stock":v.stock.name(),"ribbon":v.ribbon.name(),
        "x":0,"y":0,"density":5,"measurement":{"density":5,"mode":"quality","date":"2026-01-01",
        "x_ink":2,"x_gap":3,"y_ink":3,"y_gap":4,"spread":"x"}});
    server.tool_json("save_media_profile", profile);
    let made = server.tool_json(
        "create_calibration_chart",
        json!({"kind":"density","path":source,"variant":0,"to":chart}),
    );
    assert_eq!(made["levels"], 5);
    let a = server.tool_json("approve_variant", json!({"path":chart,"variant":"D2"}));
    let preview = server.tool_json(
        "virtual_print",
        json!({"path":chart,"approval":a["approval"],"use_profile":true}),
    );
    assert_eq!(preview["density"], 2);
    assert_eq!(preview["copies"], 1);
    assert!(Path::new(preview["saved"].as_str().unwrap()).is_file());
    assert_eq!(peelwell::Project::load(chart).unwrap().approvals[0].sent, 0);
    assert!(
        peelwell::Project::load(source)
            .unwrap()
            .approvals
            .is_empty()
    );
}
