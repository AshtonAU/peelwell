//! `peelwell-mcp`: Peelwell's tools for AI agents, served over the Model Context Protocol on
//! standard input and output. Add it to an MCP client as a stdio server; `--current-folder`
//! also lets the tools use files in the folder it starts in.
//!
//! Messages are JSON-RPC 2.0, one per line. Standard output carries only protocol messages;
//! anything else goes to standard error.

#![forbid(unsafe_code)]

use std::io::{BufRead, Read, Write};

use base64::Engine;
use serde_json::{Value, json};

/// Protocol revisions this server speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

fn main() -> std::process::ExitCode {
    peelwell::dirs::check_test_home();
    if peelwell::cli::print_information("peelwell-mcp", std::env::args_os().nth(1), print_help) {
        return std::process::ExitCode::SUCCESS;
    }
    let mut current_folder = false;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--current-folder") => current_folder = true,
            _ => peelwell::cli::unknown_argument(&arg),
        }
    }
    if current_folder {
        peelwell::agent::allow_current_folder();
    }
    let mut session = Session::default();
    let mut input = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();
    loop {
        let line = match read_line(&mut input) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(e) => {
                eprintln!("peelwell-mcp: couldn't read input: {e}");
                return std::process::ExitCode::FAILURE;
            }
        };
        let reply = match line {
            Line::TooLong => Some(error(
                Value::Null,
                -32600,
                "The message is larger than 16 MiB.",
            )),
            Line::NotUtf8 => Some(error(
                Value::Null,
                -32700,
                "Parse error: the message isn't UTF-8.",
            )),
            Line::Text(text) if text.trim().is_empty() => None,
            Line::Text(text) => match serde_json::from_str::<Value>(&text) {
                Ok(Value::Array(batch)) => session.batch(&batch),
                Ok(message) => session.handle(&message),
                Err(e) => Some(error(Value::Null, -32700, &format!("Parse error: {e}"))),
            },
        };
        if let Some(reply) = reply {
            let sent = serde_json::to_writer(&mut stdout, &reply)
                .map_err(std::io::Error::other)
                .and_then(|()| stdout.write_all(b"\n"))
                .and_then(|()| stdout.flush());
            if let Err(e) = sent {
                eprintln!("peelwell-mcp: couldn't write output: {e}");
                return std::process::ExitCode::FAILURE;
            }
        }
    }
    std::process::ExitCode::SUCCESS
}

fn print_help() {
    println!(
        "peelwell-mcp: Peelwell's agent tools over MCP (stdio).\n\n\
         Register it with an MCP client as a stdio server, for example:\n  \
         claude mcp add peelwell -- peelwell-mcp\n\n\
         Options:\n  \
         --current-folder  also let the tools use files in the folder the server starts in\n\n\
         Tools: {}",
        peelwell::agent::tools()
            .iter()
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect::<Vec<_>>()
            .join(", ")
    );
}

/// The largest message accepted, in bytes.
const MAX_MESSAGE: u64 = 16 * 1024 * 1024;

enum Line {
    Text(String),
    TooLong,
    NotUtf8,
}

/// Reads one line of at most [`MAX_MESSAGE`] bytes. A longer line is skipped to its end, so
/// the next message still reads cleanly. `None` at the end of input.
fn read_line<R: BufRead>(input: &mut R) -> std::io::Result<Option<Line>> {
    let mut bytes = Vec::new();
    let n = Read::take(&mut *input, MAX_MESSAGE + 1).read_until(b'\n', &mut bytes)?;
    if n == 0 {
        return Ok(None);
    }
    if bytes.len() as u64 > MAX_MESSAGE && bytes.last() != Some(&b'\n') {
        loop {
            bytes.clear();
            let n = Read::take(&mut *input, MAX_MESSAGE).read_until(b'\n', &mut bytes)?;
            if n == 0 || bytes.last() == Some(&b'\n') {
                break;
            }
        }
        return Ok(Some(Line::TooLong));
    }
    Ok(Some(match String::from_utf8(bytes) {
        Ok(text) => Line::Text(text),
        Err(_) => Line::NotUtf8,
    }))
}

/// What the client and server have agreed so far.
#[derive(Default)]
struct Session {
    /// The protocol revision chosen at initialization.
    version: Option<&'static str>,
}

impl Session {
    /// Batches were removed in the 2025-06-18 revision; earlier ones may send them.
    fn batch(&mut self, batch: &[Value]) -> Option<Value> {
        if batch.is_empty() || matches!(self.version, None | Some("2025-06-18")) {
            return Some(error(
                Value::Null,
                -32600,
                "Batches aren't supported in this protocol revision.",
            ));
        }
        let replies: Vec<Value> = batch.iter().filter_map(|m| self.handle(m)).collect();
        (!replies.is_empty()).then_some(Value::Array(replies))
    }

    /// Answers one message; notifications and responses get no reply.
    fn handle(&mut self, message: &Value) -> Option<Value> {
        let invalid = |id: Value, why: &str| Some(error(id, -32600, why));
        let Some(object) = message.as_object() else {
            return invalid(Value::Null, "Invalid request: not a JSON-RPC object.");
        };
        let id = object.get("id").cloned();
        if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return invalid(
                id.unwrap_or(Value::Null),
                "Invalid request: jsonrpc must be \"2.0\".",
            );
        }
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            // A response to a request this server never sends: nothing to answer.
            if object.contains_key("result") || object.contains_key("error") {
                return None;
            }
            return invalid(id.unwrap_or(Value::Null), "Invalid request: no method.");
        };
        // Notifications (no id) are never answered.
        let id = id?;
        if !(id.is_string() || id.is_number()) {
            return invalid(
                Value::Null,
                "Invalid request: the id must be a string or number.",
            );
        }
        let params = object.get("params").cloned().unwrap_or(Value::Null);
        if self.version.is_none() && !matches!(method, "initialize" | "ping") {
            return Some(error(
                id,
                -32002,
                "The server isn't initialized yet; send initialize first.",
            ));
        }
        Some(match method {
            "initialize" if self.version.is_some() => {
                error(id, -32600, "The session is already initialized.")
            }
            "initialize" => {
                let Some(asked) = params["protocolVersion"].as_str() else {
                    return Some(error(id, -32602, "initialize needs a protocolVersion."));
                };
                let version = VERSIONS
                    .iter()
                    .find(|v| **v == asked)
                    .unwrap_or(&VERSIONS[0]);
                self.version = Some(version);
                result(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {"listChanged": false}},
                        "serverInfo": {
                            "name": "peelwell",
                            "title": "Peelwell",
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                        "instructions": peelwell::agent::INSTRUCTIONS,
                    }),
                )
            }
            "ping" => result(id, json!({})),
            "tools/list" => result(id, json!({"tools": peelwell::agent::tools()})),
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return Some(error(id, -32602, "tools/call needs a tool name."));
                };
                let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
                if !arguments.is_null() && !arguments.is_object() {
                    return Some(error(id, -32602, "Tool arguments must be an object."));
                }
                if !peelwell::agent::is_tool(name) {
                    return Some(error(id, -32602, &format!("Unknown tool: {name}")));
                }
                result(id, call(name, &arguments))
            }
            "resources/list" => result(id, json!({"resources": []})),
            "prompts/list" => result(id, json!({"prompts": []})),
            _ => error(id, -32601, &format!("Method not found: {method}")),
        })
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// A tool's result as MCP content. Tool failures are results marked `isError`, so the agent
/// reads the message and can correct its call.
fn call(name: &str, arguments: &Value) -> Value {
    // A panic in one tool must not end the session.
    let outcome = std::panic::catch_unwind(|| peelwell::agent::call(name, arguments))
        .unwrap_or_else(|_| Err(format!("{name} failed unexpectedly.")));
    match outcome {
        Ok(output) => {
            let mut content = vec![json!({"type": "text", "text": output.text})];
            if let Some(png) = output.image {
                content.push(json!({
                    "type": "image",
                    "mimeType": "image/png",
                    "data": base64::engine::general_purpose::STANDARD.encode(png),
                }));
            }
            json!({"content": content, "isError": false})
        }
        Err(message) => json!({
            "content": [{"type": "text", "text": message}],
            "isError": true,
        }),
    }
}
