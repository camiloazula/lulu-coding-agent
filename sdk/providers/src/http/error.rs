use model::{ModelError, StreamErrorKind};
use reqwest::header::HeaderMap;
use serde_json::Value;

pub(crate) const MAX_RETRY_AFTER_SECS: u64 = 60;

/// What a request that was redirected where the client does not follow says: the
/// text of `keyed_http::same_host_redirects`, shared with the search clients.
pub(crate) use keyed_http::REDIRECT_REFUSED;

pub(crate) fn request_error(error: reqwest::Error) -> ModelError {
    if error.is_redirect() {
        return ModelError::request(REDIRECT_REFUSED);
    }
    if error.is_decode() {
        return ModelError::Decode {
            message: error.to_string(),
        };
    }
    ModelError::request(error.to_string())
}

pub(super) fn retry_after_secs(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|secs| secs.min(MAX_RETRY_AFTER_SECS))
}

pub(crate) fn classify_http_error(status: u16, headers: &HeaderMap, body: &str) -> ModelError {
    if status == 429 {
        return ModelError::RateLimited {
            retry_after_secs: retry_after_secs(headers),
        };
    }
    // Before overflow: a memory rejection often *advises* reducing the
    // context, which is not a statement that the context overflowed.
    if is_out_of_memory(status, body) {
        return ModelError::ServerOutOfMemory {
            status,
            message: server_message(body),
        };
    }
    if is_context_overflow(body) {
        return ModelError::ContextOverflow {
            window: crate::engine::generic::overflow_window(body),
        };
    }
    if is_auth_error(status, body) {
        return ModelError::Auth {
            status,
            body: server_message(body),
        };
    }
    if is_invalid_request(status, body) {
        return ModelError::InvalidRequest {
            status,
            body: server_message(body),
        };
    }
    // Every cause a frontend shows is the server's own words, trimmed: an
    // error object's message, not its JSON, and never a whole HTML page.
    ModelError::Http {
        status,
        body: server_message(body),
    }
}

pub(crate) fn classify_sse_error_event(value: &Value) -> ModelError {
    let raw = value.to_string();
    if is_out_of_memory(0, &raw) {
        return ModelError::ServerOutOfMemory {
            status: 0,
            message: server_message(&raw),
        };
    }
    if is_context_overflow(&raw) {
        return ModelError::ContextOverflow {
            window: crate::engine::generic::overflow_window(&raw),
        };
    }
    // A broken call's own code travels with the error, so a record of the
    // turn says what the server called it; no other error's is read.
    let code = value
        .get("error")
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str);
    if is_broken_call(value) {
        return ModelError::stream(
            StreamErrorKind::BrokenCall,
            provider_error_message(value),
            true,
        )
        .with_code(code);
    }
    ModelError::stream(
        StreamErrorKind::Provider,
        provider_error_message(value),
        is_transient_overload(&raw),
    )
}

/// Whether an in-stream error says the model's tool call did not parse
/// ([`crate::engine::generic::BROKEN_CALL_CODES`]), on either protocol's
/// error object.
fn is_broken_call(value: &Value) -> bool {
    value
        .get("error")
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str)
        .is_some_and(|code| crate::engine::generic::BROKEN_CALL_CODES.contains(&code))
}

/// A JSON body is judged field by field (its code, its type, each message), so
/// words from different fields never add up to an overflow: oMLX's memory
/// guard has `exceed` in its code and `context length` in its advice. Only a
/// body that is not JSON is read whole.
pub(crate) fn is_context_overflow(body: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return message_is_overflow(&body.to_lowercase());
    };
    let error = value.get("error").unwrap_or(&value);
    let code_at = |fields: &[&str]| {
        fields
            .iter()
            .try_fold(error, |value, field| value.get(field))
            .and_then(Value::as_str)
    };
    if crate::engine::generic::OVERFLOW_CODE_FIELDS
        .iter()
        .filter_map(|fields| code_at(fields))
        .any(|code| crate::engine::generic::OVERFLOW_CODES.contains(&code))
    {
        return true;
    }
    // llama.cpp names the overflow in its type: `exceed_context_size_error`.
    let kind = error.get("type").and_then(Value::as_str).unwrap_or("");
    let fields = [
        Some(kind),
        error.get("message").and_then(Value::as_str),
        value.get("message").and_then(Value::as_str),
        value.get("detail").and_then(Value::as_str),
        // A bare string error (LM Studio, TGI).
        value.get("error").and_then(Value::as_str),
    ];
    for field in fields.into_iter().flatten() {
        if message_is_overflow(&field.to_lowercase()) {
            return true;
        }
    }
    false
}

/// An overflow is a statement that the request is over a limit. Naming the
/// context alone is not one: oMLX's memory guard ends "…or reduce context
/// length", which is advice, and once read as an overflow it hid the real
/// problem behind "context overflow".
fn message_is_overflow(message: &str) -> bool {
    use crate::engine::generic::{OVERFLOW_EXCESS, OVERFLOW_LIMITS, OVERFLOW_STATEMENTS};
    OVERFLOW_STATEMENTS
        .iter()
        .any(|phrase| message.contains(phrase))
        || (OVERFLOW_LIMITS.iter().any(|limit| message.contains(limit))
            && OVERFLOW_EXCESS
                .iter()
                .any(|excess| message.contains(excess)))
}

/// The server had no memory or capacity for the request: HTTP 507
/// (Insufficient Storage, oMLX's "model does not fit"), or a body saying so
/// (oMLX's prefill memory guard answers 400). `status` is `0` for an error
/// that arrived inside a stream.
pub(crate) fn is_out_of_memory(status: u16, body: &str) -> bool {
    if status == 507 {
        return true;
    }
    let haystack = body.to_lowercase();
    crate::engine::generic::OUT_OF_MEMORY
        .iter()
        .any(|phrase| haystack.contains(phrase))
}

/// The longest server message a problem carries: enough for any engine's
/// advice, short enough that a pasted HTML error page cannot flood the turn.
const MAX_SERVER_MESSAGE_CHARS: usize = 600;

/// The server's own words from an error body: `error.message`, a bare
/// `message`, `FastAPI`'s `detail`, else the body itself, trimmed.
fn server_message(body: &str) -> String {
    let from_json = serde_json::from_str::<Value>(body).ok().and_then(|value| {
        let error = value.get("error").unwrap_or(&value);
        [
            error.get("message"),
            value.get("message"),
            value.get("detail"),
        ]
        .into_iter()
        .flatten()
        .find_map(Value::as_str)
        .map(str::to_string)
    });
    let message = from_json.unwrap_or_else(|| body.to_string());
    let message = message.trim();
    match message.char_indices().nth(MAX_SERVER_MESSAGE_CHARS) {
        Some((end, _)) => format!("{}…", &message[..end]),
        None => message.to_string(),
    }
}

pub(crate) fn is_transient_overload(body: &str) -> bool {
    let haystack = body.to_lowercase();
    haystack.contains("no slot available")
        || haystack.contains("slots are full")
        || haystack.contains("server is busy")
        || haystack.contains("currently loading")
        || haystack.contains("model is loading")
        || haystack.contains("loading model")
        || haystack.contains("try again later")
        || haystack.contains("overloaded")
}

fn provider_error_message(value: &Value) -> String {
    value
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .map_or_else(
            || format!("unknown error (raw event: {value})"),
            str::to_string,
        )
}

fn error_field(body: &str, field: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            let error = value.get("error").unwrap_or(&value);
            error
                .get(field)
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
    let kind = error_field(body, "type");
    matches!(
        code.as_str(),
        "invalid_api_key" | "incorrect_api_key" | "authentication_error" | "permission_error"
    ) || matches!(
        kind.as_str(),
        "authentication_error" | "permission_error" | "auth_error"
    )
}

fn is_invalid_request(status: u16, body: &str) -> bool {
    if matches!(status, 400 | 422) {
        return true;
    }
    let code = error_field(body, "code");
    let kind = error_field(body, "type");
    kind == "invalid_request_error" || code.starts_with("invalid_")
}

/// A deterministic rejection of the request as sent — resending the same bytes
/// cannot succeed, so it must not be retried.
///
/// Deliberately independent of the status code, because local
/// OpenAI-compatible servers routinely report request-shape errors as `5xx`.
/// One such server surfaces an unhandled nlohmann/json type error out of its
/// chat-template layer as a bare `500`, which the status-only rule classified as
/// transient and sent three times before showing the user an error no retry
/// could ever shake off.
pub(crate) fn is_permanent_request_error(status: u16, body: &str) -> bool {
    is_auth_error(status, body) || is_invalid_request(status, body) || is_json_exception(body)
}

/// Signatures of a JSON (de)serialization failure *inside* the server: a
/// property of the bytes we sent, not of server load. nlohmann/json — used by
/// llama.cpp, `ONNX` Runtime `GenAI` and most C++ inference servers — formats these
/// as `[json.exception.type_error.302] type must be string, but is array`.
fn is_json_exception(body: &str) -> bool {
    let haystack = body.to_lowercase();
    haystack.contains("json.exception")
        || haystack.contains("type_error")
        || haystack.contains("parse_error")
}
