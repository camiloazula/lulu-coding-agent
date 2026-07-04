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
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::workspace_fs;
use crate::{spill, ToolCode, ToolIdentity, ToolResponse};

const JOURNAL_MAX_BYTES: u64 = 512 * 1024;
const JOURNAL_READ_MAX_BYTES: u64 = 768 * 1024;
const JOURNAL_KEEP_LINES: usize = 400;
const JOURNAL_LOCK_TIMEOUT: Duration = Duration::from_millis(250);
const JOURNAL_LOCK_RETRY: Duration = Duration::from_millis(10);
const HISTORY_EVENT_VERSION: u32 = 1;
const MAX_RENDERED_ITEMS: usize = 8;

/// Workspace-relative path of one session's execution journal.
#[must_use]
pub fn journal_rel_path(session_id: &str) -> Option<PathBuf> {
    spill::session_root(session_id).map(|root| root.join("events.jsonl"))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryKind {
    UserRequest,
    ToolCompleted,
    TurnCompleted,
    TurnErrored,
    TurnCancelled,
}

/// One observed event. Most fields are optional because tool families differ;
/// the task-state derivation uses the stable subset it understands.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEvent {
    /// JSONL schema version. Missing in legacy journals; new writes stamp the
    /// current version so future migrations can distinguish shapes.
    #[serde(default = "history_event_version")]
    pub version: u32,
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
}

impl HistoryEvent {
    #[must_use]
    pub fn new(session_id: &str, run_id: &str, step: u32, kind: HistoryKind) -> Self {
        Self {
            version: HISTORY_EVENT_VERSION,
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
        }
    }
}

fn history_event_version() -> u32 {
    HISTORY_EVENT_VERSION
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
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
    event.exit_code = data
        .get("exit_code")
        .and_then(Value::as_i64)
        .or_else(|| data.get("exit").and_then(Value::as_i64))
        .or_else(|| data.get("code").and_then(Value::as_i64));
}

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

fn truncate(mut s: String, max: usize) -> String {
    if s.chars().count() <= max {
        return s;
    }
    s = s.chars().take(max.saturating_sub(1)).collect();
    s.push_str("...");
    s
}

/// Append an event with no-follow path checks and bounded journal retention.
pub fn append_event_nofollow(workspace: &Path, event: &HistoryEvent) -> std::io::Result<()> {
    if !spill::is_safe_session_id(&event.session_id) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid history session id",
        ));
    }
    let session_dir = ensure_session_dir_nofollow(workspace, &event.session_id)?;
    let journal = session_dir.join("events.jsonl");
    append_history_event_locked(&journal, event)
}

/// Read one session's journal through the no-follow workspace boundary.
pub fn read_events_nofollow(
    workspace: &Path,
    session_id: &str,
) -> std::io::Result<Vec<HistoryEvent>> {
    let relative = journal_rel_path(session_id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid history session id",
        )
    })?;
    let file = workspace_fs::open_file_nofollow(workspace, &relative, "history-read")?;
    if file.metadata()?.len() > JOURNAL_READ_MAX_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "history journal exceeds the read limit",
        ));
    }
    let mut contents = String::new();
    file.take(JOURNAL_READ_MAX_BYTES + 1)
        .read_to_string(&mut contents)?;
    Ok(parse_events(&contents, session_id))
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

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TaskState {
    pub latest_user_request: Option<String>,
    pub inspected_files: Vec<String>,
    pub modified_files: Vec<String>,
    pub passed_commands: Vec<String>,
    pub failed_commands: Vec<String>,
    pub artifacts: Vec<String>,
    pub recent_errors: Vec<String>,
    pub cancelled_effects: Vec<String>,
}

#[must_use]
pub fn task_state_from_events(events: &[HistoryEvent]) -> TaskState {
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
            HistoryKind::UserRequest => {
                if let Some(summary) = &event.summary {
                    state.latest_user_request = Some(summary.clone());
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
                    if path.starts_with(".lulu/sessions/") {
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
            HistoryKind::TurnCompleted => {}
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
    if state == &TaskState::default() {
        return None;
    }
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
    Some(lines.join("\n"))
}

#[must_use]
pub fn lookup(events: &[HistoryEvent], query: &str) -> String {
    let q = query.trim();
    if q.eq_ignore_ascii_case("last_failed_command") {
        return events
            .iter()
            .rev()
            .find(|e| {
                e.tool.as_deref().and_then(ToolIdentity::parse) == Some(ToolIdentity::Bash)
                    && (e.status.as_deref() == Some("error")
                        || e.exit_code.is_some_and(|code| code != 0))
            })
            .and_then(render_event)
            .unwrap_or_else(|| "No failed command recorded.".to_string());
    }
    if q.eq_ignore_ascii_case("last_successful_test")
        || q.eq_ignore_ascii_case("last_passed_command")
    {
        return events
            .iter()
            .rev()
            .find(|e| {
                e.tool.as_deref().and_then(ToolIdentity::parse) == Some(ToolIdentity::Bash)
                    && e.status.as_deref() != Some("error")
                    && e.exit_code.is_none_or(|code| code == 0)
            })
            .and_then(render_event)
            .unwrap_or_else(|| "No successful command recorded.".to_string());
    }
    if let Some(path) = q.strip_prefix("file ") {
        return lookup_contains(events, path.trim(), true);
    }
    if let Some(text) = q.strip_prefix("search ") {
        return lookup_contains(events, text.trim(), false);
    }
    lookup_contains(events, q, false)
}

fn lookup_contains(events: &[HistoryEvent], needle: &str, path_only: bool) -> String {
    let needle = needle.to_ascii_lowercase();
    let mut lines = Vec::new();
    for event in events.iter().rev() {
        let haystack = if path_only {
            event.path.as_deref().unwrap_or("").to_string()
        } else {
            serde_json::to_string(event).unwrap_or_default()
        };
        if haystack.to_ascii_lowercase().contains(&needle) {
            if let Some(line) = render_event(event) {
                lines.push(line);
            }
        }
        if lines.len() >= MAX_RENDERED_ITEMS {
            break;
        }
    }
    if lines.is_empty() {
        "No matching history events recorded.".to_string()
    } else {
        lines.join("\n")
    }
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
    }
}

fn push_items(lines: &mut Vec<String>, label: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    lines.push(format!("- {label}: {}", items.join(", ")));
}

fn tail(mut items: Vec<String>) -> Vec<String> {
    if items.len() > MAX_RENDERED_ITEMS {
        items.drain(..items.len() - MAX_RENDERED_ITEMS);
    }
    items
}

fn push_latest_unique(items: &mut Vec<String>, item: String) {
    items.retain(|existing| existing != &item);
    items.push(item);
}

fn ensure_session_dir_nofollow(workspace: &Path, session_id: &str) -> std::io::Result<PathBuf> {
    let relative = spill::session_root(session_id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid history session id",
        )
    })?;
    workspace_fs::ensure_dir_nofollow(workspace, &relative, "history")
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
mod tests {
    use super::*;

    #[test]
    fn task_state_derives_observed_facts() {
        let mut events = Vec::new();
        let mut user = HistoryEvent::new("s1", "r1", 0, HistoryKind::UserRequest);
        user.summary = Some("fix history".into());
        events.push(user);
        events.push(tool_event_from_result(
            "s1",
            "r1",
            1,
            "read",
            &serde_json::json!({"path":"src/lib.rs"}),
            r#"{"summary":"FILE src/lib.rs","data":{"path":"src/lib.rs"}}"#,
        ));
        events.push(tool_event_from_result(
            "s1",
            "r1",
            2,
            "edit",
            &serde_json::json!({"path":"src/lib.rs"}),
            r#"{"summary":"edited","data":{"path":"src/lib.rs"}}"#,
        ));
        events.push(tool_event_from_result(
            "s1",
            "r1",
            3,
            "bash",
            &serde_json::json!({"command":"cargo test"}),
            r#"{"summary":"passed","data":{"command":"cargo test","exit_code":0}}"#,
        ));
        let state = task_state_from_events(&events);
        assert_eq!(state.latest_user_request.as_deref(), Some("fix history"));
        assert_eq!(state.inspected_files, vec!["src/lib.rs"]);
        assert_eq!(state.modified_files, vec!["src/lib.rs"]);
        assert_eq!(state.passed_commands, vec!["cargo test"]);
        assert!(render_task_state(&state)
            .unwrap()
            .contains("Modified files"));
    }

    #[test]
    fn search_patterns_are_not_reported_as_inspected_files() {
        let events = vec![tool_event_from_result(
            "s1",
            "r1",
            1,
            "text_search",
            &serde_json::json!({"pattern":"fn important_symbol"}),
            r#"{"summary":"0 hits","data":{"count":0,"files_scanned":10}}"#,
        )];
        let state = task_state_from_events(&events);
        assert!(state.inspected_files.is_empty());
        assert_eq!(events[0].target.as_deref(), Some("fn important_symbol"));
        assert_eq!(
            lookup(&events, "file important_symbol"),
            "No matching history events recorded."
        );
    }

    #[test]
    fn cancelled_effects_only_include_the_cancelled_run() {
        let events = vec![
            tool_event_from_result(
                "s1",
                "completed-run",
                1,
                "edit",
                &serde_json::json!({"path":"src/finished.rs"}),
                r#"{"summary":"edited","data":{"path":"src/finished.rs"}}"#,
            ),
            HistoryEvent::new("s1", "completed-run", 2, HistoryKind::TurnCompleted),
            tool_event_from_result(
                "s1",
                "cancelled-run",
                1,
                "write",
                &serde_json::json!({"path":"src/partial.rs"}),
                r#"{"summary":"wrote","data":{"path":"src/partial.rs"}}"#,
            ),
            HistoryEvent::new("s1", "cancelled-run", 2, HistoryKind::TurnCancelled),
        ];
        let state = task_state_from_events(&events);
        assert_eq!(state.cancelled_effects, vec!["src/partial.rs"]);
        assert_eq!(
            state.modified_files,
            vec!["src/finished.rs", "src/partial.rs"]
        );
    }

    #[test]
    fn failed_write_or_edit_is_not_reported_as_modified() {
        let events = vec![
            tool_event_from_result(
                "s1",
                "failed-run",
                1,
                "edit",
                &serde_json::json!({"path":"src/not_changed.rs"}),
                r#"{"error":"denied"}"#,
            ),
            HistoryEvent::new("s1", "failed-run", 2, HistoryKind::TurnCancelled),
        ];
        let state = task_state_from_events(&events);
        assert!(state.modified_files.is_empty());
        assert!(state.cancelled_effects.is_empty());
        assert!(
            lookup(&events, "file src/not_changed.rs").contains("src/not_changed.rs"),
            "failed path should remain discoverable in history lookup"
        );
    }

    #[test]
    fn bash_exit_field_populates_exit_code() {
        let events = vec![tool_event_from_result(
            "s1",
            "r1",
            1,
            "bash",
            &serde_json::json!({"command":"cargo check"}),
            r#"{"code":"error","summary":"exit=101","data":{"exit":101}}"#,
        )];
        assert_eq!(events[0].exit_code, Some(101));
        assert!(lookup(&events, "last_failed_command").contains("cargo check"));
    }

    #[test]
    fn lookup_finds_last_failed_command() {
        let events = vec![tool_event_from_result(
            "s1",
            "r1",
            1,
            "bash",
            &serde_json::json!({"command":"cargo check"}),
            r#"{"error":"failed","data":{"command":"cargo check","exit_code":101}}"#,
        )];
        assert!(lookup(&events, "last_failed_command").contains("cargo check"));
    }

    #[test]
    fn legacy_history_event_line_defaults_version_and_rewrites_current_shape() {
        let legacy = r#"{"timestamp_ms":1,"session_id":"s1","run_id":"r1","step":1,"kind":"user_request","summary":"hello"}"#;
        let parsed = parse_events(legacy, "s1");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].version, 1);
        let rewritten = serde_json::to_string(&parsed[0]).unwrap();
        assert!(rewritten.contains(r#""version":1"#));
    }

    #[test]
    fn journal_round_trips() {
        let dir = tempfile::TempDir::new().unwrap();
        let workspace = dir.path().canonicalize().unwrap();
        let mut event = HistoryEvent::new("session-test", "run-test", 1, HistoryKind::UserRequest);
        event.summary = Some("hello".into());
        append_event_nofollow(&workspace, &event).unwrap();
        let loaded = read_events_nofollow(&workspace, "session-test").unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].summary.as_deref(), Some("hello"));
    }

    #[cfg(unix)]
    #[test]
    fn journal_rejects_symlinked_file_targets() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::TempDir::new().unwrap();
        let workspace = dir.path().canonicalize().unwrap();
        let session_dir = ensure_session_dir_nofollow(&workspace, "session-symlink").unwrap();
        let outside = dir.path().join("outside.jsonl");
        std::fs::write(&outside, "").unwrap();
        symlink(outside, session_dir.join("events.jsonl")).unwrap();

        let event = HistoryEvent::new("session-symlink", "run-test", 1, HistoryKind::UserRequest);
        assert!(append_event_nofollow(&workspace, &event).is_err());
        assert!(read_events_nofollow(&workspace, "session-symlink").is_err());
    }
}
