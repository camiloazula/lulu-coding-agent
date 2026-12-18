//! The host over real TCP, with a scripted model in front of the real io
//! and permission capabilities over a temporary workspace.

use super::*;
use agent::model::{
    BoxStream, CompletionRequest, CompletionResponse, Model, ModelError, StopReason,
    StreamErrorKind, StreamEvent, Usage,
};
use agent::Agent;
use capability_io::LocalIo;
use capability_permission::PermissionCapability;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Replays one scripted assistant turn per model call.
struct ScriptedModel {
    turns: Mutex<VecDeque<Vec<StreamEvent>>>,
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "scripted"
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, ModelError> {
        Err(ModelError::stream(
            StreamErrorKind::Provider,
            "the host streams",
            false,
        ))
    }

    fn stream(&self, _request: CompletionRequest) -> BoxStream {
        let frames = self
            .turns
            .lock()
            .expect("turns lock")
            .pop_front()
            .expect("the test scripted enough turns");
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

fn done(stop: StopReason) -> StreamEvent {
    StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(stop),
    }
}

fn call_turn(id: &str, name: &str, args: &Value) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: args.to_string(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        done(StopReason::ToolUse),
    ]
}

fn text_turn(chunks: &[&str]) -> Vec<StreamEvent> {
    let mut frames: Vec<_> = chunks
        .iter()
        .map(|chunk| StreamEvent::TextDelta((*chunk).to_string()))
        .collect();
    frames.push(done(StopReason::EndTurn));
    frames
}

/// A freshly built host over `workspace`, serving on an ephemeral port.
/// Returns its address.
async fn start_host(workspace: &Path, turns: Vec<Vec<StreamEvent>>) -> std::net::SocketAddr {
    start_host_with(workspace, turns, Limits::default()).await
}

/// [`start_host`] with `limits` in place of the defaults.
async fn start_host_with(
    workspace: &Path,
    turns: Vec<Vec<StreamEvent>>,
    limits: Limits,
) -> std::net::SocketAddr {
    // Built as `main` builds it: through the builder, with no config file and
    // a temporary directory for storage.
    let storage = tempfile::tempdir().expect("a storage directory");
    let bundle = Agent::builder()
        .config(host_config())
        .own_model(Arc::new(ScriptedModel {
            turns: Mutex::new(turns.into()),
        }))
        .capability(LocalIo::with_workspace(vec![workspace.to_path_buf()]).expect("a workspace"))
        .capability(PermissionCapability::default())
        .storage_dir(storage.path())
        .build()
        .expect("the host's agent builds");
    assert!(bundle.config.model.is_none(), "no config file was read");

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind the host");
    let addr = listener.local_addr().expect("host address");
    tokio::spawn(async move {
        // The storage lives as long as the host does.
        let _storage = storage;
        serve_with(listener, Arc::new(bundle), limits).await
    });
    addr
}

/// Send raw request bytes; return the status code and the body.
async fn exchange(addr: std::net::SocketAddr, request: &[u8]) -> (u16, String) {
    let mut socket = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect to the host");
    socket.write_all(request).await.expect("send the request");
    response(&mut socket).await
}

/// Read the whole response on `socket`; return the status code and the body.
async fn response(socket: &mut tokio::net::TcpStream) -> (u16, String) {
    let mut response = String::new();
    socket
        .read_to_string(&mut response)
        .await
        .expect("read the response");
    let (head, body) = response.split_once("\r\n\r\n").expect("a response head");
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("a status code");
    (status, body.to_string())
}

fn request(method: &str, path: &str, body: &str) -> Vec<u8> {
    format!(
        "{method} {path} HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// `POST /turn` with `body`; the frames of the event stream.
async fn post_turn(addr: std::net::SocketAddr, body: &Value) -> Vec<Value> {
    let (status, stream) = exchange(addr, &request("POST", TURN_PATH, &body.to_string())).await;
    assert_eq!(status, 200, "{stream}");
    stream
        .split("\n\n")
        .filter_map(|event| event.strip_prefix("data: "))
        .map(|data| serde_json::from_str(data).expect("a JSON frame"))
        .collect()
}

fn kinds(frames: &[Value]) -> Vec<&str> {
    frames
        .iter()
        .map(|frame| frame["type"].as_str().expect("a frame type"))
        .collect()
}

fn terminal(frames: &[Value]) -> &Value {
    frames.last().expect("a terminal frame")
}

/// A run that starts with a `write` of `hello.txt` and ends deferred;
/// returns the deferred frame.
async fn deferred_write(workspace: &Path) -> Value {
    let args = json!({"path": "hello.txt", "content": "hi\n"});
    let host = start_host(workspace, vec![call_turn("w1", "write", &args)]).await;
    let frames = post_turn(host, &json!({"history": [], "message": "create hello.txt"})).await;
    terminal(&frames).clone()
}

/// The approval round trip crosses two requests to two
/// separately built hosts, with the conversation carried by the client.
#[tokio::test]
async fn a_deferred_write_resumes_on_a_freshly_started_host() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let file = workspace.path().join("hello.txt");

    let deferred = deferred_write(workspace.path()).await;
    assert_eq!(deferred["type"], "deferred");
    assert_eq!(
        deferred["calls"],
        json!([{
            "call_id": "w1",
            "tool_name": "write",
            "args": {"path": "hello.txt", "content": "hi\n"},
        }])
    );
    assert!(!file.exists(), "a deferred call does not run");
    let history = deferred["history"].clone();

    let fresh = start_host(workspace.path(), vec![text_turn(&["Created hello.txt."])]).await;
    let frames = post_turn(
        fresh,
        &json!({
            "history": history,
            "decisions": [{"call_id": "w1", "decision": "approve"}],
        }),
    )
    .await;

    assert!(kinds(&frames).contains(&"tool_end"), "{frames:?}");
    let output = terminal(&frames);
    assert_eq!(output["type"], "output", "{output}");
    assert_eq!(output["text"], "Created hello.txt.");
    assert_eq!(
        std::fs::read_to_string(&file).expect("the approved write ran"),
        "hi\n"
    );
    let sent = history.as_array().expect("history is a list");
    let returned = output["history"].as_array().expect("history is a list");
    assert!(returned.len() > sent.len());
    assert_eq!(&returned[..sent.len()], sent.as_slice());
}

#[tokio::test]
async fn a_denied_call_never_runs_and_the_run_still_answers() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let deferred = deferred_write(workspace.path()).await;

    let fresh = start_host(workspace.path(), vec![text_turn(&["Left it alone."])]).await;
    let frames = post_turn(
        fresh,
        &json!({
            "history": deferred["history"],
            "decisions": [{"call_id": "w1", "decision": "deny", "reason": "not today"}],
        }),
    )
    .await;

    let output = terminal(&frames);
    assert_eq!(output["type"], "output", "{output}");
    assert!(!workspace.path().join("hello.txt").exists());
    assert!(output["history"].to_string().contains("not today"));
}

#[test]
fn a_rejected_draft_is_a_progress_frame() {
    let frame = Frame::progress(agent::RunEvent::FinishRejected {
        capability: "grounding".to_string(),
        reason: "unsupported".to_string(),
        draft_bytes: None,
    })
    .expect("the client learns the streamed text was a draft");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({"type": "finish_rejected", "capability": "grounding", "reason": "unsupported"})
    );
}

/// A rejection of one stream's text says how much of the text sent it is, so
/// a client keeps the reply the run continued.
#[test]
fn a_rejected_stream_says_how_much_of_the_text_it_is() {
    let frame = Frame::progress(agent::RunEvent::FinishRejected {
        capability: "lulu".to_string(),
        reason: "cut".to_string(),
        draft_bytes: Some(12),
    })
    .expect("a progress frame");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({"type": "finish_rejected", "capability": "lulu", "reason": "cut", "draft_bytes": 12})
    );
}

/// A tool call's frame carries its title as a person reads it, beside the
/// tool's name and arguments.
#[test]
fn a_tool_start_frame_carries_the_calls_title() {
    let args = json!({ "path": "." });
    let frame = Frame::progress(agent::RunEvent::ToolStart {
        name: "repo_map".to_string(),
        label: agent::capabilities_core::tool_label("repo_map", &args),
        args: args.clone(),
        call_id: "c1".to_string(),
    })
    .expect("a progress frame");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "tool_start",
            "name": "repo_map",
            "title": "Map project",
            "args": args,
            "call_id": "c1",
        })
    );
}

/// A call a guard of the run held back says so in its `tool_end` frame; any
/// other call's frame has no `held` key.
#[test]
fn a_held_call_says_so_in_its_tool_end_frame() {
    let end = |held| {
        let frame = Frame::progress(agent::RunEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: "r".to_string(),
            held,
        })
        .expect("a progress frame");
        serde_json::to_value(frame).expect("frames serialize")
    };
    assert_eq!(
        end(Some(agent::Held::Repeated)),
        json!({"type": "tool_end", "call_id": "c1", "result": "r", "held": "repeated"})
    );
    assert_eq!(
        end(None),
        json!({"type": "tool_end", "call_id": "c1", "result": "r"})
    );
}

#[test]
fn an_incomplete_run_ends_in_an_incomplete_frame() {
    let ending = agent::TurnIncomplete {
        reason: agent::IncompleteReason::Stalled,
        promised: "Let me read:".to_string(),
        recovery_spent: false,
    };
    assert!(
        Frame::progress(agent::RunEvent::TurnIncomplete(ending.clone())).is_none(),
        "the terminal frame carries it"
    );
    let frame = Frame::terminal(Ok(agent::RunResult {
        end: agent::RunEnd::Incomplete(ending.clone()),
        messages: Vec::new(),
        new_messages: Vec::new(),
        usage: Usage::default(),
    }));
    let frame = serde_json::to_value(frame).expect("frames serialize");
    assert_eq!(frame["type"], "incomplete");
    assert_eq!(frame["reason"], "stalled");
    assert_eq!(frame["promised"], "Let me read:");
    assert_eq!(frame["notice"], ending.notice());
    assert_eq!(frame["history"], json!([]));
}

#[tokio::test]
async fn text_streams_before_the_terminal_frame() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), vec![text_turn(&["Hel", "lo"])]).await;

    let frames = post_turn(host, &json!({"message": "hi"})).await;

    // The response's counted request follows its text.
    assert_eq!(
        kinds(&frames),
        ["text_delta", "text_delta", "context", "output"]
    );
    assert_eq!(frames[0]["text"], "Hel");
    assert_eq!(frames[1]["text"], "lo");
    let output = terminal(&frames);
    assert_eq!(output["text"], "Hello");
    let roles: Vec<_> = output["history"]
        .as_array()
        .expect("history is a list")
        .iter()
        .map(|message| message["role"].clone())
        .collect();
    assert_eq!(roles, [json!("user"), json!("assistant")]);
}

#[tokio::test]
async fn a_resume_with_nothing_pending_ends_in_an_error_frame() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let frames = post_turn(host, &json!({"history": [], "decisions": []})).await;

    assert_eq!(kinds(&frames), ["error"]);
    assert!(
        terminal(&frames)["message"]
            .as_str()
            .expect("an error message")
            .contains("resume"),
        "{frames:?}"
    );
}

#[tokio::test]
async fn requests_the_host_refuses_get_a_plain_status() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let cases: [(Vec<u8>, u16); 7] = [
        (request("GET", TURN_PATH, ""), 405),
        (request("POST", "/elsewhere", "{}"), 404),
        (request("POST", TURN_PATH, "not json"), 400),
        (request("POST", TURN_PATH, r#"{"history": []}"#), 400),
        (
            request("POST", TURN_PATH, r#"{"message": "a", "decisions": []}"#),
            400,
        ),
        (
            request("POST", TURN_PATH, r#"{"message": "a", "session": "s-1"}"#),
            400,
        ),
        (
            format!(
                "POST {TURN_PATH} HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n",
                http::MAX_BODY_BYTES + 1
            )
            .into_bytes(),
            413,
        ),
    ];
    for (raw, expected) in cases {
        let (status, body) = exchange(host, &raw).await;
        assert_eq!(
            status,
            expected,
            "{}: {body}",
            String::from_utf8_lossy(&raw)
        );
    }
}

/// A body the host refuses is answered with why, as the parse wrote it.
#[tokio::test]
async fn a_refused_body_says_why() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let (status, body) = exchange(host, &request("POST", TURN_PATH, "not json")).await;
    assert_eq!(status, 400);
    assert_eq!(body, "expected ident at line 1 column 2\n");

    let both = r#"{"message": "a", "decisions": []}"#;
    let (status, body) = exchange(host, &request("POST", TURN_PATH, both)).await;
    assert_eq!(status, 400);
    assert_eq!(body, "send either `message` or `decisions`, not both\n");
}

#[tokio::test]
async fn a_malformed_head_is_a_bad_request() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    for raw in [
        &b"NONSENSE\r\n\r\n"[..],
        b"POST /turn HTTP/1.1\r\nhost: localhost\r\ncontent-length: many\r\n\r\n",
        b"POST /turn HTTP/1.1\r\nhost: localhost\r\nHost: evil.example\r\n\r\n",
        b"POST /turn HTTP/1.1\r\nhost: localhost\r\ncontent-length: 0\r\ncontent-length: 5\r\n\r\n",
    ] {
        let (status, _) = exchange(host, raw).await;
        assert_eq!(status, 400, "{}", String::from_utf8_lossy(raw));
    }
}

/// A request with `headers` (each ending in `\r\n`) and a small JSON body.
fn request_with_headers(headers: &str) -> Vec<u8> {
    let body = r#"{"message": "hi"}"#;
    format!(
        "POST {TURN_PATH} HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// A page in a browser can send a CORS-simple POST to the host, and a
/// rebound DNS name can reach it; neither may start a run.
#[tokio::test]
async fn requests_a_browser_could_send_are_refused() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;
    let json = "content-type: application/json\r\n";

    let cases = [
        (
            format!("host: 127.0.0.1\r\norigin: https://evil.example\r\n{json}"),
            403,
        ),
        (format!("Origin: null\r\nhost: localhost\r\n{json}"), 403),
        (format!("host: evil.example\r\n{json}"), 403),
        (format!("host: evil.example:8787\r\n{json}"), 403),
        (format!("host: 127.0.0.1.evil.example\r\n{json}"), 403),
        (format!("host: localhost.evil.example\r\n{json}"), 403),
        (format!("host: [::1]evil\r\n{json}"), 403),
        (format!("host: 127.0.0.1:port\r\n{json}"), 403),
        (json.to_string(), 403),
        (
            "host: 127.0.0.1\r\ncontent-type: text/plain\r\n".to_string(),
            415,
        ),
        ("host: 127.0.0.1\r\n".to_string(), 415),
        (
            "host: 127.0.0.1\r\ncontent-type: application/jsonx\r\n".to_string(),
            415,
        ),
        (
            "host: 127.0.0.1\r\ntransfer-encoding: chunked\r\ncontent-type: application/json\r\n"
                .to_string(),
            501,
        ),
    ];
    for (headers, expected) in cases {
        let (status, body) = exchange(host, &request_with_headers(&headers)).await;
        assert_eq!(status, expected, "{headers}: {body}");
    }
}

/// Every loopback spelling of the host reaches the route; a request that
/// gets past the checks answers 404 on the wrong path.
#[tokio::test]
async fn loopback_hosts_are_accepted() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    for name in [
        "localhost",
        "LocalHost:8787",
        "127.0.0.1",
        "127.0.0.1:8787",
        "[::1]",
        "[::1]:8787",
    ] {
        let raw = format!("POST /elsewhere HTTP/1.1\r\nhost: {name}\r\ncontent-length: 0\r\n\r\n");
        let (status, body) = exchange(host, raw.as_bytes()).await;
        assert_eq!(status, 404, "{name}: {body}");
    }
    let json = "host: [::1]:8787\r\ncontent-type: Application/JSON; charset=utf-8\r\n";
    let raw = format!("POST {TURN_PATH} HTTP/1.1\r\n{json}content-length: 8\r\n\r\nnot json");
    let (status, body) = exchange(host, raw.as_bytes()).await;
    assert_eq!(status, 400, "{body}");
}

#[tokio::test]
async fn a_body_shorter_than_its_length_is_a_bad_request() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let mut socket = tokio::net::TcpStream::connect(host)
        .await
        .expect("connect to the host");
    let head = format!(
        "POST {TURN_PATH} HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n0123456789"
    );
    socket
        .write_all(head.as_bytes())
        .await
        .expect("send the request");
    socket.shutdown().await.expect("close the write half");

    let (status, body) = response(&mut socket).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("Content-Length"), "{body}");
}

#[tokio::test]
async fn a_head_that_never_ends_times_out() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let limits = Limits {
        head_timeout: Duration::from_millis(100),
        ..Limits::default()
    };
    let host = start_host_with(workspace.path(), Vec::new(), limits).await;

    let (status, body) = exchange(host, b"POST /turn HTTP/1.1\r\nhost: 127.0.0.1\r\n").await;
    assert_eq!(status, 408, "{body}");
}

#[tokio::test]
async fn a_body_that_never_ends_times_out() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let limits = Limits {
        body_timeout: Duration::from_millis(100),
        ..Limits::default()
    };
    let host = start_host_with(workspace.path(), Vec::new(), limits).await;

    let head = format!(
        "POST {TURN_PATH} HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{{"
    );
    let (status, body) = exchange(host, head.as_bytes()).await;
    assert_eq!(status, 408, "{body}");
}

#[tokio::test]
async fn connections_past_the_bound_are_turned_away() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let limits = Limits {
        max_connections: 1,
        ..Limits::default()
    };
    let host = start_host_with(workspace.path(), Vec::new(), limits).await;

    let mut held = tokio::net::TcpStream::connect(host)
        .await
        .expect("connect to the host");
    held.write_all(b"POST /turn HTTP/1.1\r\n")
        .await
        .expect("send part of a head");
    let (status, body) = exchange(host, &request("POST", TURN_PATH, "{}")).await;
    assert_eq!(status, 503, "{body}");

    // Closing the held connection frees its slot.
    drop(held);
    let mut status = 503;
    for _ in 0..50 {
        (status, _) = exchange(host, &request("POST", "/elsewhere", "{}")).await;
        if status != 503 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, 404);
}

/// Each response's counted request is a progress frame, and a silent cut
/// carries the line every frontend shows.
#[test]
fn a_counted_request_and_a_cut_are_progress_frames() {
    let frame = Frame::progress(agent::RunEvent::RequestCounted {
        tokens: 1_200,
        window: 32_768,
        split: agent::ContextSplit::default(),
    })
    .expect("a client can follow the context size");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({"type": "context", "tokens": 1200, "window": 32768})
    );
    let frame = Frame::progress(agent::RunEvent::PromptCut {
        expected: 9_100,
        reported: 4_000,
    })
    .expect("a client learns the server cut the conversation");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "prompt_cut",
            "expected": 9100,
            "reported": 4000,
            "notice": "The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit"
        })
    );
    let frame = Frame::progress(agent::RunEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: agent::ThinkingRecovery::ReasoningOff,
    })
    .expect("a client learns the thinking was cut off");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "thinking_cut",
            "thought": 2500,
            "limit": 2000,
            "notice": "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn"
        })
    );
    let frame = Frame::progress(agent::RunEvent::ThinkingRepeat {
        thought: 1_200,
        looped: 300,
        recovery: agent::ThinkingRecovery::ReasoningOff,
    })
    .expect("a client learns the thinking was stopped for repeating itself");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "thinking_repeat",
            "thought": 1200,
            "looped": 300,
            "notice": "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking"
        })
    );
    let frame = Frame::progress(agent::RunEvent::ThinkingRepeat {
        thought: 1_200,
        looped: 300,
        recovery: agent::ThinkingRecovery::Told,
    })
    .expect("a client learns the thinking was stopped and the model told");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "thinking_repeat",
            "thought": 1200,
            "looped": 300,
            "notice": "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; stopped it and told the model to act or answer"
        })
    );
    let frame = Frame::progress(agent::RunEvent::RepeatCut {
        dropped: 600,
        bytes: 2_400,
    })
    .expect("a client learns the reply was stopped for repeating itself");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "repeat_cut",
            "dropped": 600,
            "bytes": 2400,
            "notice": "The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
        })
    );
    let frame = Frame::progress(agent::RunEvent::Compacting)
        .expect("a client learns the turn is compacting the conversation");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "compacting",
            "notice": "Compacting the conversation to make room"
        })
    );
    let frame = Frame::progress(agent::RunEvent::Compacted {
        before: 30,
        after: 2,
        summary: None,
    })
    .expect("a client learns the turn compacted the conversation");
    assert_eq!(
        serde_json::to_value(frame).expect("frames serialize"),
        json!({
            "type": "compacted",
            "before": 30,
            "after": 2,
            "notice": "Compacted 30 messages → 2"
        })
    );
}
