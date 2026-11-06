use std::collections::BTreeMap;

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

/// The text of a lookup, without its cap flag (see [`lookup_result`]).
#[must_use]
pub fn lookup(events: &[HistoryEvent], query: &str) -> String {
    lookup_result(events, query).text
}

/// Look up a query in the journal: the single most recent failed or passing
/// command, or every event that matches a `file`/`search` term, newest first.
#[must_use]
pub fn lookup_result(events: &[HistoryEvent], query: &str) -> Lookup {
    let q = query.trim();
    let whole = |text: String| Lookup {
        text,
        capped: false,
    };
    if q.eq_ignore_ascii_case("last_failed_command") {
        return whole(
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
        );
    }
    if q.eq_ignore_ascii_case("last_successful_test")
        || q.eq_ignore_ascii_case("last_passed_command")
    {
        return whole(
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
        );
    }
    if let Some(path) = q.strip_prefix("file ") {
        return lookup_contains(events, path.trim(), true);
    }
    if let Some(text) = q.strip_prefix("search ") {
        return lookup_contains(events, text.trim(), false);
    }
    lookup_contains(events, q, false)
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
