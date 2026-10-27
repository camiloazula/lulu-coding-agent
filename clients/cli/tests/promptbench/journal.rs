//! Reads the session journal lulu keeps in the run's workspace, through the
//! memory capability's own layout and reader: what the model's `edit` calls
//! came to. A pass rate over two runs cannot show a small effect; the number
//! of `edit` calls that failed in a run is a steadier signal of a prompt that
//! teaches the call better or worse.
//!
//! What is counted, exactly: calls to `edit` (under its own name or an
//! alias's: the journal records the tool that ran) that ran or were denied and
//! whose result was an error: the text was not found, matched twice, the file
//! was too large, a permission denial. What the journal never sees is not
//! counted: a call whose arguments were not valid JSON, and a repeated call
//! the run refused before it ran. A denial such as "read it before editing it"
//! is counted although it is a read-order slip, not a bad `old_str`.

use std::path::Path;

use agent::capabilities_core::history::{self, HistoryEvent, HistoryKind};
use agent::capabilities_core::{SessionLayout, ToolIdentity};
use capability_memory::WORKSPACE_SESSIONS_DIR;

/// Whether `event` is a call to `edit` that ended in error. The journal
/// records the tool that ran, so a call the model made under an alias
/// (`str_replace_editor`) is an `edit` here too. An alias is resolved only
/// when the run has the tool it maps to: without `edit` among its tools, the
/// unknown-tool error is journalled under the alias and not counted here; the
/// bench always registers `edit`.
fn is_failed_edit(event: &HistoryEvent) -> bool {
    let is_edit = event
        .tool
        .as_deref()
        .is_some_and(|tool| ToolIdentity::parse(tool) == Some(ToolIdentity::Edit));
    event.kind == HistoryKind::ToolCompleted && is_edit && event.status.as_deref() == Some("error")
}

/// How many `edit` calls failed across the sessions a run left in its
/// `workspace` (the directory lulu ran in, not its home). A workspace with no
/// journal (the run died before a tool ran) has none.
pub(crate) fn failed_edits(workspace: &Path) -> usize {
    let Ok(sessions) = std::fs::read_dir(workspace.join(WORKSPACE_SESSIONS_DIR)) else {
        return 0;
    };
    sessions
        .filter_map(Result::ok)
        .filter_map(|session| session.file_name().into_string().ok())
        .filter_map(|id| SessionLayout::under(Path::new(WORKSPACE_SESSIONS_DIR), &id))
        .filter_map(|layout| history::read_events_nofollow(workspace, &layout).ok())
        .flatten()
        .filter(is_failed_edit)
        .count()
}

/// Append a finished tool call to `workspace`'s journal for session `id`,
/// written the way the run loop writes it (`history::tool_event_from_result`
/// and `append_event_nofollow`), so a test reads what lulu would have left.
#[cfg(test)]
pub(crate) fn record_tool(workspace: &Path, id: &str, tool: &str, failed: bool) {
    use agent::capabilities_core::ToolResponse;
    let result = if failed {
        ToolResponse::<serde_json::Value>::error("old_str not found", "no changes made").to_json()
    } else {
        ToolResponse::ok("edited", serde_json::json!({ "path": "src/parse.rs" })).to_json()
    };
    let layout = SessionLayout::under(Path::new(WORKSPACE_SESSIONS_DIR), id).expect("a layout");
    let event = history::tool_event_from_result(
        id,
        "run",
        1,
        tool,
        &serde_json::json!({ "path": "src/parse.rs" }),
        &result,
    );
    history::append_event_nofollow(workspace, &layout, &event).expect("the journal takes it");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_edit_calls_that_ended_in_error_are_counted() {
        let workspace = tempfile::tempdir().expect("a workspace");
        let root = workspace.path();
        record_tool(root, "one", "edit", true);
        record_tool(root, "one", "edit", false);
        record_tool(root, "one", "read", true);
        record_tool(root, "one", "bash", true);
        record_tool(root, "one", "text_search", true);
        record_tool(root, "one", "edit", true);
        assert_eq!(failed_edits(root), 2);
    }

    #[test]
    fn a_failed_edit_in_another_kind_of_event_is_not_a_call() {
        let workspace = tempfile::tempdir().expect("a workspace");
        let layout = SessionLayout::under(Path::new(WORKSPACE_SESSIONS_DIR), "one").expect("ok");
        let mut errored = HistoryEvent::new("one", "run", 1, HistoryKind::TurnErrored);
        errored.tool = Some("edit".to_string());
        errored.status = Some("error".to_string());
        history::append_event_nofollow(workspace.path(), &layout, &errored).expect("appended");
        assert_eq!(failed_edits(workspace.path()), 0);
    }

    #[test]
    fn the_sessions_of_a_workspace_are_summed() {
        let workspace = tempfile::tempdir().expect("a workspace");
        let root = workspace.path();
        record_tool(root, "one", "edit", true);
        record_tool(root, "two", "edit", true);
        record_tool(root, "two", "edit", true);
        // A session with no journal, and a stray file, add nothing.
        std::fs::create_dir_all(root.join(WORKSPACE_SESSIONS_DIR).join("three")).expect("a dir");
        std::fs::write(root.join(WORKSPACE_SESSIONS_DIR).join("stray.txt"), "x").expect("a file");

        assert_eq!(failed_edits(root), 3);
        assert_eq!(failed_edits(&root.join("elsewhere")), 0);
    }
}
