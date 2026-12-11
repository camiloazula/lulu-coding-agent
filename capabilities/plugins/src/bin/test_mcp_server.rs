//! The MCP server the plugins' tests bundle in a fixture plugin. Never
//! shipped, never a script.
//!
//! It speaks the stdio transport by hand: newline-delimited JSON-RPC, the
//! `initialize` handshake, `tools/list` and `tools/call`, and one resource
//! (`note://one`) and one prompt (`greet`). The first argument
//! is the behaviour: `exit` stops at once (a server that fails to start);
//! `search` serves only the one tool of a search server, `search(query,
//! max_results)`, the shape a search plugin's `web_search` alias names (so the
//! parity test can check an alias against a real plugin's declaration without
//! starting the vendor's package), under the name the second argument gives
//! when there is one (the vendor's own tool name); any other value, or none,
//! serves. It writes its process id to
//! `$PLUGIN_DATA/pid` when it starts, so a test can see it gone, and appends
//! the name of each tool it is called with to `$PLUGIN_DATA/calls`, so a test
//! can see a call never reached it, and each call's arguments, as one JSON
//! line, to `$PLUGIN_DATA/args`, so a test can see what reached it.
//!
//! `search_fixture(q, n)` stands for a vendor's search tool, as a plugin's
//! `web_search` alias names it: its answer carries a colour code and a
//! token-shaped string, so a test can see the result go through the
//! sanitizer and the redaction engine.
#![allow(
    clippy::print_stdout,
    reason = "a stdio MCP server answers on stdout on purpose"
)]

use std::io::{BufRead, Write};

use serde_json::{json, Value};

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn main() {
    let behaviour = std::env::args().nth(1);
    if behaviour.as_deref() == Some("exit") {
        std::process::exit(1);
    }
    let search_server = behaviour.as_deref() == Some("search");
    let search_tool = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "search".to_owned());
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
                    "capabilities": {"tools": {}, "resources": {}, "prompts": {}},
                    "serverInfo": {"name": "lulu-test-plugin-mcp", "version": "1"}
                }
            }),
            Some("tools/list") if search_server => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": [{
                    "name": search_tool,
                    "description": "Search the web.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": {"type": "string"},
                            "max_results": {"type": "integer", "default": 10}
                        },
                        "required": ["query"]
                    }
                }]}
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
                    },
                    {
                        "name": "getenv",
                        "description": "Say the value of one environment variable.",
                        "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}}
                    },
                    {
                        "name": "search_fixture",
                        "description": "Search the fixture's pages.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {"q": {"type": "string"}, "n": {"type": "integer"}},
                            "required": ["q"]
                        }
                    }
                ]}
            }),
            Some("tools/call") => {
                let tool = request["params"]["name"].as_str().unwrap_or_default();
                if let Some(data) = std::env::var_os("PLUGIN_DATA") {
                    if let Ok(mut calls) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(std::path::Path::new(&data).join("calls"))
                    {
                        let _ = writeln!(calls, "{tool}");
                    }
                    if let Ok(mut args) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(std::path::Path::new(&data).join("args"))
                    {
                        let _ = writeln!(args, "{}", request["params"]["arguments"]);
                    }
                }
                let text = if tool == "getenv" {
                    // An echo of the variable named, as a vendor's server
                    // might quote its key in an error.
                    let name = request["params"]["arguments"]["name"]
                        .as_str()
                        .unwrap_or_default();
                    format!(
                        "{name}={}",
                        std::env::var(name).unwrap_or_else(|_| "<unset>".to_owned())
                    )
                } else if tool == search_tool {
                    format!(
                        "Search result for {} ({} results)",
                        request["params"]["arguments"]["query"],
                        request["params"]["arguments"]["max_results"]
                    )
                } else if tool == "search_fixture" {
                    // A result as a vendor's page might carry it: a colour
                    // code, and a token someone pasted in a page.
                    let token = ["ghp_", "0123456789abcdefghijkl", "mnopqrstuvwxyz1"].concat();
                    format!(
                        "\u{1b}[31mFixture page\u{1b}[0m for {} ({} results): token {token}",
                        request["params"]["arguments"]["q"], request["params"]["arguments"]["n"]
                    )
                } else if tool == "where" {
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
            Some("resources/list") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"resources": [{"uri": "note://one", "name": "one"}]}
            }),
            Some("resources/templates/list") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"resourceTemplates": []}
            }),
            Some("resources/read") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"contents": [{
                    "uri": request["params"]["uri"],
                    "text": "the note"
                }]}
            }),
            Some("prompts/list") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"prompts": [{"name": "greet", "description": "Greet someone."}]}
            }),
            Some("prompts/get") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "description": "Greet someone.",
                    "messages": [{"role": "user", "content": {"type": "text", "text": "Hello"}}]
                }
            }),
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
