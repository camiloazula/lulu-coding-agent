use futures::StreamExt;
use model::{ModelError, StreamErrorKind};

use super::client::STREAM_IDLE_TIMEOUT;

/// Upper bound on the bytes buffered while waiting for an SSE line to end.
/// A real event is a few KiB; a server that never sends a newline would
/// otherwise grow the buffer without limit for as long as it keeps the
/// connection busy.
pub(crate) const SSE_MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Decode an SSE response body into its `data:` payload strings while
/// preserving UTF-8 boundaries and enforcing the idle timeout.
pub(crate) fn sse_data(
    response: reqwest::Response,
) -> impl futures::Stream<Item = Result<String, ModelError>> {
    sse_data_capped(response, SSE_MAX_LINE_BYTES)
}

/// [`sse_data`] with an explicit line-buffer cap. The stream fails with a
/// non-retryable error once an unterminated line exceeds `max_line_bytes`.
pub(crate) fn sse_data_capped(
    response: reqwest::Response,
    max_line_bytes: usize,
) -> impl futures::Stream<Item = Result<String, ModelError>> {
    async_stream::try_stream! {
        let mut byte_stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        loop {
            let next = tokio::time::timeout(STREAM_IDLE_TIMEOUT, byte_stream.next()).await;
            let chunk = match next {
                Ok(Some(chunk)) => chunk.map_err(|error| {
                    ModelError::stream(StreamErrorKind::Transport, error.to_string(), true)
                })?,
                Ok(None) => break,
                Err(_) => Err(ModelError::stream(
                    StreamErrorKind::Timeout,
                    "stream idle timeout",
                    true,
                ))?,
            };
            buffer.extend_from_slice(&chunk);

            let mut consumed = 0;
            let mut ready = Vec::new();
            for index in 0..buffer.len() {
                if buffer[index] == b'\n' {
                    let line = String::from_utf8_lossy(&buffer[consumed..index]);
                    if let Some(payload) = line.trim().strip_prefix("data: ") {
                        ready.push(payload.to_string());
                    }
                    consumed = index + 1;
                }
            }
            if consumed > 0 {
                buffer.drain(..consumed);
            }
            for payload in ready {
                yield payload;
            }
            // Complete lines are delivered before the check, so only the
            // unterminated remainder counts against the cap.
            if buffer.len() > max_line_bytes {
                Err(ModelError::stream(
                    StreamErrorKind::Transport,
                    format!(
                        "sse line exceeds {max_line_bytes} bytes without a line break; \
                         aborting the stream"
                    ),
                    false,
                ))?;
            }
        }
    }
}
