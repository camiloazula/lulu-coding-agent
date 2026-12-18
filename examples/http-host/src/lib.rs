//! A stateless HTTP host for the agent, written against the `agent` crate
//! alone.
//!
//! `POST /turn` takes a message (or decisions) plus the conversation so far,
//! runs one turn through [`agent::Runner`], and streams the run back as
//! server-sent events (see [`wire`]). A run ends with the model's text or
//! with the tool calls that need a decision; the client resumes with its
//! decisions on its next request. The host holds only the [`AgentBundle`]:
//! every run gets a fresh [`AgentBundle::stateless_context`], so a request can
//! land on a freshly started process and continue where the last one ended.

mod http;
pub mod wire;

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use agent::{AgentBundle, RunRequest};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Semaphore};

use crate::http::Status;
use crate::wire::{Frame, Input, InputError, TurnRequest};

/// The one route the host serves.
pub const TURN_PATH: &str = "/turn";

/// Why a turn's body was refused.
#[derive(Debug, thiserror::Error)]
enum RefusedTurn {
    /// The body is not a turn's JSON.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// The turn has both a message and decisions, or neither.
    #[error(transparent)]
    Input(#[from] InputError),
}

/// The host's configuration: the `manual` permission mode. The host keeps no
/// session, so every writable call (bar a shell line that only reads inside
/// the workspace) ends the run deferred for the client to decide; a fresh
/// config would start in `auto`, which runs a write its guard finds safe.
#[must_use]
pub fn host_config() -> agent::Config {
    let mut config = agent::Config::default();
    capability_permission::PermissionConfigExt::set_permission_mode(&mut config, "manual");
    config
}

/// How long the host waits for a client and how many it serves at once.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Time allowed for the request line and headers to arrive.
    pub head_timeout: Duration,
    /// Time allowed for the body to arrive once the head has.
    pub body_timeout: Duration,
    /// Connections served at once; one more gets `503`.
    pub max_connections: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            head_timeout: Duration::from_secs(10),
            body_timeout: Duration::from_secs(30),
            max_connections: 64,
        }
    }
}

/// Serve `POST /turn` on `listener` with the default [`Limits`] until
/// accepting fails.
///
/// # Errors
///
/// When the listener stops accepting connections.
pub async fn serve(listener: TcpListener, bundle: Arc<AgentBundle>) -> std::io::Result<()> {
    serve_with(listener, bundle, Limits::default()).await
}

/// Serve `POST /turn` on `listener` until accepting fails. Each connection
/// carries one request and is handled on its own task, at most
/// `limits.max_connections` of them at once.
///
/// # Errors
///
/// When the listener stops accepting connections.
pub async fn serve_with(
    listener: TcpListener,
    bundle: Arc<AgentBundle>,
    limits: Limits,
) -> std::io::Result<()> {
    let slots = Arc::new(Semaphore::new(limits.max_connections));
    loop {
        let (mut socket, peer) = listener.accept().await?;
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            // Turn the client away on a task of its own, bounded like a
            // request head, so a client that never reads cannot stall
            // accepting.
            tokio::spawn(async move {
                let busy = async {
                    http::write_status(
                        &mut socket,
                        Status::ServiceUnavailable,
                        "the host is serving as many connections as it allows",
                    )
                    .await?;
                    http::discard(&mut socket).await
                };
                let _ = tokio::time::timeout(limits.head_timeout, busy).await;
            });
            continue;
        };
        let bundle = bundle.clone();
        tokio::spawn(async move {
            if let Err(error) = answer_request(&mut socket, &bundle, &limits).await {
                eprintln!("http-host: connection from {peer} failed: {error}");
            }
            // The slot is free once the connection is done.
            drop(slot);
        });
    }
}

/// Answer one request on `stream`.
async fn answer_request<S>(
    stream: &mut S,
    bundle: &AgentBundle,
    limits: &Limits,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let request = match http::read_request(stream, limits).await? {
        Ok(request) => request,
        Err((status, detail)) => return http::write_status(stream, status, detail).await,
    };
    if request.path != TURN_PATH {
        return http::write_status(stream, Status::NotFound, "the host serves POST /turn").await;
    }
    if request.method != "POST" {
        return http::write_status(stream, Status::MethodNotAllowed, "use POST").await;
    }
    // A browser sends a cross-site POST without asking first only when its
    // type is one a form could send, such as `text/plain`. Requiring JSON
    // keeps every browser request behind a preflight the host never answers.
    if !http::is_json(request.content_type.as_deref()) {
        return http::write_status(
            stream,
            Status::UnsupportedMediaType,
            "send the body as content-type: application/json",
        )
        .await;
    }
    let parsed = serde_json::from_slice::<TurnRequest>(&request.body)
        .map_err(RefusedTurn::from)
        .and_then(|turn| turn.into_parts().map_err(RefusedTurn::from));
    let (history, input) = match parsed {
        Ok(parts) => parts,
        Err(refused) => {
            return http::write_status(stream, Status::BadRequest, &refused.to_string()).await;
        }
    };

    http::write_stream_head(stream).await?;
    let (events, mut received) = mpsc::channel(64);
    let runner = bundle.runner.clone();
    let ctx = bundle.stateless_context();
    let run = tokio::spawn(async move {
        match input {
            Input::Message(message) => {
                let request = RunRequest::prompt(&message).history(&history);
                runner.run_request(ctx, request.events(events)).await
            }
            Input::Decisions(decisions) => {
                let request = RunRequest::resume(decisions).history(&history);
                runner.run_request(ctx, request.events(events)).await
            }
        }
    });

    while let Some(event) = received.recv().await {
        if let Some(frame) = Frame::progress(event) {
            write_frame(stream, &frame).await?;
        }
    }
    let terminal = match run.await {
        Ok(result) => Frame::terminal(result),
        Err(error) => Frame::Error {
            message: format!("the run did not finish: {error}"),
        },
    };
    write_frame(stream, &terminal).await?;
    tokio::io::AsyncWriteExt::shutdown(stream).await
}

async fn write_frame<S: AsyncWrite + Unpin>(stream: &mut S, frame: &Frame) -> std::io::Result<()> {
    let json = serde_json::to_string(frame).map_err(std::io::Error::other)?;
    http::write_event(stream, &json).await
}
