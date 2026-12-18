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

mod frames;
mod requests;
mod runs;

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
