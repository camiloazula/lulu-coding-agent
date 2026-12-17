use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::{mark_hostile, SessionLayout, ToolIdentity};

use super::ran_command::{changes_directory, push_latest_unique, record_command, tail, tail_of};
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
pub(super) const MAX_RENDERED_COMMANDS: usize = 5;
/// How many recent tool errors the task state lists (the newest).
pub(super) const MAX_RENDERED_ERRORS: usize = 4;
/// How many passed `bash` commands that did something other than read
/// (`ls`, `cat`, `grep` do not count) a failed command outlives. A failure
/// stays listed until the same run passes, and a model that gives up on a
/// timed-out suite and watches its log instead never runs it the same way
/// again; after this many passes the failure is old news and the list stops
/// feeding it back into every request.
pub(super) const STALE_AFTER_PASSES: usize = 10;
/// How many ranges of one file's coverage the task state names before it
/// says `…`: a file read in many pieces stays one line.
pub(super) const MAX_SHOWN_RANGES: usize = 4;
/// How many characters of the line that identifies a command the task state
/// shows. The `…` that says the command goes on is not counted.
pub(super) const COMMAND_SHOWN_CHARS: usize = 80;
/// How many characters of a tool error the task state shows, on one line. The
/// `…` that says it was cut is not counted.
pub(super) const ERROR_SHOWN_CHARS: usize = 120;
/// How many characters of the latest user request the task state shows, on one
/// line. The `…` that says it was cut is not counted.
pub(super) const REQUEST_SHOWN_CHARS: usize = 180;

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
pub(super) fn ends_a_command(event: &HistoryEvent) -> bool {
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
