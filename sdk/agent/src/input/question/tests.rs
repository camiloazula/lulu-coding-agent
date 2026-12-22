use std::path::Path;

use serde_json::{json, Value};

use super::*;
use crate::turn::{Block, ToolStatus};

fn prompt(tool: &str, args: Value, workspace: &Path) -> Prompt {
    Prompt::new(1, tool.to_string(), args, None, workspace)
}

#[test]
fn each_choice_has_its_answer_and_the_safe_one_denies() {
    assert_eq!(
        ApprovalChoice::AllowOnce.answer(),
        ApprovalAnswer::AllowOnce
    );
    assert_eq!(
        ApprovalChoice::AllowForSession.answer(),
        ApprovalAnswer::AllowForSession
    );
    assert_eq!(ApprovalChoice::Deny.answer(), ApprovalAnswer::Deny);
    assert_eq!(
        ApprovalChoice::SAFE,
        ApprovalChoice::Deny,
        "a question dismissed is never answered yes"
    );
}

/// The session choice is offered only with a rule to keep.
#[test]
fn the_session_choice_follows_the_rule() {
    let mut with_rule = prompt("bash", json!({"command": "ls"}), Path::new("/w"));
    assert_eq!(
        with_rule.choices(),
        [ApprovalChoice::AllowOnce, ApprovalChoice::Deny]
    );
    assert_eq!(with_rule.allow_for_session(), None);
    with_rule.session_rule = Some("ls".to_string());
    assert_eq!(
        with_rule.choices(),
        [
            ApprovalChoice::AllowOnce,
            ApprovalChoice::AllowForSession,
            ApprovalChoice::Deny
        ]
    );
    assert_eq!(
        with_rule.allow_for_session().as_deref(),
        Some("Allow ls for this session")
    );
    assert_eq!(with_rule.focused(), ApprovalChoice::AllowOnce);
    with_rule.move_focus(true);
    assert_eq!(with_rule.focused(), ApprovalChoice::AllowForSession);
    with_rule.move_focus(true);
    with_rule.move_focus(true);
    assert_eq!(
        with_rule.focused(),
        ApprovalChoice::Deny,
        "stops at the end"
    );
    for _ in 0..4 {
        with_rule.move_focus(false);
    }
    assert_eq!(
        with_rule.focused(),
        ApprovalChoice::AllowOnce,
        "and at the start"
    );
}

#[test]
fn a_title_and_a_reason_per_kind_of_call() {
    let nowhere = Path::new("/nowhere");
    let cases = [
        ("bash", json!({"command": "ls"}), "Run a command?"),
        ("edit", json!({"path": "x.rs"}), "Edit a file?"),
        (
            "write",
            json!({"path": "x.rs", "content": "a"}),
            "Create a file?",
        ),
        // A fetch asks in its step's own words.
        (
            "web_fetch",
            json!({"url": "https://docs.rs/ratatui"}),
            "Fetch docs.rs/ratatui?",
        ),
        ("use_skill", json!({"skill": "s"}), "Use a skill?"),
    ];
    for (tool, args, title) in cases {
        assert_eq!(prompt(tool, args, nowhere).title(), title, "{tool}");
    }
    let run = prompt("bash", json!({"command": "ls"}), nowhere);
    assert_eq!(
        run.reason(PermissionMode::Manual).as_deref(),
        Some("manual mode asks before commands")
    );
    assert_eq!(
        run.reason(PermissionMode::Auto).as_deref(),
        Some("auto mode did not clear this")
    );
    assert_eq!(run.reason(PermissionMode::Bypass), None);
    let edit = prompt("edit", json!({"path": "x.rs"}), nowhere);
    assert_eq!(
        edit.reason(PermissionMode::Manual).as_deref(),
        Some("manual mode asks before edits")
    );
    let skill = prompt("use_skill", json!({}), nowhere);
    assert_eq!(
        skill.reason(PermissionMode::Bypass).as_deref(),
        Some("project skills ask before they run"),
        "a skill asks in any mode"
    );
}

/// A command previews its lines and its folder.
#[test]
fn a_command_previews_its_lines_and_folder() {
    let one = prompt("bash", json!({"command": "cargo test"}), Path::new("/w"));
    match &one.preview {
        Preview::Command { lines, dir } => {
            assert_eq!(lines, &["cargo test"]);
            // Windows spells a folder with `\` throughout.
            assert_eq!(dir, if cfg!(windows) { r"\w" } else { "/w" });
        }
        other => panic!("{other:?}"),
    }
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

/// A deny settles the call's step as denied now, and stops the turn; an
/// allow settles nothing and does not stop it.
#[test]
fn a_deny_settles_the_step_and_stops_the_turn_and_an_allow_does_neither() {
    let call = |mut transcript: Transcript| {
        transcript.begin(None);
        transcript.apply(&crate::AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &json!({"command": "ls"})),
            args: json!({"command": "ls"}),
            call_id: "c1".to_string(),
        });
        transcript
    };
    let ask =
        || prompt("bash", json!({"command": "ls"}), Path::new("/w")).with_call_id("c1".to_string());

    let mut allowed = call(Transcript::new());
    let ops = ask().answer(ApprovalChoice::AllowOnce, &mut allowed);
    assert!(matches!(
        ops.as_slice(),
        [AgentOp::ApprovalResponse {
            approval_id: 1,
            answer: ApprovalAnswer::AllowOnce
        }]
    ));
    assert!(!allowed.is_settled("c1"), "the call still runs");

    let mut denied = call(Transcript::new());
    let ops = ask().answer(ApprovalChoice::SAFE, &mut denied);
    assert!(matches!(
        ops.as_slice(),
        [
            AgentOp::ApprovalResponse {
                approval_id: 1,
                answer: ApprovalAnswer::Deny
            },
            AgentOp::CancelDenied
        ]
    ));
    assert!(denied.is_settled("c1"));
    let turns = denied.turns();
    let settled = turns[0].blocks.iter().find_map(|block| match block {
        Block::ToolCall { status, result, .. } => {
            Some((*status, result.clone().unwrap_or_default()))
        }
        _ => None,
    });
    let (status, result) = settled.expect("the step");
    assert_eq!(status, ToolStatus::Error);
    assert!(result.contains(present::STEP_DENIED), "{result}");
}

/// What made the gate judge a command risky is one row each, the same words
/// in every frontend: the reason, then the argument it is about, then what
/// to do instead where the guard knows a way out.
#[test]
fn the_findings_are_rows_under_the_command() {
    let finding = |reason: &str, target: Option<&str>, instead: Option<&str>| RiskFinding {
        rule: "delete".to_string(),
        reason: reason.to_string(),
        target: target.map(str::to_string),
        instead: instead.map(str::to_string),
    };
    let risky = prompt(
        "bash",
        json!({"command": "rm -rf ~ && sudo reboot && git reset --hard"}),
        Path::new("/w"),
    )
    .with_findings(vec![
        finding("deletes your home directory", Some("~"), None),
        finding("restarts the computer", None, None),
        finding(
            "throws away uncommitted changes",
            None,
            Some("stash the changes first (`git stash`)"),
        ),
        finding(
            "deletes untracked files",
            Some("."),
            Some("list what would go first"),
        ),
    ]);
    assert_eq!(
        risky.risk_rows(),
        [
            "deletes your home directory · ~".to_string(),
            "restarts the computer".to_string(),
            "throws away uncommitted changes · instead, stash the changes first (`git stash`)"
                .to_string(),
            "deletes untracked files · . · instead, list what would go first".to_string(),
        ]
    );
    assert_eq!(
        risky.choices(),
        [ApprovalChoice::AllowOnce, ApprovalChoice::Deny],
        "the gate named no session rule"
    );
    let safe = prompt("bash", json!({"command": "ls"}), Path::new("/w"));
    assert!(safe.risk_rows().is_empty());
}

/// How the guard read a command is on the question for a frontend to open
/// under `why am I asked?`: the guard's own account, one row per line, each
/// program with its arguments and where each lands, and what it found; the
/// command and the verdict, which the card shows already, are left out. A
/// call that is not a command has none.
#[test]
fn how_the_guard_read_a_command_is_on_the_question() {
    let risky = prompt(
        "bash",
        json!({"command": "rm -rf ~ && cat src/main.rs"}),
        Path::new("/w"),
    );
    let rows = risky.reading_rows();
    assert!(rows.iter().any(|row| row == "unit 1: rm"), "{rows:?}");
    assert!(rows.iter().any(|row| row == "unit 2: cat"), "{rows:?}");
    assert!(
        rows.iter()
            .any(|row| row.contains("~ (as a path: your home directory)")),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.contains("deletes your home directory")),
        "{rows:?}"
    );
    assert!(
        !rows
            .iter()
            .any(|row| row.starts_with("line (") || row.starts_with("verdict")),
        "{rows:?}"
    );
    let read = prompt("read", json!({"path": "src/main.rs"}), Path::new("/w"));
    assert!(read.reading_rows().is_empty());
}

/// Previewing a file on a share would open it, and send the server the user's
/// credentials before the question is answered.
#[cfg(windows)]
#[test]
fn a_file_on_a_share_is_not_read_to_preview_it() {
    let workspace = tempfile::tempdir().expect("a workspace");
    // The machine's own disk, reached as a share.
    let prompt = prompt(
        "write",
        json!({ "path": "//localhost/c$/Windows/win.ini", "content": "x" }),
        workspace.path(),
    );
    assert!(matches!(prompt.preview, Preview::Summary(_)));
}
