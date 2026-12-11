//! Session execution journal and deterministic task-state rendering.
//!
//! The global transcript remains the human conversation. This journal records
//! environment facts that are safer to preserve mechanically: user requests,
//! tools that ran, files touched, commands that passed or failed, and cancelled
//! runs that may have left side effects in the workspace.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::workspace_fs;
use crate::{spill, SessionLayout, ToolCode, ToolIdentity, ToolResponse};

const JOURNAL_MAX_BYTES: u64 = 512 * 1024;
const JOURNAL_READ_MAX_BYTES: u64 = 768 * 1024;
/// The newest lines a journal past its size limit is cut back to.
pub const JOURNAL_KEEP_LINES: usize = 400;
const JOURNAL_LOCK_TIMEOUT: Duration = Duration::from_millis(250);
const JOURNAL_LOCK_RETRY: Duration = Duration::from_millis(10);
const HISTORY_EVENT_VERSION: u32 = 2;
const DELIVERABLE_LINEAGE_MAX: usize = 64;
/// The most findings one journal line keeps, and the longest each of a
/// finding's texts may be: a line stays small whatever the call held.
const JOURNAL_FINDINGS_MAX: usize = 8;
const JOURNAL_FINDING_CHARS: usize = 160;

static HISTORY_RECORD_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryKind {
    UserRequest,
    ToolCompleted,
    TurnCompleted,
    TurnErrored,
    TurnCancelled,
    /// The run ended on tool calls that need a caller's decision.
    TurnDeferred,
    /// A run resumed deferred tool calls with the caller's decisions.
    TurnResumed,
    /// A capability's `before_finish` rejected the final answer and sent the
    /// model back for another pass, or the run sent back a rewrite that left
    /// the rejected answer out (`<capability>` is `lulu`). The summary is
    /// `"<capability>: <reason>"`.
    FinishRejected,
    /// A reply announced an action but made no tool call (or stopped to call
    /// a tool and carried none), and the run nudged the model once with a
    /// tool call required. The summary is `"<signal>: <first line>"`. A
    /// reader older than this kind skips the line as unparseable.
    StallNudged,
    /// The turn ended before the model finished, after the run's one retry
    /// for the cause: a stall after its nudge, a reply cut off at the length
    /// limit twice, or a stream that broke twice during a tool call. There
    /// is no answer. The summary is `"<reason>"` or `"<reason>: <promised>"`.
    TurnIncomplete,
    /// The run resumed the session's unfinished last turn: its first request
    /// carried a note on what that turn did, restated its question, and
    /// required a tool call. The summary is the question; `target` is the
    /// run it resumed.
    TurnRecovered,
}

/// One observed event. Most fields are optional because tool families differ;
/// the task-state derivation uses the stable subset it understands.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEvent {
    /// JSONL schema version. Missing in legacy journals; new writes stamp the
    /// current version so future migrations can distinguish shapes.
    #[serde(default = "legacy_history_event_version")]
    pub version: u32,
    /// Unique append identity used by derived artifact provenance. Empty only
    /// for journals written before lineage tracking existed.
    #[serde(default)]
    pub record_id: String,
    pub timestamp_ms: u128,
    pub session_id: String,
    pub run_id: String,
    pub step: u32,
    pub kind: HistoryKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// Generation-time input/content fingerprints for this observation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<spill::SpillProvenance>,
    /// Which lines of the file a `read` really returned. Only a `read` of a
    /// file whose result says (`excerpt_ranges`) has one; a line written
    /// before this field, and any other call, read as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<ReadCoverage>,
    /// What the guard found in a call the gate refused: the rule, what the
    /// call would do, the argument it is about and the way out. Empty for a
    /// call that ran, and for a refusal no guard had a finding for; a line
    /// written before this field reads as empty. Bounded by
    /// [`journal_findings`]; the run loop scrubs it first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<model::RiskFinding>,
}

impl HistoryEvent {
    /// Whether this is a `read` of a directory: its summary is `DIR <path>
    /// (…)` (a file's is `FILE …`), and its entries are no lines of a file.
    #[must_use]
    pub fn is_listing(&self) -> bool {
        self.tool.as_deref().and_then(ToolIdentity::parse) == Some(ToolIdentity::Read)
            && self
                .summary
                .as_deref()
                .is_some_and(|summary| summary.starts_with("DIR "))
    }

    /// Whether this is a `read` that returned no line of the file: one too
    /// large to open whole, sent back with a range to ask for.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn read_nothing(&self) -> bool {
        self.status.as_deref() == Some("truncated")
            && self
                .coverage
                .as_ref()
                .is_some_and(|c| c.total == 0 && c.ranges.is_empty())
    }

    #[must_use]
    pub fn new(session_id: &str, run_id: &str, step: u32, kind: HistoryKind) -> Self {
        Self {
            version: HISTORY_EVENT_VERSION,
            record_id: history_record_id(),
            timestamp_ms: now_ms(),
            session_id: session_id.to_string(),
            run_id: run_id.to_string(),
            step,
            kind,
            tool: None,
            target: None,
            status: None,
            summary: None,
            path: None,
            command: None,
            exit_code: None,
            provenance: None,
            coverage: None,
            findings: Vec::new(),
        }
    }
}

/// The lines of a file one `read` returned: the ranges its excerpt holds
/// (`excerpt_ranges` of the result, 1-indexed and inclusive) and the file's
/// line count. A large file's head and tail are two ranges; a range cut for
/// size holds fewer lines than asked. Said in the journal so that the task
/// state can tell a whole read from a partial one.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReadCoverage {
    pub ranges: Vec<(usize, usize)>,
    pub total: usize,
}

impl ReadCoverage {
    /// Whether the ranges are every line of the file, with no gap. An empty
    /// file is whole once it was read.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.total == 0
            || merge_ranges(&self.ranges)
                .first()
                .is_some_and(|&(from, to)| from <= 1 && to >= self.total)
    }

    /// `self` with the ranges of `other` (a later read of the same file)
    /// added. The file's size is the later read's.
    pub fn add(&mut self, other: &Self) {
        self.ranges.extend_from_slice(&other.ranges);
        self.ranges = merge_ranges(&self.ranges);
        self.total = other.total;
    }

    /// The merged ranges as the task state shows them, at most `max` and `…`
    /// after them when there are more: `1-100, 214-263`. Empty when no
    /// complete line was returned.
    #[must_use]
    pub fn ranges_text(&self, max: usize) -> String {
        ranges_text(&merge_ranges(&self.ranges), max)
    }

    /// The lines of `1..=total` that no range holds, in order: what a reader
    /// of this file has not seen. Empty for a whole file, and for one with no
    /// line count. A file with no range at all has one gap, all of it.
    #[must_use]
    pub fn gaps(&self) -> Vec<(usize, usize)> {
        let mut gaps = Vec::new();
        let mut next = 1;
        for (from, to) in merge_ranges(&self.ranges) {
            if from > next {
                gaps.push((next, (from - 1).min(self.total)));
            }
            next = next.max(to + 1);
            if next > self.total {
                break;
            }
        }
        if next <= self.total {
            gaps.push((next, self.total));
        }
        gaps.retain(|&(from, to)| from <= to);
        gaps
    }

    /// [`Self::gaps`] as [`Self::ranges_text`] shows ranges: at most `max`,
    /// and `…` after them when there are more.
    #[must_use]
    pub fn gaps_text(&self, max: usize) -> String {
        ranges_text(&self.gaps(), max)
    }

    /// Whether the lines returned are one line, which a note then calls
    /// `line` and not `lines`.
    #[must_use]
    pub fn is_one_line(&self) -> bool {
        matches!(merge_ranges(&self.ranges).as_slice(), [(from, to)] if from == to)
    }
}

/// `ranges` as `1-100, 214-263`, at most `max` of them and `…` after when
/// there are more.
fn ranges_text(ranges: &[(usize, usize)], max: usize) -> String {
    let mut text = ranges
        .iter()
        .take(max)
        .map(|&(from, to)| {
            if from == to {
                from.to_string()
            } else {
                format!("{from}-{to}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if ranges.len() > max {
        text.push_str(", …");
    }
    text
}

/// `ranges` sorted, with those that overlap or touch joined.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn merge_ranges(ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut sorted: Vec<(usize, usize)> = ranges.iter().copied().filter(|(f, t)| f <= t).collect();
    sorted.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (from, to) in sorted {
        match merged.last_mut() {
            Some((_, end)) if from <= *end + 1 => *end = (*end).max(to),
            _ => merged.push((from, to)),
        }
    }
    merged
}

fn legacy_history_event_version() -> u32 {
    1
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
}

fn history_record_id() -> String {
    let timestamp = now_ms();
    let sequence = HISTORY_RECORD_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{timestamp:x}-{:x}-{sequence:x}", std::process::id())
}

/// Conservative evidence inherited by an assistant deliverable. The journal
/// cannot prove which observations contributed to each sentence, so retained
/// dependencies are useful stale detectors but explicitly incomplete: an
/// unchanged set evaluates `Unknown`, never falsely `Fresh`.
#[must_use]
pub fn deliverable_evidence(events: &[HistoryEvent]) -> (spill::FreshnessBasis, Vec<String>) {
    let mut snapshots: BTreeMap<(usize, String, bool), spill::DependencySnapshot> = BTreeMap::new();
    let mut lineage = Vec::new();
    for event in events {
        let Some(provenance) = &event.provenance else {
            continue;
        };
        if let spill::FreshnessBasis::Dependencies {
            snapshots: observed,
            ..
        } = &provenance.basis
        {
            for snapshot in observed {
                snapshots.insert(
                    (
                        snapshot.root_index,
                        snapshot.path.clone(),
                        snapshot.include_ignored,
                    ),
                    snapshot.clone(),
                );
            }
        }
        let identity = if event.record_id.is_empty() {
            format!(
                "legacy:{}:{}:{}",
                event.run_id, event.step, event.timestamp_ms
            )
        } else {
            event.record_id.clone()
        };
        if lineage.last() != Some(&identity) {
            lineage.push(identity);
        }
    }
    if lineage.len() > DELIVERABLE_LINEAGE_MAX {
        lineage.drain(..lineage.len() - DELIVERABLE_LINEAGE_MAX);
    }
    let snapshots: Vec<_> = snapshots.into_values().collect();
    let basis = if snapshots.is_empty() {
        spill::FreshnessBasis::Historical
    } else {
        spill::FreshnessBasis::Dependencies {
            snapshots,
            complete: false,
        }
    };
    (basis, lineage)
}

/// Extract the model-useful facts from a tool envelope into a journal event.
#[must_use]
pub fn tool_event_from_result(
    session_id: &str,
    run_id: &str,
    step: u32,
    tool: &str,
    args: &Value,
    result: &str,
) -> HistoryEvent {
    let mut event = HistoryEvent::new(session_id, run_id, step, HistoryKind::ToolCompleted);
    event.tool = Some(tool.to_string());
    event.status = Some("ok".to_string());
    event.summary = Some(truncate(summary_from_result(result), 180));
    event.target = target_from_args(tool, args);

    let tool_id = ToolIdentity::parse(tool);
    let raw_value = serde_json::from_str::<Value>(result).ok();

    if let Some(envelope) = parse_tool_response(result) {
        if envelope.error.is_some() || envelope.code == ToolCode::Error {
            event.status = Some("error".to_string());
        }
        if envelope.code == ToolCode::Truncated {
            event.status = Some("truncated".to_string());
        }
        fill_event_from_data(
            &mut event,
            tool,
            tool_id,
            envelope.data.as_ref().unwrap_or(&Value::Null),
            args,
        );
    } else if let Some(value) = raw_value.as_ref() {
        if value.get("error").is_some() {
            event.status = Some("error".to_string());
        }
        if value
            .get("code")
            .and_then(Value::as_str)
            .is_some_and(|code| code == "truncated")
        {
            event.status = Some("truncated".to_string());
        }
        fill_event_from_data(
            &mut event,
            tool,
            tool_id,
            value.get("data").unwrap_or(&Value::Null),
            args,
        );
    }

    event
}

fn fill_event_from_data(
    event: &mut HistoryEvent,
    tool: &str,
    tool_id: Option<ToolIdentity>,
    data: &Value,
    args: &Value,
) {
    event.path = data
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| path_from_args(tool, args))
        .map(str::to_string);
    event.command = data
        .get("command")
        .and_then(Value::as_str)
        .or_else(|| {
            (tool_id == Some(ToolIdentity::Bash))
                .then(|| args.get("command").and_then(Value::as_str))
                .flatten()
        })
        .map(str::to_string);
    if tool_id == Some(ToolIdentity::Read) {
        event.coverage = read_coverage(data);
    }
    event.exit_code = data
        .get("exit_code")
        .and_then(Value::as_i64)
        .or_else(|| data.get("exit").and_then(Value::as_i64))
        .or_else(|| data.get("code").and_then(Value::as_i64));
    // A command that carried on as the session's job has not ended, whatever
    // `exit` the shell that started it has (`cmd &` returns 0): it did not
    // pass, and it did not fail. A line that went on after the `&`
    // (`./server & sleep 1 && cargo test`) ended with the exit of its last
    // command, a check like any other.
    if tool_id == Some(ToolIdentity::Bash)
        && is_running_job(data, event.command.as_deref(), event.exit_code)
    {
        event.status = Some(RUNNING_STATUS.to_string());
    }
    // `exit` is the last stage's: a pipeline that hid a failing stage behind
    // a passing one did fail, and the journal says so, as the task state and
    // a lookup of the last failed command read it.
    if tool_id == Some(ToolIdentity::Bash)
        && failed_stage(data).is_some()
        && event.status.as_deref() == Some("ok")
    {
        event.status = Some("error".to_string());
    }
}

/// The status of a `bash` event whose command is still running as the
/// session's job: neither a pass nor a failure of the command it ran.
pub const RUNNING_STATUS: &str = "running";

/// Whether a `bash` result's `data` is of a command that is still running as
/// the session's job, so that the call checked nothing: it has a `job`, and
/// either no `exit` (still running past its budget) or an `exit` that is the
/// shell's that sent the command to the background (`command` ends in `&`, or
/// starts with `nohup`: see [`backgrounded`]). A line that went on after a
/// top-level `&` (`./server & sleep 1 && cargo test`) has the `job` the `&`
/// adopted but the real `exit` of its last command, and is a call like any
/// other. `exit` is the result's `exit` and `command` the line it ran, when
/// known; with an `exit` and no command, the call is not a running job.
#[must_use]
pub fn is_running_job(data: &Value, command: Option<&str>, exit: Option<i64>) -> bool {
    data.get("job").is_some_and(Value::is_u64)
        && (exit.is_none() || command.is_some_and(backgrounded))
}

/// Whether `command` starts what it runs in the background: its last line ends
/// in `&` (not `&&`), or it starts with `nohup`.
#[must_use]
pub fn backgrounded(command: &str) -> bool {
    let command = command.trim();
    command.starts_with("nohup ")
        || command
            .lines()
            .next_back()
            .map(str::trim_end)
            .is_some_and(|last| last.ends_with('&') && !last.ends_with("&&"))
}

/// The exit code of the first stage before the last of a `bash` result's
/// pipeline (`data.pipe_status`, which the tool sets only when one failed) that
/// failed, other than by `SIGPIPE` (141: `grep … | head` ends `grep` that way).
/// `None` for a command that is no pipeline or whose earlier stages passed.
#[must_use]
pub fn failed_stage(data: &Value) -> Option<i64> {
    const SIGPIPE_EXIT: i64 = 141;
    let stages = data.get("pipe_status")?.as_array()?;
    let (_, earlier) = stages.split_last()?;
    earlier
        .iter()
        .filter_map(Value::as_i64)
        .find(|code| *code != 0 && *code != SIGPIPE_EXIT)
}

/// What a `read` result says it returned: `excerpt_ranges` and `lines`.
/// `None` for a result that says no ranges (an older one, or a directory,
/// whose entries are no lines).
fn read_coverage(data: &Value) -> Option<ReadCoverage> {
    let ranges = data
        .get("excerpt_ranges")?
        .as_array()?
        .iter()
        .filter_map(|range| {
            let from = usize::try_from(range.get(0)?.as_u64()?).ok()?;
            let to = usize::try_from(range.get(1)?.as_u64()?).ok()?;
            Some((from, to))
        })
        .collect();
    let total = usize::try_from(data.get("lines")?.as_u64()?).ok()?;
    Some(ReadCoverage { ranges, total })
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn target_from_args(tool: &str, args: &Value) -> Option<String> {
    match ToolIdentity::parse(tool)? {
        ToolIdentity::Read | ToolIdentity::Write | ToolIdentity::Edit | ToolIdentity::RepoMap => {
            path_from_args(tool, args).map(|s| truncate(s.to_string(), 160))
        }
        ToolIdentity::TextSearch | ToolIdentity::AstSearch => args
            .get("pattern")
            .and_then(Value::as_str)
            .map(|s| truncate(s.to_string(), 160)),
        ToolIdentity::Bash => args
            .get("command")
            .and_then(Value::as_str)
            .map(|s| truncate(s.to_string(), 160)),
        _ => None,
    }
}

fn path_from_args<'a>(tool: &str, args: &'a Value) -> Option<&'a str> {
    let tool = ToolIdentity::parse(tool)?;
    if tool.uses_path_arg() {
        args.get("path").and_then(Value::as_str)
    } else {
        None
    }
}

fn summary_from_result(result: &str) -> String {
    if let Some(envelope) = parse_tool_response(result) {
        if !envelope.summary.is_empty() {
            return envelope.summary;
        }
        return envelope
            .error
            .unwrap_or_else(|| format!("{:?}", envelope.code).to_ascii_lowercase());
    }
    let Ok(value) = serde_json::from_str::<Value>(result) else {
        return result.lines().next().unwrap_or("").to_string();
    };
    value
        .get("summary")
        .and_then(Value::as_str)
        .or_else(|| value.get("error").and_then(Value::as_str))
        .or_else(|| value.get("code").and_then(Value::as_str))
        .unwrap_or("ok")
        .to_string()
}

fn parse_tool_response(result: &str) -> Option<ToolResponse<Value>> {
    serde_json::from_str(result).ok()
}

/// What a journal line keeps of a refused call's findings: the first
/// [`JOURNAL_FINDINGS_MAX`], each text cut to [`JOURNAL_FINDING_CHARS`]
/// characters, and where some were left out a last finding, rule `more`,
/// that says how many. A finding quotes the call, which the model wrote, so
/// neither their number nor their length is the journal's to trust: the other
/// fields of a line are cut the same way.
#[must_use]
pub fn journal_findings(mut findings: Vec<model::RiskFinding>) -> Vec<model::RiskFinding> {
    let left_out = findings.len().saturating_sub(JOURNAL_FINDINGS_MAX);
    findings.truncate(JOURNAL_FINDINGS_MAX);
    for finding in &mut findings {
        finding.rule = truncate(std::mem::take(&mut finding.rule), JOURNAL_FINDING_CHARS);
        finding.reason = truncate(std::mem::take(&mut finding.reason), JOURNAL_FINDING_CHARS);
        finding.target = finding
            .target
            .take()
            .map(|target| truncate(target, JOURNAL_FINDING_CHARS));
        finding.instead = finding
            .instead
            .take()
            .map(|instead| truncate(instead, JOURNAL_FINDING_CHARS));
    }
    if left_out > 0 {
        findings.push(model::RiskFinding {
            rule: "more".to_string(),
            reason: format!("and {left_out} more findings"),
            target: None,
            instead: None,
        });
    }
    findings
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn truncate(mut s: String, max: usize) -> String {
    if s.chars().count() <= max {
        return s;
    }
    s = s.chars().take(max.saturating_sub(1)).collect();
    s.push_str("...");
    s
}

/// Append an event to `layout`'s journal with no-follow path checks and
/// bounded journal retention. The event must belong to that session.
pub fn append_event_nofollow(
    workspace: &Path,
    layout: &SessionLayout,
    event: &HistoryEvent,
) -> std::io::Result<()> {
    if event.session_id != layout.session_id {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "history event belongs to another session",
        ));
    }
    let journal_dir = ensure_journal_dir_nofollow(workspace, layout)?;
    let journal = journal_dir.join(journal_file_name(layout)?);
    append_history_event_locked(&journal, event)
}

/// A session's journal as read: its events, and how many lines it held (an
/// unparseable line, or one of another session, is a line all the same).
#[derive(Debug, Clone, Default)]
pub struct Journal {
    pub events: Vec<HistoryEvent>,
    pub lines: usize,
}

impl Journal {
    /// Whether the journal may have lost its oldest lines to its bound: past
    /// its size limit it is cut back to its newest `JOURNAL_KEEP_LINES`
    /// lines, and appends only add to them, so one that holds fewer lost
    /// none. One that holds that many may also have lost none.
    #[must_use]
    pub fn may_have_dropped(&self) -> bool {
        self.lines >= JOURNAL_KEEP_LINES
    }
}

/// Read `layout`'s journal through the no-follow workspace boundary.
pub fn read_events_nofollow(
    workspace: &Path,
    layout: &SessionLayout,
) -> std::io::Result<Vec<HistoryEvent>> {
    read_journal_nofollow(workspace, layout).map(|journal| journal.events)
}

/// [`read_events_nofollow`], with the count of the journal's lines.
pub fn read_journal_nofollow(workspace: &Path, layout: &SessionLayout) -> std::io::Result<Journal> {
    let file = workspace_fs::open_file_nofollow(workspace, &layout.journal, "history-read")?;
    if file.metadata()?.len() > JOURNAL_READ_MAX_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "history journal exceeds the read limit",
        ));
    }
    let mut contents = String::new();
    file.take(JOURNAL_READ_MAX_BYTES + 1)
        .read_to_string(&mut contents)?;
    Ok(Journal {
        events: parse_events(&contents, &layout.session_id),
        lines: contents
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
    })
}

#[must_use]
pub fn parse_events(contents: &str, session_id: &str) -> Vec<HistoryEvent> {
    let mut invalid = 0usize;
    let events = contents
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            if let Ok(event) = serde_json::from_str::<HistoryEvent>(line) {
                Some(event)
            } else {
                invalid += 1;
                None
            }
        })
        .filter(|event| event.session_id == session_id)
        .collect();
    if invalid > 0 {
        tracing::warn!(invalid, "skipped unparseable history journal lines");
    }
    events
}

mod digest;
mod last_turn;
mod state;

pub use digest::{
    run_digest, stopped_job, RunDigest, DIGEST_LINES, DIGEST_LINE_CHARS, JOB_STOPPED,
};
pub use last_turn::{last_turn, LastTurn, TurnEnding};
pub use state::{
    lookup_result, render_task_state, shown_command, shown_command_in, task_state_from_events,
    task_state_in, Lookup, LookupKind, LookupQuery, MissingValue, TaskState,
};

fn invalid_journal_path() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "invalid history journal path",
    )
}

fn journal_file_name(layout: &SessionLayout) -> std::io::Result<&std::ffi::OsStr> {
    layout.journal.file_name().ok_or_else(invalid_journal_path)
}

fn ensure_journal_dir_nofollow(
    workspace: &Path,
    layout: &SessionLayout,
) -> std::io::Result<PathBuf> {
    let relative = layout.journal.parent().ok_or_else(invalid_journal_path)?;
    workspace_fs::ensure_dir_nofollow(workspace, relative, "history")
}

fn append_history_event_locked(path: &Path, event: &HistoryEvent) -> std::io::Result<()> {
    let line = serde_json::to_string(event)?;
    let options = workspace_fs::LockedJsonlOptions {
        lock_file_name: "events.lock",
        max_bytes: JOURNAL_MAX_BYTES,
        tail_read_bytes: JOURNAL_READ_MAX_BYTES,
        keep_lines: JOURNAL_KEEP_LINES,
        lock_timeout: JOURNAL_LOCK_TIMEOUT,
        retry_interval: JOURNAL_LOCK_RETRY,
    };
    match workspace_fs::append_jsonl_locked(path, &line, &options)? {
        workspace_fs::LockedJsonlOutcome::Appended => Ok(()),
        workspace_fs::LockedJsonlOutcome::LockTimeout => {
            tracing::warn!(
                path = %path.display(),
                timeout_ms = JOURNAL_LOCK_TIMEOUT.as_millis(),
                "history journal append skipped because the lock is busy"
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
