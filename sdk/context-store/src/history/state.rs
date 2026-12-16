use std::collections::BTreeMap;
use std::path::PathBuf;

use model::tool_display::command_headline;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    classify_shell_line, mark_hostile, SessionLayout, ShellLine, ShellLineKind, ShellScope,
    ToolIdentity,
};

use super::{HistoryEvent, HistoryKind, ReadCoverage};

// The bounds below are per-item display bounds of the task-state block, not a
// threshold on the context: they do not depend on the window, so they are
// plain constants and not `WindowPlan` fields. With them the block has a size
// of its own whatever a command or an error said (see `render_task_state`).

/// How many files, cancelled-run effects and artifacts the task state lists,
/// and how many events a journal lookup lists.
pub(super) const MAX_RENDERED_ITEMS: usize = 8;
/// How many passed commands, and how many failed ones, the task state lists
/// (the newest, after de-duplicating on the whole command).
const MAX_RENDERED_COMMANDS: usize = 5;
/// How many recent tool errors the task state lists (the newest).
const MAX_RENDERED_ERRORS: usize = 4;
/// How many passed `bash` commands that did something other than read
/// (`ls`, `cat`, `grep` do not count) a failed command outlives. A failure
/// stays listed until the same run passes, and a model that gives up on a
/// timed-out suite and watches its log instead never runs it the same way
/// again; after this many passes the failure is old news and the list stops
/// feeding it back into every request.
const STALE_AFTER_PASSES: usize = 10;
/// How many ranges of one file's coverage the task state names before it
/// says `…`: a file read in many pieces stays one line.
const MAX_SHOWN_RANGES: usize = 4;
/// How many characters of the line that identifies a command the task state
/// shows. The `…` that says the command goes on is not counted.
const COMMAND_SHOWN_CHARS: usize = 80;
/// How many characters of a tool error the task state shows, on one line. The
/// `…` that says it was cut is not counted.
const ERROR_SHOWN_CHARS: usize = 120;
/// How many characters of the latest user request the task state shows, on one
/// line. The `…` that says it was cut is not counted.
const REQUEST_SHOWN_CHARS: usize = 180;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TaskState {
    pub latest_user_request: Option<String>,
    /// The run that journaled [`Self::latest_user_request`]: a request of that
    /// run carries the message itself ([`Self::for_run`]).
    pub latest_user_request_run: Option<String>,
    /// The files a `read` returned lines of, the newest
    /// [`MAX_RENDERED_ITEMS`]. A directory or a map is in [`Self::mapped`],
    /// and a `read` that returned no line (a file too large to open) is in
    /// neither.
    pub inspected_files: Vec<String>,
    /// Which lines of each of [`Self::inspected_files`] the reads returned,
    /// for the files not read whole; a file with no entry was read whole, or
    /// the journal says nothing of what it returned.
    pub read_coverage: BTreeMap<String, ReadCoverage>,
    /// What `repo_map` mapped and `read` listed (directories), the newest
    /// [`MAX_RENDERED_ITEMS`]: looked at, but no file was read.
    pub mapped: Vec<String>,
    pub modified_files: Vec<String>,
    pub passed_commands: Vec<String>,
    pub failed_commands: Vec<String>,
    pub artifacts: Vec<String>,
    pub recent_errors: Vec<String>,
    pub cancelled_effects: Vec<String>,
    /// How many of each the session has, where the lists above hold only
    /// the newest: a heading says `8 of 11, newest shown`. A count below the
    /// list's own length (a state built by hand) is the list's length.
    pub totals: TaskTotals,
    /// The workspace folders, so that a `cd` into one is not what a command
    /// is shown as.
    pub roots: Vec<PathBuf>,
}

/// How many items each list of the [`TaskState`] had before it was cut to
/// the newest ones.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TaskTotals {
    pub inspected: usize,
    pub mapped: usize,
    pub modified: usize,
    pub passed: usize,
    pub failed: usize,
    pub artifacts: usize,
    pub errors: usize,
    pub cancelled: usize,
}

impl TaskState {
    /// The state as the tail of a request of run `run_id`: without the latest
    /// user request when that run journaled it, since the request carries the
    /// message itself (a turn that resumes an unfinished one restates the
    /// question in its note). A request of a later run, such as the one that
    /// resumes deferred calls, keeps it.
    #[must_use]
    pub fn for_run(mut self, run_id: &str) -> Self {
        if !run_id.is_empty() && self.latest_user_request_run.as_deref() == Some(run_id) {
            self.latest_user_request = None;
            self.latest_user_request_run = None;
        }
        self
    }
}

#[must_use]
pub fn task_state_from_events(events: &[HistoryEvent], layout: &SessionLayout) -> TaskState {
    task_state_in(events, layout, &[])
}

/// What one event says of what the session looked at.
pub(super) enum Inspection<'a> {
    /// Lines of a file, and which (when the journal says).
    File(&'a str, Option<&'a ReadCoverage>),
    /// A folder mapped or listed: looked at, no file read.
    Mapped(&'a str),
}

/// What `event` inspected: `None` for a call that is no inspection, one that
/// failed (listing its path would tell the model it saw a file that is not
/// there), one with no path, and a `read` that returned no line of the file
/// (too large to open). A truncated read did read the file.
pub(super) fn inspection_of(event: &HistoryEvent) -> Option<Inspection<'_>> {
    let tool = event.tool.as_deref().and_then(ToolIdentity::parse)?;
    if !tool.is_inspection() || event.status.as_deref() == Some("error") {
        return None;
    }
    let path = event.path.as_deref()?;
    if tool == ToolIdentity::RepoMap || event.is_listing() {
        return Some(Inspection::Mapped(path));
    }
    if event.read_nothing() {
        return None;
    }
    Some(Inspection::File(path, event.coverage.as_ref()))
}

/// Whether `event` is the end of a command: a `bash` call that did not leave
/// its command running as the session's job, or the `wait` that saw a job end
/// (its result has the job's `command` and its `exit`; a `stop` has no exit,
/// and a `wait` that found the job still running has none either).
fn ends_a_command(event: &HistoryEvent) -> bool {
    match event.tool.as_deref().and_then(ToolIdentity::parse) {
        Some(ToolIdentity::Bash) => event.status.as_deref() != Some(super::RUNNING_STATUS),
        Some(ToolIdentity::Wait | ToolIdentity::Stop) => {
            event.exit_code.is_some() && event.command.is_some()
        }
        _ => false,
    }
}

/// The command `event` ran, when it names one that is not blank.
fn command_of(event: &HistoryEvent) -> Option<&String> {
    event
        .command
        .as_ref()
        .filter(|text| !text.trim().is_empty())
}

/// [`task_state_from_events`] for a session whose workspace folders are
/// `roots`: a command is shown without a `cd` into one of them.
#[must_use]
pub fn task_state_in(
    events: &[HistoryEvent],
    layout: &SessionLayout,
    roots: &[PathBuf],
) -> TaskState {
    let mut state = TaskState::default();
    let mut inspected = Vec::new();
    let mut mapped = Vec::new();
    let mut coverage: BTreeMap<String, ReadCoverage> = BTreeMap::new();
    let mut modified = Vec::new();
    let mut passed = Vec::new();
    let mut failed = Vec::new();
    let mut artifacts = Vec::new();
    let mut errors = Vec::new();
    let mut cancelled = Vec::new();
    let mut modified_by_run: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    // The directory epoch `bash` is in; see `record_command`.
    let mut epoch = 0;

    for event in events {
        match event.kind {
            // A resumed turn works on the question it restated, whatever
            // the message that resumed it said.
            HistoryKind::UserRequest | HistoryKind::TurnRecovered => {
                if let Some(summary) = &event.summary {
                    state.latest_user_request = Some(summary.clone());
                    state.latest_user_request_run = Some(event.run_id.clone());
                }
            }
            HistoryKind::ToolCompleted => {
                let tool = event.tool.as_deref().unwrap_or("");
                let tool_id = ToolIdentity::parse(tool);
                match inspection_of(event) {
                    Some(Inspection::File(path, read)) => {
                        push_latest_unique(&mut inspected, path.to_string());
                        if let Some(read) = read {
                            coverage.entry(path.to_string()).or_default().add(read);
                        }
                    }
                    Some(Inspection::Mapped(path)) => {
                        push_latest_unique(&mut mapped, path.to_string());
                    }
                    None => {}
                }
                if tool_id.is_some_and(ToolIdentity::writes_file)
                    && event.status.as_deref() != Some("error")
                {
                    if let Some(path) = event.path.as_ref() {
                        push_latest_unique(&mut modified, path.clone());
                        push_latest_unique(
                            modified_by_run.entry(event.run_id.as_str()).or_default(),
                            path.clone(),
                        );
                    }
                }
                // A command still running as a job has not passed or failed;
                // the `wait` that sees it end is its end.
                if ends_a_command(event) {
                    if let Some(command) = command_of(event) {
                        let did_fail = event.status.as_deref() == Some("error")
                            || event.exit_code.is_some_and(|code| code != 0);
                        if changes_directory(command) {
                            epoch += 1;
                        }
                        record_command(&mut passed, &mut failed, command, epoch, did_fail);
                    }
                }
                if let Some(path) = &event.path {
                    if layout.is_session_state_path(path) {
                        push_latest_unique(&mut artifacts, path.clone());
                    }
                }
                if event.status.as_deref() == Some("error") {
                    if let Some(summary) = &event.summary {
                        errors.push(tool_error_line(event, summary));
                    }
                }
            }
            HistoryKind::TurnCompleted
            | HistoryKind::TurnDeferred
            | HistoryKind::TurnResumed
            | HistoryKind::FinishRejected
            | HistoryKind::StallNudged
            | HistoryKind::TurnIncomplete => {}
            // A failed turn is not a tool error: listing it under "Recent
            // tool errors" repeats it in every later request. The next turn's
            // unfinished-turn note says how it ended, and `history_lookup`
            // still finds it.
            HistoryKind::TurnErrored => {}
            HistoryKind::TurnCancelled => {
                let Some(paths) = modified_by_run.get(event.run_id.as_str()) else {
                    continue;
                };
                for path in paths {
                    push_latest_unique(&mut cancelled, path.clone());
                }
            }
        }
    }

    state.totals = TaskTotals {
        inspected: inspected.len(),
        mapped: mapped.len(),
        modified: modified.len(),
        passed: passed.len(),
        failed: failed.len(),
        artifacts: artifacts.len(),
        errors: errors.len(),
        cancelled: cancelled.len(),
    };
    state.inspected_files = tail(inspected);
    // The coverage of the files shown, and only of those not read whole.
    state.read_coverage = state
        .inspected_files
        .iter()
        .filter_map(|path| {
            let read = coverage.remove(path)?;
            (!read.is_whole()).then(|| (path.clone(), read))
        })
        .collect();
    state.mapped = tail(mapped);
    state.modified_files = tail(modified);
    state.passed_commands = tail_of(
        passed.into_iter().map(|run| run.command).collect(),
        MAX_RENDERED_COMMANDS,
    );
    state.failed_commands = tail_of(
        failed.into_iter().map(|run| run.command).collect(),
        MAX_RENDERED_COMMANDS,
    );
    state.artifacts = tail(artifacts);
    state.recent_errors = tail_of(errors, MAX_RENDERED_ERRORS);
    state.cancelled_effects = tail(cancelled);
    state.roots = roots.to_vec();
    state
}

/// The line a failed tool call adds to the recent errors: `tool path: summary`
/// (`read src/views.rs: file not found`), or `tool: summary` when the event
/// has no path. The path comes before the summary because the whole line is
/// cut at [`ERROR_SHOWN_CHARS`] characters, and a long summary is the part
/// that can spare its end: the model needs the path to tell which guess
/// failed. The path is shown as in the path lists, a line break or another
/// control character in it as U+FFFD, so it stays on the line.
fn tool_error_line(event: &HistoryEvent, summary: &str) -> String {
    let tool = event.tool.as_deref().unwrap_or("tool");
    match &event.path {
        Some(path) => format!(
            "{tool} {}: {summary}",
            mark_hostile(path).replace('\n', "\u{FFFD}")
        ),
        None => format!("{tool}: {summary}"),
    }
}

/// The block the model reads, every item bounded: a command is one line that
/// identifies it, an error is one line cut short, and the request is one line
/// cut short. A path is shown whole, on one line. A list that holds only the
/// newest of what there is says so in its heading (`Passed commands (5 of 10,
/// newest shown)`), so the block never reads as the whole history. The events
/// file on disk keeps every command whole; `history_lookup` shows the cut of
/// about 160 characters that each event records (`target`). Everything but the
/// paths is at most about 2,200 characters whatever the session did (the
/// request, two lists of five commands, four errors and the headings: the
/// number of lists is fixed and none of them grows with the session). An error
/// line names the tool and the path of the call that failed, and the whole
/// line is cut at 120 characters, so a path in it adds nothing to that bound.
/// The five path lists hold eight paths each, so the paths add at most 40
/// times (a path's length plus the 2 of its separator), and each inspected
/// file adds the note of the lines read, at most about 90 characters: a path
/// is as long as the file system allows, so they are bounded by their number
/// alone. With paths of 139 characters (a spill path) the block is at most
/// about 8,000 characters.
#[must_use]
pub fn render_task_state(state: &TaskState) -> Option<String> {
    let mut lines = vec!["# Current task state (observed, not summarized)".to_string()];
    if let Some(request) = &state.latest_user_request {
        let request = cut_end(&one_line(request), REQUEST_SHOWN_CHARS);
        if !request.is_empty() {
            lines.push(format!("- Latest user request: {request}"));
        }
    }
    let totals = &state.totals;
    push_paths(
        &mut lines,
        "Modified files",
        &state.modified_files,
        totals.modified,
    );
    let inspected: Vec<String> = tail(state.inspected_files.clone())
        .into_iter()
        .map(|path| match state.read_coverage.get(&path) {
            Some(read) => format!("{} {}", shown_path(&path), coverage_note(read)),
            None => shown_path(&path),
        })
        .collect();
    push_line(
        &mut lines,
        &capped_heading(
            "Inspected files",
            inspected.len(),
            totals.inspected.max(state.inspected_files.len()),
        ),
        &inspected,
    );
    push_paths(&mut lines, "Mapped", &state.mapped, totals.mapped);
    push_commands(
        &mut lines,
        "Passed commands",
        &state.passed_commands,
        totals.passed,
        &state.roots,
    );
    push_commands(
        &mut lines,
        "Failed commands",
        &state.failed_commands,
        totals.failed,
        &state.roots,
    );
    push_paths(
        &mut lines,
        "Cancelled-run effects",
        &state.cancelled_effects,
        totals.cancelled,
    );
    push_paths(
        &mut lines,
        "Recoverable artifacts",
        &state.artifacts,
        totals.artifacts,
    );
    push_errors(
        &mut lines,
        "Recent tool errors",
        &state.recent_errors,
        totals.errors,
    );
    // Nothing observed: the heading alone says nothing.
    (lines.len() > 1).then(|| lines.join("\n"))
}

/// A heading for a list that shows `shown` of `total` items, the newest:
/// `label` alone when it shows them all.
fn capped_heading(label: &str, shown: usize, total: usize) -> String {
    if total > shown {
        format!("{label} ({shown} of {total}, newest shown)")
    } else {
        label.to_string()
    }
}

/// What a partial read of a file adds to its path: `(lines 1-100, 214-263 of
/// 263)`, at most [`MAX_SHOWN_RANGES`] ranges and `…` after them.
fn coverage_note(read: &ReadCoverage) -> String {
    let ranges = read.ranges_text(MAX_SHOWN_RANGES);
    if ranges.is_empty() {
        return format!("(no complete line of {})", read.total);
    }
    let single = read.is_one_line();
    format!(
        "({} {ranges} of {})",
        if single { "line" } else { "lines" },
        read.total
    )
}

/// What a journal lookup found: the text the model reads, and whether the
/// matches were cut at the rendered-item limit (more matched than shown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub text: String,
    pub capped: bool,
}

// The kinds of journal lookup, said once: the `history_lookup` tool's `kind`
// argument is this enum, so its schema, its decoding and the lookup itself can
// never list different kinds. Plain comments, not rustdoc: the schema is
// derived from the enum, and a doc comment would become model-facing text.
//
// Deserialization is by hand: a kind is read in any case, and the old
// `last_passed_command` is read as `last_successful_test`. Those spellings
// are not advertised: the schema (derived) lists the four names only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum LookupKind {
    // The newest `bash` call that failed.
    LastFailedCommand,
    // The newest `bash` call that passed.
    LastSuccessfulTest,
    // The events that touched one file, named by `value`.
    File,
    // The events whose recorded text holds `value`.
    Search,
}

impl LookupKind {
    /// Every kind, in the order the schema lists them.
    pub const ALL: [Self; 4] = [
        Self::LastFailedCommand,
        Self::LastSuccessfulTest,
        Self::File,
        Self::Search,
    ];

    /// The spelling the argument and the echoed result use (the serde name).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LastFailedCommand => "last_failed_command",
            Self::LastSuccessfulTest => "last_successful_test",
            Self::File => "file",
            Self::Search => "search",
        }
    }

    /// Whether the kind looks for something named by a `value`.
    #[must_use]
    pub const fn takes_value(self) -> bool {
        matches!(self, Self::File | Self::Search)
    }

    /// The kind a model's spelling names: the four names in any case, and
    /// `last_passed_command` for `last_successful_test`. Only the four names
    /// are advertised.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .or_else(|| (text == "last_passed_command").then_some(Self::LastSuccessfulTest))
    }
}

impl<'de> Deserialize<'de> for LookupKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        const NAMES: &[&str] = &[
            "last_failed_command",
            "last_successful_test",
            "file",
            "search",
        ];
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::unknown_variant(&text, NAMES))
    }
}

/// A journal lookup, as the lookup runs it: a [`LookupKind`] and, for the two
/// kinds that look for something, the thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupQuery {
    LastFailedCommand,
    LastSuccessfulTest,
    /// The events that touched this path.
    File(String),
    /// The events whose recorded text holds this text, in any case.
    Search(String),
}

/// A `file` or `search` lookup that was given no `value`, or an empty one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingValue(pub LookupKind);

impl LookupQuery {
    /// The query for `kind` and `value`. A `value` given with a kind that
    /// takes none is ignored; one given to `file` or `search` is trimmed, and
    /// an empty one is as good as none.
    ///
    /// # Errors
    ///
    /// [`MissingValue`] for `file` or `search` without a (non-empty) `value`.
    pub fn new(kind: LookupKind, value: Option<&str>) -> Result<Self, MissingValue> {
        let value = value.map(str::trim).filter(|value| !value.is_empty());
        match (kind, value) {
            (LookupKind::LastFailedCommand, _) => Ok(Self::LastFailedCommand),
            (LookupKind::LastSuccessfulTest, _) => Ok(Self::LastSuccessfulTest),
            (LookupKind::File, Some(value)) => Ok(Self::File(value.to_string())),
            (LookupKind::Search, Some(value)) => Ok(Self::Search(value.to_string())),
            (kind, None) => Err(MissingValue(kind)),
        }
    }

    /// The kind of this query.
    #[must_use]
    pub const fn kind(&self) -> LookupKind {
        match self {
            Self::LastFailedCommand => LookupKind::LastFailedCommand,
            Self::LastSuccessfulTest => LookupKind::LastSuccessfulTest,
            Self::File(_) => LookupKind::File,
            Self::Search(_) => LookupKind::Search,
        }
    }

    /// The path or text this query looks for, when its kind takes one.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        match self {
            Self::File(value) | Self::Search(value) => Some(value),
            Self::LastFailedCommand | Self::LastSuccessfulTest => None,
        }
    }
}

/// Look up a query in the journal: the single most recent failed or passing
/// command, or every event that matches a `file`/`search` term, newest first.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn lookup_result(events: &[HistoryEvent], query: &LookupQuery) -> Lookup {
    let whole = |text: String| Lookup {
        text,
        capped: false,
    };
    match query {
        LookupQuery::LastFailedCommand => whole(
            events
                .iter()
                .rev()
                .find(|e| {
                    ends_a_command(e)
                        && (e.status.as_deref() == Some("error")
                            || e.exit_code.is_some_and(|code| code != 0))
                })
                .and_then(render_event)
                .unwrap_or_else(|| "No failed command recorded.".to_string()),
        ),
        LookupQuery::LastSuccessfulTest => whole(
            events
                .iter()
                .rev()
                .find(|e| {
                    ends_a_command(e)
                        && e.status.as_deref() != Some("error")
                        && e.exit_code.is_none_or(|code| code == 0)
                })
                .and_then(render_event)
                .unwrap_or_else(|| "No successful command recorded.".to_string()),
        ),
        LookupQuery::File(path) => lookup_contains(events, path, true),
        LookupQuery::Search(text) => lookup_contains(events, text, false),
    }
}

fn lookup_contains(events: &[HistoryEvent], needle: &str, path_only: bool) -> Lookup {
    let needle = needle.to_ascii_lowercase();
    let mut lines = Vec::new();
    let mut capped = false;
    for event in events.iter().rev() {
        let haystack = if path_only {
            event.path.as_deref().unwrap_or("").to_string()
        } else {
            serde_json::to_string(event).unwrap_or_default()
        };
        if !haystack.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        let Some(line) = render_event(event) else {
            continue;
        };
        // Capped only when a renderable match is left over after a full list.
        if lines.len() == MAX_RENDERED_ITEMS {
            capped = true;
            break;
        }
        lines.push(line);
    }
    let text = if lines.is_empty() {
        "No matching history events recorded.".to_string()
    } else {
        lines.join("\n")
    };
    Lookup { text, capped }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render_event(event: &HistoryEvent) -> Option<String> {
    match event.kind {
        HistoryKind::UserRequest => event.summary.as_ref().map(|s| format!("user: {s}")),
        HistoryKind::ToolCompleted => Some(format!(
            "{} {} -> {}{}",
            event.tool.as_deref().unwrap_or("tool"),
            event
                .path
                .as_ref()
                .or(event.target.as_ref())
                .or(event.command.as_ref())
                .map_or("", String::as_str),
            event.status.as_deref().unwrap_or("ok"),
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnCompleted => Some("turn completed".to_string()),
        HistoryKind::TurnErrored => Some(format!(
            "turn errored{}",
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnCancelled => Some("turn cancelled".to_string()),
        HistoryKind::TurnDeferred => Some(format!(
            "turn deferred{}",
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
        HistoryKind::FinishRejected => Some(format!(
            "answer rejected{}",
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnIncomplete => Some(format!(
            "turn incomplete{}",
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
        HistoryKind::StallNudged => Some(format!(
            "stall nudged{}",
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnResumed => Some(format!(
            "turn resumed{}",
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnRecovered => Some(format!(
            "turn recovered{}",
            event
                .summary
                .as_ref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )),
    }
}

fn push_line(lines: &mut Vec<String>, label: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    lines.push(format!("- {label}: {}", items.join(", ")));
}

/// A path as the task state shows it: whole, on one line. A path is what the
/// model `read`s next, so it is never cut; a line break or another control
/// character in it is shown as U+FFFD (`mark_hostile`), so it stays on one
/// line.
fn shown_path(path: &str) -> String {
    mark_hostile(path).replace('\n', "\u{FFFD}")
}

/// A list of paths, the newest [`MAX_RENDERED_ITEMS`], each whole
/// ([`shown_path`]), under a heading that says how many there are when there
/// are more than shown.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn push_paths(lines: &mut Vec<String>, label: &str, paths: &[String], total: usize) {
    let shown: Vec<String> = tail(paths.to_vec()).iter().map(|p| shown_path(p)).collect();
    let heading = capped_heading(label, shown.len(), total.max(paths.len()));
    push_line(lines, &heading, &shown);
}

/// A list of commands under its heading, one per line: the newest
/// [`MAX_RENDERED_COMMANDS`] after de-duplicating on the whole command (a
/// repeat moves to the newest place), each as [`shown_command_in`]. Two
/// commands that show the same text are both listed. `total` is how many
/// there were before the list was cut to the newest, or less.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn push_commands(
    lines: &mut Vec<String>,
    label: &str,
    commands: &[String],
    total: usize,
    roots: &[PathBuf],
) {
    let mut recent = Vec::new();
    for command in commands.iter().filter(|c| !c.trim().is_empty()) {
        push_latest_unique(&mut recent, command.clone());
    }
    let total = total.max(recent.len());
    let recent = tail_of(recent, MAX_RENDERED_COMMANDS);
    if recent.is_empty() {
        return;
    }
    lines.push(format!("- {}:", capped_heading(label, recent.len(), total)));
    lines.extend(
        recent
            .iter()
            .map(|command| format!("  - {}", shown_command_in(command, roots))),
    );
}

/// The newest [`MAX_RENDERED_ERRORS`] errors, each on one line, cut at the end.
fn push_errors(lines: &mut Vec<String>, label: &str, errors: &[String], total: usize) {
    let shown: Vec<String> = errors
        .iter()
        .map(|error| cut_end(&one_line(error), ERROR_SHOWN_CHARS))
        .filter(|error| !error.is_empty())
        .collect();
    let total = total.max(shown.len());
    let shown = tail_of(shown, MAX_RENDERED_ERRORS);
    let heading = capped_heading(label, shown.len(), total);
    push_line(lines, &heading, &shown);
}

/// How the task state shows a command: the first line that identifies
/// something, as it ran, cut to [`COMMAND_SHOWN_CHARS`] characters, with `…`
/// after it when it was cut or when a later line has substance (one that is
/// not blank, a comment, only setup or a banner). A line is skipped when it is
/// blank, a comment (a shebang too), only setup (`cd`, `set`, `export`,
/// `source`, `.`, an environment assignment) or an `echo`/`printf` banner
/// (`echo "=== build ==="`, alone or before `&&` or `;`: a model that labels
/// its output spends the 80 characters on the label, and nothing of the
/// command shows). A `cd` into the workspace root is dropped (`roots`; without
/// them none is). The directory is otherwise kept: a leading `cd <dir> &&` on
/// the chosen line stays, and when the chosen line follows a line that was
/// only `cd <dir>`, the last such line is put before it (`cd <dir> &&
/// <line>`), so `cd frontend && npm test` and `cd backend && npm test` read
/// differently. A command with nothing but skippable lines shows its first
/// non-blank line. Lines end at `\n`, `\r`, U+2028, U+2029, U+0085, a vertical
/// tab or a form feed. A control or other hostile character is shown as U+FFFD
/// ([`mark_hostile`]), as in a path, so the command stays on its own line.
/// Nothing else is replaced: a heredoc of thousands of lines is one short
/// line, and the whole command stays in the events file.
#[must_use]
pub fn shown_command_in(command: &str, roots: &[PathBuf]) -> String {
    let roots: Vec<String> = roots
        .iter()
        .map(|root| root.to_string_lossy().trim_end_matches('/').to_string())
        .collect();
    let headline = command_headline(command, &|dir: &str| {
        let dir = dir.trim_end_matches('/');
        roots.iter().any(|root| root == dir)
    });
    let chosen = mark_hostile(&headline.text);
    let cut = chosen.chars().nth(COMMAND_SHOWN_CHARS).is_some();
    let mut text: String = chosen.chars().take(COMMAND_SHOWN_CHARS).collect();
    if cut || headline.more {
        text.push('…');
    }
    text
}

/// [`shown_command_in`] with no workspace folder known.
#[must_use]
pub fn shown_command(command: &str) -> String {
    shown_command_in(command, &[])
}

/// Whether running `command` can change the directory later `bash` calls run
/// in. The tool keeps the shell's `pwd` from the end of each call, so a `cd`
/// (or `pushd`, `popd`) anywhere in the command counts, not only a leading
/// one. Read from the words, so a command that merely names `cd` counts too:
/// the error is toward keeping more.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn changes_directory(command: &str) -> bool {
    command
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '~')))
        .any(|word| matches!(word, "cd" | "pushd" | "popd"))
}

/// A command with the directory epoch it ran in: the count of `bash` calls
/// before it that could change the shell's directory ([`changes_directory`]).
#[derive(Debug, Clone)]
struct RanCommand {
    command: String,
    epoch: usize,
    /// For a failed run: how many commands that did something (not a read)
    /// passed since ([`STALE_AFTER_PASSES`]).
    passes_since: usize,
}

/// Programs that run the command after them, and the words of that command:
/// what `nohup cargo test` and `timeout 600 cargo test` are.
const RUN_WRAPPERS: [&str; 8] = [
    "nohup", "time", "sudo", "env", "nice", "command", "exec", "timeout",
];

/// Programs of a line that only set the scene: the run is what comes after.
const RUN_PRELUDE: [&str; 9] = [
    "cd", "pushd", "popd", "echo", "printf", "true", ":", "set", "export",
];

/// What a command runs, with the wrappers, redirects, pipes and prelude left
/// out: the words of its first real program (`cargo test --workspace` for
/// `cd /app && nohup cargo test --workspace > log 2>&1 &`). `None` for a line
/// that cannot be read that way (a heredoc, a substitution, a tokenizer
/// gap): two such lines are never taken for one run.
fn run_of(command: &str) -> Option<String> {
    if command.contains("<<") {
        return None;
    }
    let line = ShellLine::parse(command);
    if line.unmodelled {
        return None;
    }
    let words = line.commands.iter().find(|words| {
        words
            .iter()
            .find(|word| !word.contains('='))
            .is_some_and(|program| !RUN_PRELUDE.contains(&program.as_str()))
    })?;
    let mut words: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .skip_while(|word| word.contains('='))
        .collect();
    while let Some(&program) = words.first() {
        if !RUN_WRAPPERS.contains(&program) {
            break;
        }
        // `timeout` takes its duration, and any wrapper its flags.
        let skip = 1 + usize::from(program == "timeout");
        words.drain(..skip.min(words.len()));
        while words.first().is_some_and(|word| word.starts_with('-')) {
            words.remove(0);
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// Record the outcome of `command`, run in directory epoch `epoch`: it joins
/// the passed list or the failed one, as the newest, and leaves the other, so
/// a command is in one list, by its latest outcome (fix it, run it again).
/// Commands are the same when their whole text is. That holds only within one
/// epoch: `bash` keeps its directory between calls, so after a `cd` the same
/// text is another run, and an earlier outcome in the other list stays.
///
/// A failure also goes when it is old news, so that it stops being fed back
/// into every request of a turn that moved on:
///
/// - a pass of what the failed command ran (`run_of`: the same program and
///   arguments, whatever the wrappers, the redirects and the pipes after it,
///   so a suite that timed out and runs again with its output in a file is
///   answered), in the same epoch; a line that only starts it in the
///   background (`&` at the end, or `nohup`) is not a pass: it ended with 0
///   whatever the run will do, so it neither clears the failure nor is listed
///   as a passed run of it;
/// - [`STALE_AFTER_PASSES`] passes of commands that did something other than
///   read since it.
fn record_command(
    passed: &mut Vec<RanCommand>,
    failed: &mut Vec<RanCommand>,
    command: &str,
    epoch: usize,
    did_fail: bool,
) {
    if did_fail {
        passed.retain(|run| run.command != command || run.epoch != epoch);
        failed.retain(|run| run.command != command);
        failed.push(RanCommand {
            command: command.to_string(),
            epoch,
            passes_since: 0,
        });
        return;
    }
    let does_something = classify_shell_line(command, ShellScope::NONE) != ShellLineKind::Reads;
    let ran = run_of(command);
    // A line that starts the run in the background ended with 0 whatever the
    // run will do: it says nothing of the failure it re-runs, and a pass it
    // is not.
    if super::backgrounded(command)
        && failed
            .iter()
            .any(|run| run.command == command || ran.is_some() && run_of(&run.command) == ran)
    {
        return;
    }
    failed.retain_mut(|run| {
        if run.epoch == epoch
            && (run.command == command || ran.is_some() && run_of(&run.command) == ran)
        {
            return false;
        }
        run.passes_since += usize::from(does_something);
        run.passes_since < STALE_AFTER_PASSES
    });
    passed.retain(|run| run.command != command);
    passed.push(RanCommand {
        command: command.to_string(),
        epoch,
        passes_since: 0,
    });
}

/// `text` on one line: every run of whitespace, a newline among it, is one
/// space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `max` characters of `text`, and `…` when there are more.
fn cut_end(text: &str, max: usize) -> String {
    if text.chars().nth(max).is_none() {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

pub(super) fn tail(items: Vec<String>) -> Vec<String> {
    tail_of(items, MAX_RENDERED_ITEMS)
}

/// The newest `max` of `items`, newest last.
fn tail_of(mut items: Vec<String>, max: usize) -> Vec<String> {
    if items.len() > max {
        items.drain(..items.len() - max);
    }
    items
}

pub(super) fn push_latest_unique(items: &mut Vec<String>, item: String) {
    items.retain(|existing| existing != &item);
    items.push(item);
}
