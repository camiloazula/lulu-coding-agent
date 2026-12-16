use super::*;

mod digest;
mod events;
mod last_turn;
mod lookup;
mod state_commands;
mod state_jobs;
mod state_reads;

fn layout(session_id: &str) -> SessionLayout {
    SessionLayout::under(Path::new(".lulu/sessions"), session_id).unwrap()
}

/// What a lookup of `query` says, without its cap flag.
fn lookup(events: &[HistoryEvent], query: LookupQuery) -> String {
    lookup_result(events, &query).text
}

/// A journal event of `kind` in run `run`, with `summary`.
fn event(run: &str, kind: HistoryKind, summary: &str) -> HistoryEvent {
    let mut event = HistoryEvent::new("s1", run, 0, kind);
    event.summary = (!summary.is_empty()).then(|| summary.to_string());
    event
}

fn read_event(run: &str, path: &str) -> HistoryEvent {
    tool_event_from_result(
        "s1",
        run,
        1,
        "read",
        &serde_json::json!({ "path": path }),
        &format!(r#"{{"summary":"FILE {path}","data":{{"path":"{path}"}}}}"#),
    )
}

/// A `read` of `path` that failed with `message` (no such file, say).
fn failed_read_event(run: &str, path: &str, message: &str) -> HistoryEvent {
    tool_event_from_result(
        "s1",
        run,
        1,
        "read",
        &serde_json::json!({ "path": path }),
        &format!(r#"{{"code":"error","error":"{message}"}}"#),
    )
}

fn recovered(run: &str, question: &str, resumes: &str) -> HistoryEvent {
    let mut event = event(run, HistoryKind::TurnRecovered, question);
    event.target = Some(resumes.to_string());
    event
}

/// A `bash` event for `command`, failed or passed, built as the journal
/// builds it ([`tool_event_from_result`]): the command is whole in `command`
/// and cut to about 160 characters in `target`.
fn journaled(step: u32, command: &str, failed: bool) -> HistoryEvent {
    let result = if failed {
        r#"{"code":"error","summary":"exit=1","data":{"exit":1}}"#
    } else {
        r#"{"code":"ok","summary":"exit=0","data":{"exit":0}}"#
    };
    tool_event_from_result(
        "s1",
        "r1",
        step,
        "bash",
        &serde_json::json!({ "command": command }),
        result,
    )
}

/// The heading of the rendered block's `- {label}` item, as shown: the label
/// and, when the list holds only the newest of more, its count (`Passed
/// commands (5 of 7, newest shown)`).
fn heading_of(state: &TaskState, label: &str) -> String {
    let block = render_task_state(state).expect("a block");
    block
        .lines()
        .find_map(|line| {
            let heading = line.strip_prefix("- ")?;
            let heading = heading
                .split_once(": ")
                .map_or(heading, |(heading_text, _)| heading_text);
            let heading = heading.strip_suffix(':').unwrap_or(heading);
            (heading == label || heading.starts_with(&format!("{label} (")))
                .then(|| heading.to_string())
        })
        .unwrap_or_else(|| panic!("no {label} item in {block}"))
}

/// The line of the rendered block that starts with `- {label}: `, or with the
/// label and a count.
fn rendered_line(state: &TaskState, label: &str) -> String {
    let block = render_task_state(state).expect("a block");
    let prefix = format!("- {}: ", heading_of(state, label));
    block
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no {label} line in {block}"))
        .to_string()
}

/// The commands listed under `- {label}:`, one `  - ` line each, as shown.
fn shown_commands(state: &TaskState, label: &str) -> Vec<String> {
    let block = render_task_state(state).expect("a block");
    let Some(heading) = block.lines().find(|line| {
        line.strip_prefix("- ").is_some_and(|rest| {
            rest.strip_suffix(':').is_some_and(|heading_text| {
                heading_text == label || heading_text.starts_with(&format!("{label} ("))
            })
        })
    }) else {
        return Vec::new();
    };
    block
        .lines()
        .skip_while(|line| line != &heading)
        .skip(1)
        .map_while(|line| line.strip_prefix("  - "))
        .map(str::to_string)
        .collect()
}

/// The task state of commands `(command, failed)`, in order.
fn state_of_commands(commands: &[(&str, bool)]) -> TaskState {
    let events: Vec<_> = commands
        .iter()
        .zip(1..)
        .map(|((command, failed), step)| journaled(step, command, *failed))
        .collect();
    task_state_from_events(&events, &layout("s1"))
}

fn runs(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}
