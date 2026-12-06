//! End-to-end workflows through the real app, run headless with a scripted pointer and keyboard.
//! Each run gets its own settings, library and data folders, and the simulated printer, which
//! never sends anything. Assertions read the element tree the app reports and the files it
//! saves, and the framebuffer for canvas sampling.

mod common;
use std::path::{Path, PathBuf};
#[path = "workflows/process.rs"]
mod process;
use process::TimedOutput;

use peelwell::{Identity, Project, printers};
use serde_json::Value;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        let sandbox = Self::fresh();
        common::welcome_seen(sandbox.dir.path());
        sandbox
    }

    fn fresh() -> Sandbox {
        Sandbox {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn config_dir(&self) -> PathBuf {
        common::config_dir(self.dir.path())
    }

    /// Settings with experimental printers allowed and nothing else, such as a remembered
    /// printer from an earlier run.
    fn allow_experimental(&self) {
        let config = self.config_dir();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("settings.json"),
            r#"{"version":1,"experimental":true}"#,
        )
        .unwrap();
    }

    fn state_dir(&self) -> PathBuf {
        common::state_dir(self.dir.path())
    }

    fn last_print_log(&self) -> String {
        let path = std::fs::read_dir(self.state_dir().join("logs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("print-"))
            })
            .max()
            .unwrap();
        std::fs::read_to_string(path).unwrap()
    }

    fn save(&self, name: &str, project: &Project) -> PathBuf {
        let path = self.path(name);
        project.save(&path).unwrap();
        path
    }

    /// Runs the app through `events` and returns the element tree at the script mark `at`.
    fn run(&self, events: &str, at: &str) -> String {
        self.run_sized(events, at, "1240x820")
    }

    /// [`Sandbox::run`] in a window `size` points, such as `1240x1100`.
    fn run_sized(&self, events: &str, at: &str, size: &str) -> String {
        self.run_mode(events, at, size, "counted")
    }

    /// Keep the simulated window open while a workflow waits for a rendered state.
    fn trace(&self, steps: &str, mode: &str) -> (std::process::Child, PathBuf) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(self.dir.path(), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        let trace = self.path("frames.jsonl");
        if trace.exists() {
            std::fs::remove_file(&trace).unwrap();
        }
        let script = self.path("script.json");
        std::fs::write(&script, steps).unwrap();
        let app = common::command(env!("CARGO_BIN_EXE_peelwell"), self.dir.path())
            .args([
                "--realtime",
                "--fps",
                "15",
                "--scale",
                "1",
                "--size",
                "1440x900",
                "--script",
            ])
            .arg(script)
            .arg("--trace")
            .arg(&trace)
            .args(["--at", "90"])
            .env("PEELWELL_HEADLESS_CONTROL", "1")
            .env("PEELWELL_SIMULATED_PRINTER", mode)
            .env("LANGUAGE", "en")
            .spawn()
            .unwrap();
        (app, trace)
    }

    fn run_mode(&self, events: &str, at: &str, size: &str, mode: &str) -> String {
        let mut cmd = self.headless(events, at, size, 1.);
        cmd.args(
            if matches!(
                mode,
                "progress" | "changed-roll" | "m3" | "m3-disconnect" | "m3-disconnect-after-one"
            ) {
                &["--realtime", "--fps", "15"][..]
            } else if mode == "hang" {
                // This workflow observes a seconds counter and a 90-second deadline.
                &["--fps", "2"][..]
            } else if mode == "scan-hang" {
                &["--fps", "10"][..]
            } else {
                &[]
            },
        )
        .env("PEELWELL_SIMULATED_PRINTER", mode);
        self.run_headless(cmd, &format!("{mode} at {at}"))
    }

    fn capture(&self, events: &str, at: &str, size: &str, scale: f32) -> (String, image::RgbImage) {
        let png = self.path("canvas.png");
        let mut cmd = self.headless(events, at, size, scale);
        cmd.arg("--snap").arg(&png);
        let tree = self.run_headless(cmd, &format!("capture at {at}"));
        (tree, image::open(png).unwrap().into_rgb8())
    }

    fn headless(&self, events: &str, at: &str, size: &str, scale: f32) -> std::process::Command {
        let script = self.path("script.json");
        std::fs::write(&script, events).unwrap();
        let mut cmd = common::command(env!("CARGO_BIN_EXE_peelwell"), self.dir.path());
        cmd.args(["--scale", &scale.to_string(), "--script"])
            .arg(script)
            .arg("--tree")
            .arg(self.path("tree.json"))
            .args(["--at", &format!("mark:{at}"), "--size", size])
            // The interface follows the system's language; these workflows read English.
            .env("LANGUAGE", "en");
        cmd
    }

    fn run_headless(&self, mut cmd: std::process::Command, context: &str) -> String {
        let output = cmd
            .timed_output()
            .unwrap_or_else(|e| panic!("Headless {context}: {e}"));
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "the app failed:\n{log}");
        assert!(
            !log.contains("no element"),
            "a scripted key wasn't on screen:\n{log}"
        );
        std::fs::read_to_string(self.path("tree.json")).unwrap()
    }
}

fn open(path: &Path) -> String {
    format!(
        r#"{{"t":0.4,"key":"open"}},{{"t":0.7,"type":"file-dialog","path":{:?}}}"#,
        path.to_str().unwrap()
    )
}

/// The element whose path is `path` or ends with `/path`, from a tree the app reported.
fn element(tree: &str, path: &str) -> Option<Value> {
    let tree: Value = serde_json::from_str(tree).unwrap();
    let suffix = format!("/{path}");
    tree["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let at = e["path"].as_str().unwrap_or("");
            at == path || at.ends_with(&suffix)
        })
        .cloned()
}

/// Match text presented by the window, excluding internal element paths and keys.
fn shows_text(tree: &str, text: &str) -> bool {
    let tree: Value = serde_json::from_str(tree).unwrap();
    tree["title"]
        .as_str()
        .is_some_and(|title| title.contains(text))
        || tree["elements"].as_array().unwrap().iter().any(|element| {
            ["label", "text", "help"].iter().any(|field| {
                element[*field]
                    .as_str()
                    .is_some_and(|value| value.contains(text))
            })
        })
}

/// The text the element at `path` shows.
fn text_at(tree: &str, path: &str) -> String {
    let e = element(tree, path).unwrap_or_else(|| panic!("no element at {path}"));
    e["text"].as_str().unwrap_or("").to_string()
}

/// The key of the element holding keyboard focus.
fn focused(tree: &str) -> Option<String> {
    let tree: Value = serde_json::from_str(tree).unwrap();
    tree["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["focused"] == true)
        .and_then(|e| e["key"].as_str().map(str::to_string))
}

/// A design file with a fixed catalogue identity, so a script can find its tile by key.
fn with_identity(mut project: Project, id: &str) -> Project {
    project.identity = Some(Identity {
        id: id.into(),
        source: None,
    });
    project
}

/// Open the design, open Press's printer panel, scan and verify the simulated M3. With the
/// experimental opt-in a second simulated printer is usable too, so the M3 is chosen first.
fn verify_in_press(path: &Path, experimental: bool) -> String {
    let choose = if experimental {
        r#"{"t":2.0,"key":"printer-simulated-m3"},"#
    } else {
        ""
    };
    format!(
        r#"{},{{"t":1.2,"key":"press"}},{{"t":1.4,"key":"printer-chip"}},{{"t":1.6,"key":"scan"}},{choose}{{"t":2.7,"key":"verify"}}"#,
        open(path)
    )
}

/// A label with a kept picture, small type and a QR code, for the artwork view.
fn artwork_design() -> Project {
    let mut project = Project::demo();
    project.master.width_mm = 50.0;
    project.master.height_mm = 30.0;
    project.master.imported = Some(Vec::new());
    let star = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M50 4 61 38 97 38 68 59 79 93 50 72 21 93 32 59 3 38 39 38Z"/></svg>"#;
    let source = peelwell::ImageSource::decode(star.as_bytes()).unwrap();
    let (picture, w, h) = peelwell::image_prep::new_image(source, 180., 180.).unwrap();
    let layer = |name: &str, [x, y, width, height]: [f32; 4], kind| {
        peelwell::Layer::placed(name.into(), [x, y, width, height], kind)
    };
    project.master.layers = vec![
        layer("Logo", [24., 24., w, h], picture),
        layer(
            "Small",
            [230., 40., 340., 56.],
            peelwell::LayerKind::text("Raw · unfiltered · 250 g", 21., false, "left"),
        ),
        layer(
            "QR",
            [440., 200., 128., 128.],
            peelwell::LayerKind::code("https://example.com", peelwell::CodeKind::Qr),
        ),
    ];
    project
}

fn save_test_stock(sandbox: &Sandbox, inventory: &peelwell::stock::Stock) -> PathBuf {
    let state = sandbox.state_dir();
    std::fs::create_dir_all(&state).unwrap();
    let inventory_path = state.join("stock.json");
    std::fs::write(&inventory_path, serde_json::to_vec(inventory).unwrap()).unwrap();
    inventory_path
}

#[path = "workflows/approval.rs"]
mod approval;
#[path = "workflows/artwork.rs"]
mod artwork;
#[path = "workflows/brother.rs"]
mod brother;
#[path = "workflows/catalogue.rs"]
mod catalogue;
#[path = "workflows/connect.rs"]
mod connect;
#[path = "workflows/consumer.rs"]
mod consumer;
#[path = "workflows/dot_check.rs"]
mod dot_check;
#[path = "workflows/editing.rs"]
mod editing;
#[path = "workflows/elements.rs"]
mod elements;
#[path = "workflows/gallery.rs"]
mod gallery;
#[path = "workflows/import_canvas.rs"]
mod import_canvas;
#[path = "workflows/inventory.rs"]
mod inventory;
#[path = "workflows/languages.rs"]
mod languages;
#[path = "workflows/layer_list.rs"]
mod layer_list;
#[path = "workflows/lineup.rs"]
mod lineup;
#[path = "workflows/numbered_copies.rs"]
mod numbered_copies;
#[path = "workflows/order.rs"]
mod order;
#[path = "workflows/order_management.rs"]
mod order_management;
#[path = "workflows/phomemo.rs"]
mod phomemo;
#[path = "workflows/press.rs"]
mod press;
#[path = "workflows/press_supplies.rs"]
mod press_supplies;
#[path = "workflows/proof_pixels.rs"]
mod proof_pixels;
#[path = "workflows/queue.rs"]
mod queue;
#[path = "workflows/roll_change.rs"]
mod roll_change;
#[path = "workflows/spreadsheet_review.rs"]
mod spreadsheet_review;
#[path = "workflows/stock_load.rs"]
mod stock_load;
#[path = "workflows/tables.rs"]
mod tables;
#[path = "workflows/typography.rs"]
mod typography;
#[path = "workflows/updates.rs"]
mod updates;
#[path = "workflows/workspace.rs"]
mod workspace;
