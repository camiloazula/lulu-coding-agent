use capabilities_core::{ToolCode, ToolResponse};
use serde_json::Value;

use super::{truncate, MAX_DIAGNOSTIC_LEN};

/// Whether a tool-result envelope reports success. Two failure shapes exist: the
/// tool's own `{"code":"error",...}` and the agent-level `{"error":...}` (a gate
/// denial or dispatch failure, which has NO `code` field) — both must read as
/// NOT ok, or denied writes/reads would falsely count as grounded. An
/// unparseable / plain-text body defaults to ok so the ledger never *invents* a
/// failure.
pub(super) fn envelope_ok(result: &str) -> bool {
    if let Some(envelope) = parse_tool_response(result) {
        return envelope.error.is_none() && envelope.code != ToolCode::Error;
    }
    let Ok(value) = serde_json::from_str::<Value>(result) else {
        return true;
    };
    value.get("error").is_none()
        && value
            .get("code")
            .and_then(Value::as_str)
            .is_none_or(|code| code != "error")
}

/// Pull `(exit, diagnostic)` from a `bash` result envelope's `data` payload
/// (`{exit, key_lines, stdout_tail}`). The diagnostic prefers the key error
/// lines and falls back to the stdout tail.
pub(super) fn parse_bash(result: &str) -> (Option<i32>, Option<String>) {
    let Some(envelope) = parse_tool_response(result) else {
        return (None, None);
    };
    let data = envelope.data.as_ref();
    let exit = data
        .and_then(|d| d.get("exit"))
        .and_then(Value::as_i64)
        .map(|n| n as i32);
    let key_lines: Vec<String> = data
        .and_then(|d| d.get("key_lines"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let diagnostic = if key_lines.is_empty() {
        data.and_then(|d| d.get("stdout_tail"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| truncate(s, MAX_DIAGNOSTIC_LEN))
    } else {
        Some(truncate(&key_lines.join("\n"), MAX_DIAGNOSTIC_LEN))
    };
    (exit, diagnostic)
}

/// Pull the hit count from a `text_search`/`ast_search` result envelope's
/// `data.count` — what R10 checks a "0 found" claim against.
pub(super) fn parse_search_hits(result: &str) -> Option<usize> {
    parse_tool_response(result)?
        .data?
        .get("count")?
        .as_u64()
        .map(|n| n as usize)
}

fn parse_tool_response(result: &str) -> Option<ToolResponse<Value>> {
    serde_json::from_str(result).ok()
}
