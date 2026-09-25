//! The host over real TCP, with a scripted model in front of the real io
//! and permission capabilities over a temporary workspace.

use super::*;
use agent::{Capability, CapabilityContext, Runner};
use capability_io::LocalIo;
use capability_permission::PermissionCapability;
use model::{
    BoxStream, CompletionRequest, CompletionResponse, Model, ModelError, StopReason,
    StreamErrorKind, StreamEvent, Usage,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Replays one scripted assistant turn per model call.
struct ScriptedModel {
    turns: Mutex<VecDeque<Vec<StreamEvent>>>,
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "scripted"
    }

    async fn complete(&self, _req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        Err(ModelError::stream(
            StreamErrorKind::Provider,
            "the host streams",
            false,
        ))
    }

    fn stream(&self, _req: CompletionRequest) -> BoxStream {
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
    let io = LocalIo::with_workspace(vec![workspace.to_path_buf()]).expect("a workspace root");
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(ScriptedModel {
            turns: Mutex::new(turns.into()),
        }))
        .system_prompt("sys");
    for tool in io.tools() {
        builder = builder.tool(tool);
    }
    let runner = builder
        .capabilities(vec![
            Arc::new(io) as Arc<dyn Capability>,
            Arc::new(PermissionCapability),
        ])
        .build()
        .expect("the runner has a model");
    let bundle = AgentBundle::new(
        Arc::new(runner),
        Arc::new(config::Config::default()),
        None,
        None,
        vec![workspace.to_path_buf()],
    )
    .expect("a valid bundle");

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind the host");
    let addr = listener.local_addr().expect("host address");
    tokio::spawn(serve(listener, Arc::new(bundle)));
    addr
}

/// Send raw request bytes; return the status code and the body.
async fn exchange(addr: std::net::SocketAddr, request: &[u8]) -> (u16, String) {
    let mut socket = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect to the host");
    socket.write_all(request).await.expect("send the request");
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
        "{method} {path} HTTP/1.1\r\nhost: test\r\ncontent-type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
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

/// Roadmap check 1: the approval round trip crosses two requests to two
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

#[tokio::test]
async fn text_streams_before_the_terminal_frame() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), vec![text_turn(&["Hel", "lo"])]).await;

    let frames = post_turn(host, &json!({"message": "hi"})).await;

    assert_eq!(kinds(&frames), ["text_delta", "text_delta", "output"]);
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
                "POST {TURN_PATH} HTTP/1.1\r\ncontent-length: {}\r\n\r\n",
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

#[tokio::test]
async fn a_malformed_head_is_a_bad_request() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    for raw in [
        &b"NONSENSE\r\n\r\n"[..],
        b"POST /turn HTTP/1.1\r\ncontent-length: many\r\n\r\n",
    ] {
        let (status, _) = exchange(host, raw).await;
        assert_eq!(status, 400, "{}", String::from_utf8_lossy(raw));
    }
}
