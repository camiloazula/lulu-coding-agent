use std::path::Path;

use serde_json::json;

use super::*;

/// The approval for `tool(args)`, named by the label its `ToolStart` carried.
fn prompt(tool: &str, args: Value, workspace: &Path) -> ApprovalPrompt {
    let label = crate::registration::label_of(tool, &args);
    ApprovalPrompt::new(1, tool.to_string(), args, None, workspace).with_label(label)
}

#[test]
fn each_choice_has_its_letter_action_and_answer() {
    for (choice, action, answer) in [
        (Choice::AllowOnce, Action::Allow, ApprovalAnswer::AllowOnce),
        (
            Choice::AllowForSession,
            Action::AllowForSession,
            ApprovalAnswer::AllowForSession,
        ),
        (Choice::Deny, Action::Deny, ApprovalAnswer::Deny),
    ] {
        assert_eq!(choice.action(), action);
        assert_eq!(Choice::of(action), Some(choice));
        assert_eq!(choice.answer(), answer);
    }
    assert_eq!(Choice::of(Action::Move), None);
}

/// The session choice is offered only with a rule to keep.
#[test]
fn the_session_choice_follows_the_rule() {
    let mut with_rule = prompt("bash", json!({"command": "ls"}), Path::new("/w"));
    assert_eq!(with_rule.choices(), [Choice::AllowOnce, Choice::Deny]);
    with_rule.session_rule = Some("ls".to_string());
    assert_eq!(
        with_rule.choices(),
        [Choice::AllowOnce, Choice::AllowForSession, Choice::Deny]
    );
    assert_eq!(with_rule.focused(), Choice::AllowOnce);
    with_rule.move_focus(true);
    assert_eq!(with_rule.focused(), Choice::AllowForSession);
}

#[test]
fn a_title_and_a_reason_per_kind_of_call() {
    let w = Path::new("/nowhere");
    let cases = [
        ("bash", json!({"command": "ls"}), "Run a command?"),
        ("edit", json!({"path": "x.rs"}), "Edit a file?"),
        (
            "write",
            json!({"path": "x.rs", "content": "a"}),
            "Create a file?",
        ),
        // A fetch and a browser call ask in their step's own words.
        (
            "web_fetch",
            json!({"url": "https://docs.rs/ratatui"}),
            "Fetch docs.rs/ratatui?",
        ),
        (
            "browser_navigate",
            json!({"url": "https://docs.rs/ratatui"}),
            "Browse docs.rs/ratatui?",
        ),
        ("use_skill", json!({"skill": "s"}), "Use a skill?"),
        (
            "mcp_call_tool",
            json!({"server": "github", "tool": "create_issue"}),
            "Create issue github?",
        ),
    ];
    for (tool, args, title) in cases {
        assert_eq!(prompt(tool, args, w).title(), title, "{tool}");
    }
    let run = prompt("bash", json!({"command": "ls"}), w);
    assert_eq!(
        run.reason(Mode::Default).as_deref(),
        Some("default mode asks before commands")
    );
    assert_eq!(
        run.reason(Mode::Auto).as_deref(),
        Some("auto mode did not clear this")
    );
    assert_eq!(run.reason(Mode::Bypass), None);
    let edit = prompt("edit", json!({"path": "x.rs"}), w);
    assert_eq!(
        edit.reason(Mode::Default).as_deref(),
        Some("default mode asks before edits")
    );
    let skill = prompt("use_skill", json!({}), w);
    assert_eq!(
        skill.reason(Mode::Bypass).as_deref(),
        Some("project skills ask before they run"),
        "a skill asks in any mode"
    );
}

/// A command previews its lines (three at most) and its folder.
#[test]
fn a_command_previews_its_lines_and_folder() {
    let one = prompt("bash", json!({"command": "cargo test"}), Path::new("/w"));
    match &one.preview {
        Preview::Command { lines, dir } => {
            assert_eq!(lines, &["cargo test"]);
            assert_eq!(dir, "/w");
        }
        other => panic!("{other:?}"),
    }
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

/// An edit is previewed as a diff only when it would apply: its old text
/// once in a readable file. Otherwise one line sums it up.
#[test]
fn an_edit_is_a_diff_only_when_it_would_apply() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("a.rs"), "one\ntwo\ntwo\n").unwrap();
    let edit = |old: &str| {
        prompt(
            "edit",
            json!({"path": "a.rs", "old_str": old, "new_str": "three"}),
            dir.path(),
        )
    };
    match &edit("one").preview {
        Preview::File {
            before: Some(before),
            after,
            ..
        } => {
            assert_eq!(before, "one\ntwo\ntwo\n");
            assert_eq!(after, "three\ntwo\ntwo\n");
        }
        other => panic!("{other:?}"),
    }
    for old in ["two", "", "missing"] {
        assert!(
            matches!(edit(old).preview, Preview::Summary(_)),
            "{old:?}: not once"
        );
    }
    let missing = prompt(
        "edit",
        json!({"path": "b.rs", "old_str": "x", "new_str": "y"}),
        dir.path(),
    );
    assert!(matches!(missing.preview, Preview::Summary(_)));
    let diff = edit("one").diff(80).expect("a diff");
    assert_eq!((diff.added, diff.removed), (1, 1));
    assert_eq!(edit("one").preview_rows(), 1 + diff.rows.len());
}

/// A write over a file is an edit of it; a new file is created; a path
/// that exists but cannot be read (a folder) has no diff.
#[test]
fn a_write_previews_a_new_or_a_changed_file() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("a.rs"), "old\n").unwrap();
    std::fs::create_dir(dir.path().join("folder")).unwrap();
    let write = |path: &str| {
        prompt(
            "write",
            json!({"path": path, "content": "new\n"}),
            dir.path(),
        )
    };
    assert!(matches!(
        write("a.rs").preview,
        Preview::File {
            before: Some(_),
            ..
        }
    ));
    assert!(matches!(
        write("b.rs").preview,
        Preview::File { before: None, .. }
    ));
    assert!(matches!(write("folder").preview, Preview::Summary(_)));
    let nothing = prompt("write", json!({"path": "c.rs"}), dir.path());
    assert!(matches!(nothing.preview, Preview::Summary(_)), "no content");
}
