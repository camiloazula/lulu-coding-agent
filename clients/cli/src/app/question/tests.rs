use std::path::Path;

use serde_json::json;

use super::*;

/// The approval for `tool(args)`, named by the label its `ToolStart` carried.
fn prompt(tool: &str, args: Value, workspace: &Path) -> ApprovalPrompt {
    let label = crate::registration::label_of(tool, &args);
    ApprovalPrompt::new(1, tool.to_string(), args, None, workspace).with_label(label)
}

/// Each choice's letter is a key action, and the action finds the choice
/// again (the choices themselves are `agent::question`'s).
#[test]
fn each_choice_has_its_key_action() {
    for (choice, action) in [
        (Choice::AllowOnce, Action::Allow),
        (Choice::AllowForSession, Action::AllowForSession),
        (Choice::Deny, Action::Deny),
    ] {
        assert_eq!(action_of(choice), action);
        assert_eq!(choice_of(action), Some(choice));
    }
    assert_eq!(choice_of(Action::Move), None);
}

/// A title the registry's labels add to: an MCP call asks in its step's own
/// words, which only the terminal's registry knows.
#[test]
fn a_registered_tool_asks_in_its_own_words() {
    let w = Path::new("/nowhere");
    for (tool, args, title) in [
        (
            "browser_navigate",
            json!({"url": "https://docs.rs/ratatui"}),
            "Browse docs.rs/ratatui?",
        ),
        (
            "mcp_call_tool",
            json!({"server": "github", "tool": "create_issue"}),
            "Create issue github?",
        ),
    ] {
        assert_eq!(prompt(tool, args, w).title(), title, "{tool}");
    }
    let run = prompt("bash", json!({"command": "ls"}), w);
    assert_eq!(
        run.reason(Mode::Default).as_deref(),
        Some("default mode asks before commands")
    );
    assert_eq!(run.reason(Mode::Bypass), None);
}

/// A command previews its lines (three at most) and its folder.
#[test]
fn a_command_takes_the_rows_of_its_lines_and_folder() {
    let one = prompt("bash", json!({"command": "cargo test"}), Path::new("/w"));
    assert_eq!(one.preview_rows(), 2, "the command and its folder");
    let long = prompt("bash", json!({"command": "a\nb\nc\nd\ne"}), Path::new("/w"));
    assert_eq!(
        long.preview_rows(),
        3 + 1 + 1,
        "three lines, the rest, the folder"
    );
    let none = prompt("bash", json!({}), Path::new("/w"));
    assert_eq!(none.preview_rows(), 2);
}

/// An edit's preview is drawn as a diff, folded after a few rows.
#[test]
fn an_edit_takes_the_rows_of_its_diff() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("a.rs"), "one\ntwo\ntwo\n").unwrap();
    let edit = prompt(
        "edit",
        json!({"path": "a.rs", "old_str": "one", "new_str": "three"}),
        dir.path(),
    );
    let diff = edit.diff(80).expect("a diff");
    assert_eq!((diff.added, diff.removed), (1, 1));
    assert_eq!(edit.preview_rows(), 1 + diff.rows.len());
    let summary = prompt("edit", json!({"path": "gone.rs"}), dir.path());
    assert!(summary.diff(80).is_none());
    assert_eq!(summary.preview_rows(), 1);
}
