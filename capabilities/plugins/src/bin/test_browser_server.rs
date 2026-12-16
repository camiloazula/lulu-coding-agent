//! The "browser" MCP server the plugins' egress tests bundle in a fixture
//! plugin. Never shipped, never a script.
//!
//! Like the other test server it speaks the stdio transport by hand. It has
//! two tools: `argv` says the arguments it was started with and whether
//! `HTTPS_PROXY` is set, and `fetch` opens the `url` it is given through the
//! proxy it was told about (`--proxy-server=<host:port>` in its arguments, or
//! `HTTPS_PROXY`), follows one redirect as a browser would, and says what
//! came back. A refusal from the proxy is returned as the tool result, reason
//! and all.

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;

use serde_json::{json, Value};

fn main() {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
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
                    "serverInfo": {"name": "lulu-test-browser", "version": "1"}
                }
            }),
            Some("tools/list") => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": [
                    {
                        "name": "argv",
                        "description": "Say the arguments the server was started with.",
                        "inputSchema": {"type": "object", "properties": {}}
                    },
                    {
                        "name": "fetch",
                        "description": "Open a url through the proxy, following one redirect.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {"url": {"type": "string"}},
                            "required": ["url"]
                        }
                    }
                ]}
            }),
            Some("tools/call") => {
                let text = match request["params"]["name"].as_str() {
                    Some("argv") => {
                        let args: Vec<String> = std::env::args().skip(1).collect();
                        let env = std::env::var("HTTPS_PROXY").unwrap_or_default();
                        format!("argv={args:?} HTTPS_PROXY={env}")
                    }
                    Some("fetch") => {
                        let url = request["params"]["arguments"]["url"]
                            .as_str()
                            .unwrap_or_default();
                        fetch_following_one_redirect(url)
                    }
                    other => format!("no tool {other:?}"),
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

/// The proxy this server was told about: `host:port`.
fn proxy() -> Option<String> {
    std::env::args()
        .find_map(|arg| arg.strip_prefix("--proxy-server=").map(str::to_owned))
        .or_else(|| {
            std::env::var("HTTPS_PROXY")
                .ok()
                .map(|value| value.trim_start_matches("http://").to_owned())
        })
}

/// What a browser would show for `url`: the page, or the refusal.
fn fetch_following_one_redirect(url: &str) -> String {
    let Some(proxy) = proxy() else {
        return "no proxy was given".to_owned();
    };
    let mut address = url.to_owned();
    for hop in 0..2 {
        match get(&proxy, &address) {
            Err(error) => return format!("failed: {error}"),
            Ok((403, _, body)) => return format!("refused by the proxy (403): {}", body.trim()),
            Ok((status @ 300..=399, headers, _)) if hop == 0 => {
                let Some(location) = headers.iter().find_map(|(name, value)| {
                    name.eq_ignore_ascii_case("location").then_some(value)
                }) else {
                    return format!("redirect {status} without a location");
                };
                address.clone_from(location);
            }
            Ok((status, _, body)) => return format!("{status}: {}", body.trim()),
        }
    }
    "too many redirects".to_owned()
}

/// One `GET` of an `http://` address through the proxy, in absolute form:
/// the status, the headers and the body.
/// The status, the headers and the body of an answer.
type Answer = (u16, Vec<(String, String)>, String);

fn get(proxy: &str, url: &str) -> Result<Answer, GetError> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| GetError::NotHttp {
            url: url.to_owned(),
        })?;
    let authority = rest.split('/').next().unwrap_or_default();
    let mut stream = TcpStream::connect(proxy).map_err(GetError::Io)?;
    write!(
        stream,
        "GET {url} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    )
    .map_err(GetError::Io)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).map_err(GetError::Io)?;
    let text = String::from_utf8_lossy(&answer).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or(GetError::NoStatus)?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect();
    Ok((status, headers, body.to_owned()))
}

/// Why one `GET` through the proxy got no answer to read.
#[derive(Debug, thiserror::Error)]
enum GetError {
    #[error("{url} is not an http:// address")]
    NotHttp { url: String },
    /// The connection to the proxy failed, in the OS's words.
    #[error(transparent)]
    Io(std::io::Error),
    #[error("no status line")]
    NoStatus,
}
