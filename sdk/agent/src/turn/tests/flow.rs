//! Steps from start to end, and who settles one that has none.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::support::*;
use crate::turn::{Block, ToolStatus};
use crate::{present, AgentEvent};

fn end_ok(call_id: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: call_id.to_string(),
        result: r#"{"code":"ok","summary":"done"}"#.to_string(),
        held: None,
    }
}

/// A call whose block left the active area before its end (a text delta
/// opened a block of its own) stays running while the text streams and is
/// taken once, settled, in its `ToolStart`'s words.
#[test]
fn a_step_pushed_out_by_text_settles_once() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.apply(&text_delta("Running it now.\n\n"));
    assert_eq!(turn.running_steps.len(), 1, "the step waits running");
    assert!(
        turn.pending_blocks.iter().all(|b| !b.is_running_step()),
        "a running step is never taken"
    );

    turn.apply(&end_ok("c1"));
    assert!(turn.running_steps.is_empty());
    let steps = steps(&turn);
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0].1, ToolStatus::Done);
    assert!(turn.started("c1").is_none());
}

/// Two calls in parallel: each is taken once, settled, whichever order they
/// end in.
#[test]
fn steps_in_parallel_settle_once_each() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.apply(&start_bash("c2"));
    assert_eq!(turn.running_steps.len(), 1);
    turn.apply(&end_ok("c2"));
    turn.apply(&end_ok("c1"));
    let ids: Vec<String> = steps(&turn).into_iter().map(|(id, ..)| id).collect();
    assert_eq!(ids, ["c2", "c1"], "taken as they settled");
    assert!(steps(&turn)
        .iter()
        .all(|(_, status, _)| *status == ToolStatus::Done));
}

/// The state of a step comes from its result: a failure is `Error`.
#[test]
fn a_failed_result_settles_the_step_as_failed() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c1".to_string(),
        result: r#"{"code":"error","error":"boom"}"#.to_string(),
        held: None,
    });
    assert_eq!(steps(&turn)[0].1, ToolStatus::Error);
}

/// An end that never had a start has no words to show.
#[test]
fn an_end_with_no_start_adds_nothing() {
    let mut turn = turn();
    turn.apply(&end_ok("ghost"));
    assert!(turn.pending_blocks.is_empty());
}

/// A call the gate refuses with no question (Bypass denying a line that
/// wipes a disk) ends as any failed call does, its step saying why in the
/// tool's words, and the turn goes on: nothing here is a user's deny.
#[test]
fn a_call_the_gate_refused_ends_as_a_failed_step_that_says_why() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    let result = r#"{"code":"error","error":"denied: deletes your home directory (~)"}"#;
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c1".to_string(),
        result: result.to_string(),
        held: None,
    });
    let steps = steps(&turn);
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0].1, ToolStatus::Error);
    assert_eq!(steps[0].2.as_deref(), Some(result));
    assert!(!present::is_unfinished_step(result), "not a user's deny");
    let rows = present::output(present::StepSource::Shell, true, result);
    assert!(
        rows.iter()
            .any(|row| row.error && row.text.contains("denied: deletes your home directory (~)")),
        "{rows:?}"
    );
}

/// A deny settles the call's step at once, whether its start arrived before
/// the permission request or after it: one failed step that says why, none
/// running, whatever arrives for it after the deny.
#[test]
fn a_denied_call_settles_in_either_order() {
    for start_first in [true, false] {
        let mut turn = turn();
        let unstarted = {
            let args = serde_json::json!({ "command": "echo hi" });
            crate::turn::Unstarted::new(
                "bash".to_string(),
                capabilities_core::tool_label("bash", &args),
                args,
            )
        };
        if start_first {
            turn.apply(&start_bash("c1"));
        }
        turn.deny("c1", Some(unstarted));
        if !start_first {
            turn.apply(&start_bash("c1"));
        }
        turn.apply(&AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: r#"{"code":"error","error":"denied"}"#.to_string(),
            held: None,
        });
        turn.apply(&stopped());
        turn.apply(&AgentEvent::TurnIdle);

        let steps = steps(&turn);
        assert_eq!(steps.len(), 1, "start first: {start_first}: {steps:?}");
        assert_eq!(steps[0].1, ToolStatus::Error);
        assert_eq!(
            steps[0].2.as_deref(),
            Some(present::unfinished_step(present::STEP_DENIED).as_str())
        );
        assert!(turn.started("c1").is_none());
    }
}

/// Two calls in parallel and a deny of either: the steps read in the order
/// the calls started, the denied one saying why and the other stopped with
/// the turn, never in the order they settled.
#[test]
fn a_deny_with_calls_in_parallel_reads_in_start_order() {
    for denied in ["c1", "c2"] {
        let mut turn = turn();
        turn.apply(&start_bash("c1"));
        turn.apply(&start_bash("c2"));
        turn.apply(&ask_bash(denied));
        turn.deny(denied, None);
        turn.apply(&stopped());
        turn.apply(&AgentEvent::TurnIdle);

        let steps = steps(&turn);
        let ids: Vec<&str> = steps.iter().map(|(id, ..)| id.as_str()).collect();
        assert_eq!(ids, ["c1", "c2"], "{denied} denied: {steps:?}");
        for (call_id, status, result) in &steps {
            let why = if call_id == denied {
                present::STEP_DENIED
            } else {
                present::STEP_STOPPED
            };
            assert_eq!(*status, ToolStatus::Error, "{denied} denied: {call_id}");
            assert_eq!(
                result.as_deref(),
                Some(present::unfinished_step(why).as_str()),
                "{denied} denied: {call_id}"
            );
        }
    }
}

/// A call settled by a deny starts nothing when its start arrives late, and
/// the phase does not move for it.
#[test]
fn a_start_for_a_settled_call_starts_nothing() {
    let mut turn = turn();
    turn.deny(
        "c1",
        Some(crate::turn::Unstarted::new(
            "bash".to_string(),
            capabilities_core::tool_label("bash", &serde_json::json!({})),
            serde_json::json!({}),
        )),
    );
    let phase = turn.live.phase.clone();
    let applied = turn.apply(&start_bash("c1"));
    assert_eq!(applied.started, None);
    assert!(turn.active_block.is_none());
    assert_eq!(turn.live.phase, phase);
}

/// A call's label stays what its `ToolStart` said, for the question that
/// asks about it.
#[test]
fn a_started_call_keeps_its_label() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    let started = turn.started("c1").expect("started");
    assert_eq!(started.name, "bash");
    assert!(matches!(
        turn.active_block,
        Some(Block::ToolCall {
            status: ToolStatus::Running,
            ..
        })
    ));
}

fn ask_call(turn: &mut Turn, call_id: &str, command: &str, ago_ms: u64) {
    let args = serde_json::json!({ "command": command });
    turn.announce(
        call_id,
        crate::turn::Unstarted {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &args),
            args,
            since: std::time::Instant::now().checked_sub(std::time::Duration::from_millis(ago_ms)),
        },
    );
}

/// A call announced by its permission request and then denied, before its
/// start arrived, keeps its time: since the request.
#[test]
fn a_denied_announced_call_keeps_its_time() {
    let mut turn = turn();
    ask_call(&mut turn, "c1", "make", 250);
    turn.settle_unfinished("c1", crate::turn::UnfinishedStep::Denied, None);
    let Some(Block::ToolCall {
        elapsed_ms: Some(ms),
        status,
        result,
        ..
    }) = turn.pending_blocks.last()
    else {
        panic!("{:?}", turn.pending_blocks);
    };
    assert!(*ms >= 250, "{ms}");
    assert_eq!(*status, ToolStatus::Error);
    assert_eq!(
        result.as_deref(),
        Some(present::unfinished_step(present::STEP_DENIED).as_str())
    );
    // Its start, when it comes, changes nothing.
    assert_eq!(turn.apply(&start_bash("c1")).started, None);
}

/// A stop settles the started calls and those only announced together, in
/// the order they began, not in the order of their ids.
#[test]
fn a_stop_settles_started_and_announced_calls_in_start_order() {
    let mut turn = turn();
    ask_call(&mut turn, "z-first", "one", 900);
    turn.apply(&start_bash("m-second"));
    ask_call(&mut turn, "a-third", "three", 0);
    turn.apply(&stopped());
    let ids: Vec<String> = steps(&turn).into_iter().map(|(id, ..)| id).collect();
    assert_eq!(ids, ["z-first", "m-second", "a-third"]);
}

/// A call announced and then started is a started call.
#[test]
fn a_start_ends_the_announcement() {
    let mut turn = turn();
    ask_call(&mut turn, "c1", "make", 10);
    assert!(turn.announced("c1").is_some());
    turn.apply(&start_bash("c1"));
    assert!(turn.announced("c1").is_none());
    assert!(turn.started("c1").is_some());
}

/// The agent going away leaves the steps, stopped, and nothing of the answer
/// still held back: it will not be judged, so it is not sent.
#[test]
fn an_abandoned_turn_leaves_only_its_stopped_steps() {
    let mut turn = turn();
    turn.apply(&text_delta("Settled before the call.\n\n"));
    turn.apply(&start_bash("c1"));
    turn.apply(&text_delta("a draft that may be rejected"));
    turn.apply(&thinking("hm"));
    let steps = turn.abandon();
    assert!(matches!(
        steps.as_slice(),
        [Block::ToolCall {
            status: ToolStatus::Error,
            ..
        }]
    ));
    assert!(turn.pending_blocks.is_empty());
    assert!(turn.active_block.is_none());
    assert!(!turn.live.streaming);
}
