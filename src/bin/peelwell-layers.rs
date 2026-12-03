//! Open a saved design on its artwork in the main workspace.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use std::{
    env,
    process::{Command, ExitCode},
};

fn launch() -> Result<ExitCode, String> {
    let app = env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("peelwell{}", env::consts::EXE_SUFFIX));
    Command::new(app)
        .arg("--edit-layers")
        .args(env::args_os().skip(1))
        .status()
        .map(|s| ExitCode::from(s.code().and_then(|c| c.try_into().ok()).unwrap_or(1)))
        .map_err(|e| e.to_string())
}
fn main() -> ExitCode {
    match launch() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Peelwell: {e}");
            ExitCode::FAILURE
        }
    }
}
