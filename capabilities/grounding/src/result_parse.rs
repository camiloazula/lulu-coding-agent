use capabilities_core::history::ReadCoverage;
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

/// The `output` of a `bash` result and whether it was `truncated` (a middle
/// left out). `None` for a result with no output.
pub(super) fn parse_bash_output(result: &str) -> Option<(String, bool)> {
    let data = parse_tool_response(result)?.data?;
    let output = data.get("output")?.as_str()?.to_string();
    let truncated = data.get("truncated").and_then(Value::as_bool) == Some(true);
    Some((output, truncated))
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
    // `exit` is the last stage's: a build piped into `tail` that failed in
    // its first stage ran and failed, and R6 and R9 must read it so.
    let exit = match (
        exit,
        data.and_then(capabilities_core::history::failed_stage),
    ) {
        (Some(0), Some(stage)) => Some(i32::try_from(stage).unwrap_or(1)),
        (exit, _) => exit,
    };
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
    Some(SearchHits {
        count,
        complete,
        cut_output: false,
    })
}

/// Which lines of a file a `read` result holds: its `data.excerpt_ranges`
/// (a head and a tail are two) and the file's `data.lines`. A result that
/// predates the ranges gives its `excerpt_range` as the one range. `None` for
/// a directory, whose entries are no lines, and for a file too large to open,
/// which returned none.
pub(super) fn parse_read_coverage(result: &str) -> Option<ReadCoverage> {
    let envelope = parse_tool_response(result)?;
    if envelope.summary.starts_with("DIR ") {
        return None;
    }
    let data = envelope.data?;
    let total = usize::try_from(data.get("lines")?.as_u64()?).ok()?;
    if total == 0 && envelope.code == ToolCode::Truncated {
        return None;
    }
    let pair = |value: &Value| -> Option<(usize, usize)> {
        let from = usize::try_from(value.get(0)?.as_u64()?).ok()?;
        let to = usize::try_from(value.get(1)?.as_u64()?).ok()?;
        Some((from, to))
    };
    let ranges = match data.get("excerpt_ranges").and_then(Value::as_array) {
        Some(ranges) => ranges.iter().filter_map(pair).collect(),
        None => vec![pair(data.get("excerpt_range")?)?],
    };
    Some(ReadCoverage { ranges, total })
}

/// The files a `text_search`/`ast_search` result lists: the file of each
/// `file:line: text` line of its `data.hits`, as the result spells it
/// (relative to the primary workspace root, or absolute). Context lines
/// (`file-line- text`) name no hit and are left out.
pub(super) fn parse_search_files(result: &str) -> Vec<String> {
    let Some(data) = parse_tool_response(result).and_then(|envelope| envelope.data) else {
        return Vec::new();
    };
    let hits = data.get("hits").and_then(Value::as_str).unwrap_or_default();
    hits.lines().filter_map(hit_file).collect()
}

/// The file of a hit line: what comes before the first `:` that is followed by
/// a line number and then `:`, `-`, a space or the end of the line.
fn hit_file(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    (1..bytes.len())
        .filter(|&at| bytes[at] == b':')
        .find(|&at| {
            let digits = bytes[at + 1..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            digits > 0
                && bytes
                    .get(at + 1 + digits)
                    .is_none_or(|byte| matches!(byte, b':' | b'-' | b' '))
        })
        .map(|at| line[..at].to_string())
}

pub(super) fn parse_tool_response(result: &str) -> Option<ToolResponse<Value>> {
    serde_json::from_str(result).ok()
}
