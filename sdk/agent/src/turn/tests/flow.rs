//! Steps from start to end, and who settles one that has none.

use super::support::*;
use crate::turn::{Block, ToolStatus};
use crate::{present, AgentEvent};

fn end_ok(call_id: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: call_id.to_string(),
        result: r#"{"code":"ok","summary":"done"}"#.to_string(),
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

/// A deny settles the call's step at once, whether its start arrived before
/// the permission request or after it: one failed step that says why, none
/// running, whatever arrives for it after the deny.
#[test]
fn a_denied_call_settles_in_either_order() {
    for start_first in [true, false] {
        let mut turn = turn();
        let unstarted = {
            let args = serde_json::json!({ "command": "echo hi" });
            (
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
            result: r#"{"error":"denied"}"#.to_string(),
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
        Some((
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

/// A step that lost its end settles between the narration and the problem of
/// an incomplete turn, and the narration is still found.
#[test]
fn narration_is_found_past_a_step_that_lost_its_end() {
    let mut turn = turn();
    turn.apply(&text_delta("Checking."));
    turn.apply(&start_bash("c1"));
    turn.apply(&text_delta("Let me read the rest:"));
    turn.apply(&AgentEvent::TurnIncomplete {
        ending: crate::TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: String::new(),
            recovery_spent: false,
        },
    });
    let mut blocks = turn.release();
    assert_eq!(
        crate::turn::take_narration(&mut blocks),
        "Checking.Let me read the rest:"
    );
    assert!(matches!(
        blocks.as_slice(),
        [Block::ToolCall { .. }, Block::Incomplete { .. }]
    ));
}
