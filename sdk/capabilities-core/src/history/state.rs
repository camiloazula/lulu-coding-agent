use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{mark_hostile, strip_leading_cd, SessionLayout, ToolIdentity};

use super::{HistoryEvent, HistoryKind};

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
    pub inspected_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub passed_commands: Vec<String>,
    pub failed_commands: Vec<String>,
    pub artifacts: Vec<String>,
    pub recent_errors: Vec<String>,
    pub cancelled_effects: Vec<String>,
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
    let mut state = TaskState::default();
    let mut inspected = Vec::new();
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
                // A read that failed (no such file) inspected nothing: listing
                // its path would tell the model it saw a file that is not
                // there. A truncated read did read the file.
                if tool_id.is_some_and(ToolIdentity::is_inspection)
                    && event.status.as_deref() != Some("error")
                {
                    if let Some(path) = event.path.as_ref() {
                        push_latest_unique(&mut inspected, path.clone());
                    }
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
                if tool_id == Some(ToolIdentity::Bash) {
                    if let Some(command) = event.command.as_ref().filter(|c| !c.trim().is_empty()) {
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
            HistoryKind::TurnErrored => {
                if let Some(summary) = &event.summary {
                    errors.push(summary.clone());
                }
            }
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

    state.inspected_files = tail(inspected);
    state.modified_files = tail(modified);
    state.passed_commands = passed.into_iter().map(|(command, _)| command).collect();
    state.failed_commands = failed.into_iter().map(|(command, _)| command).collect();
    state.artifacts = tail(artifacts);
    state.recent_errors = tail_of(errors, MAX_RENDERED_ERRORS);
    state.cancelled_effects = tail(cancelled);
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
/// cut short. A path is shown whole, on one line. The events file on disk keeps
/// every command whole; `history_lookup` shows the cut of about 160 characters
/// that each event records (`target`). Everything but the paths is at most
/// 1,800 characters whatever the session did (the request, two lists of five
/// commands, four errors and the headings: the number of lists is fixed and
/// none of them grows with the session). An error line names the tool and the
/// path of the call that failed, and the whole line is cut at 120 characters,
/// so a path in it adds nothing to that bound. The four path lists hold eight paths
/// each, so the paths add at most 32 times (a path's length plus the 2 of its
/// separator): a path is as long as the file system allows, so they are
/// bounded by their number alone. With paths of 139 characters (a spill path)
/// the block is at most about 6,300 characters.
#[must_use]
pub fn render_task_state(state: &TaskState) -> Option<String> {
    let mut lines = vec!["# Current task state (observed, not summarized)".to_string()];
    if let Some(request) = &state.latest_user_request {
        let request = cut_end(&one_line(request), REQUEST_SHOWN_CHARS);
        if !request.is_empty() {
            lines.push(format!("- Latest user request: {request}"));
        }
    }
    push_paths(&mut lines, "Modified files", &state.modified_files);
    push_paths(&mut lines, "Inspected files", &state.inspected_files);
    push_commands(&mut lines, "Passed commands", &state.passed_commands);
    push_commands(&mut lines, "Failed commands", &state.failed_commands);
    push_paths(
        &mut lines,
        "Cancelled-run effects",
        &state.cancelled_effects,
    );
    push_paths(&mut lines, "Recoverable artifacts", &state.artifacts);
    push_errors(&mut lines, "Recent tool errors", &state.recent_errors);
    // Nothing observed: the heading alone says nothing.
    (lines.len() > 1).then(|| lines.join("\n"))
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
                    e.tool.as_deref().and_then(ToolIdentity::parse) == Some(ToolIdentity::Bash)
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
                    e.tool.as_deref().and_then(ToolIdentity::parse) == Some(ToolIdentity::Bash)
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

fn render_event(event: &HistoryEvent) -> Option<String> {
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

/// A list of paths, the newest [`MAX_RENDERED_ITEMS`], each whole. A path is
/// what the model `read`s next, so it is never cut; a line break or another
/// control character in it is shown as U+FFFD (`mark_hostile`), so it stays on
/// one line.
fn push_paths(lines: &mut Vec<String>, label: &str, paths: &[String]) {
    let shown: Vec<String> = tail(paths.to_vec())
        .iter()
        .map(|path| mark_hostile(path).replace('\n', "\u{FFFD}"))
        .collect();
    push_line(lines, label, &shown);
}

/// A list of commands under its heading, one per line: the newest
/// [`MAX_RENDERED_COMMANDS`] after de-duplicating on the whole command (a
/// repeat moves to the newest place), each as [`shown_command`]. Two commands
/// that show the same text are both listed.
fn push_commands(lines: &mut Vec<String>, label: &str, commands: &[String]) {
    let mut recent = Vec::new();
    for command in commands.iter().filter(|c| !c.trim().is_empty()) {
        push_latest_unique(&mut recent, command.clone());
    }
    let recent = tail_of(recent, MAX_RENDERED_COMMANDS);
    if recent.is_empty() {
        return;
    }
    lines.push(format!("- {label}:"));
    lines.extend(
        recent
            .iter()
            .map(|command| format!("  - {}", shown_command(command))),
    );
}

/// The newest [`MAX_RENDERED_ERRORS`] errors, each on one line, cut at the end.
fn push_errors(lines: &mut Vec<String>, label: &str, errors: &[String]) {
    let shown: Vec<String> = errors
        .iter()
        .map(|error| cut_end(&one_line(error), ERROR_SHOWN_CHARS))
        .filter(|error| !error.is_empty())
        .collect();
    push_line(lines, label, &tail_of(shown, MAX_RENDERED_ERRORS));
}

/// How the task state shows a command: the first line that identifies
/// something, as it ran, cut to [`COMMAND_SHOWN_CHARS`] characters, with `…`
/// after it when it was cut or when a later line has substance (one that is
/// not blank, a comment or only setup). A line is skipped when it is blank, a
/// comment (a shebang too) or only setup (`cd`, `set`, `export`, `source`,
/// `.`, an environment assignment). The directory is kept: a leading `cd <dir>
/// &&` on the chosen line stays, and when the chosen line follows a line that
/// was only `cd <dir>`, the last such line is put before it (`cd <dir> &&
/// <line>`), so `cd frontend && npm test` and `cd backend && npm test` read
/// differently. A command with nothing but skippable lines shows its first
/// non-blank line. Lines end at `\n`, `\r`, U+2028, U+2029, U+0085, a vertical
/// tab or a form feed. A control or other hostile character is shown as U+FFFD
/// ([`mark_hostile`]), as in a path, so the command stays on its own line.
/// Nothing else is replaced: a heredoc of thousands of lines is one short
/// line, and the whole command stays in the events file.
#[must_use]
pub fn shown_command(command: &str) -> String {
    let command = command.trim();
    let lines: Vec<&str> = command
        .split(is_line_break)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let (chosen, more) = match lines.iter().position(|line| !is_setup_line(line)) {
        Some(at) => {
            let cd = lines[..at].iter().rev().find(|line| is_bare_cd(line));
            let chosen = match cd {
                Some(cd) => format!(
                    "{} && {}",
                    cd.trim_end_matches([';', '&']).trim_end(),
                    lines[at]
                ),
                None => lines[at].to_string(),
            };
            // Lines after it that only set up or comment add nothing to show.
            (
                chosen,
                lines[at + 1..].iter().any(|line| !is_setup_line(line)),
            )
        }
        None => (lines.first().copied().unwrap_or("").to_string(), false),
    };
    let chosen = mark_hostile(&chosen);
    let cut = chosen.chars().nth(COMMAND_SHOWN_CHARS).is_some();
    let mut text: String = chosen.chars().take(COMMAND_SHOWN_CHARS).collect();
    if cut || more {
        text.push('…');
    }
    text
}

/// Whether a line ends a line of a command: `\n`, `\r`, U+2028, U+2029,
/// U+0085, a vertical tab or a form feed.
fn is_line_break(ch: char) -> bool {
    matches!(
        ch,
        '\n' | '\r' | '\u{2028}' | '\u{2029}' | '\u{85}' | '\u{0B}' | '\u{0C}'
    )
}

/// Whether a (trimmed, non-blank) line is only a `cd <dir>` (or ends it with
/// `&&` or `;`), with nothing after it.
fn is_bare_cd(line: &str) -> bool {
    strip_leading_cd(line).is_none_or(|rest| rest.trim().is_empty())
        && line.split_whitespace().next() == Some("cd")
}

/// Whether running `command` can change the directory later `bash` calls run
/// in. The tool keeps the shell's `pwd` from the end of each call, so a `cd`
/// (or `pushd`, `popd`) anywhere in the command counts, not only a leading
/// one. Read from the words, so a command that merely names `cd` counts too:
/// the error is toward keeping more.
fn changes_directory(command: &str) -> bool {
    command
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '~')))
        .any(|word| matches!(word, "cd" | "pushd" | "popd"))
}

/// Whether a (trimmed, non-blank) line of a command says nothing about what
/// the command does: a comment or shebang, or only a `cd`, `set`, `export`,
/// `source`, `.` or environment assignment (after a leading `cd <dir> &&`). A
/// line that goes on with `&&`, `;`, `|` or `&` does something.
fn is_setup_line(line: &str) -> bool {
    if line.starts_with('#') {
        return true;
    }
    let Some(rest) = strip_leading_cd(line).map(str::trim) else {
        return true;
    };
    if rest.is_empty() {
        return true;
    }
    if rest.contains(['&', ';', '|']) {
        return false;
    }
    let mut words = rest.split_whitespace();
    matches!(words.next(), Some("set" | "export" | "source" | "."))
        || rest.split_whitespace().all(is_assignment)
}

/// Whether `word` is `NAME=value`, an environment assignment.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// A command with the directory epoch it ran in: the count of `bash` calls
/// before it that could change the shell's directory ([`changes_directory`]).
type Run = (String, usize);

/// Record the outcome of `command`, run in directory epoch `epoch`: it joins
/// the passed list or the failed one, as the newest, and leaves the other, so
/// a command is in one list, by its latest outcome (fix it, run it again).
/// Commands are the same when their whole text is. That holds only within one
/// epoch: `bash` keeps its directory between calls, so after a `cd` the same
/// text is another run, and an earlier outcome in the other list stays. Each
/// list holds the newest [`MAX_RENDERED_COMMANDS`].
fn record_command(
    passed: &mut Vec<Run>,
    failed: &mut Vec<Run>,
    command: &str,
    epoch: usize,
    did_fail: bool,
) {
    let (list, other) = if did_fail {
        (failed, passed)
    } else {
        (passed, failed)
    };
    other.retain(|(existing, ran)| existing != command || *ran != epoch);
    list.retain(|(existing, _)| existing != command);
    list.push((command.to_string(), epoch));
    if list.len() > MAX_RENDERED_COMMANDS {
        list.drain(..list.len() - MAX_RENDERED_COMMANDS);
    }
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
