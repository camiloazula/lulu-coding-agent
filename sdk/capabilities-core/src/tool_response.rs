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

/// The disposition of a tool call, with one meaning for every tool.
///
/// `Truncated` is the rule for a call that worked but whose payload was capped
/// (a hit limit, an output or excerpt clamp, a directory listing cut
/// short): `data` is then only part of the result. A call that
/// failed is `Error` even when it still carries partial `data`, so `Error`
/// wins over `Truncated`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "How the call went. `ok`: it ran and `data` is the whole result. \
                   `truncated`: it ran and succeeded, but its payload was capped, so `data` is \
                   only part of the result; the flags in `data` say what was cut, and the next \
                   call should narrow its arguments to get the rest. `error`: it did not \
                   succeed; `error` says why, and `data` may hold partial output."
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
#[schemars(
    description = "The envelope every tool returns. Read `code` first: it says whether the \
                   call worked and whether `data` is whole. Take facts from `data`, not from \
                   `summary`."
)]
pub struct ToolResponse<T: JsonSchema + Serialize + Clone> {
    #[schemars(
        description = "How the call went: `ok` (whole result), `truncated` (worked, but `data` \
                       is capped) or `error` (failed). Act on the code before reading the rest."
    )]
    pub code: ToolCode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[schemars(
        description = "A one-line reading of the result, for orientation only. It can round off \
                       or omit what `data` holds, so use `data` for the facts."
    )]
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "The tool's payload. Present for `ok` and `truncated`, and for an `error` \
                       that still produced output (such as a command that exited non-zero). \
                       Absent when nothing ran."
    )]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Why the call did not succeed. Present only with `code` `error`. Fix the \
                       cause it names (an argument, a path, a permission) before retrying; do not \
                       repeat the same call unchanged."
    )]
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

/// A failed call's `result` cut to its `code` and `summary`: what failed and
/// in one line why, without the detail (`error`, partial `data`) the model
/// read once already. A bare `{"error": "…"}` envelope, which has no
/// summary, keeps the first line of its error as one, trimmed like every
/// summary. `None` for a result that is not a failure, or not a JSON object;
/// a cut result cuts to itself.
#[must_use]
pub fn error_essentials(result: &str) -> Option<String> {
    if !is_error_result(result) {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(result).ok()?;
    let object = value.as_object()?;
    let code = object
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("error");
    let summary = object
        .get("summary")
        .and_then(serde_json::Value::as_str)
        .filter(|summary| !summary.is_empty())
        .map(str::to_string)
        .or_else(|| {
            object
                .get("error")
                .and_then(serde_json::Value::as_str)
                .and_then(|error| error.lines().next())
                .map(|line| trim(line.trim(), 200))
        })
        .unwrap_or_default();
    Some(serde_json::json!({ "code": code, "summary": summary }).to_string())
}

/// `result` as the model reads it: the envelope without the `data` keys the
/// tool declared only a frontend shows (`ToolDef::display_only`): a file
/// before and after an edit, which the frontends draw as a diff and the model
/// would only read twice. `None` when nothing was removed (a result that is
/// not a JSON object envelope, has no `data` object, or holds none of `keys`),
/// so the caller keeps the body it had. Pretty-printed, as every envelope is
/// ([`ToolResponse::to_json`]).
#[must_use]
pub fn without_display_only(result: &str, keys: &[&str]) -> Option<String> {
    if keys.is_empty() {
        return None;
    }
    let mut value: serde_json::Value = serde_json::from_str(result).ok()?;
    let data = value.get_mut("data")?.as_object_mut()?;
    let mut removed = false;
    for key in keys {
        removed |= data.remove(*key).is_some();
    }
    removed.then(|| serde_json::to_string_pretty(&value).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::{error_essentials, is_error_result, without_display_only};

    /// A failure cuts to its code and summary, a bare error to its first line,
    /// a cut result to itself; a success or plain text is not cut.
    #[test]
    fn a_failure_cuts_to_its_code_and_summary() {
        let failed = r#"{"code":"error","summary":"pattern not found","error":"old_str not found in a.rs; nearest lines: 3: fn a()","data":{"n":1}}"#;
        let cut = error_essentials(failed).expect("a failure");
        assert_eq!(cut, r#"{"code":"error","summary":"pattern not found"}"#);
        assert_eq!(error_essentials(&cut).as_deref(), Some(cut.as_str()));

        let bare =
            error_essentials("{\"error\":\"repeated tool call: stop.\\nmore\"}").expect("bare");
        assert_eq!(
            bare,
            r#"{"code":"error","summary":"repeated tool call: stop."}"#
        );

        assert_eq!(
            error_essentials(r#"{"code":"ok","summary":"3 hits"}"#),
            None
        );
        assert_eq!(error_essentials("plain text"), None);
    }

    /// The declared keys go from `data` and nothing else moves; a result
    /// with none of them, with no `data`, or that is not an envelope is left
    /// as it was.
    #[test]
    fn display_only_keys_are_removed_from_data_alone() {
        let result = r#"{"code":"ok","summary":"EDITED a.rs","data":{"path":"a.rs","before":"x","after":"y","bytes":1}}"#;
        let stripped = without_display_only(result, &["before", "after"]).expect("removed");
        let value: serde_json::Value = serde_json::from_str(&stripped).unwrap();
        assert_eq!(value["code"], "ok");
        assert_eq!(value["summary"], "EDITED a.rs");
        assert_eq!(value["data"]["path"], "a.rs");
        assert_eq!(value["data"]["bytes"], 1);
        assert!(value["data"].get("before").is_none());
        assert!(value["data"].get("after").is_none());
        assert!(stripped.contains('\n'), "pretty, like every envelope");

        assert_eq!(without_display_only(result, &[]), None);
        assert_eq!(
            without_display_only(r#"{"code":"ok","data":{"path":"a.rs"}}"#, &["before"]),
            None
        );
        assert_eq!(
            without_display_only(r#"{"code":"error","error":"no"}"#, &["before"]),
            None
        );
        assert_eq!(without_display_only("plain text", &["before"]), None);
    }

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
