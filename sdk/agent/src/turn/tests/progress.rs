//! What a running command prints before it ends: it joins its own step.

use super::support::*;
use crate::turn::{Block, ToolStatus};
use crate::AgentEvent;

fn progress(call_id: &str, chunk: &str) -> AgentEvent {
    AgentEvent::ToolProgress {
        call_id: call_id.to_string(),
        chunk: chunk.to_string(),
    }
}

fn printed(block: &Block) -> &str {
    match block {
        Block::ToolCall { progress, .. } => progress,
        other => panic!("not a step: {other:?}"),
    }
}

/// The lines join the running step in order, whether it is the active block
/// or was pushed out of it by text, and the result replaces them.
#[test]
fn lines_join_the_running_step_until_its_result_replaces_them() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.apply(&progress("c1", "one\n"));
    turn.apply(&progress("c1", "two\n"));
    assert_eq!(printed(turn.active_block.as_ref().unwrap()), "one\ntwo\n");

    turn.apply(&text_delta("Meanwhile.\n\n"));
    turn.apply(&progress("c1", "three\n"));
    assert_eq!(printed(&turn.running_steps[0]), "one\ntwo\nthree\n");

    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c1".to_string(),
        result: r#"{"code":"ok","summary":"exit=0"}"#.to_string(),
    });
    let steps = steps(&turn);
    assert_eq!(steps[0].1, ToolStatus::Done);
    let settled = turn
        .pending_blocks
        .iter()
        .find(|block| block.call_id() == Some("c1"))
        .unwrap();
    assert_eq!(printed(settled), "", "the result holds the output now");
}

/// A call that is not running shows nothing of what it prints: one that
/// ended, one settled by a stop, one that never started.
#[test]
fn lines_for_a_call_that_is_not_running_change_nothing() {
    let mut turn = turn();
    turn.apply(&progress("ghost", "x\n"));
    assert!(turn.active_block.is_none() && turn.pending_blocks.is_empty());

    turn.apply(&start_bash("c1"));
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c1".to_string(),
        result: r#"{"code":"ok","summary":"done"}"#.to_string(),
    });
    turn.apply(&progress("c1", "late\n"));
    assert!(turn
        .pending_blocks
        .iter()
        .all(|block| printed(block).is_empty()));

    turn.apply(&start_bash("c2"));
    turn.settle_running_steps("stopped");
    turn.apply(&progress("c2", "after the stop\n"));
    assert!(turn
        .pending_blocks
        .iter()
        .all(|block| printed(block).is_empty()));
}

/// Two calls in parallel keep their own lines.
#[test]
fn parallel_calls_keep_their_own_lines() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.apply(&start_bash("c2"));
    turn.apply(&progress("c1", "from one\n"));
    turn.apply(&progress("c2", "from two\n"));
    assert_eq!(printed(&turn.running_steps[0]), "from one\n");
    assert_eq!(printed(turn.active_block.as_ref().unwrap()), "from two\n");
}

/// A line printed says the call is still running: the live word stays
/// `Running`.
#[test]
fn a_line_keeps_the_live_word_running() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    let before = turn.live.phase.label();
    turn.apply(&progress("c1", "x\n"));
    assert_eq!(turn.live.phase.label(), before);
    assert_eq!(before, "Running");
}
