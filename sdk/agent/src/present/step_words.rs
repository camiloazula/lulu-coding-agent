//! A step's words: its verb, size, meta, output rows and the file change it reports.

use capabilities_core::ToolIdentity;
use serde_json::Value;

use super::{duration, plural, FACT_SEPARATOR};

/// What ran a step, which decides the words its result gives (§9.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepSource {
    /// The model's call to a tool: its canonical identity, `None` for a
    /// tool with none (an MCP server's, a call to a missing tool).
    Call(Option<ToolIdentity>),
    /// The user's own command (`!cmd`): a run that keeps its whole output,
    /// because the user asked to see it.
    Shell,
}

/// The kind of step a size or a failure's rows depend on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StepKind {
    Read,
    Search,
    Run,
    Other,
}

impl StepSource {
    const fn kind(self) -> StepKind {
        match self {
            Self::Call(Some(ToolIdentity::Read)) => StepKind::Read,
            Self::Call(Some(
                ToolIdentity::TextSearch | ToolIdentity::AstSearch | ToolIdentity::WebSearch,
            )) => StepKind::Search,
            Self::Call(Some(ToolIdentity::Bash)) | Self::Shell => StepKind::Run,
            Self::Call(_) => StepKind::Other,
        }
    }
}

/// What the meta of a `write` of the bytes the file already held says: it
/// changed nothing, so it is neither a new file nor a diff.
pub const UNCHANGED: &str = "unchanged";

/// Whether a result's `data` is a `write` that found the file as it would
/// leave it (the io tool's `unchanged` marker): its `after` is empty because
/// nothing was captured, not because the file is empty.
fn is_unchanged_write(data: &Value) -> bool {
    data.get("unchanged").and_then(Value::as_bool) == Some(true)
}

/// The verb a settled step of the tool `name` shows, where `label_verb` is the
/// one its call was labelled with: a `write` that changed nothing does not
/// `Create` anything, so it reads [`UNCHANGED_VERB`]. Every frontend says it.
#[must_use]
pub fn settled_verb(name: &str, label_verb: &str, result: Option<&str>) -> String {
    let unchanged = ToolIdentity::parse(name) == Some(ToolIdentity::Write)
        && result.is_some_and(write_unchanged);
    if unchanged {
        UNCHANGED_VERB.to_string()
    } else {
        label_verb.to_string()
    }
}

/// The verb of a `write` that left the file as it was.
pub const UNCHANGED_VERB: &str = "Write";

/// Whether `result` is a successful `write` that changed nothing. Such a
/// write has no [`file_change`] and its meta says [`UNCHANGED`].
#[must_use]
pub fn write_unchanged(result: &str) -> bool {
    serde_json::from_str::<Value>(result)
        .ok()
        .and_then(|parsed| parsed.get("data").map(is_unchanged_write))
        .unwrap_or(false)
}

/// What the live row says while the request has delivered no output for a
/// while (`AgentEvent::StreamQuiet`): the model may be writing a call the
/// engine sends whole when it is done, or be stuck. Said once, the same in
/// every frontend; the time quiet goes beside it.
pub const QUIET_CALL: &str = "writing a tool call, no output yet";

/// The size a settled step reports, the first half of its meta: `112
/// lines`, `4 matches` (`4+ matches` when the search was cut short), a
/// failed run's `exit 101` (the failing stage's code when an earlier stage
/// of its pipeline failed, `search failed (exit 2)` when only a search did),
/// a `write` of what the file held `unchanged`.
/// `None` when the result says no size.
#[must_use]
pub fn size(step: StepSource, failed: bool, result: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(result).ok()?;
    let data = parsed.get("data")?;
    if !failed && is_unchanged_write(data) {
        return Some(UNCHANGED.to_string());
    }
    let count = |key: &str| data.get(key).and_then(Value::as_u64);
    match (step.kind(), failed) {
        (StepKind::Read, false) => count("lines").map(|n| plural(n, "line", "lines")),
        (StepKind::Search, false) => count("count").map(|n| {
            let more = data.get("truncated").and_then(Value::as_bool) == Some(true);
            let noun = if n == 1 && !more { "match" } else { "matches" };
            format!("{n}{} {noun}", if more { "+" } else { "" })
        }),
        (StepKind::Run, true) => {
            let exit = data.get("exit").and_then(Value::as_i64);
            let stage = data
                .get("pipe_status")
                .and_then(Value::as_array)
                .and_then(|stages| failing_stage(stages.iter().filter_map(Value::as_i64)));
            match (exit, stage) {
                // The line ended well and a search in it did not: the row
                // failed on that stage, and `exit 0` would say the opposite.
                (Some(0), Some(code)) => Some(format!("search failed (exit {code})")),
                (_, Some(code)) | (Some(code), None) => Some(format!("exit {code}")),
                (None, None) => None,
            }
        }
        _ => None,
    }
}

/// The stage of a pipeline a failed row is about, from its stages' exit codes
/// in order: the first that exited 2 or more (a program's own failure; a
/// search's 1 only says it matched nothing), else the first non-zero one.
/// A broken pipe (141, `grep … | head`) is neither.
fn failing_stage(stages: impl Iterator<Item = i64> + Clone) -> Option<i64> {
    let real = |code: &i64| *code != 0 && *code != BROKEN_PIPE;
    stages
        .clone()
        .find(|code| *code >= 2 && real(code))
        .or_else(|| stages.into_iter().find(real))
}

/// The exit code of a stage that wrote into a pipe nobody reads any more
/// (`SIGPIPE`, 128 + 13).
const BROKEN_PIPE: i64 = 141;

/// A settled step's meta (§9.6): its size, then its time, `112 lines ·
/// 12ms`, a failed run's `exit 101 · 2.1s`; either alone when the other is
/// unknown (a replayed step has no time), empty when both are.
#[must_use]
pub fn meta(step: StepSource, failed: bool, result: &str, elapsed_ms: Option<u64>) -> String {
    let mut facts: Vec<String> = size(step, failed, result).into_iter().collect();
    facts.extend(elapsed_ms.map(duration));
    facts.join(FACT_SEPARATOR)
}

/// A settled step's words and its meta on one line, as a title carries
/// them where there is no column for the meta: `Read src/main.rs · 112
/// lines · 12ms`.
#[must_use]
pub fn with_meta(words: &str, meta: &str) -> String {
    if meta.is_empty() {
        words.to_string()
    } else {
        format!("{words}{FACT_SEPARATOR}{meta}")
    }
}

/// One row under a step: a line of what it printed, or of its error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputRow {
    pub text: String,
    /// The row is the step's error, not its output.
    pub error: bool,
}

/// Why a step settled without its own end (§9.6, §9.11): the user denied
/// the call.
pub const STEP_DENIED: &str = "Denied by you";

/// How a step ends that the run itself refused to run (a guard, `Held`): the
/// words of the outcome, beside [`STEP_DENIED`]. What lulu did and why is
/// [`crate::Held::notice`].
pub const STEP_HELD: &str = "Held by lulu";

/// What the row of a step that was held says where its size and time would
/// be: nothing ran, so there are none. [`STEP_HELD`] in lower case, as a meta
/// slot reads (a test keeps the two one).
pub const HELD_META: &str = "held by lulu";

/// Why a step settled without its own end: the turn stopped (Esc, a deny's
/// stop, a failed run) while it ran.
pub const STEP_STOPPED: &str = "Stopped before it finished";

/// Why a step settled without its own end: the turn finished (or ended
/// incomplete) and the step never reported a result.
pub const STEP_NO_RESULT: &str = "Ended without a result";

/// What a running command's output says when the tool shows no more of it
/// until it ends (its budget for what it shows while it runs is spent).
pub const OUTPUT_AT_END: &str = "More output when the command ends";

/// What a step that settled without its output in its result says above the
/// lines it printed before.
pub const PARTIAL_OUTPUT: &str = "What it printed before it ended:";

/// The tag of a `bash` step that started a background job, for a frontend
/// that tags it.
pub const BACKGROUND: &str = "background";

/// What a `wait` or a `stop` step's link to the `bash` step that started its
/// job reads before the step.
pub const STARTED_BY: &str = "Started by";

/// What a `bash` step's link to the `wait` and `stop` steps of its job reads
/// before the steps.
pub const WAITED_BY: &str = "Waited on by";

/// The words a turn you stopped closes on (§9.10), before how long it ran:
/// a choice of yours, not a failure.
pub const STOPPED_BY_YOU: &str = "Stopped by you";

/// `Stopped by you after 12s`.
#[must_use]
pub fn stopped_by_you(elapsed_ms: u64) -> String {
    format!("{STOPPED_BY_YOU} after {}", duration(elapsed_ms))
}

/// The result a step settled without its own end carries: a failure whose
/// error is `why` ([`STEP_DENIED`], [`STEP_STOPPED`], [`STEP_NO_RESULT`]), so
/// its `└` row reads it the way a failed call's does, in every frontend.
#[must_use]
pub fn unfinished_step(why: &str) -> String {
    capabilities_core::error_envelope(why)
}

/// Whether `result` is one a step settled without its own end carries
/// ([`unfinished_step`]): there is no tool output behind it.
#[must_use]
pub fn is_unfinished_step(result: &str) -> bool {
    [STEP_DENIED, STEP_STOPPED, STEP_NO_RESULT]
        .into_iter()
        .any(|why| result == unfinished_step(why))
}

/// The rows under a settled step (§9.6): only for a failure, where they say
/// why. A failed run shows the last 3 lines of its output (else of its
/// error), any other failed step its whole error. The user's own `!cmd`
/// keeps its output: all of it when it worked, its whole error when it
/// printed nothing.
#[must_use]
pub fn output(step: StepSource, failed: bool, result: &str) -> Vec<OutputRow> {
    let parsed: Option<Value> = serde_json::from_str(result).ok();
    let field = |key: &str| {
        parsed
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .map(ToString::to_string)
    };
    let shell = step == StepSource::Shell;
    if !failed {
        if !shell {
            return Vec::new();
        }
        // Every line, blank ones too: it is what the command printed.
        return field("summary")
            .unwrap_or_default()
            .lines()
            .map(|line| OutputRow {
                text: line.to_string(),
                error: false,
            })
            .collect();
    }
    let run = step.kind() == StepKind::Run;
    let run_output = parsed
        .as_ref()
        .and_then(|value| value.pointer("/data/output"))
        .and_then(Value::as_str)
        .filter(|output| run && !output.trim().is_empty());
    if let Some(output) = run_output {
        return last_lines(output, 3, false);
    }
    let error = field("error")
        .or_else(|| field("summary"))
        .unwrap_or_else(|| result.to_string());
    last_lines(&error, if run && !shell { 3 } else { usize::MAX }, true)
}

/// The last `keep` non-blank lines of `text`.
fn last_lines(text: &str, keep: usize, error: bool) -> Vec<OutputRow> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let skip = lines.len().saturating_sub(keep);
    lines
        .into_iter()
        .skip(skip)
        .map(|line| OutputRow {
            text: line.to_string(),
            error,
        })
        .collect()
}

/// The file an `edit` or `write` changed, as its result reports it (§9.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// The file before the call; `None` for a file the call created.
    pub before: Option<String>,
    pub after: String,
}

impl FileChange {
    /// The lines the change added and removed, `(+A, −D)`: a created file
    /// adds all of its lines.
    #[must_use]
    pub fn line_changes(&self) -> (usize, usize) {
        let before = self.before.as_deref().unwrap_or("");
        similar::TextDiff::from_lines(before, self.after.as_str())
            .iter_all_changes()
            .fold((0, 0), |(added, removed), change| match change.tag() {
                similar::ChangeTag::Insert => (added + 1, removed),
                similar::ChangeTag::Delete => (added, removed + 1),
                similar::ChangeTag::Equal => (added, removed),
            })
    }
}

/// The file change a successful `edit` or `write` result reports, or `None`
/// when the call is neither, failed, or carries no text to compare. A capture
/// cut at its limit is `truncated`, not `ok`, so it has no diff rather than a
/// wrong one.
#[must_use]
pub fn file_change(tool: ToolIdentity, result: &str) -> Option<FileChange> {
    if !matches!(tool, ToolIdentity::Edit | ToolIdentity::Write) {
        return None;
    }
    let parsed: Value = serde_json::from_str(result).ok()?;
    if parsed.get("code").and_then(Value::as_str) != Some("ok") {
        return None;
    }
    let data = parsed.get("data")?;
    // A write of what the file held changed nothing: no diff, whatever its
    // `after` leaves out.
    if is_unchanged_write(data) {
        return None;
    }
    let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_string);
    let created = data.get("created").and_then(Value::as_bool) == Some(true);
    let before = match tool {
        ToolIdentity::Edit => Some(text("before")?),
        _ if created => None,
        _ => text("before"),
    };
    Some(FileChange {
        path: text("path")?,
        before,
        after: text("after")?,
    })
}
