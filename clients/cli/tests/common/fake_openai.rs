//! A loopback OpenAI-compatible server and a throwaway `HOME` pointing lulu
//! at it, for the tests that drive the real binary end to end
//! (`acp_stdio.rs`, `one_shot_permission_mode.rs`, `named_providers.rs`).
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The fake's answer once the tool result is in.
pub(crate) const ANSWER: &str = "The command printed hi.";

/// What the fake answers a request that offers no tools: the side agent's
/// (`/aside`).
pub(crate) const ASIDE_ANSWER: &str = "It skips the commit hooks.";

/// The tool call the fake asks for: a tool's name and its JSON arguments.
#[derive(Clone)]
struct Call {
    name: &'static str,
    arguments: String,
}

/// A loopback OpenAI-compatible server. A request with no tool result gets a
/// tool call (`bash` running its command, unless it was started with another
/// call); one with a tool result gets
/// [`ANSWER`]. Streaming and plain requests are both served, and every
/// request body is recorded.
pub(crate) struct FakeOpenAi {
    pub(crate) base_url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    /// The `authorization` header of EVERY request (model lists included), in
    /// arrival order; `None` when the request carried none.
    authorizations: Arc<Mutex<Vec<Option<String>>>>,
    /// The request line and ALL headers of every request, lower-cased, for a
    /// test that asks whether a secret appeared in any header (`x-api-key`
    /// included).
    raw_heads: Arc<Mutex<Vec<String>>>,
}

impl FakeOpenAi {
    /// A fake whose tool call runs `bash` with `command`.
    pub(crate) async fn start(command: &'static str) -> Self {
        Self::start_calling("bash", &json!({"command": command})).await
    }

    /// A fake whose tool call is `name` with `arguments`.
    pub(crate) async fn start_calling(name: &'static str, arguments: &Value) -> Self {
        let call = Call {
            name,
            arguments: arguments.to_string(),
        };
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind the fake server");
        let base_url = format!("http://{}/v1", listener.local_addr().expect("its address"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let authorizations = Arc::new(Mutex::new(Vec::new()));
        let raw_heads = Arc::new(Mutex::new(Vec::new()));
        let record = requests.clone();
        let heads = authorizations.clone();
        let raw = raw_heads.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(
                    socket,
                    record.clone(),
                    heads.clone(),
                    raw.clone(),
                    call.clone(),
                ));
            }
        });
        Self {
            base_url,
            requests,
            authorizations,
            raw_heads,
        }
    }

    pub(crate) fn requests(&self) -> Vec<Value> {
        self.requests.lock().expect("request log").clone()
    }

    /// The `authorization` header of every request this server saw.
    pub(crate) fn authorizations(&self) -> Vec<Option<String>> {
        self.authorizations.lock().expect("header log").clone()
    }

    /// The request line and all headers (lower-cased) of every request.
    pub(crate) fn raw_heads(&self) -> Vec<String> {
        self.raw_heads.lock().expect("head log").clone()
    }
}

/// Answer one request on `socket`, then close it.
async fn serve(
    mut socket: TcpStream,
    requests: Arc<Mutex<Vec<Value>>>,
    authorizations: Arc<Mutex<Vec<Option<String>>>>,
    raw_heads: Arc<Mutex<Vec<String>>>,
    call: Call,
) {
    let Some((head, body)) = read_request(&mut socket).await else {
        return;
    };
    raw_heads
        .lock()
        .expect("head log")
        .push(head.to_ascii_lowercase());
    authorizations
        .lock()
        .expect("header log")
        .push(head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_string())
        }));
    let (content_type, body) = if head.starts_with("GET ") {
        let models = json!({"object": "list", "data": [{"id": "fake", "object": "model"}]});
        ("application/json", models.to_string())
    } else {
        let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        requests.lock().expect("request log").push(request.clone());
        completion(&request, &call)
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.shutdown().await;
}

/// The request line and headers, and the body by its `content-length`.
async fn read_request(socket: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut raw = Vec::new();
    let mut buf = [0_u8; 8192];
    loop {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        if raw.len() >= end + 4 + length {
            return Some((head, raw[end + 4..end + 4 + length].to_vec()));
        }
    }
}

/// The fake's reply to a chat request: `(content type, body)`.
fn completion(request: &Value, call: &Call) -> (&'static str, String) {
    let has_tool_result = request["messages"]
        .as_array()
        .is_some_and(|messages| messages.iter().any(|m| m["role"] == "tool"));
    let offers_tools = request["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    let (delta, finish) = if !offers_tools {
        (json!({"content": ASIDE_ANSWER}), "stop")
    } else if has_tool_result {
        (json!({"content": ANSWER}), "stop")
    } else {
        let tool_call = json!({
            "index": 0,
            "id": "call_1",
            "type": "function",
            "function": {"name": call.name, "arguments": call.arguments},
        });
        (json!({"tool_calls": [tool_call]}), "tool_calls")
    };
    // No prompt count: a fake server has no tokenizer, and a made-up size far
    // below what was sent reads as a silent cut (`RequestCount`).
    let usage = json!({"prompt_tokens": 0, "completion_tokens": 5, "total_tokens": 5});
    if request["stream"] == true {
        let chunk = |delta: Value, finish: Value| {
            json!({
                "id": "c",
                "object": "chat.completion.chunk",
                "model": "fake",
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
            })
        };
        let mut end = chunk(json!({}), json!(finish));
        end["usage"] = usage;
        let body = format!(
            "data: {}\n\ndata: {end}\n\ndata: [DONE]\n\n",
            chunk(delta, Value::Null)
        );
        ("text/event-stream", body)
    } else {
        let message = json!({
            "role": "assistant",
            "content": delta.get("content"),
            "tool_calls": delta.get("tool_calls"),
        });
        let body = json!({
            "id": "c",
            "object": "chat.completion",
            "choices": [{"index": 0, "message": message, "finish_reason": finish}],
            "usage": usage,
        });
        ("application/json", body.to_string())
    }
}

/// A throwaway `HOME` whose config sends the `openai` provider to `base_url`,
/// with the permission capability in `mode`.
pub(crate) fn home_for(base_url: &str, mode: &str) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("temp home");
    std::fs::create_dir_all(home.path().join(".lulu")).expect("config dir");
    let config = format!(
        "model: {{provider: openai, id: fake}}\n\
         providers: {{openai: {{base_url: {base_url}, models: {{}}}}}}\n\
         capabilities: {{permission: {{enabled: true, configurations: {{mode: {mode}}}}}}}\n"
    );
    std::fs::write(home.path().join(".lulu/config.yaml"), config).expect("write config");
    home
}

/// A throwaway `HOME` with `config` as its whole `~/.lulu/config.yaml`.
///
/// A spawned `lulu` must run with `LULU_KEYRING=memory`: on macOS the Keychain
/// is not scoped by `HOME`, so without it the binary would read the user's real
/// login keychain (`tests/spawned_binaries.rs` fails a test file that forgets).
/// In that mode a custom provider has no key source at all, and a local
/// `base_url` needs none; the `openai` provider alone takes `OPENAI_API_KEY`.
pub(crate) fn home_with(config: &str) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("temp home");
    std::fs::create_dir_all(home.path().join(".lulu")).expect("config dir");
    std::fs::write(home.path().join(".lulu/config.yaml"), config).expect("write config");
    home
}
