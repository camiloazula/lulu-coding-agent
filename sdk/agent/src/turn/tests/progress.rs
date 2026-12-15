//! What a running command prints before it ends: it joins its own step, and
//! stays there as a partial output when the step settles without its own.

use super::support::*;
use crate::turn::detail::{self, PieceTone};
use crate::turn::{Block, ToolStatus};
use crate::{present, AgentEvent};

fn progress(call_id: &str, chunk: &str) -> AgentEvent {
    AgentEvent::ToolProgress {
        call_id: call_id.to_string(),
        chunk: chunk.to_string(),
        spent: false,
    }
}

fn printed(block: &Block) -> &str {
    match block {
        Block::ToolCall { progress, .. } => &progress.text,
        other => panic!("not a step: {other:?}"),
    }
}

fn settled<'a>(turn: &'a Turn, call_id: &str) -> &'a Block {
    turn.pending_blocks
        .iter()
        .find(|block| block.call_id() == Some(call_id))
        .expect("the step settled")
}

fn rows(block: &Block) -> Vec<(String, PieceTone)> {
    detail::content(block)
        .lines()
        .into_iter()
        .map(|row| (row.text, row.tone))
        .collect()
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
        result: r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"output":"one\ntwo\nthree"}}"#
            .to_string(),
        held: None,
    });
    let steps = steps(&turn);
    assert_eq!(steps[0].1, ToolStatus::Done);
    assert_eq!(
        printed(settled(&turn, "c1")),
        "",
        "the result holds the output now"
    );
}

/// A call that never started, or ended, shows nothing of what it prints late.
#[test]
fn lines_for_a_call_that_is_not_running_change_nothing() {
    let mut turn = turn();
    turn.apply(&progress("ghost", "x\n"));
    assert!(turn.active_block.is_none() && turn.pending_blocks.is_empty());

    turn.apply(&start_bash("c1"));
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c1".to_string(),
        result: r#"{"code":"ok","summary":"done"}"#.to_string(),
        held: None,
    });
    turn.apply(&progress("c1", "late\n"));
    assert_eq!(printed(settled(&turn, "c1")), "");
}

/// A step stopped, denied or timed out keeps the lines it showed, and its
/// content says they are what it printed before it ended.
#[test]
fn a_step_that_settles_without_its_output_keeps_the_lines_as_a_partial_output() {
    // Stopped.
    let mut turn = turn();
    turn.apply(&start_bash("c2"));
    turn.apply(&progress("c2", "half\n"));
    turn.settle_running_steps(crate::turn::UnfinishedStep::Stopped);
    turn.apply(&progress("c2", "after the stop\n"));
    let stopped = settled(&turn, "c2");
    assert_eq!(printed(stopped), "half\n", "late lines change nothing");
    let rows = rows(stopped);
    assert!(
        rows.contains(&(present::STEP_STOPPED.to_string(), PieceTone::Err)),
        "{rows:?}"
    );
    assert!(
        rows.contains(&(present::PARTIAL_OUTPUT.to_string(), PieceTone::Hint)),
        "{rows:?}"
    );
    assert_eq!(rows.last(), Some(&("half".to_string(), PieceTone::Text)));

    // Timed out: an error result with no data.
    let mut turn = super::support::turn();
    turn.apply(&start_bash("c3"));
    turn.apply(&progress("c3", "building\n"));
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c3".to_string(),
        result: r#"{"code":"error","summary":"timeout after 30s","error":"command timed out"}"#
            .to_string(),
        held: None,
    });
    assert_eq!(printed(settled(&turn, "c3")), "building\n");

    // Parked behind text, then timed out: the same.
    let mut turn = super::support::turn();
    turn.apply(&start_bash("c4"));
    turn.apply(&progress("c4", "building\n"));
    turn.apply(&text_delta("Waiting.\n\n"));
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c4".to_string(),
        result: r#"{"code":"error","summary":"timeout after 30s","error":"command timed out"}"#
            .to_string(),
        held: None,
    });
    assert_eq!(printed(settled(&turn, "c4")), "building\n");

    // A failing command that ran has its output in its result: nothing kept.
    let mut turn = super::support::turn();
    turn.apply(&start_bash("c5"));
    turn.apply(&progress("c5", "oops\n"));
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c5".to_string(),
        result: r#"{"code":"error","summary":"exit=1","error":"exit 1","data":{"exit":1,"output":"oops"}}"#
            .to_string(),
        held: None,
    });
    assert_eq!(printed(settled(&turn, "c5")), "");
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
    let before = turn.live.phase.label().to_owned();
    turn.apply(&progress("c1", "x\n"));
    assert_eq!(turn.live.phase.label(), before);
    assert_eq!(before, "Running");
}

/// Once the tool's budget is spent the running step says the rest comes with
/// the result, so a long run does not look frozen.
#[test]
fn a_spent_budget_is_said_under_the_lines() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.apply(&AgentEvent::ToolProgress {
        call_id: "c1".to_string(),
        chunk: "last shown\n".to_string(),
        spent: true,
    });
    let rows = rows(turn.active_block.as_ref().unwrap());
    assert_eq!(
        &rows[rows.len() - 2..],
        [
            ("last shown".to_string(), PieceTone::Text),
            (present::OUTPUT_AT_END.to_string(), PieceTone::Hint)
        ]
    );
}
