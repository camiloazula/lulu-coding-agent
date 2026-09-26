use model::{ModelError, StreamErrorKind};
use reqwest::header::HeaderMap;
use serde_json::Value;

pub(crate) const MAX_RETRY_AFTER_SECS: u64 = 60;

pub(crate) fn request_error(error: reqwest::Error) -> ModelError {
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

pub(crate) fn classify_sse_error_event(value: &Value) -> ModelError {
    let raw = value.to_string();
    if is_context_overflow(&raw) {
        return ModelError::ContextOverflow;
    }
    ModelError::stream(
        StreamErrorKind::Provider,
        provider_error_message(value),
        is_transient_overload(&raw),
    )
}

pub(crate) fn is_context_overflow(body: &str) -> bool {
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        let error = value.get("error").unwrap_or(&value);
        let code = error.get("code").and_then(Value::as_str).unwrap_or("");
        if code == "context_length_exceeded" || code == "string_above_max_length" {
            return true;
        }
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if message_is_overflow(&message) {
            return true;
        }
    }
    message_is_overflow(&body.to_lowercase())
}

fn message_is_overflow(message: &str) -> bool {
    message.contains("context_length_exceeded")
        || message.contains("context length")
        || message.contains("maximum context")
        || message.contains("context window")
        || message.contains("prompt is too long")
        || message.contains("too many tokens")
        || message.contains("maximum number of tokens")
        || message.contains("exceeds the maximum")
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
