use capabilities_core::{ToolCode, ToolResponse};
use serde_json::Value;

use super::ledger::SearchHits;
use super::MAX_DIAGNOSTIC_LEN;

/// Whether a tool-result envelope reports success. A failure is the tool's own
/// `{"code":"error",...}` or the run loop's refusal (a gate denial or dispatch
/// failure, `{"code":"error","error":...}`); a plain-JSON body with an `error`
/// and no `code` reads as a failure too. All must read as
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
/// (`{exit, output, …}`). The diagnostic is the end of the output, where a
/// build or a test run prints its failure and its summary.
pub(super) fn parse_bash(result: &str) -> (Option<i32>, Option<String>) {
    let Some(envelope) = parse_tool_response(result) else {
        return (None, None);
    };
    let data = envelope.data.as_ref();
    let exit = data
        .and_then(|d| d.get("exit"))
        .and_then(Value::as_i64)
        .map(|n| n as i32);
    let diagnostic = data
        .and_then(|d| d.get("output"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| tail(s, MAX_DIAGNOSTIC_LEN));
    (exit, diagnostic)
}

/// The last `max` bytes of `s` or fewer, cut at a char boundary, marked when
/// something was cut.
fn tail(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &s[start..])
}

/// Pull the hit count from a `text_search`/`ast_search` result envelope's
/// `data.count` — what R10 checks a count claim against. The count is
/// complete only when the result says `truncated: false`; a result that
/// stopped at its limit, or does not say, gives only a floor.
pub(super) fn parse_search_hits(result: &str) -> Option<SearchHits> {
    let data = parse_tool_response(result)?.data?;
    let count = data.get("count")?.as_u64()? as usize;
    let complete = data.get("truncated").and_then(Value::as_bool) == Some(false);
    Some(SearchHits { count, complete })
}

fn parse_tool_response(result: &str) -> Option<ToolResponse<Value>> {
    serde_json::from_str(result).ok()
}
