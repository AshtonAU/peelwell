//! Talking to the running Peelwell window: what it shows, and opening or showing things in
//! it, so a person sees an agent's work as it happens.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;

use super::Output;
use super::args::Args;
use crate::control::{self, Reply, Request, SendError, View};

pub(super) fn optional_status() -> Result<Option<crate::control::Status>, String> {
    #[cfg(unix)]
    match control::send(&Request::Status) {
        Ok(reply) if reply.ok => Ok(reply.status),
        Ok(reply) => Err(reply
            .error
            .unwrap_or_else(|| "Cannot read window status.".into())),
        Err(SendError::NotRunning(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
    #[cfg(not(unix))]
    Ok(None)
}

fn reply(reply: Reply) -> Result<Output, String> {
    if !reply.ok {
        return Err(reply
            .error
            .unwrap_or_else(|| "Peelwell refused the request.".into()));
    }
    Ok(Output::json(
        json!({"app": "running", "status": reply.status}),
    ))
}

pub fn app_status(_: &Args) -> Result<Output, String> {
    match control::send(&Request::Status) {
        Ok(r) => reply(r),
        Err(SendError::NotRunning(why)) => {
            Ok(Output::json(json!({"app": "not_running", "detail": why})))
        }
        Err(e) => Err(e.into()),
    }
}

/// The installed app beside this program, else `peelwell` on the PATH.
fn app_program() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("peelwell")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("peelwell"))
}

pub fn app_open(a: &Args) -> Result<Output, String> {
    let path = a.design_path("path")?;
    let design = crate::Project::load(&path)?;
    let variant = a.opt_u32("variant")?.map(|v| v as usize);
    if variant.is_some_and(|i| i >= design.variants.len()) {
        return Err("Choose an existing variant index.".into());
    }
    let request = Request::Open {
        path: path.clone(),
        variant,
    };
    match control::send(&request) {
        Ok(r) => reply(r),
        Err(e @ SendError::NoAnswer(_)) => Err(e.into()),
        Err(SendError::NotRunning(_)) => {
            if cfg!(test) || std::env::var_os("PEELWELL_TEST_HOME").is_some() {
                return Err("No headless test window is listening.".into());
            }
            // Not running: start it with the file, then wait briefly for it to answer.
            let mut child = std::process::Command::new(app_program())
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| format!("Couldn't start Peelwell: {e}"))?;
            let (exited, exit) = std::sync::mpsc::channel();
            std::thread::spawn(move || exited.send(child.wait()));
            for _ in 0..40 {
                match exit.recv_timeout(Duration::from_millis(250)) {
                    Ok(status) => {
                        return Err(format!(
                            "Peelwell exited before answering: {}",
                            status.map_err(|e| e.to_string())?
                        ));
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return Err("Lost contact with the newly started window.".into());
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                if let Ok(r) = control::send(&Request::Status) {
                    if variant.is_none()
                        && r.status.as_ref().and_then(|s| s.path.as_ref()) == Some(&path)
                    {
                        return reply(r);
                    }
                    return reply(control::send(&request)?);
                }
            }
            Ok(Output::json(json!({
                "app": "starting",
                "detail": "Peelwell was started with the design but hasn't answered yet.",
            })))
        }
    }
}

pub fn app_show(a: &Args) -> Result<Output, String> {
    let view: View = serde_json::from_value(json!(a.str("view")?)).map_err(|_| {
        "\"view\" must be one of: library, design, press, orders, history, stock, assets, settings."
            .to_string()
    })?;
    if let Some(page) = a.opt_str("page")? {
        if view != View::Settings || a.has("variant") || a.has("approval") {
            return Err("Use page with view settings alone.".into());
        }
        let page = serde_json::from_value(json!(page))
            .map_err(|_| "Choose a Settings page listed in the schema.")?;
        return reply(control::send(&Request::SettingsPage { page })?);
    }
    let request = Request::Show {
        view,
        variant: a.opt_u32("variant")?.map(|v| v as usize),
        approval: a.opt_u64("approval")?,
    };
    reply(control::send(&request)?)
}

pub fn queue_add(a: &Args) -> Result<Output, String> {
    let path = a.design_path("path")?;
    let approval = a.u64("approval")?;
    let copies = a.opt_u32("copies")?.ok_or("Enter the copy count.")?;
    reply(control::send(&Request::QueueAdd {
        path,
        approval,
        copies,
    })?)
}

pub fn order_action(request: impl FnOnce(PathBuf) -> Request) -> Result<Output, String> {
    let status = control::send(&Request::Status)?;
    if !status.ok {
        return reply(status);
    }
    let open = status
        .status
        .and_then(|s| s.path)
        .ok_or("Open a saved design first.")?;
    let path = super::args::design_file(open)?;
    reply(control::send(&request(path))?)
}

pub fn queue_order(a: &Args) -> Result<Output, String> {
    let collated = a
        .opt_bool("collated")?
        .ok_or("Choose collated or grouped order.")?;
    reply(control::send(&Request::QueueOrder { collated })?)
}

pub fn navigate(name: &str, a: &Args) -> Result<Output, String> {
    let request = match name {
        "app_refresh" => Request::Refresh,
        "app_select_variant" => Request::SelectVariant {
            variant: a.opt_u32("variant")?.ok_or("Supply the variant index.")? as usize,
        },
        _ => Request::SetView {
            view: serde_json::from_value(json!(a.str("view")?))
                .map_err(|_| "Choose artwork, print or dots.")?,
        },
    };
    reply(control::send(&request)?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn navigation_rejects_an_invalid_selection_or_target_before_contacting_the_window() {
        for (name, input, expected) in [
            ("app_select_variant", json!({}), "variant"),
            (
                "app_set_view",
                json!({"view":"paper"}),
                "artwork, print or dots",
            ),
            (
                "app_refresh",
                json!({"path":"unrelated"}),
                "Unknown argument",
            ),
            (
                "app_show",
                json!({"view":"press","page":"library"}),
                "view settings alone",
            ),
        ] {
            let error = super::super::call(name, &input).unwrap_err();
            assert!(error.contains(expected), "{name}: {error}");
        }
    }
}
