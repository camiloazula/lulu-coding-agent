//! The task state and a journal event as the model reads them: every item
//! bounded, a list that holds only the newest saying so.

use std::path::PathBuf;

use crate::mark_hostile;

use super::ran_command::{cut_end, one_line, push_latest_unique, shown_command_in, tail, tail_of};
use super::state::{
    TaskState, ERROR_SHOWN_CHARS, MAX_RENDERED_COMMANDS, MAX_RENDERED_ERRORS, MAX_SHOWN_RANGES,
    REQUEST_SHOWN_CHARS,
};
use super::{HistoryEvent, HistoryKind, ReadCoverage};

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

pub(super) fn render_event(event: &HistoryEvent) -> Option<String> {
    match event.kind {
        HistoryKind::UserRequest => event
            .summary
            .as_ref()
            .map(|summary| format!("user: {summary}")),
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
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnCompleted => Some("turn completed".to_string()),
        HistoryKind::TurnErrored => Some(format!(
            "turn errored{}",
            event
                .summary
                .as_ref()
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnCancelled => Some("turn cancelled".to_string()),
        HistoryKind::TurnDeferred => Some(format!(
            "turn deferred{}",
            event
                .summary
                .as_ref()
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default()
        )),
        HistoryKind::FinishRejected => Some(format!(
            "answer rejected{}",
            event
                .summary
                .as_ref()
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnIncomplete => Some(format!(
            "turn incomplete{}",
            event
                .summary
                .as_ref()
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default()
        )),
        HistoryKind::StallNudged => Some(format!(
            "stall nudged{}",
            event
                .summary
                .as_ref()
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnResumed => Some(format!(
            "turn resumed{}",
            event
                .summary
                .as_ref()
                .map(|summary| format!(" ({summary})"))
                .unwrap_or_default()
        )),
        HistoryKind::TurnRecovered => Some(format!(
            "turn recovered{}",
            event
                .summary
                .as_ref()
                .map(|summary| format!(" ({summary})"))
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
fn push_paths(lines: &mut Vec<String>, label: &str, paths: &[String], total: usize) {
    let shown: Vec<String> = tail(paths.to_vec())
        .iter()
        .map(|path| shown_path(path))
        .collect();
    let heading = capped_heading(label, shown.len(), total.max(paths.len()));
    push_line(lines, &heading, &shown);
}

/// A list of commands under its heading, one per line: the newest
/// [`MAX_RENDERED_COMMANDS`] after de-duplicating on the whole command (a
/// repeat moves to the newest place), each as [`shown_command_in`]. Two
/// commands that show the same text are both listed. `total` is how many
/// there were before the list was cut to the newest, or less.
fn push_commands(
    lines: &mut Vec<String>,
    label: &str,
    commands: &[String],
    total: usize,
    roots: &[PathBuf],
) {
    let mut recent = Vec::new();
    for command in commands.iter().filter(|text| !text.trim().is_empty()) {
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
