//! Resuming a deferred run: the pending calls, and the decisions a resume refuses.

use super::*;

fn call(id: &str) -> Part {
    Part::ToolCall {
        id: id.into(),
        name: "write".into(),
        args: serde_json::json!({"n": id}),
    }
}

fn result(id: &str) -> Part {
    Part::ToolResult {
        call_id: id.into(),
        content: "ok".into(),
    }
}

fn ids(calls: &[PendingCall]) -> Vec<&str> {
    calls.iter().map(|call| call.id.as_str()).collect()
}

fn decide(id: &str) -> CallDecision {
    CallDecision {
        call_id: id.into(),
        decision: ResumeDecision::Approve,
    }
}

#[test]
fn every_call_of_a_trailing_assistant_message_is_pending() {
    let history = vec![
        Message::user("go"),
        Message::new(Role::Assistant, vec![call("a"), call("b")]),
    ];
    let pending = pending_calls(&history);
    assert_eq!(ids(&pending), ["a", "b"]);
    assert_eq!(pending[0].args, serde_json::json!({"n": "a"}));
}

#[test]
fn answered_calls_are_not_pending_even_across_messages() {
    let history = vec![
        Message::user("go"),
        Message::new(Role::Assistant, vec![call("a"), call("b"), call("c")]),
        Message::new(Role::User, vec![result("a")]),
        Message::new(Role::User, vec![result("c")]),
    ];
    assert_eq!(ids(&pending_calls(&history)), ["b"]);
}

#[test]
fn nothing_is_pending_once_the_conversation_moved_on() {
    let finished = vec![Message::user("go"), Message::assistant_text("done")];
    assert!(pending_calls(&finished).is_empty());
    let all_answered = vec![
        Message::new(Role::Assistant, vec![call("a")]),
        Message::new(Role::User, vec![result("a")]),
    ];
    assert!(pending_calls(&all_answered).is_empty());
    let new_prompt = vec![
        Message::new(Role::Assistant, vec![call("a")]),
        Message::user("never mind"),
    ];
    assert!(pending_calls(&new_prompt).is_empty());
    assert!(pending_calls(&[]).is_empty());
}

#[test]
fn a_resume_rejects_a_history_with_nothing_pending() {
    let history = vec![Message::user("go"), Message::assistant_text("done")];
    let error = plan_resume(&history, vec![decide("a")]).unwrap_err();
    assert!(matches!(error, RunError::Resume(_)), "{error}");
}

#[test]
fn a_resume_rejects_unknown_and_duplicate_decisions() {
    let history = vec![Message::new(Role::Assistant, vec![call("a")])];
    let unknown = plan_resume(&history, vec![decide("zzz")]).unwrap_err();
    assert!(unknown.to_string().contains("`zzz`"), "{unknown}");
    let twice = plan_resume(&history, vec![decide("a"), decide("a")]).unwrap_err();
    assert!(twice.to_string().contains("more than one"), "{twice}");
}

#[test]
fn a_resume_may_leave_pending_calls_undecided() {
    let history = vec![Message::new(Role::Assistant, vec![call("a"), call("b")])];
    let plan = plan_resume(&history, vec![decide("b")]).expect("valid resume");
    assert_eq!(ids(&plan.calls), ["a", "b"]);
    assert_eq!(plan.decisions.len(), 1);
    assert_eq!(plan.decisions.get("b"), Some(&ResumeDecision::Approve));
}
