//! Shared HTTP plumbing for the concrete providers: a timeout-configured
//! client, structured error classification, and a small retry-with-backoff
//! wrapper for the initial (pre-stream) request.
//!
//! Kept provider-agnostic so `OpenAI` and Anthropic share one definition of
//! "what counts as a context overflow" and "how long do we back off on a
//! 429" rather than each re-deriving it from substring sniffing.

use std::time::Duration;

use futures::StreamExt;
use model::{
    BoxStream, CompletionResponse, Message, ModelError, Part, Role, StopReason, StreamErrorKind,
    StreamEvent, Usage,
};
use reqwest::header::HeaderMap;
use serde_json::Value;

/// How long the TCP/TLS connect may take before we give up.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Max idle gap between bytes on the response body. A model endpoint that
/// stops sending mid-stream (stalled proxy, dropped upstream) would
/// otherwise hang the agent forever (C4). `reqwest`'s `read_timeout`
/// applies per-read, so a healthy stream that simply takes a long time
/// overall is fine — only a *stall* trips it.
pub(crate) const STREAM_IDLE_TIMEOUT: Duration = Duration::from_mins(2);

/// Attempts for the initial request (the one that returns headers/status).
/// Once the body starts streaming we never retry — replaying a partially
/// consumed stream would duplicate tokens.
const MAX_ATTEMPTS: usize = 3;
const MAX_RETRY_AFTER_SECS: u64 = 60;

/// Build the shared client with connect + idle-read timeouts. We do *not*
/// set a total request `timeout`: streamed completions are legitimately
/// long-lived, so a wall-clock cap would kill healthy long generations.
pub(crate) fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(STREAM_IDLE_TIMEOUT)
        .build()
        // Builder only fails if the TLS backend can't initialise, which
        // is a process-wide environment fault, not a per-call condition.
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// Parse a `Retry-After` header (RFC 7231: either delta-seconds or an
/// HTTP-date). We only honour the delta-seconds form; an HTTP-date is
/// uncommon for rate limits and not worth a date parser here.
pub(crate) fn retry_after_secs(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|secs| secs.min(MAX_RETRY_AFTER_SECS))
}

/// Turn a >=400 response's status + body into the right typed error.
///
/// Replaces the old `body.contains("token")` heuristic (M6), which
/// false-matched any error mentioning a token. We classify on the
/// provider's structured `error.code`/`error.type`/`error.message`
/// fields, falling back to a tight set of overflow phrases.
pub(crate) fn classify_http_error(status: u16, headers: &HeaderMap, body: &str) -> ModelError {
    if status == 429 {
        return ModelError::RateLimited {
            retry_after_secs: retry_after_secs(headers),
        };
    }
    if is_context_overflow(body) {
        return ModelError::ContextOverflow;
    }
    if is_auth_error(status, body) {
        return ModelError::Auth {
            status,
            body: body.to_string(),
        };
    }
    if is_invalid_request(status, body) {
        return ModelError::InvalidRequest {
            status,
            body: body.to_string(),
        };
    }
    ModelError::Http {
        status,
        body: body.to_string(),
    }
}

pub(crate) fn classify_sse_error_event(v: &Value) -> ModelError {
    let raw = v.to_string();
    if is_context_overflow(&raw) {
        return ModelError::ContextOverflow;
    }
    let message = provider_error_message(v);
    ModelError::stream(
        StreamErrorKind::Provider,
        message,
        is_transient_overload(&raw),
    )
}

/// Whether an error body denotes a prompt/context-window overflow. Checks
/// the structured fields first (`error.code == "context_length_exceeded"`
/// for `OpenAI`; Anthropic signals it in the message text), then a narrow
/// phrase allowlist. Deliberately does NOT match a bare "token" — that
/// appears in auth and quota errors too.
pub(crate) fn is_context_overflow(body: &str) -> bool {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        let err = v.get("error").unwrap_or(&v);
        let code = err.get("code").and_then(Value::as_str).unwrap_or("");
        if code == "context_length_exceeded" || code == "string_above_max_length" {
            return true;
        }
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if message_is_overflow(&msg) {
            return true;
        }
    }
    message_is_overflow(&body.to_lowercase())
}

fn message_is_overflow(msg: &str) -> bool {
    msg.contains("context_length_exceeded")
        || msg.contains("context length")
        || msg.contains("maximum context")
        || msg.contains("context window")
        || msg.contains("prompt is too long")
        || msg.contains("too many tokens")
        || msg.contains("maximum number of tokens")
        || msg.contains("exceeds the maximum")
}

/// Whether an error body denotes a *transient* server-overload condition a
/// retry can clear — as opposed to a permanent client error. Local inference
/// servers (llama.cpp, LM Studio, vLLM) return these — often as a 400 or 503 —
/// when every generation slot is busy or the model is still loading: the
/// request itself is well-formed and will succeed once a slot frees up.
/// Deliberately narrow so a genuine malformed-request 400 is NOT retried.
pub(crate) fn is_transient_overload(body: &str) -> bool {
    let hay = body.to_lowercase();
    hay.contains("no slot available")
        || hay.contains("slots are full")
        || hay.contains("server is busy")
        || hay.contains("currently loading")
        || hay.contains("model is loading")
        || hay.contains("loading model")
        || hay.contains("try again later")
        || hay.contains("overloaded")
}

fn provider_error_message(v: &Value) -> String {
    v.get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map_or_else(|| format!("unknown error (raw event: {v})"), str::to_string)
}

fn error_field(body: &str, field: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            let err = v.get("error").unwrap_or(&v);
            err.get(field)
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
        })
        .unwrap_or_default()
}

fn is_auth_error(status: u16, body: &str) -> bool {
    if matches!(status, 401 | 403) {
        return true;
    }
    let code = error_field(body, "code");
    let typ = error_field(body, "type");
    matches!(
        code.as_str(),
        "invalid_api_key" | "incorrect_api_key" | "authentication_error" | "permission_error"
    ) || matches!(
        typ.as_str(),
        "authentication_error" | "permission_error" | "auth_error"
    )
}

fn is_invalid_request(status: u16, body: &str) -> bool {
    if matches!(status, 400 | 422) {
        return true;
    }
    let code = error_field(body, "code");
    let typ = error_field(body, "type");
    typ == "invalid_request_error" || code.starts_with("invalid_")
}

/// Run the initial request with bounded retry/backoff on transient
/// failures (429, 5xx, and transient-overload 4xx — see
/// [`is_transient_overload`]). Returns the live response on success (`<400`,
/// body untouched so a streaming caller keeps it) or a classified error.
///
/// `send` is invoked afresh each attempt because a `reqwest::Response`
/// can't be replayed. We retry only this header-returning phase — never a
/// stream already in flight. A `>=400` response is read and classified here:
/// its body is destined to be consumed as an error anyway, and reading it is
/// what lets us distinguish a retryable "no slot available" from a permanent
/// client error.
pub(crate) async fn send_with_retry<F, Fut>(mut send: F) -> Result<reqwest::Response, ModelError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    let mut attempt = 0;
    loop {
        attempt += 1;
        match send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                if status < 400 {
                    return Ok(resp);
                }
                // Error response: read the body once so we can decide
                // retryability and, if we give up, classify it precisely.
                let headers = resp.headers().clone();
                let body = resp.text().await.unwrap_or_default();
                // Context overflow is recovered by the reactive shed, never by a
                // blind retry — so an overflow body that also happens to contain
                // a transient phrase must not be retried.
                let retryable = !is_context_overflow(&body)
                    && (status == 429
                        || (500..=599).contains(&status)
                        || is_transient_overload(&body));
                if retryable && attempt < MAX_ATTEMPTS {
                    let wait = retry_after_secs(&headers)
                        .map_or_else(|| backoff(attempt), Duration::from_secs);
                    tokio::time::sleep(wait).await;
                    continue;
                }
                return Err(classify_http_error(status, &headers, &body));
            }
            Err(e) => {
                // Connection-level failures (connect timeout, reset) are
                // worth one or two retries. Deliberately narrower than
                // `is_connect() || is_timeout() || is_request()`:
                // `is_request()` is a broad reqwest category that also covers
                // errors while the request body was being SENT, where we
                // can't tell "never reached the server" from "the server saw
                // some or all of it" — blindly retrying that case risks
                // firing the same (possibly side-effecting, billed) request
                // twice. `is_connect()`/`is_timeout()` are unambiguous: the
                // request never got far enough to reach the server.
                if attempt < MAX_ATTEMPTS && (e.is_connect() || e.is_timeout()) {
                    tokio::time::sleep(backoff(attempt)).await;
                    continue;
                }
                return Err(ModelError::Request(e));
            }
        }
    }
}

/// Bail with a classified error on a >=400 status; pass the live response
/// through otherwise, so a streaming caller keeps the unconsumed body.
///
/// Defensive backstop: [`send_with_retry`] already reads and classifies every
/// error status (status >= 400) itself, returning `Err`, so callers chained off
/// it only ever pass a success (status < 400) response here. This still guards
/// any future caller that doesn't go through `send_with_retry`.
pub(crate) async fn ensure_success(
    resp: reqwest::Response,
) -> Result<reqwest::Response, ModelError> {
    let status = resp.status().as_u16();
    if status >= 400 {
        let headers = resp.headers().clone();
        let body = resp.text().await.unwrap_or_default();
        return Err(classify_http_error(status, &headers, &body));
    }
    Ok(resp)
}

/// Decode an SSE response body into its `data:` payload strings — the
/// transport skeleton both providers share, so the chunk loop, idle
/// timeout, and UTF-8 handling exist exactly once.
///
/// Accumulates into a byte buffer, not a `String`: a chunk boundary can
/// fall in the middle of a multi-byte UTF-8 character, and decoding each
/// chunk eagerly with `from_utf8_lossy` would turn that split char into a
/// U+FFFD replacement. We only decode *complete* lines (a `\n` byte never
/// appears inside a UTF-8 multi-byte sequence), so the decode is always on
/// a valid boundary.
///
/// Each chunk wait is bounded by [`STREAM_IDLE_TIMEOUT`] so a stalled
/// stream can't hang the agent indefinitely (C4). Non-`data:` lines
/// (`event:` headers, keep-alive blanks) are skipped — every provider we
/// speak to carries the payload on `data:` lines; `OpenAI`'s `[DONE]`
/// sentinel is yielded as a payload for the caller to recognise.
pub(crate) fn sse_data(
    resp: reqwest::Response,
) -> impl futures::Stream<Item = Result<String, ModelError>> {
    async_stream::try_stream! {
        let mut byte_stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let next = tokio::time::timeout(STREAM_IDLE_TIMEOUT, byte_stream.next()).await;
            let chunk = match next {
                Ok(Some(c)) => c.map_err(|e| {
                    ModelError::stream(StreamErrorKind::Transport, e.to_string(), true)
                })?,
                Ok(None) => break,
                Err(_) => Err(ModelError::stream(
                    StreamErrorKind::Timeout,
                    "stream idle timeout",
                    true,
                ))?,
            };
            buf.extend_from_slice(&chunk);

            // Scan the buffer once for all complete lines, decoding each from a
            // borrowed slice, then front-drain the consumed prefix ONCE. The old
            // per-line `position()` + `drain(..=pos)` re-scanned from index 0 and
            // memmoved the whole remainder for every line — O(M·B) when a proxy
            // or coarse-flushing local endpoint delivers many lines in one chunk.
            // A `\n` never falls inside a UTF-8 multi-byte sequence, so slicing
            // on it is always a valid decode boundary. Only `data:` payloads
            // allocate an owned String (to yield); `event:`/keep-alive lines cost
            // nothing.
            let mut consumed = 0;
            let mut ready: Vec<String> = Vec::new();
            for i in 0..buf.len() {
                if buf[i] == b'\n' {
                    let line = String::from_utf8_lossy(&buf[consumed..i]);
                    if let Some(payload) = line.trim().strip_prefix("data: ") {
                        ready.push(payload.to_string());
                    }
                    consumed = i + 1;
                }
            }
            if consumed > 0 {
                buf.drain(..consumed);
            }
            for payload in ready {
                yield payload;
            }
        }
    }
}

#[cfg(test)]
pub(crate) async fn serve_sse_once(body: impl Into<String>) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let body = body.into();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test SSE listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept SSE request");
        let mut buf = [0_u8; 4096];
        let _ = socket.read(&mut buf).await.expect("read SSE request");
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket
            .write_all(response.as_bytes())
            .await
            .expect("write SSE response");
    });
    format!("http://{addr}")
}

#[cfg(test)]
pub(crate) async fn serve_sse_once_capturing_request(
    body: impl Into<String>,
) -> (String, tokio::sync::oneshot::Receiver<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let body = body.into();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test SSE listener");
    let addr = listener.local_addr().expect("listener addr");
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept SSE request");
        let mut request = Vec::new();
        let mut buf = [0_u8; 4096];
        let mut body_len = None;
        loop {
            let n = socket.read(&mut buf).await.expect("read SSE request");
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
            let Some(header_end) = find_header_end(&request) else {
                continue;
            };
            if body_len.is_none() {
                body_len = content_length(&request[..header_end]);
            }
            let expected = body_len.unwrap_or(0);
            if request.len().saturating_sub(header_end + 4) >= expected {
                let request_body =
                    String::from_utf8_lossy(&request[header_end + 4..header_end + 4 + expected])
                        .to_string();
                let _ = tx.send(request_body);
                break;
            }
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket
            .write_all(response.as_bytes())
            .await
            .expect("write SSE response");
    });
    (format!("http://{addr}"), rx)
}

#[cfg(test)]
fn find_header_end(request: &[u8]) -> Option<usize> {
    request.windows(4).position(|w| w == b"\r\n\r\n")
}

#[cfg(test)]
fn content_length(headers: &[u8]) -> Option<usize> {
    let headers = String::from_utf8_lossy(headers);
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            value.trim().parse().ok()
        } else {
            None
        }
    })
}

/// Saturating narrow of a token count to the `u32` the `Usage` type uses.
/// Token counts never approach `u32::MAX` in practice; this just makes the
/// boundary explicit instead of a silently-wrapping `as u32` cast (L4).
pub(crate) fn u64_to_u32(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// The error a `complete()` drain returns when a stream closed cleanly but
/// produced neither a terminal `Done` nor any content — truncated/empty.
/// Surfacing it as success with zero usage would mask the failure (H12).
/// Shared so both providers report the identical message.
pub(crate) fn empty_stream_error() -> ModelError {
    ModelError::stream(
        StreamErrorKind::Empty,
        "model stream closed before producing a response",
        false,
    )
}

/// Shared fold for provider stream events into the assistant message shape used
/// by non-streaming `complete()` and telemetry payload capture.
#[derive(Default)]
pub(crate) struct StreamAccumulator {
    text: String,
    think_blocks: Vec<(String, String)>,
    cur_think: String,
    cur_sig: String,
    tool_calls: std::collections::HashMap<String, (String, String)>,
    tool_order: Vec<String>,
    usage: Usage,
    saw_done: bool,
    reported_stop: Option<StopReason>,
}

impl StreamAccumulator {
    pub(crate) fn push(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::TextDelta(d) => self.text.push_str(&d),
            StreamEvent::ThinkingDelta(d) => {
                if !self.cur_sig.is_empty() {
                    self.think_blocks.push((
                        std::mem::take(&mut self.cur_think),
                        std::mem::take(&mut self.cur_sig),
                    ));
                }
                self.cur_think.push_str(&d);
            }
            StreamEvent::SignatureDelta(d) => self.cur_sig.push_str(&d),
            StreamEvent::ToolCallStart { id, name } => {
                if !self.tool_calls.contains_key(&id) {
                    self.tool_order.push(id.clone());
                    self.tool_calls.insert(id, (name, String::new()));
                } else if let Some((stored_name, _)) = self.tool_calls.get_mut(&id) {
                    *stored_name = name;
                }
            }
            StreamEvent::ToolCallArgsDelta { id, fragment } => {
                if let Some((_, args)) = self.tool_calls.get_mut(&id) {
                    args.push_str(&fragment);
                }
            }
            StreamEvent::ToolCallEnd { .. } | StreamEvent::UsageUpdate { .. } => {}
            StreamEvent::Done { usage, stop } => {
                self.usage = usage;
                self.reported_stop = stop;
                self.saw_done = true;
            }
        }
    }

    fn has_content(&self) -> bool {
        !self.text.is_empty()
            || !self.cur_think.is_empty()
            || !self.cur_sig.is_empty()
            || !self.think_blocks.is_empty()
            || !self.tool_order.is_empty()
    }

    pub(crate) fn parts(&self) -> Result<Vec<Part>, ModelError> {
        let mut parts = Vec::new();
        for (content, signature) in &self.think_blocks {
            if !content.is_empty() || !signature.is_empty() {
                parts.push(Part::Thinking {
                    content: content.clone().into(),
                    signature: signature.clone(),
                });
            }
        }
        if !self.cur_think.is_empty() || !self.cur_sig.is_empty() {
            parts.push(Part::Thinking {
                content: self.cur_think.clone().into(),
                signature: self.cur_sig.clone(),
            });
        }
        if !self.text.is_empty() {
            parts.push(Part::Text {
                content: self.text.clone().into(),
            });
        }
        for id in &self.tool_order {
            let Some((name, args_str)) = self.tool_calls.get(id) else {
                continue;
            };
            let trimmed = args_str.trim();
            let args = if trimmed.is_empty() {
                Value::Object(serde_json::Map::new())
            } else {
                serde_json::from_str(trimmed).map_err(|e| {
                    ModelError::stream(
                        StreamErrorKind::Malformed,
                        format!("tool call '{name}' has truncated/malformed arguments: {e}"),
                        false,
                    )
                })?
            };
            parts.push(Part::ToolCall {
                id: id.clone(),
                name: name.clone(),
                args,
            });
        }
        Ok(parts)
    }

    pub(crate) fn response(&self) -> Result<CompletionResponse, ModelError> {
        let has_default_usage = self.usage.input_tokens == 0 && self.usage.output_tokens == 0;
        if !self.has_content() && (!self.saw_done || has_default_usage) {
            return Err(empty_stream_error());
        }
        Ok(finish_message(
            self.parts()?,
            self.usage.clone(),
            self.reported_stop.clone(),
        ))
    }

    pub(crate) fn assistant_message(&self) -> Result<Message, ModelError> {
        Ok(Message {
            role: Role::Assistant,
            parts: self.parts()?,
        })
    }
}

pub(crate) async fn complete_from_stream(
    mut stream: BoxStream,
) -> Result<CompletionResponse, ModelError> {
    let mut acc = StreamAccumulator::default();
    while let Some(event) = stream.next().await {
        acc.push(event?);
    }
    acc.response()
}

/// Assemble the [`CompletionResponse`] a `complete()` drain returns once the
/// stream is fully consumed: the assistant message, the final usage, and the
/// stop reason inferred from the reported value + the produced parts. Shared so
/// both providers build the terminal response identically.
pub(crate) fn finish_message(
    parts: Vec<Part>,
    usage: Usage,
    reported_stop: Option<StopReason>,
) -> CompletionResponse {
    let stop_reason = crate::infer_stop_reason(reported_stop, &parts);
    CompletionResponse {
        message: Message {
            role: Role::Assistant,
            parts,
        },
        usage,
        stop_reason,
    }
}

/// Exponential backoff: 500ms, 1s, 2s, … capped.
fn backoff(attempt: usize) -> Duration {
    let secs = Duration::from_millis(500) * 2u32.saturating_pow(attempt as u32 - 1);
    secs.min(Duration::from_secs(8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_via_openai_code() {
        let body = r#"{"error":{"code":"context_length_exceeded","message":"too long"}}"#;
        assert!(is_context_overflow(body));
    }

    #[test]
    fn overflow_via_anthropic_message() {
        let body = r#"{"error":{"type":"invalid_request_error","message":"prompt is too long: 250000 tokens > 200000"}}"#;
        assert!(is_context_overflow(body));
    }

    #[test]
    fn auth_error_mentioning_token_is_not_overflow() {
        let body = r#"{"error":{"code":"invalid_api_key","message":"Incorrect API key / token provided"}}"#;
        assert!(!is_context_overflow(body));
    }

    #[test]
    fn rate_limit_classified_with_retry_after() {
        let mut h = HeaderMap::new();
        h.insert(reqwest::header::RETRY_AFTER, "30".parse().unwrap());
        match classify_http_error(429, &h, "slow down") {
            ModelError::RateLimited { retry_after_secs } => assert_eq!(retry_after_secs, Some(30)),
            other => panic!("expected RateLimited, got {other:?}"),
        }
    }

    #[test]
    fn retry_after_is_capped() {
        let mut h = HeaderMap::new();
        h.insert(reqwest::header::RETRY_AFTER, "86400".parse().unwrap());
        match classify_http_error(429, &h, "slow down") {
            ModelError::RateLimited { retry_after_secs } => {
                assert_eq!(retry_after_secs, Some(MAX_RETRY_AFTER_SECS));
            }
            other => panic!("expected RateLimited, got {other:?}"),
        }
    }

    #[test]
    fn auth_and_invalid_request_are_typed() {
        let h = HeaderMap::new();
        match classify_http_error(
            401,
            &h,
            r#"{"error":{"code":"invalid_api_key","message":"bad key"}}"#,
        ) {
            ModelError::Auth { status, .. } => assert_eq!(status, 401),
            other => panic!("expected Auth, got {other:?}"),
        }
        match classify_http_error(
            400,
            &h,
            r#"{"error":{"type":"invalid_request_error","message":"bad request"}}"#,
        ) {
            ModelError::InvalidRequest { status, .. } => assert_eq!(status, 400),
            other => panic!("expected InvalidRequest, got {other:?}"),
        }
    }

    #[test]
    fn sse_error_event_classifies_provider_errors() {
        let event = serde_json::json!({
            "error": {
                "message": "stream exploded"
            }
        });
        match classify_sse_error_event(&event) {
            ModelError::Stream {
                kind,
                message,
                retryable,
            } => {
                assert_eq!(kind, StreamErrorKind::Provider);
                assert_eq!(message, "stream exploded");
                assert!(!retryable);
            }
            other => panic!("expected Stream error, got {other:?}"),
        }

        let overflow = serde_json::json!({
            "error": {
                "code": "context_length_exceeded",
                "message": "too long"
            }
        });
        assert!(matches!(
            classify_sse_error_event(&overflow),
            ModelError::ContextOverflow
        ));

        let malformed = serde_json::json!({ "error": { "message": 42 } });
        match classify_sse_error_event(&malformed) {
            ModelError::Stream { message, .. } => {
                assert!(message.contains("unknown error (raw event:"));
                assert!(message.contains("\"message\":42"));
            }
            other => panic!("expected raw Stream error, got {other:?}"),
        }

        let overloaded = serde_json::json!({
            "error": {
                "type": "overloaded_error",
                "message": "server is busy, try again later"
            }
        });
        match classify_sse_error_event(&overloaded) {
            ModelError::Stream {
                kind, retryable, ..
            } => {
                assert_eq!(kind, StreamErrorKind::Provider);
                assert!(retryable);
            }
            other => panic!("expected retryable Stream error, got {other:?}"),
        }
    }

    #[test]
    fn plain_http_error_passthrough() {
        let h = HeaderMap::new();
        match classify_http_error(503, &h, "upstream down") {
            ModelError::Http { status, .. } => assert_eq!(status, 503),
            other => panic!("expected Http, got {other:?}"),
        }
    }

    #[test]
    fn transient_overload_detected_for_busy_local_server() {
        assert!(is_transient_overload(
            r#"{"error":{"message":"no slot available"}}"#
        ));
        assert!(is_transient_overload("Server is busy, try again later"));
        assert!(is_transient_overload("the model is loading, please wait"));
    }

    #[test]
    fn transient_overload_not_matched_for_plain_client_error() {
        // A genuine malformed-request 400 must NOT be retried.
        assert!(!is_transient_overload(
            r#"{"error":{"message":"invalid 'tools[0].function.parameters'"}}"#
        ));
        // Context overflow is handled separately (reactive shed), not retried.
        assert!(!is_transient_overload("context length exceeded"));
    }

    #[tokio::test]
    async fn complete_fold_preserves_multiple_signed_thinking_blocks() {
        let stream = futures::stream::iter(vec![
            Ok(StreamEvent::ThinkingDelta("first ".into())),
            Ok(StreamEvent::ThinkingDelta("block".into())),
            Ok(StreamEvent::SignatureDelta("sig-1".into())),
            Ok(StreamEvent::ThinkingDelta("second block".into())),
            Ok(StreamEvent::SignatureDelta("sig-2".into())),
            Ok(StreamEvent::TextDelta("answer".into())),
            Ok(StreamEvent::Done {
                usage: Usage {
                    input_tokens: 3,
                    output_tokens: 4,
                    ..Usage::default()
                },
                stop: Some(StopReason::EndTurn),
            }),
        ]);

        let response = complete_from_stream(Box::pin(stream)).await.unwrap();
        assert_eq!(response.usage.input_tokens, 3);
        assert_eq!(response.usage.output_tokens, 4);
        assert_eq!(response.message.parts.len(), 3);
        assert!(matches!(
            &response.message.parts[0],
            Part::Thinking { content, signature }
                if content.as_ref() == "first block" && signature == "sig-1"
        ));
        assert!(matches!(
            &response.message.parts[1],
            Part::Thinking { content, signature }
                if content.as_ref() == "second block" && signature == "sig-2"
        ));
        assert!(matches!(
            &response.message.parts[2],
            Part::Text { content } if content.as_ref() == "answer"
        ));
    }

    #[tokio::test]
    async fn complete_fold_keeps_unsigned_thinking_delta() {
        let stream = futures::stream::iter(vec![
            Ok(StreamEvent::ThinkingDelta("reasoning".into())),
            Ok(StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            }),
        ]);

        let response = complete_from_stream(Box::pin(stream)).await.unwrap();
        assert!(matches!(
            &response.message.parts[..],
            [Part::Thinking { content, signature }]
                if content.as_ref() == "reasoning" && signature.is_empty()
        ));
    }

    #[tokio::test]
    async fn complete_fold_preserves_tool_order_and_rejects_malformed_args() {
        let ordered = futures::stream::iter(vec![
            Ok(StreamEvent::ToolCallStart {
                id: "b".into(),
                name: "second".into(),
            }),
            Ok(StreamEvent::ToolCallArgsDelta {
                id: "b".into(),
                fragment: r#"{"n":2}"#.into(),
            }),
            Ok(StreamEvent::ToolCallStart {
                id: "a".into(),
                name: "first".into(),
            }),
            Ok(StreamEvent::ToolCallArgsDelta {
                id: "a".into(),
                fragment: r#"{"n":1}"#.into(),
            }),
            Ok(StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            }),
        ]);
        let response = complete_from_stream(Box::pin(ordered)).await.unwrap();
        assert!(matches!(
            &response.message.parts[..],
            [
                Part::ToolCall { id: id_b, name: name_b, .. },
                Part::ToolCall { id: id_a, name: name_a, .. },
            ] if id_b == "b" && name_b == "second" && id_a == "a" && name_a == "first"
        ));

        let malformed = futures::stream::iter(vec![
            Ok(StreamEvent::ToolCallStart {
                id: "bad".into(),
                name: "broken".into(),
            }),
            Ok(StreamEvent::ToolCallArgsDelta {
                id: "bad".into(),
                fragment: "{".into(),
            }),
            Ok(StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            }),
        ]);
        match complete_from_stream(Box::pin(malformed)).await {
            Err(ModelError::Stream { kind, message, .. }) => {
                assert_eq!(kind, StreamErrorKind::Malformed);
                assert!(message.contains("truncated/malformed arguments"));
            }
            other => panic!("expected malformed-args stream error, got {other:?}"),
        }
    }
}
