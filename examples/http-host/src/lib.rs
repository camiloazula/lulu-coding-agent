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

use agent::AgentBundle;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::http::Status;
use crate::wire::{Frame, Input, TurnRequest};

/// The one route the host serves.
pub const TURN_PATH: &str = "/turn";

/// Serve `POST /turn` on `listener` until accepting fails. Each connection
/// carries one request and is handled on its own task.
///
/// # Errors
///
/// When the listener stops accepting connections.
pub async fn serve(listener: TcpListener, bundle: Arc<AgentBundle>) -> std::io::Result<()> {
    loop {
        let (mut socket, peer) = listener.accept().await?;
        let bundle = bundle.clone();
        tokio::spawn(async move {
            if let Err(error) = handle(&mut socket, &bundle).await {
                eprintln!("http-host: connection from {peer} failed: {error}");
            }
        });
    }
}

/// Answer one request on `stream`.
async fn handle<S>(stream: &mut S, bundle: &AgentBundle) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let request = match http::read_request(stream).await? {
        Ok(request) => request,
        Err(status) => return http::write_status(stream, status, "malformed request").await,
    };
    if request.path != TURN_PATH {
        return http::write_status(stream, Status::NotFound, "the host serves POST /turn").await;
    }
    if request.method != "POST" {
        return http::write_status(stream, Status::MethodNotAllowed, "use POST").await;
    }
    let parsed = serde_json::from_slice::<TurnRequest>(&request.body)
        .map_err(|error| error.to_string())
        .and_then(|turn| turn.into_parts().map_err(str::to_string));
    let (history, input) = match parsed {
        Ok(parts) => parts,
        Err(detail) => return http::write_status(stream, Status::BadRequest, &detail).await,
    };

    http::write_stream_head(stream).await?;
    let (events, mut received) = mpsc::channel(64);
    let runner = bundle.runner.clone();
    let ctx = bundle.stateless_context();
    let run = tokio::spawn(async move {
        match input {
            Input::Message(message) => {
                runner
                    .run_with_events(ctx, &message, &history, Some(events))
                    .await
            }
            Input::Decisions(decisions) => {
                runner
                    .resume_with_events(ctx, decisions, &history, Some(events))
                    .await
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
