//! The example agent runs a whole turn against a loopback fake model.
//!
//! The real binary starts with a throwaway `HOME` and working directory and
//! its `openai` provider pointed at a fake OpenAI-compatible server on
//! 127.0.0.1. The fake calls the agent's own `add_to_tally` tool twice (2,
//! then 3), then answers with the last total the tool returned. So one run
//! goes through the SDK's builder, the default capabilities, the provider,
//! the `#[tool]` the example declares (its state kept across both calls),
//! and back out as the printed answer.

#![expect(
    clippy::expect_used,
    reason = "test setup and I/O helpers: a failed step should fail the test loudly"
)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;

/// Longest the run may take before it counts as hung.
const DEADLINE: Duration = Duration::from_mins(1);

/// A loopback OpenAI-compatible server that records every chat request and
/// answers it by [`completion`].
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

/// The amounts the fake adds to the tally, one call each.
const AMOUNTS: [u32; 2] = [2, 3];

/// The tool results in `request`, in order.
fn tool_results(request: &Value) -> Vec<String> {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The fake's reply to a chat request: `(content type, body)`. It calls
/// `add_to_tally` with the next of [`AMOUNTS`], and once every amount is
/// in, answers with the last total.
fn completion(request: &Value) -> (&'static str, String) {
    let results = tool_results(request);
    let (delta, finish) = if let Some(amount) = AMOUNTS.get(results.len()) {
        let call = json!({
            "index": 0,
            "id": format!("call_{}", results.len() + 1),
            "type": "function",
            "function": {
                "name": "add_to_tally",
                "arguments": json!({"amount": amount}).to_string(),
            },
        });
        (json!({"tool_calls": [call]}), "tool_calls")
    } else {
        let total = results.last().cloned().unwrap_or_default();
        (json!({"content": format!("The tally is {total}.")}), "stop")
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

/// The names of the tools a chat request offers.
fn offered_tools(request: &Value) -> Vec<String> {
    request["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool["function"]["name"].as_str())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_example_runs_a_turn_through_its_own_tool() {
    let fake = FakeOpenAi::start().await;
    // A throwaway home and workspace: the agent reads and writes nothing of
    // the machine it runs on.
    let home = tempfile::TempDir::new().expect("temp home");
    let run = Command::new(env!("CARGO_BIN_EXE_sdk-agent"))
        .args(["--model", "openai:fake", "--base-url", &fake.base_url])
        .args(["Add", "2", "and", "then", "3", "to", "the", "tally."])
        .env("HOME", home.path())
        .env_remove("OPENAI_API_KEY")
        .current_dir(home.path())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("the agent finishes")
        .expect("the agent starts");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        stdout.trim(),
        "The tally is {\"total\":5.0}.",
        "stderr: {stderr}"
    );

    let requests = fake.requests();
    assert_eq!(requests.len(), 3, "{requests:#?}");
    let tools = offered_tools(&requests[0]);
    // The agent's own tool, next to the default capabilities' tools.
    for name in ["add_to_tally", "read", "bash"] {
        assert!(tools.iter().any(|tool| tool == name), "{name}: {tools:?}");
    }
    // The tool kept its total from one call to the next.
    assert_eq!(
        tool_results(&requests[2]),
        [r#"{"total":2.0}"#, r#"{"total":5.0}"#]
    );
    // The prompt as asked, and the workspace context a default capability adds
    // to the system message, where it stays the same from request to request.
    let role_text = |request: &Value, role: &str| {
        request["messages"]
            .as_array()
            .and_then(|messages| messages.iter().find(|m| m["role"] == role))
            .and_then(|message| message["content"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let asked = role_text(&requests[0], "user");
    assert!(
        asked.starts_with("Add 2 and then 3 to the tally."),
        "{asked}"
    );
    assert!(!asked.contains("# Workspace context"), "{asked}");
    let system = role_text(&requests[0], "system");
    assert!(system.contains("# Workspace context"), "{system}");
    assert_eq!(role_text(&requests[2], "system"), system);
}

/// The same turn under a provider name of the host's own: `--protocol` says
/// which wire protocol the name speaks, and the turn reaches its endpoint.
#[tokio::test(flavor = "multi_thread")]
async fn a_named_provider_runs_the_same_turn() {
    let fake = FakeOpenAi::start().await;
    let home = tempfile::TempDir::new().expect("temp home");
    let run = Command::new(env!("CARGO_BIN_EXE_sdk-agent"))
        .args([
            "--model",
            "Local Llama:fake",
            "--protocol",
            "openai-compatible",
        ])
        .args(["--base-url", &fake.base_url])
        .args(["Add", "2", "and", "then", "3", "to", "the", "tally."])
        .env("HOME", home.path())
        .env_remove("OPENAI_API_KEY")
        .current_dir(home.path())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, run)
        .await
        .expect("the agent finishes")
        .expect("the agent starts");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        stdout.trim(),
        "The tally is {\"total\":5.0}.",
        "stderr: {stderr}"
    );
    assert_eq!(fake.requests().len(), 3);
}
