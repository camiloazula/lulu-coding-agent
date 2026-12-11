use futures::StreamExt;
use model::{ModelError, StreamErrorKind};

use super::capture::RawCapture;
use super::client::STREAM_IDLE_TIMEOUT;
use super::skipped::Skipped;

/// Upper bound on the bytes buffered while waiting for an SSE line to end.
/// A real event is a few KiB; a server that never sends a newline would
/// otherwise grow the buffer without limit for as long as it keeps the
/// connection busy.
pub(crate) const SSE_MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Decode an SSE response body into its `data:` payload strings while
/// preserving UTF-8 boundaries and enforcing the idle timeout. `provider`
/// labels the warnings for skipped lines and the raw capture.
pub(crate) fn sse_data(
    response: reqwest::Response,
    provider: &'static str,
) -> impl futures::Stream<Item = Result<String, ModelError>> {
    sse_data_capped(response, SSE_MAX_LINE_BYTES, provider)
}

/// What one SSE line means to a reader that only wants `data` payloads.
#[derive(Debug, PartialEq, Eq)]
enum SseLine<'a> {
    /// A `data` field (with or without the optional space after the colon).
    Data(&'a str),
    /// A blank line, a comment, or a field the protocol defines but a reader
    /// of `data` does not need (`event`, `id`, `retry`).
    Ignored,
    /// Anything else: a field SSE does not define, or text with no field
    /// name at all. It is skipped, with a warning naming its kind.
    Unknown(String),
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn classify_line(line: &str) -> SseLine<'_> {
    let line = line.trim();
    if line.is_empty() || line.starts_with(':') {
        return SseLine::Ignored;
    }
    let (field, value) = line.split_once(':').unwrap_or((line, ""));
    match field {
        "data" => SseLine::Data(value.strip_prefix(' ').unwrap_or(value)),
        "event" | "id" | "retry" => SseLine::Ignored,
        _ if !field.is_empty()
            && field.len() <= 32
            && field
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
        {
            SseLine::Unknown(format!("sse:{field}"))
        }
        _ => SseLine::Unknown("sse:unframed_line".to_string()),
    }
}

/// [`sse_data`] with an explicit line-buffer cap. The stream fails with a
/// non-retryable error once an unterminated line exceeds `max_line_bytes`.
pub(crate) fn sse_data_capped(
    response: reqwest::Response,
    max_line_bytes: usize,
    provider: &'static str,
) -> impl futures::Stream<Item = Result<String, ModelError>> {
    sse_data_with_idle(response, max_line_bytes, STREAM_IDLE_TIMEOUT, provider)
}

/// [`sse_data_capped`] with an explicit idle timeout. A quiet stretch longer
/// than `idle` ends the stream with [`StreamErrorKind::Timeout`].
pub(crate) fn sse_data_with_idle(
    response: reqwest::Response,
    max_line_bytes: usize,
    idle: std::time::Duration,
    provider: &'static str,
) -> impl futures::Stream<Item = Result<String, ModelError>> {
    async_stream::try_stream! {
        let mut capture = RawCapture::start(provider, response.url().as_str());
        let mut skipped = Skipped::new(provider);
        let mut byte_stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        loop {
            let next = tokio::time::timeout(idle, byte_stream.next()).await;
            let chunk = match next {
                Ok(Some(chunk)) => chunk.map_err(|error| {
                    // The client's own read timeout races the one above; both
                    // are the same silence.
                    let kind = if error.is_timeout() {
                        StreamErrorKind::Timeout
                    } else {
                        StreamErrorKind::Transport
                    };
                    ModelError::stream(kind, error.to_string(), true)
                })?,
                Ok(None) => break,
                Err(_) => Err(ModelError::stream(
                    StreamErrorKind::Timeout,
                    "stream idle timeout",
                    true,
                ))?,
            };
            if let Some(capture) = capture.as_mut() {
                capture.push(&chunk);
            }
            buffer.extend_from_slice(&chunk);

            let mut consumed = 0;
            let mut ready = Vec::new();
            for index in 0..buffer.len() {
                if buffer[index] == b'\n' {
                    let line = String::from_utf8_lossy(&buffer[consumed..index]);
                    match classify_line(&line) {
                        SseLine::Data(payload) if !payload.is_empty() => {
                            ready.push(payload.to_string());
                        }
                        SseLine::Data(_) | SseLine::Ignored => {}
                        SseLine::Unknown(kind) => {
                            skipped.skip(kind, "not an SSE field this reader uses");
                        }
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
        if !String::from_utf8_lossy(&buffer).trim().is_empty() {
            skipped.skip("sse:unterminated_line", "the stream ended mid-line");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{classify_line, SseLine};

    #[test]
    fn data_is_read_with_or_without_the_space() {
        assert_eq!(classify_line("data: {\"a\":1}"), SseLine::Data("{\"a\":1}"));
        assert_eq!(
            classify_line("data:{\"a\":1}\r"),
            SseLine::Data("{\"a\":1}")
        );
    }

    #[test]
    fn protocol_fields_and_comments_are_ignored_quietly() {
        for line in [
            "",
            "\r",
            ": keep-alive",
            "event: ping",
            "id: 7",
            "retry: 100",
        ] {
            assert_eq!(classify_line(line), SseLine::Ignored, "{line:?}");
        }
    }

    #[test]
    fn anything_else_is_an_unknown_piece_with_a_kind() {
        assert_eq!(
            classify_line("foo: bar"),
            SseLine::Unknown("sse:foo".to_string())
        );
        assert_eq!(
            classify_line("{\"type\":\"tool_use\"}"),
            SseLine::Unknown("sse:unframed_line".to_string())
        );
    }
}
