use capabilities_core::history::ReadCoverage;
use capabilities_core::{ToolCode, ToolResponse};
use serde_json::Value;

use super::ledger::SearchHits;
use super::limits::MAX_DIAGNOSTIC_LEN;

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

/// Whether a `bash` result is of a command that carried on as the session's
/// job (`data.job`): one still running past its budget (no `exit`), or one the
/// line sent to the background (`cargo test > log 2>&1 &`), whose `exit` is the
/// shell's that started it and says nothing of the command. Such a call checked
/// nothing, and it is neither a pass nor a failure: its end comes with the
/// `wait` that sees it (`job_end_command`). A line that went on after a `&`
/// (`./server & sleep 1 && cargo test`) has the real `exit` of its last command
/// and is a check; `command` is the line the call ran (see
/// `capabilities_core::history::is_running_job`).
pub(super) fn is_running_job(result: &str, command: Option<&str>) -> bool {
    let Some(data) = parse_tool_response(result).and_then(|envelope| envelope.data) else {
        return false;
    };
    let exit = data.get("exit").and_then(Value::as_i64);
    capabilities_core::history::is_running_job(&data, command, exit)
}

/// The command line a `wait` or `stop` result is the end of: its
/// `data.command`, when the result has an `exit`. A job that was stopped (no
/// `exit`) or is still running did not end by itself, and gives none.
pub(super) fn job_end_command(result: &str) -> Option<String> {
    let data = parse_tool_response(result)?.data?;
    data.get("exit").and_then(Value::as_i64)?;
    data.get("command")
        .and_then(Value::as_str)
        .filter(|command| !command.trim().is_empty())
        .map(str::to_string)
}

/// The `output` of a `bash` result and whether it was `truncated` (a middle
/// left out). `None` for a result with no output.
pub(super) fn parse_bash_output(result: &str) -> Option<(String, bool)> {
    let data = parse_tool_response(result)?.data?;
    let output = data.get("output")?.as_str()?.to_string();
    let truncated = data.get("truncated").and_then(Value::as_bool) == Some(true);
    Some((output, truncated))
}

/// Whether a `bash` result's `data.pipe_status` names a stage before the last
/// that exited 2 or more and not on `SIGPIPE` (141): a search that failed
/// behind a last stage that did not (`grep -rn x src nothere | wc -l`).
pub(super) fn a_stage_failed(result: &str) -> bool {
    parse_tool_response(result)
        .and_then(|envelope| envelope.data)
        .and_then(|data| {
            let stages: Vec<i64> = data
                .get("pipe_status")?
                .as_array()?
                .iter()
                .filter_map(Value::as_i64)
                .collect();
            let (_, earlier) = stages.split_last()?;
            Some(earlier.iter().any(|&code| code >= 2 && code != 141))
        })
        .unwrap_or(false)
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
        .and_then(|payload| payload.get("exit"))
        .and_then(Value::as_i64)
        .map(|n| n as i32);
    // `exit` is the last stage's: a build piped into `tail` that failed in its
    // first stage ran and failed, and the unverified-change rule and the
    // undisclosed-tool-failure rule must read it so.
    let exit = match (
        exit,
        data.and_then(capabilities_core::history::failed_stage),
    ) {
        (Some(0), Some(stage)) => Some(i32::try_from(stage).unwrap_or(1)),
        (exit, _) => exit,
    };
    let diagnostic = data
        .and_then(|payload| payload.get("output"))
        .and_then(Value::as_str)
        .filter(|output| !output.trim().is_empty())
        .map(|output| tail(output, MAX_DIAGNOSTIC_LEN));
    (exit, diagnostic)
}

/// The last `max` bytes of `text` or fewer, cut at a char boundary, marked when
/// something was cut.
fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &text[start..])
}

/// Pull the hit count from a `text_search`/`ast_search` result envelope's
/// `data.count` — what the contradicted-count rule checks a count claim
/// against. The count is complete only when the result says `truncated: false`;
/// a result that stopped at its limit, or does not say, gives only a floor.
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

#[cfg(test)]
mod tests {
    use super::*;

    const STARTED: &str = r#"{"code":"ok","summary":"still running as job 1 after 60s","data":{"job":1,"output":"","truncated":false,"total_bytes":0}}"#;
    const LEFT: &str = r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"job":2,"output":"","truncated":false,"total_bytes":0}}"#;
    const ENDED: &str = r#"{"code":"error","summary":"job 1 ended after 90s, exit=101","error":"command exited with code 101","data":{"exit":101,"command":"cargo test","output":"boom","truncated":false,"total_bytes":4}}"#;
    const STOPPED: &str = r#"{"code":"ok","summary":"stopped job 1 after 3s","data":{"command":"cargo test","output":"","truncated":false,"total_bytes":0}}"#;
    const STILL: &str = r#"{"code":"ok","summary":"still running as job 1 after 120s","data":{"job":1,"command":"cargo test","output":"","truncated":false,"total_bytes":0}}"#;

    #[test]
    fn a_command_that_carried_on_as_a_job_has_not_ended() {
        assert!(is_running_job(STARTED, Some("cargo test")));
        assert!(is_running_job(STILL, None));
        // A line sent to the background ends its shell with an exit, and the
        // command it started runs on: the exit is not its.
        assert!(is_running_job(LEFT, Some("cargo test > log 2>&1 &")));
        assert!(!is_running_job(ENDED, Some("cargo test")));
        // A line that went on after its `&` ended with its last command's
        // exit, and checked what that command checks.
        assert!(!is_running_job(
            LEFT,
            Some("./server & sleep 1 && cargo test")
        ));
        assert!(!is_running_job(LEFT, None), "an exit and no command");
        assert!(!is_running_job("not json", Some("cargo test")));
    }

    #[test]
    fn only_a_wait_that_saw_a_job_end_gives_the_command_it_ended() {
        assert_eq!(job_end_command(ENDED).as_deref(), Some("cargo test"));
        assert_eq!(job_end_command(STOPPED), None, "killed: no exit");
        assert_eq!(job_end_command(STILL), None, "still running: no exit");
        assert_eq!(job_end_command(STARTED), None);
    }

    /// `tail` keeps whole characters: the byte lengths it leaves of eight
    /// `a`s, a two-, three- or four-byte character and `count` `b`s, with
    /// the character across the cut and ending at it somewhere in the range.
    #[test]
    fn a_tail_starts_after_a_character_across_the_cut() {
        let kept: Vec<String> = ["é", "€", "😀"]
            .iter()
            .map(|character| {
                let lengths: Vec<String> = (0..=6)
                    .map(|count| {
                        let text = format!("aaaaaaaa{character}{}", "b".repeat(count));
                        tail(&text, 6).len().to_string()
                    })
                    .collect();
                format!("{character} {}", lengths.join(" "))
            })
            .collect();
        assert_eq!(
            kept.join(", "),
            "é 9 9 9 9 9 8 9, € 9 9 9 9 7 8 9, 😀 9 9 9 6 7 8 9"
        );
    }
}
