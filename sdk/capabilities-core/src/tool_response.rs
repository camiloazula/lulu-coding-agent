//! The shared, structure-authoritative tool-result envelope.
//!
//! Every capability tool returns the SAME outer shape — a `code`
//! (ok/error/truncated), a short human `summary`, an optional typed `data`
//! payload, and an optional `error` string — so the runtime, the CLI
//! renderers, and the model all parse one envelope rather than per-tool
//! ad-hoc JSON or free prose. The runtime's `display_envelope` reads
//! `code`/`summary`/`error`/`data` off this shape; keeping it in
//! `capabilities-core` lets *every* `capability-*` crate emit it without
//! re-declaring the type or drifting from that contract.
//!
//! `T` is the per-tool payload struct (e.g. `RepoMapData`, `WebSearchData`).
//! It is defined alongside each tool; only the envelope is shared.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Trim `s` to at most `max` bytes, snapping the cut down to a UTF-8 char
/// boundary so we never slice through a multi-byte codepoint (em dashes,
/// emoji, accented chars, …). Appends an ellipsis when truncation happens.
/// Internal helper of the `ToolResponse` constructors below.
fn trim(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut cut = max.saturating_sub(1);
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &s[..cut])
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "The disposition of a tool call. The runtime/CLI branch on this to decide\n\
                   how to render the result; `Truncated` is a *successful* call whose payload\n\
                   was capped, distinct from an `Error`."
)]
pub enum ToolCode {
    Ok,
    Error,
    Truncated,
}

/// The shared envelope wrapping every tool result. `summary` is a short
/// human line; `data` is the typed, model-facing payload; `error` carries the
/// failure detail when `code == Error`. The `skip_serializing_if`s keep the
/// wire form lean (no empty summary, no null data/error).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ToolResponse<T: JsonSchema + Serialize + Clone> {
    pub code: ToolCode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl<T: JsonSchema + Serialize + Clone> ToolResponse<T> {
    /// A successful call carrying its typed payload.
    pub fn ok(summary: impl Into<String>, data: T) -> Self {
        Self {
            code: ToolCode::Ok,
            summary: trim(&summary.into(), 200),
            data: Some(data),
            error: None,
        }
    }

    /// A failed call. `summary` is the one-line reason; `err` the detail.
    pub fn error(summary: impl Into<String>, err: impl Into<String>) -> Self {
        Self {
            code: ToolCode::Error,
            summary: trim(&summary.into(), 200),
            data: None,
            error: Some(trim(&err.into(), 400)),
        }
    }

    /// A successful call whose payload was capped/truncated — still carries
    /// the (partial) typed data, but flags the cap so the model doesn't read
    /// the cut-off result as the whole.
    pub fn truncated(summary: impl Into<String>, data: T) -> Self {
        Self {
            code: ToolCode::Truncated,
            summary: trim(&summary.into(), 200),
            data: Some(data),
            error: None,
        }
    }

    /// A failed call that still carries a typed `data` payload (e.g. a shell
    /// command that ran but exited non-zero: we have stdout/exit data AND a
    /// failure). Like [`error`](Self::error) it sets the `Error` code, trims
    /// the summary, and fills `error` with the detail — but keeps `data`
    /// rather than dropping it.
    pub fn error_with_data(summary: impl Into<String>, err: impl Into<String>, data: T) -> Self {
        Self {
            code: ToolCode::Error,
            summary: trim(&summary.into(), 200),
            data: Some(data),
            error: Some(trim(&err.into(), 400)),
        }
    }

    /// Serialize to the wire JSON the runtime/model consume. Pretty-printed
    /// (multi-line) on purpose: a large result (e.g. a `text_search`/`repo_map`
    /// hit list) is offloaded to a spill file the model re-reads via the
    /// line-based `read` tool — single-line JSON reports as "1 line" and can't
    /// be paged, so newlines let the model slice it by line range. Infallible
    /// in practice (the payload is `Serialize`); falls back to an empty string
    /// rather than panicking.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// Whether a serialized tool-result envelope reports a FAILURE — the single
/// classifier every frontend (TUI status glyph, ACP `tool_call_update` status)
/// shares, so they can't drift.
///
/// A tool failure reaches a frontend in one of two envelope shapes, and both
/// count:
///   - the canonical [`ToolResponse`] with `code` = `error` / `denied`; or
///   - the bare `{"error": "…"}` envelope the runtime emits for a handler that
///     returned `Err` (argument-decode failures, tool internals, permission
///     denials), which carries NO `code`.
///
/// So a present, non-null *top-level* `error` field is itself proof of failure:
/// a successful [`ToolResponse`] never serializes `error` (it is
/// `skip_serializing_if = "Option::is_none"`), and a nested `data.error` stays
/// under `data`. A non-JSON body (an external plain-text tool) is not a failure.
#[must_use]
pub fn is_error_result(result: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(result) else {
        return false;
    };
    let code = value.get("code").and_then(serde_json::Value::as_str);
    matches!(code, Some("error" | "denied")) || value.get("error").is_some_and(|e| !e.is_null())
}

#[cfg(test)]
mod tests {
    use super::is_error_result;

    #[test]
    fn classifies_both_error_envelope_shapes() {
        // Canonical ToolResponse failure (code present).
        assert!(is_error_result(r#"{"code":"error","error":"boom"}"#));
        assert!(is_error_result(r#"{"code":"denied"}"#));
        // Bare {"error":…} envelope (handler Err / arg-decode / denial), no code.
        assert!(is_error_result(
            r#"{"error":"tool argument decode failed: missing field `path`"}"#
        ));
        assert!(is_error_result(r#"{"error":"denied: not allowed"}"#));
    }

    #[test]
    fn successes_and_non_json_are_not_errors() {
        assert!(!is_error_result(r#"{"code":"ok","summary":"3 hits"}"#));
        assert!(!is_error_result(r#"{"code":"truncated","data":{"n":1}}"#));
        assert!(!is_error_result(r#"{"code":"ok","error":null}"#));
        // A nested data.error is not a top-level failure.
        assert!(!is_error_result(
            r#"{"code":"ok","data":{"error":"inner"}}"#
        ));
        assert!(!is_error_result("just some text"));
    }
}
