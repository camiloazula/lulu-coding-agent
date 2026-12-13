//! Results that would mislead: superseded reads, cut failures, stubbed copies, failed edits.

use super::*;

fn resolve(name: &str) -> Option<ToolIdentity> {
    ToolIdentity::parse(name)
}

fn call(id: &str, name: &str, path: &str) -> Message {
    Message::new(
        Role::Assistant,
        vec![Part::ToolCall {
            id: id.into(),
            name: name.into(),
            args: serde_json::json!({ "path": path }),
        }],
    )
}

fn result(id: &str, body: &str) -> Message {
    Message::new(
        Role::User,
        vec![Part::ToolResult {
            call_id: id.into(),
            content: body.into(),
        }],
    )
}

fn body(messages: &[Message], index: usize) -> String {
    match &messages[index].parts[0] {
        Part::ToolResult { content, .. } => content.to_string(),
        _ => unreachable!("a result"),
    }
}

const EDITED: &str = r#"{"code":"ok","summary":"EDITED a.rs"}"#;
const FAILED: &str =
    r#"{"code":"error","summary":"pattern not found","error":"old_str not found; nearest: 3: x"}"#;

/// A read before a landed change of its path is superseded, spelled
/// another way included; one after it, one of another path, and one
/// before a change that failed, stay.
#[test]
fn a_read_before_a_landed_change_is_superseded() {
    let mut messages = vec![
        call("r1", "read", "./src/../a.rs"),
        result("r1", "1: old"),
        call("r2", "read", "b.rs"),
        result("r2", "1: b"),
        call("e1", "edit", "a.rs"),
        result("e1", FAILED),
        call("e2", "edit", "a.rs"),
        result("e2", EDITED),
        call("r3", "read", "a.rs"),
        result("r3", "1: new"),
    ];
    assert!(supersede_reads(&mut messages, &resolve));
    assert_eq!(body(&messages, 1), superseded_stub("a.rs", 4));
    assert_eq!(body(&messages, 3), "1: b");
    assert_eq!(body(&messages, 9), "1: new");
    assert!(!supersede_reads(&mut messages, &resolve), "once");
}

/// A `write` of what the file already held changed nothing: a read of it
/// before stays whole.
#[test]
fn a_read_stands_after_a_write_that_changed_nothing() {
    let unchanged =
        r#"{"code":"ok","summary":"UNCHANGED a.rs: it already has exactly this content"}"#;
    let mut messages = vec![
        call("r1", "read", "a.rs"),
        result("r1", "1: old"),
        call("w1", "write", "a.rs"),
        result("w1", unchanged),
    ];
    assert!(!supersede_reads(&mut messages, &resolve));
    assert_eq!(body(&messages, 1), "1: old");
}

/// Failures older than the newest results are cut; the newest stay
/// whole until shedding asks for everything.
#[test]
fn failures_are_cut_once_answered() {
    let mut messages = vec![
        call("e1", "edit", "a.rs"),
        result("e1", FAILED),
        call("e2", "edit", "a.rs"),
        result("e2", FAILED),
    ];
    assert!(cut_failures(&mut messages, true));
    assert_eq!(
        body(&messages, 1),
        r#"{"code":"error","summary":"pattern not found"}"#
    );
    assert_eq!(body(&messages, 3), FAILED);
    assert!(shed_poisoned(&mut messages, &resolve));
    assert_eq!(body(&messages, 3), body(&messages, 1));
}

/// A failure that carries output (a command that ran and exited
/// non-zero) is what the model fixes from, and is never cut.
#[test]
fn a_failure_with_output_is_not_cut() {
    let ran = r#"{"code":"error","summary":"exit=101: test a fails","data":{"exit":101,"output":"assertion failed at src/a.rs:3"}}"#;
    let mut messages = vec![result("b1", ran), result("e1", FAILED), result("b2", ran)];
    assert!(cut_failures(&mut messages, true));
    assert_eq!(body(&messages, 0), ran);
    assert!(body(&messages, 1).starts_with(r#"{"code":"error","summary""#));
    assert!(!shed_poisoned(&mut messages, &resolve));
    assert_eq!(body(&messages, 2), ran);
}

fn call_with(id: &str, name: &str, args: serde_json::Value) -> Message {
    Message::new(
        Role::Assistant,
        vec![Part::ToolCall {
            id: id.into(),
            name: name.into(),
            args,
        }],
    )
}

/// An older result that a later result of the same exact call repeats
/// byte for byte is stubbed and the newest stays whole; another call's
/// identical body, a body that differs, a small one and a failure stay.
#[test]
fn an_older_copy_of_a_repeated_result_is_stubbed() {
    let big = "x".repeat(300);
    let other = "y".repeat(300);
    let args = || serde_json::json!({"command": "tail -n 5 job.log"});
    let mut messages = vec![
        call_with("p1", "bash", args()),
        result("p1", &big),
        call_with("q1", "bash", serde_json::json!({"command": "ls"})),
        result("q1", &big),
        call_with("p2", "bash", args()),
        result("p2", &other),
        call_with("p3", "bash", args()),
        result("p3", &other),
        call_with("p4", "bash", args()),
        result("p4", &other),
        call_with("s1", "bash", serde_json::json!({"command": "pwd"})),
        result("s1", "/tmp"),
        call_with("s2", "bash", serde_json::json!({"command": "pwd"})),
        result("s2", "/tmp"),
    ];
    assert!(supersede_repeats(&mut messages));
    assert_eq!(body(&messages, 1), big, "a different body follows it");
    assert_eq!(body(&messages, 3), big, "another call");
    assert!(is_stub(&body(&messages, 5)), "{}", body(&messages, 5));
    assert!(is_stub(&body(&messages, 7)));
    assert_eq!(body(&messages, 9), other, "the newest stays whole");
    assert_eq!(body(&messages, 11), "/tmp", "too small to stub");
    assert!(!supersede_repeats(&mut messages), "once");
    assert!(capabilities_core::budget::is_superseded_stub(
        &repeated_stub("bash")
    ));
}

/// Two failed edits of a path refuse the third; a read lifts it, a
/// landed change resets it, a denial and another path do not count.
#[test]
fn two_failed_edits_refuse_the_third_until_a_read() {
    let args = serde_json::json!({ "path": "a.rs" });
    let edit = Some(ToolIdentity::Edit);
    let mut streaks = EditStreaks::default();
    streaks.record(edit, &args, FAILED, false);
    streaks.record(edit, &args, FAILED, true);
    streaks.record(edit, &serde_json::json!({ "path": "b.rs" }), FAILED, false);
    assert_eq!(streaks.refusal(edit, &args), None);
    streaks.record(Some(ToolIdentity::Write), &args, FAILED, false);
    let refusal = streaks.refusal(edit, &args).expect("refused");
    assert_eq!(
        refusal,
        "read a.rs before editing it again: your last two edits of it failed"
    );
    assert!(streaks.refusal(Some(ToolIdentity::Read), &args).is_none());
    streaks.record(Some(ToolIdentity::Read), &args, "1: x", false);
    assert_eq!(streaks.refusal(edit, &args), None);
    streaks.record(edit, &args, FAILED, false);
    streaks.record(edit, &args, EDITED, false);
    streaks.record(edit, &args, FAILED, false);
    assert_eq!(streaks.refusal(edit, &args), None, "a landed edit resets");

    // A write that changed nothing is neither: it neither resets the
    // count of failed edits nor adds to it.
    let unchanged =
        r#"{"code":"ok","summary":"UNCHANGED a.rs: it already has exactly this content"}"#;
    streaks.record(Some(ToolIdentity::Read), &args, "1: x", false);
    streaks.record(edit, &args, FAILED, false);
    streaks.record(Some(ToolIdentity::Write), &args, unchanged, false);
    assert_eq!(streaks.refusal(edit, &args), None, "one failure still");
    streaks.record(edit, &args, FAILED, false);
    streaks.record(Some(ToolIdentity::Write), &args, unchanged, false);
    assert!(streaks.refusal(edit, &args).is_some(), "two failures stand");
}
