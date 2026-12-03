//! Check package contents without downloading a toolchain, installing on the host or rebuilding.
#![cfg(target_os = "linux")]
use std::{path::Path, process::Command};

#[test]
fn staged_sources_build_inputs_and_installed_runtime_files() {
    let scratch = tempfile::tempdir().unwrap();
    let deps = std::env::current_exe().unwrap();
    let output = Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["-B", "tests/packaging/stages.py"])
        .arg(scratch.path())
        .arg(deps.parent().unwrap())
        .arg(env!("PEELWELL_BUILD_SCRIPT"))
        .arg(Path::new(env!("OUT_DIR")))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
