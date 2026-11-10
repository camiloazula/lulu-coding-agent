use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{SessionLayout, ToolIdentity};

use super::{HistoryEvent, HistoryKind};

pub(super) const MAX_RENDERED_ITEMS: usize = 8;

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
                if tool_id.is_some_and(ToolIdentity::is_inspection) {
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
                    if let Some(command) = &event.command {
                        if event.status.as_deref() == Some("error")
                            || event.exit_code.is_some_and(|code| code != 0)
                        {
                            failed.push(command.clone());
                        } else {
                            passed.push(command.clone());
                        }
                    }
                }
                if let Some(path) = &event.path {
                    if layout.is_session_state_path(path) {
                        push_latest_unique(&mut artifacts, path.clone());
                    }
                }
                if event.status.as_deref() == Some("error") {
                    if let Some(summary) = &event.summary {
                        errors.push(format!(
                            "{}: {}",
                            event.tool.as_deref().unwrap_or("tool"),
                            summary
                        ));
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
    state.passed_commands = tail(passed);
    state.failed_commands = tail(failed);
    state.artifacts = tail(artifacts);
    state.recent_errors = tail(errors);
    state.cancelled_effects = tail(cancelled);
    state
}

#[must_use]
pub fn render_task_state(state: &TaskState) -> Option<String> {
    let mut lines = vec!["# Current task state (observed, not summarized)".to_string()];
    if let Some(request) = &state.latest_user_request {
        lines.push(format!("- Latest user request: {request}"));
    }
    push_items(&mut lines, "Modified files", &state.modified_files);
    push_items(&mut lines, "Inspected files", &state.inspected_files);
    push_items(&mut lines, "Passed commands", &state.passed_commands);
    push_items(&mut lines, "Failed commands", &state.failed_commands);
    push_items(
        &mut lines,
        "Cancelled-run effects",
        &state.cancelled_effects,
    );
    push_items(&mut lines, "Recoverable artifacts", &state.artifacts);
    push_items(&mut lines, "Recent tool errors", &state.recent_errors);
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

fn push_items(lines: &mut Vec<String>, label: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    lines.push(format!("- {label}: {}", items.join(", ")));
}

pub(super) fn tail(mut items: Vec<String>) -> Vec<String> {
    if items.len() > MAX_RENDERED_ITEMS {
        items.drain(..items.len() - MAX_RENDERED_ITEMS);
    }
    items
}

pub(super) fn push_latest_unique(items: &mut Vec<String>, item: String) {
    items.retain(|existing| existing != &item);
    items.push(item);
}
