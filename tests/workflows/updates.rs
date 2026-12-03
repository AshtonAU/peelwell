//! Settings ▸ About ▸ Updates, against a local fixture: never the network, `gh` or a shell.

use super::*;
use sha2::{Digest, Sha256};

/// A release of 0.6.1 for this machine, its archive verified for real, and a fixture serving it
/// to a copy of 0.6.0 installed for the user.
fn fixture(sandbox: &Sandbox, extra: serde_json::Value) -> PathBuf {
    let top = format!("peelwell-0.6.1-linux-{}", std::env::consts::ARCH);
    let name = format!("{top}.tar.gz");
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (path, data) in [("install.sh", &b"#!/bin/sh\n"[..]), ("bin/peelwell", b"x")] {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        builder
            .append_data(&mut header, format!("{top}/{path}"), data)
            .unwrap();
    }
    let bytes = builder.into_inner().unwrap().finish().unwrap();
    let hash: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(sandbox.path(&name), &bytes).unwrap();
    std::fs::write(sandbox.path("sum"), format!("{hash}  {name}\n")).unwrap();
    let mut spec = serde_json::json!({
        "current": "0.6.0",
        "channel": "user",
        "releases": [{
            "tag_name": "v0.6.1",
            "body": "## Peelwell 0.6.1\n- Reconnects the last USB printer.",
            "assets": [
                {"name": name, "size": bytes.len(), "url": "https://api.github.com/a/1"},
                {"name": format!("{name}.sha256"), "size": 90, "url": "https://api.github.com/a/2"}
            ]
        }],
        "files": {"https://api.github.com/a/1": name, "https://api.github.com/a/2": "sum"}
    });
    for (key, value) in extra.as_object().unwrap() {
        spec[key] = value.clone();
    }
    let path = sandbox.path("fixture.json");
    std::fs::write(&path, spec.to_string()).unwrap();
    path
}

fn run_with(sandbox: &Sandbox, fixture: Option<&Path>, events: &str) -> String {
    let mut cmd = sandbox.headless(events, "done", "1280x800", 1.);
    cmd.env_remove(peelwell::update::FIXTURE_VAR);
    if let Some(path) = fixture {
        cmd.env(peelwell::update::FIXTURE_VAR, path);
    }
    sandbox.run_headless(cmd, "updates")
}

const CHECK: &str = r#"[{"t":0.4,"key":"open-settings"},{"t":0.8,"key":"settings-about"},{"t":1.2,"key":"check-updates"}"#;

#[test]
fn a_newer_release_shows_its_notes_and_installs_after_verification() {
    let sandbox = Sandbox::new();
    let fixture = fixture(&sandbox, serde_json::json!({}));
    let tree = run_with(
        &sandbox,
        Some(&fixture),
        &format!(r#"{CHECK},{{"t":1.8,"type":"mark","name":"done"}}]"#),
    );
    assert_eq!(
        text_at(&tree, "update-status/words/title"),
        "0.6.1 is available"
    );
    assert!(shows_text(&tree, "Reconnects the last USB printer."));
    assert!(shows_text(&tree, "What's new in 0.6.1"));
    assert!(element(&tree, "install-update").is_some());
    let tree = run_with(
        &sandbox,
        Some(&fixture),
        &format!(
            r#"{CHECK},{{"t":1.6,"key":"install-update"}},{{"t":2.4,"type":"mark","name":"done"}}]"#
        ),
    );
    assert_eq!(
        text_at(&tree, "update-status/words/title"),
        "Restart Peelwell to finish"
    );
    assert!(element(&tree, "restart-update").is_some());
}

#[test]
fn a_package_managed_copy_is_pointed_at_its_package_manager() {
    let sandbox = Sandbox::new();
    let fixture = fixture(&sandbox, serde_json::json!({"channel": "package-arch"}));
    let tree = run_with(
        &sandbox,
        Some(&fixture),
        &format!(r#"{CHECK},{{"t":1.8,"type":"mark","name":"done"}}]"#),
    );
    assert!(shows_text(&tree, "yay -Syu peelwell"));
    assert!(element(&tree, "install-update").is_none());
    assert!(element(&tree, "release-page").is_some());
}

#[test]
fn a_tampered_download_is_refused() {
    let sandbox = Sandbox::new();
    let fixture = fixture(&sandbox, serde_json::json!({}));
    std::fs::write(
        sandbox.path("sum"),
        format!(
            "{}  peelwell-0.6.1-linux-{}.tar.gz\n",
            "0".repeat(64),
            std::env::consts::ARCH
        ),
    )
    .unwrap();
    let tree = run_with(
        &sandbox,
        Some(&fixture),
        &format!(
            r#"{CHECK},{{"t":1.6,"key":"install-update"}},{{"t":2.4,"type":"mark","name":"done"}}]"#
        ),
    );
    assert_eq!(
        text_at(&tree, "update-status/words/title"),
        "Couldn't install 0.6.1"
    );
    assert!(shows_text(&tree, "Nothing was installed"));
}

#[test]
fn a_hidden_release_list_asks_for_a_sign_in_and_tests_never_reach_github() {
    let sandbox = Sandbox::new();
    let fixture = fixture(&sandbox, serde_json::json!({"check": "sign-in"}));
    let tree = run_with(
        &sandbox,
        Some(&fixture),
        &format!(r#"{CHECK},{{"t":1.8,"type":"mark","name":"done"}}]"#),
    );
    assert_eq!(
        text_at(&tree, "update-status/words/title"),
        "Can't reach the release page"
    );
    assert!(shows_text(&tree, "gh auth login"));
    // Without a fixture, a headless, simulated-printer run reports that checks are off.
    let tree = run_with(
        &sandbox,
        None,
        &format!(r#"{CHECK},{{"t":1.8,"type":"mark","name":"done"}}]"#),
    );
    assert!(shows_text(&tree, "Update checks are off"));
}
