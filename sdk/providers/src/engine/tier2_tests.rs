//! Tier 2 adapters against loopback servers replaying each engine's recorded
//! answers: `vLLM`, `SGLang`, Splash, the two official clouds and `OpenRouter` are
//! detected, their limits read with the source each deserves, their count
//! endpoints used where they have one, and their errors classified. A server
//! shaped like an engine with no adapter is generic, and read generically.

use std::sync::{Arc, Mutex};

use futures::StreamExt;
use model::{BackendProtocol, Engine, EngineChoice, Limit, LimitSource, Model, ModelError};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::tier1_tests::{engine_window, fixture, http_error};
use crate::engine::{count_request_tokens, ensure_detected, read_engine_limits, remember_engine};

mod engines;
mod generic;

/// Every request a server received: its head and its body.
pub(super) type Requests = Arc<Mutex<Vec<String>>>;

/// A loopback server answering each route (a full path with its query
/// first, then the bare path) with its body, 404 otherwise; every answer
/// carries `headers`. Each request it reads is recorded.
pub(super) async fn serve(
    routes: Vec<(&'static str, String)>,
    headers: &'static str,
) -> (String, Requests) {
    let routes = routes
        .into_iter()
        .map(|(route, body)| (route, 200, body))
        .collect();
    serve_with_status(routes, headers).await
}

/// [`serve`], with each route's status.
pub(super) async fn serve_with_status(
    routes: Vec<(&'static str, u16, String)>,
    headers: &'static str,
) -> (String, Requests) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind the engine server");
    let addr = listener.local_addr().expect("listener addr");
    let requests: Requests = Arc::default();
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let request = read_request(&mut socket).await;
            let full = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            let bare = full.split('?').next().unwrap_or("/").to_string();
            if let Ok(mut seen) = seen.lock() {
                seen.push(request);
            }
            let (status, body) = routes
                .iter()
                .find(|(route, _, _)| *route == full)
                .or_else(|| routes.iter().find(|(route, _, _)| *route == bare))
                .map_or((404, String::new()), |(_, status, body)| {
                    (*status, body.clone())
                });
            let kind = if body.starts_with("data:") {
                "text/event-stream"
            } else {
                "application/json"
            };
            let response = format!(
                "HTTP/1.1 {status} X\r\n{headers}content-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (format!("http://{addr}"), requests)
}

/// One request, read whole: its head, then as much body as it names.
async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    let mut request = Vec::new();
    let mut buf = vec![0_u8; 16 * 1024];
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        request.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&request).to_string();
        let Some(head_end) = text.find("\r\n\r\n") else {
            continue;
        };
        let length = text[..head_end]
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        if request.len() >= head_end + 4 + length {
            break;
        }
    }
    String::from_utf8_lossy(&request).to_string()
}

/// The JSON body of the recorded request to `path`.
fn body_sent_to(requests: &Requests, path: &str) -> serde_json::Value {
    let requests = requests.lock().expect("requests");
    let request = requests
        .iter()
        .find(|request| request.split_whitespace().nth(1) == Some(path))
        .unwrap_or_else(|| panic!("no request to {path}"));
    let body = request.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    serde_json::from_str(body).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn limit(tokens: usize, source: LimitSource) -> Limit {
    Limit::new(tokens, source)
}

/// A request the way a provider sends it, with the fields that shape only
/// the reply.
fn chat_request() -> serde_json::Value {
    serde_json::json!({
        "model": "m",
        "messages": [{ "role": "user", "content": "hi" }],
        "stream": true,
        "max_tokens": 4_096,
        "temperature": 0.2
    })
}
