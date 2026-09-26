//! `lulu acp` driven end to end, the way an editor drives it.
//!
//! The real binary runs over stdio with a throwaway `HOME` whose config points
//! the `openai` provider at a loopback fake. The fake's first reply is a
//! `bash` tool call and its second a sentence, so each prompt goes through
//! the run loop, the provider, the permission capability, and the client's
//! permission answer coming back over the connection. That answer path once
//! broke in Zed (every decision became "unhandled message"). The ACP crate's
//! wire tests cover the handlers with a scripted agent behind them; this
//! covers the whole chain behind the binary.

#![allow(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Longest a scenario may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// The fake's answer once the tool result is in.
const ANSWER: &str = "The command printed hi.";

/// A loopback OpenAI-compatible server. A request with no tool result gets a
/// `bash` tool call; one with a tool result gets [`ANSWER`]. Streaming and
/// plain requests are both served, and every request body is recorded.
struct FakeOpenAi {
    base_url: String,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl FakeOpenAi {
    async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind the fake server");
        let base_url = format!("http://{}/v1", listener.local_addr().expect("its address"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let record = requests.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, record.clone()));
            }
        });
        Self { base_url, requests }
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().expect("request log").clone()
    }
}

/// Answer one request on `socket`, then close it.
async fn serve(mut socket: TcpStream, requests: Arc<Mutex<Vec<Value>>>) {
    let Some((head, body)) = read_request(&mut socket).await else {
        return;
    };
    let (content_type, body) = if head.starts_with("GET ") {
        let models = json!({"object": "list", "data": [{"id": "fake", "object": "model"}]});
        ("application/json", models.to_string())
    } else {
        let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        requests.lock().expect("request log").push(request.clone());
        completion(&request)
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
fn completion(request: &Value) -> (&'static str, String) {
    let has_tool_result = request["messages"]
        .as_array()
        .is_some_and(|messages| messages.iter().any(|m| m["role"] == "tool"));
    let (delta, finish) = if has_tool_result {
        (json!({"content": ANSWER}), "stop")
    } else {
        let call = json!({
            "index": 0,
            "id": "call_1",
            "type": "function",
            "function": {"name": "bash", "arguments": json!({"command": "echo hi"}).to_string()},
        });
        (json!({"tool_calls": [call]}), "tool_calls")
    };
    let usage = json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15});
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

/// A throwaway `HOME` whose config sends the `openai` provider to `base_url`
/// and asks before every tool call.
fn home_for(base_url: &str) -> tempfile::TempDir {
    let home = tempfile::TempDir::new().expect("temp home");
    std::fs::create_dir_all(home.path().join(".lulu")).expect("config dir");
    let config = format!(
        "model: {{provider: openai, id: fake}}\n\
         providers: {{openai: {{api_key: x, base_url: {base_url}, models: {{}}}}}}\n\
         capabilities: {{permission: {{enabled: true, configurations: {{mode: default}}}}}}\n"
    );
    std::fs::write(home.path().join(".lulu/config.yaml"), config).expect("write config");
    home
}

/// `lulu acp` on stdio, speaking newline-delimited JSON-RPC.
struct Editor {
    child: Child,
    stdin: ChildStdin,
    stdout: Lines<BufReader<ChildStdout>>,
}

impl Editor {
    fn launch(home: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lulu"))
            .arg("acp")
            .env("HOME", home)
            .current_dir(home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("start lulu acp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout")).lines();
        Self {
            child,
            stdin,
            stdout,
        }
    }

    async fn send(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.stdin
            .write_all(line.as_bytes())
            .await
            .expect("write to lulu");
        self.stdin.flush().await.expect("flush to lulu");
    }

    async fn request(&mut self, id: u64, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
    }

    /// The next message lulu sends.
    async fn next(&mut self) -> Value {
        loop {
            let line = self
                .stdout
                .next_line()
                .await
                .expect("read from lulu")
                .expect("lulu closed stdout");
            if let Ok(message) = serde_json::from_str(&line) {
                return message;
            }
        }
    }

    /// Read until the response to request `id`, handing everything before it
    /// to `on_message`.
    async fn response_to(&mut self, id: u64, mut on_message: impl FnMut(&Value)) -> Value {
        loop {
            let message = self.next().await;
            if message["id"] == id && message.get("method").is_none() {
                return message;
            }
            on_message(&message);
        }
    }
}

/// What the editor saw of one prompt.
#[derive(Debug, Default)]
struct Prompted {
    permission_requested: bool,
    tool_statuses: Vec<String>,
    answer: String,
    stop_reason: Option<String>,
}

/// Open a session in `home`, send `prompt`, answer the permission request
/// with `decision`, and report what came back.
async fn prompt_once(home: &Path, prompt: Value, decision: &str) -> Prompted {
    let mut editor = Editor::launch(home);
    editor
        .request(
            1,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                },
            }),
        )
        .await;
    let initialized = editor.response_to(1, |_| {}).await;
    assert!(initialized.get("result").is_some(), "{initialized}");

    editor
        .request(2, "session/new", json!({"cwd": home, "mcpServers": []}))
        .await;
    let session = editor.response_to(2, |_| {}).await;
    let session_id = session["result"]["sessionId"].clone();
    assert!(session_id.is_string(), "{session}");

    editor
        .request(
            3,
            "session/prompt",
            json!({"sessionId": session_id, "prompt": prompt}),
        )
        .await;
    let mut seen = Prompted::default();
    let response = loop {
        let message = editor.next().await;
        if message["id"] == 3 && message.get("method").is_none() {
            break message;
        }
        match message["method"].as_str() {
            Some("session/request_permission") => {
                seen.permission_requested = true;
                editor
                    .send(json!({
                        "jsonrpc": "2.0",
                        "id": message["id"],
                        "result": {"outcome": {"outcome": "selected", "optionId": decision}},
                    }))
                    .await;
            }
            Some("session/update") => {
                let update = &message["params"]["update"];
                match update["sessionUpdate"].as_str() {
                    Some("tool_call" | "tool_call_update") => {
                        if let Some(status) = update["status"].as_str() {
                            seen.tool_statuses.push(status.to_string());
                        }
                    }
                    Some("agent_message_chunk") => {
                        if let Some(text) = update["content"]["text"].as_str() {
                            seen.answer.push_str(text);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    };
    seen.stop_reason = response["result"]["stopReason"]
        .as_str()
        .map(str::to_string);
    let _ = editor.child.start_kill();
    seen
}

fn run_echo_hi() -> Value {
    json!([{"type": "text", "text": "run echo hi"}])
}

#[tokio::test]
async fn an_allowed_tool_call_runs_and_the_turn_ends_with_the_answer() {
    let fake = FakeOpenAi::start().await;
    let home = home_for(&fake.base_url);
    let seen = tokio::time::timeout(DEADLINE, prompt_once(home.path(), run_echo_hi(), "allow"))
        .await
        .expect("the prompt finishes");

    assert!(seen.permission_requested, "{seen:?}");
    assert_eq!(
        seen.tool_statuses.last().map(String::as_str),
        Some("completed"),
        "{seen:?}"
    );
    assert_eq!(seen.answer, ANSWER, "{seen:?}");
    assert_eq!(seen.stop_reason.as_deref(), Some("end_turn"), "{seen:?}");
    // The command ran, and its output went back to the model.
    let requests = fake.requests();
    let tool_result = requests
        .iter()
        .flat_map(|r| r["messages"].as_array().cloned().unwrap_or_default())
        .find(|m| m["role"] == "tool")
        .expect("a tool result reached the model");
    assert!(tool_result.to_string().contains("hi"), "{tool_result}");
}

#[tokio::test]
async fn a_rejected_tool_call_fails_and_the_turn_still_ends() {
    let fake = FakeOpenAi::start().await;
    let home = home_for(&fake.base_url);
    let seen = tokio::time::timeout(DEADLINE, prompt_once(home.path(), run_echo_hi(), "reject"))
        .await
        .expect("the prompt finishes");

    assert!(seen.permission_requested, "{seen:?}");
    assert_eq!(
        seen.tool_statuses.last().map(String::as_str),
        Some("failed"),
        "{seen:?}"
    );
    assert_eq!(seen.stop_reason.as_deref(), Some("end_turn"), "{seen:?}");
}

#[tokio::test]
async fn a_mentioned_file_reaches_the_model_under_its_path() {
    let fake = FakeOpenAi::start().await;
    let home = home_for(&fake.base_url);
    let file = home.path().join("notes.txt");
    std::fs::write(&file, "the-mentioned-file-marker\n").expect("write the mentioned file");
    // Zed mentions a file as a resource block with no text.
    let prompt = json!([
        {"type": "resource", "resource": {"uri": format!("file://{}", file.display()), "text": ""}},
        {"type": "text", "text": "run echo hi"},
    ]);
    let seen = tokio::time::timeout(DEADLINE, prompt_once(home.path(), prompt, "allow"))
        .await
        .expect("the prompt finishes");
    assert_eq!(seen.stop_reason.as_deref(), Some("end_turn"), "{seen:?}");

    let first = fake
        .requests()
        .first()
        .cloned()
        .expect("the model was asked");
    let sent = first.to_string();
    assert!(sent.contains("the-mentioned-file-marker"), "{sent}");
    assert!(sent.contains("notes.txt"), "{sent}");
}
