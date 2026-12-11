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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

/// The most bytes of a capped result's `next`: room for the call to make and
/// a short list of places to narrow to, and no more, since it is read with
/// every capped result. A longer one is cut here, so a tool that builds a
/// list into its `next` fits the list to this and is never cut mid-item.
pub const MAX_NEXT_BYTES: usize = 600;

/// The most bytes of a result's `summary`: every constructor cuts a longer one.
/// A tool that puts something the model may copy in its summary (a path, a
/// call to make) fits it to this and never leaves the cut to the envelope.
pub const MAX_SUMMARY_BYTES: usize = 200;

/// The most bytes of a failed call's `error`: `error` and `error_with_data` cut a
/// longer one. A tool that ends an error with the call to make next fits what
/// comes before it to this, so the call is never the part that is cut.
pub const MAX_ERROR_BYTES: usize = 400;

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
                   only part of the result, and `next` says how to get the rest. `error`: it did not \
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "How to get the rest of a capped result: the call to make next, with its \
                       arguments, or that there is no rest to get. Present only with `code` \
                       `truncated`, and before `data` so that it is read first."
    )]
    pub next: Option<String>,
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
            summary: trim(&summary.into(), MAX_SUMMARY_BYTES),
            next: None,
            data: Some(data),
            error: None,
        }
    }

    /// A failed call. `summary` is the one-line reason; `err` the detail.
    pub fn error(summary: impl Into<String>, err: impl Into<String>) -> Self {
        Self {
            code: ToolCode::Error,
            summary: trim(&summary.into(), MAX_SUMMARY_BYTES),
            next: None,
            data: None,
            error: Some(trim(&err.into(), MAX_ERROR_BYTES)),
        }
    }

    /// A successful call whose payload was capped: it carries the partial
    /// data and, in `next`, how to get the rest. `next` is an argument and not
    /// a field a tool may leave out, because the model is never sent a result
    /// schema: what a capped result does not say itself, the model does not
    /// know. Write it as the next call (the tool, the argument, the value),
    /// or say that there is no rest to get; a tool's own tests pin its words.
    pub fn truncated(summary: impl Into<String>, data: T, next: impl Into<String>) -> Self {
        Self {
            code: ToolCode::Truncated,
            summary: trim(&summary.into(), MAX_SUMMARY_BYTES),
            next: Some(trim(&next.into(), MAX_NEXT_BYTES)),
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
            summary: trim(&summary.into(), MAX_SUMMARY_BYTES),
            next: None,
            data: Some(data),
            error: Some(trim(&err.into(), MAX_ERROR_BYTES)),
        }
    }

    /// Serialize to the JSON a tool hands the run loop. Pretty-printed
    /// (multi-line), the form a spill file keeps: a large result is offloaded
    /// to a file the model pages with the line-based `read` tool, and
    /// single-line JSON reads as "1 line". The model's own copy is compact
    /// ([`model_body`]). Infallible in practice (the payload is `Serialize`);
    /// falls back to an empty string rather than panicking.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// The wire form of [`error_envelope`]: `code` first, then `error`.
#[derive(Serialize)]
struct Refusal<'a> {
    code: ToolCode,
    error: &'a str,
}

/// The result of a call that did not run or failed outside its tool: `{"code":"error","error":"…"}`.
///
/// `why` is serialized whole. Unlike [`ToolResponse::error`], this cuts
/// nothing: the words are the run loop's, a denial's, a tool's own `Err` or
/// the person's own deny reason, and the person reads the same string. A
/// caller puts what the model must act on first, and bounds what it can.
#[must_use]
pub fn error_envelope(why: &str) -> String {
    serde_json::to_string(&Refusal {
        code: ToolCode::Error,
        error: why,
    })
    .unwrap_or_default()
}

/// Whether a serialized tool-result envelope reports a FAILURE — the single
/// classifier every frontend (TUI status glyph, ACP `tool_call_update` status)
/// shares, so they can't drift.
///
/// A tool failure reaches a frontend in one of two envelope shapes, and both
/// count:
///   - the canonical [`ToolResponse`] with `code` = `error`, which is also
///     what the run loop answers with for a call that did not run
///     ([`error_envelope`]); or
///   - an `{"error": "…"}` object with NO `code`, which an external plain-JSON
///     tool may return.
///
/// So a present, non-null *top-level* `error` field is itself proof of failure:
/// a successful [`ToolResponse`] never serializes `error` (it is
/// `skip_serializing_if = "Option::is_none"`), and a nested `data.error` stays
/// under `data`. A non-JSON body (an external plain-text tool) is not a failure.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn is_error_result(result: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(result) else {
        return false;
    };
    let code = value.get("code").and_then(serde_json::Value::as_str);
    code == Some("error") || value.get("error").is_some_and(|e| !e.is_null())
}

/// `result` with `note` added as a top-level `note`, the rest as it was: the
/// code, the data and the error stay what the tool said. A note the result
/// already has stays, and this one follows it after a `;`. A result that is
/// not an envelope gets the note on a line after it.
#[must_use]
pub fn with_note(result: String, note: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(&result) {
        Ok(serde_json::Value::Object(mut envelope)) => {
            let note = match envelope.get("note").and_then(serde_json::Value::as_str) {
                Some(said) => format!("{said}; {note}"),
                None => note.to_string(),
            };
            envelope.insert("note".to_string(), note.into());
            serde_json::Value::Object(envelope).to_string()
        }
        _ => format!("{result}\n({note})"),
    }
}

/// A failed call's `result` cut to its `code` and `summary`: what failed and
/// in one line why, without the detail (`error`, partial `data`) the model
/// read once already. A refusal ([`error_envelope`]), which has no summary,
/// keeps the first line of its error as one, trimmed like every summary.
/// `None` for a result that is not a failure, or not a JSON object; a cut
/// result cuts to itself.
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
                .map(|line| trim(line.trim(), MAX_SUMMARY_BYTES))
        })
        .unwrap_or_default();
    Some(serde_json::json!({ "code": code, "summary": summary }).to_string())
}

/// What starts the summary of a `write` that left a file as it was.
const UNCHANGED_PREFIX: &str = "UNCHANGED ";

/// The summary of a `write` whose content is what the file already holds: an
/// `ok` that changed nothing. The run loop reads it back
/// ([`is_unchanged_result`]) so such a write is no change of the workspace.
#[must_use]
pub fn unchanged_summary(path: &str) -> String {
    format!("{UNCHANGED_PREFIX}{path}: it already has exactly this content")
}

/// Whether `result` is an `ok` envelope whose summary says the call changed
/// nothing ([`unchanged_summary`]). Only a tool that declares it (the io
/// `write`) writes such a summary; the caller asks it of that tool's results.
#[must_use]
pub fn is_unchanged_result(result: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(result) else {
        return false;
    };
    value.get("code").and_then(serde_json::Value::as_str) == Some("ok")
        && value
            .get("summary")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|summary| summary.starts_with(UNCHANGED_PREFIX))
}

/// One line of what `result` says, at most `max_bytes` long (a cut one ends
/// in `…`): the envelope's `summary`, else the first line of its `error`
/// (a refusal has no summary). `None` for a result that says neither, or is
/// not a JSON object. For a result the model is reminded of later, not for deciding
/// anything.
#[must_use]
pub fn result_summary_line(result: &str, max_bytes: usize) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(result).ok()?;
    let object = value.as_object()?;
    let text = |key: &str| {
        object
            .get(key)
            .and_then(serde_json::Value::as_str)
            .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
    };
    let line = text("summary").or_else(|| text("error"))?;
    if line.len() <= max_bytes {
        return Some(line.to_string());
    }
    // The ellipsis is part of the bytes, and the cut is on a character.
    let mut cut = max_bytes.saturating_sub('…'.len_utf8());
    while !line.is_char_boundary(cut) {
        cut -= 1;
    }
    Some(format!("{}…", &line[..cut]))
}

/// `result` as the model reads it: a JSON body compact, on one line, without
/// the `data` keys the tool declared only a frontend shows
/// (`ToolDef::display_only`: a file before and after an edit, which the
/// frontends draw as a diff and the model would only read twice). A pretty
/// envelope's indentation and line breaks are tokens the model reads for
/// nothing: 60 search hits as objects cost 3,315 tokens pretty and 2,530
/// compact on Nemotron 3.5 Lightning's tokenizer. A body that is not JSON is
/// returned as it is.
#[must_use]
pub fn model_body(result: &str, display_only: &[&str]) -> String {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(result) else {
        return result.to_string();
    };
    if let Some(data) = value
        .get_mut("data")
        .and_then(serde_json::Value::as_object_mut)
    {
        for key in display_only {
            data.remove(*key);
        }
    }
    serde_json::to_string(&value).unwrap_or_else(|_| result.to_string())
}

/// `result` as a spill file keeps it, so that `read` can page it by line
/// range: a JSON body pretty-printed, one key a line, and each of its text
/// values of several lines moved under the body as the lines themselves,
/// below a line that names it (`--- data.hits ---`). A JSON string is one
/// line however many lines its text has, and `read` shows at most a clamped
/// head and tail of one line: left in place, a page of 50,000 characters or
/// two hundred search hits could not be paged at all. Any other body is kept
/// as it is.
#[must_use]
pub fn spill_body(result: &str) -> String {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(result) else {
        return result.to_string();
    };
    let mut texts = Vec::new();
    lift_texts(&mut value, &mut String::new(), &mut texts);
    let Ok(mut body) = serde_json::to_string_pretty(&value) else {
        return result.to_string();
    };
    for (name, text) in texts {
        body.push_str("\n\n");
        body.push_str(&text_heading(&name));
        body.push('\n');
        body.push_str(&text);
    }
    body
}

/// The line a spill file puts above a text value it moved under the body.
fn text_heading(name: &str) -> String {
    format!("--- {name} ---")
}

/// Move every string of several lines out of `value`, in document order,
/// leaving where each stood a pointer to its heading. `at` is the dotted path
/// to `value` (`data.hits`, `data.result.content[0].text`).
fn lift_texts(value: &mut serde_json::Value, at: &mut String, texts: &mut Vec<(String, String)>) {
    use serde_json::Value;
    match value {
        Value::String(text) if text.contains('\n') => {
            let pointer = format!("[the lines below `{}`]", text_heading(at));
            texts.push((at.clone(), std::mem::replace(text, pointer)));
        }
        Value::Object(map) => {
            for (key, child) in map {
                let len = at.len();
                if !at.is_empty() {
                    at.push('.');
                }
                at.push_str(key);
                lift_texts(child, at, texts);
                at.truncate(len);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter_mut().enumerate() {
                let len = at.len();
                at.push('[');
                at.push_str(&index.to_string());
                at.push(']');
                lift_texts(child, at, texts);
                at.truncate(len);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        error_envelope, error_essentials, is_error_result, is_unchanged_result, model_body,
        result_summary_line, spill_body, unchanged_summary, ToolResponse,
    };

    /// The summary of a write that changed nothing is read back as one.
    #[test]
    fn an_unchanged_write_is_known_by_its_summary() {
        let summary = unchanged_summary("a.rs");
        assert_eq!(
            summary,
            "UNCHANGED a.rs: it already has exactly this content"
        );
        let unchanged = serde_json::json!({"code": "ok", "summary": summary}).to_string();
        assert!(is_unchanged_result(&unchanged));
        // An error never is, nor a result that merely mentions it.
        let error = serde_json::json!({"code": "error", "summary": summary}).to_string();
        assert!(!is_unchanged_result(&error));
        assert!(!is_unchanged_result(
            r#"{"code":"ok","summary":"UPDATED a.rs"}"#
        ));
        assert!(!is_unchanged_result("UNCHANGED a.rs"));
    }

    /// One line, at most the bytes asked for, cut on a character with the
    /// ellipsis counted; the summary first, a bare error's first line else.
    #[test]
    fn a_result_summary_is_one_bounded_line() {
        let line = |result: &str, max| result_summary_line(result, max);
        assert_eq!(
            line(r#"{"code":"ok","summary":"exit=0: built"}"#, 200).as_deref(),
            Some("exit=0: built")
        );
        assert_eq!(
            line(r#"{"code":"error","error":"denied: no\nmore"}"#, 200).as_deref(),
            Some("denied: no")
        );
        assert_eq!(line(r#"{"code":"ok"}"#, 200), None);
        assert_eq!(line("plain text", 200), None);
        assert_eq!(line("[1]", 200), None);
        let long = serde_json::json!({"summary": format!("é{}", "x".repeat(300))}).to_string();
        let cut = line(&long, 200).expect("a summary");
        assert!(
            cut.len() <= 200 && cut.ends_with('…'),
            "{} bytes",
            cut.len()
        );
        let multibyte = serde_json::json!({"summary": "é".repeat(150)}).to_string();
        let cut = line(&multibyte, 200).expect("a summary");
        assert!(
            cut.len() <= 200 && cut.ends_with('…'),
            "{} bytes",
            cut.len()
        );
        assert_eq!(
            line(
                &serde_json::json!({"summary": "  \nfirst\nsecond"}).to_string(),
                200
            )
            .as_deref(),
            Some("first")
        );
    }

    /// A failure cuts to its code and summary, a bare error to its first line,
    /// a cut result to itself; a success or plain text is not cut.
    #[test]
    fn a_failure_cuts_to_its_code_and_summary() {
        let failed = r#"{"code":"error","summary":"pattern not found","error":"old_str not found in a.rs; nearest lines: 3: fn a()","data":{"n":1}}"#;
        let cut = error_essentials(failed).expect("a failure");
        assert_eq!(cut, r#"{"code":"error","summary":"pattern not found"}"#);
        assert_eq!(error_essentials(&cut).as_deref(), Some(cut.as_str()));

        let refusal = error_essentials(&error_envelope("repeated tool call: stop.\nmore"))
            .expect("a refusal");
        assert_eq!(
            refusal,
            r#"{"code":"error","summary":"repeated tool call: stop."}"#
        );

        assert_eq!(
            error_essentials(r#"{"code":"ok","summary":"3 hits"}"#),
            None
        );
        assert_eq!(error_essentials("plain text"), None);
    }

    /// A refusal is `code` then `error` and nothing else, and its error is
    /// whole: a `ToolResponse` cuts its own, a refusal does not.
    #[test]
    fn a_refusal_is_one_envelope_and_its_error_is_whole() {
        assert_eq!(
            error_envelope("denied: no"),
            r#"{"code":"error","error":"denied: no"}"#
        );
        assert!(is_error_result(&error_envelope("denied: no")));
        let reason = format!("é{}", "x".repeat(1_998));
        assert_eq!(reason.len(), 2_000);
        let long = error_envelope(&reason);
        let value: serde_json::Value = serde_json::from_str(&long).expect("JSON");
        assert_eq!(value["error"].as_str(), Some(reason.as_str()));
        let own = ToolResponse::<()>::error("s", reason.clone());
        assert!(own.error.expect("an error").len() < reason.len());
    }

    /// The declared keys go from `data` and nothing else moves, on one
    /// line; a result with none of them or no `data` is only made compact,
    /// and a body that is not JSON is left as it was.
    #[test]
    fn the_model_body_is_compact_and_without_display_only_keys() {
        let result = "{\n  \"code\": \"ok\",\n  \"summary\": \"EDITED a.rs\",\n  \"data\": {\"path\": \"a.rs\", \"before\": \"x\", \"after\": \"y\", \"bytes\": 1}\n}";
        assert_eq!(
            model_body(result, &["before", "after"]),
            r#"{"code":"ok","summary":"EDITED a.rs","data":{"path":"a.rs","bytes":1}}"#,
            "keys keep their order and the line is one"
        );
        assert_eq!(
            model_body(result, &[]),
            r#"{"code":"ok","summary":"EDITED a.rs","data":{"path":"a.rs","before":"x","after":"y","bytes":1}}"#
        );
        assert_eq!(
            model_body("{\"code\": \"error\", \"error\": \"no\"}", &["before"]),
            r#"{"code":"error","error":"no"}"#
        );
        assert_eq!(model_body("plain text", &["before"]), "plain text");
    }

    /// A spill keeps JSON pretty, one key a line, and any other text as it is.
    #[test]
    fn a_spill_body_is_pretty_json_or_the_text_itself() {
        assert_eq!(
            spill_body(r#"{"code":"ok","data":{"n":1}}"#),
            "{\n  \"code\": \"ok\",\n  \"data\": {\n    \"n\": 1\n  }\n}"
        );
        assert_eq!(spill_body("line 1\nline 2"), "line 1\nline 2");
    }

    /// A text value of several lines is one line as a JSON string, which
    /// `read` cannot page. The spill keeps it as its own lines under the
    /// body, in order, and the body points at each; a text of one line stays
    /// where it is.
    #[test]
    fn a_spill_body_keeps_a_text_of_several_lines_as_lines() {
        let result = serde_json::json!({
            "code": "truncated",
            "summary": "the first 2 of 9 hit(s)",
            "next": "narrow `path`",
            "data": {
                "hits": "a.rs:1: one\nb.rs:2: \"two\"",
                "count": 2,
                "result": { "content": [{ "text": "x\ny" }, { "text": "one line" }] }
            }
        })
        .to_string();
        let spilled = spill_body(&result);
        let (body, texts) = spilled
            .split_once("\n\n--- ")
            .expect("texts under the body");
        // The body is still JSON, one key a line, and says where each text is.
        let body: serde_json::Value = serde_json::from_str(body).expect("a JSON body");
        assert_eq!(body["next"], "narrow `path`");
        assert_eq!(body["data"]["count"], 2);
        assert_eq!(
            body["data"]["hits"],
            "[the lines below `--- data.hits ---`]"
        );
        assert_eq!(body["data"]["result"]["content"][1]["text"], "one line");
        // The texts are the lines themselves, unescaped, each under its name.
        assert_eq!(
            texts,
            "data.hits ---\na.rs:1: one\nb.rs:2: \"two\"\n\n\
             --- data.result.content[0].text ---\nx\ny"
        );
        let hit = spilled
            .lines()
            .position(|line| line == "b.rs:2: \"two\"")
            .expect("a hit is a line of the file");
        assert!(hit > 0);
    }

    #[test]
    fn classifies_both_error_envelope_shapes() {
        // Canonical ToolResponse failure (code present).
        assert!(is_error_result(r#"{"code":"error","error":"boom"}"#));
        // A refusal by the run loop (handler Err / arg-decode / denial).
        assert!(is_error_result(&error_envelope(
            "tool argument decode failed: missing field `path`"
        )));
        assert!(is_error_result(&error_envelope("denied: not allowed")));
        // An external tool's `{"error":…}` object, no code.
        assert!(is_error_result(r#"{"error":"boom"}"#));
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
