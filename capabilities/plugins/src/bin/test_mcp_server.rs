//! The MCP server the plugins' tests bundle in a fixture plugin. Never
//! shipped, never a script.
//!
//! It speaks the stdio transport by hand: newline-delimited JSON-RPC, the
//! `initialize` handshake, `tools/list` and `tools/call`. The first argument
//! is the behaviour: `exit` stops at once (a server that fails to start); any
//! other value, or none, serves. It writes its process id to
//! `$PLUGIN_DATA/pid` when it starts, so a test can see it gone.
#![allow(
    clippy::print_stdout,
    reason = "a stdio MCP server answers on stdout on purpose"
)]

use std::io::{BufRead, Write};

use serde_json::{json, Value};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("exit") {
        std::process::exit(1);
    }
    if let Some(data) = std::env::var_os("PLUGIN_DATA") {
        let _ = std::fs::write(
            std::path::Path::new(&data).join("pid"),
            std::process::id().to_string(),
        );
    }
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // A notification has no id and gets no answer.
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let reply = match request.get("method").and_then(Value::as_str) {
            Some("initialize") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": request["params"]["protocolVersion"],
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "lulu-test-plugin-mcp", "version": "1"}
                }
            }),
            Some("tools/list") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": [
                    {
                        "name": "lookup",
                        "description": "Look a note up.",
                        "inputSchema": {"type": "object", "properties": {}},
                        "annotations": {"readOnlyHint": true}
                    },
                    {
                        "name": "where",
                        "description": "Say the folder the server runs in and the names of its environment.",
                        "inputSchema": {"type": "object", "properties": {}}
                    }
                ]}
            }),
            Some("tools/call") => {
                let text = if request["params"]["name"] == "where" {
                    // The folder it runs in, then the names of its environment.
                    let dir = std::env::current_dir()
                        .map(|dir| dir.display().to_string())
                        .unwrap_or_default();
                    let mut names: Vec<String> = std::env::vars_os()
                        .map(|(name, _)| name.to_string_lossy().into_owned())
                        .collect();
                    names.sort();
                    format!("{dir} env=[{}]", names.join("]["))
                } else {
                    "found".to_owned()
                };
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"content": [{"type": "text", "text": text}]}
                })
            }
            Some("ping") => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": "method not found"}
            }),
        };
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{reply}");
        let _ = out.flush();
    }
}
