//! Reads the session journal lulu keeps in the run's workspace, through the
//! memory capability's own layout and reader: what the model's `edit` calls
//! came to. A pass rate over two runs cannot show a small effect; the number
//! of `edit` calls that failed in a run is a steadier signal of a prompt that
//! teaches the call better or worse.
//!
//! What is counted, exactly: calls to `edit` (or one of its aliases, below)
//! that ran or were denied and whose result was an error: the text was not
//! found, matched twice, the file was too large, a permission denial. What the
//! journal never sees is not counted: a call whose arguments were not valid
//! JSON, and a repeated call the run refused before it ran. A denial such as
//! "read it before editing it" is counted although it is a read-order slip,
//! not a bad `old_str`.

use std::path::Path;

use agent::capabilities_core::history::{self, HistoryEvent, HistoryKind};
use agent::capabilities_core::{SessionLayout, ToolIdentity};
use capability_memory::WORKSPACE_SESSIONS_DIR;

/// The names the run loop maps to `edit` when a weak model calls one of them
/// (`tool_alias` in `sdk/agent/src/runtime/tool_recovery.rs`). The journal
/// records the name the model used, not `edit`, so these are counted too.
/// A test pins this list to the SDK's table.
const EDIT_ALIASES: [&str; 6] = [
    "str_replace_editor",
    "str_replace",
    "str_replace_based_edit_tool",
    "text_editor",
    "edit_file",
    "apply_patch",
];

/// Whether `event` is a call to `edit` or an alias of it that ended in error.
fn is_failed_edit(event: &HistoryEvent) -> bool {
    let is_edit = event.tool.as_deref().is_some_and(|tool| {
        ToolIdentity::parse(tool) == Some(ToolIdentity::Edit) || EDIT_ALIASES.contains(&tool)
    });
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
    fn an_alias_of_edit_is_counted_under_the_name_the_model_used() {
        let workspace = tempfile::tempdir().expect("a workspace");
        for alias in EDIT_ALIASES {
            record_tool(workspace.path(), "one", alias, true);
        }
        // An alias of another tool is not an edit.
        record_tool(workspace.path(), "one", "write_file", true);
        assert_eq!(failed_edits(workspace.path()), EDIT_ALIASES.len());
    }

    /// The quoted names in the patterns of a `tool_alias` arm's text (an arm's
    /// patterns start at its first quote).
    fn quoted(arm: &str) -> Vec<&str> {
        arm.find('"')
            .map(|at| arm[at..].split('"').skip(1).step_by(2).collect())
            .unwrap_or_default()
    }

    /// The names of every arm of `tool_alias`'s body that ends in
    /// `ToolIdentity::Edit`, one list per arm.
    fn edit_arms(body: &str) -> Vec<Vec<&str>> {
        let arms: Vec<&str> = body.split("=>").collect();
        (1..arms.len())
            .filter(|&at| {
                let result = arms[at].split('"').next().unwrap_or_default();
                result.contains("ToolIdentity::Edit")
            })
            .map(|at| quoted(arms[at - 1]))
            .collect()
    }

    /// The aliases are the names of the SDK's `tool_alias` arms for `edit`; the
    /// table is private to the agent crate, so this reads its source and fails
    /// when the list here and there drift apart, whatever the number of arms.
    #[test]
    fn the_alias_list_is_the_sdks() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../sdk/agent/src/runtime/tool_recovery.rs");
        let source = std::fs::read_to_string(path).expect("the SDK's alias table");
        let body = source
            .split("fn tool_alias")
            .nth(1)
            .and_then(|rest| rest.split("\n}").next())
            .expect("the SDK has a tool_alias function");
        let arms = edit_arms(body);
        assert!(!arms.is_empty(), "tool_alias has no arm for edit: {body}");
        let mut names: Vec<&str> = arms.concat();
        names.sort_unstable();
        let mut pinned = EDIT_ALIASES.to_vec();
        pinned.sort_unstable();
        assert_eq!(names, pinned);
    }

    /// The reader of the table sees a second arm for `edit`, and one written
    /// with a block.
    #[test]
    fn every_arm_for_edit_is_read_from_the_table() {
        let body = r#"(name: &str) {
    Some(match name {
        "a" | "b" => ToolIdentity::Edit,
        "c" => ToolIdentity::Write,
        "d" => {
            ToolIdentity::Edit
        }
        "e" | "f" => ToolIdentity::Edit,
        _ => return None,
    })"#;
        assert_eq!(
            edit_arms(body),
            vec![vec!["a", "b"], vec!["d"], vec!["e", "f"]]
        );
        assert!(
            edit_arms("Some(match name { \"c\" => ToolIdentity::Write, _ => return None })")
                .is_empty()
        );
    }

    #[test]
    fn the_sessions_of_a_workspace_are_summed() {
        let workspace = tempfile::tempdir().expect("a workspace");
        let root = workspace.path();
        record_tool(root, "one", "edit", true);
        record_tool(root, "two", "edit", true);
        record_tool(root, "two", "str_replace", true);
        // A session with no journal, and a stray file, add nothing.
        std::fs::create_dir_all(root.join(WORKSPACE_SESSIONS_DIR).join("three")).expect("a dir");
        std::fs::write(root.join(WORKSPACE_SESSIONS_DIR).join("stray.txt"), "x").expect("a file");

        assert_eq!(failed_edits(root), 3);
        assert_eq!(failed_edits(&root.join("elsewhere")), 0);
    }
}
