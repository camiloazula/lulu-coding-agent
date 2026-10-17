use super::support::*;
use crate::turn::{Block, ToolStatus};
use crate::AgentEvent;

/// A step whose `ToolEnd` never came is settled when the turn ends, not
/// printed running: the one still active and the one text pushed out of
/// it alike, in start order and above the footer (or the problem), whether
/// the turn finished or ended incomplete.
#[test]
fn a_step_that_lost_its_end_settles_when_the_turn_ends() {
    for incomplete in [false, true] {
        for text_between in [false, true] {
            let mut app = turn();
            app.apply(&start_bash("c1"));
            app.apply(&start_bash("c2"));
            if text_between {
                app.apply(&text_delta("Reading."));
            }
            let end = if incomplete {
                AgentEvent::TurnIncomplete {
                    ending: crate::TurnIncomplete {
                        reason: crate::IncompleteReason::Stalled,
                        promised: "Let me read:".to_string(),
                        recovery_spent: false,
                    },
                }
            } else {
                AgentEvent::Done {
                    input_tokens: 1,
                    output_tokens: 1,
                }
            };
            app.apply(&end);
            app.apply(&AgentEvent::TurnIdle);

            let case = format!("incomplete: {incomplete}, text between: {text_between}");
            assert!(app.running_steps.is_empty(), "{case}");
            assert!(app.active_block.is_none(), "{case}");
            let blocks = &app.pending_blocks;
            let settled = crate::present::unfinished_step(crate::present::STEP_NO_RESULT);
            let steps: Vec<(usize, &str)> = blocks
                .iter()
                .enumerate()
                .filter_map(|(at, block)| match block {
                    Block::ToolCall {
                        call_id,
                        status,
                        result,
                        ..
                    } => {
                        assert_eq!(*status, ToolStatus::Error, "{case}: {call_id}");
                        assert_eq!(result.as_deref(), Some(settled.as_str()), "{case}");
                        Some((at, call_id.as_str()))
                    }
                    _ => None,
                })
                .collect();
            let ids: Vec<&str> = steps.iter().map(|(_, id)| *id).collect();
            assert_eq!(ids, ["c1", "c2"], "{case}: start order: {blocks:?}");
            let end = blocks
                .iter()
                .position(|block| matches!(block, Block::Stats { .. } | Block::Incomplete { .. }))
                .expect("the footer or the problem");
            assert!(
                steps.iter().all(|(at, _)| *at < end),
                "{case}: the steps go above it: {blocks:?}"
            );
            assert!(app.started_calls().next().is_none(), "{case}");
        }
    }
}

/// A stop settles every step still running, the active one and those
/// parked running beside it, as stopped: none reads `running` under the
/// stop.
#[test]
fn a_stop_settles_every_running_step() {
    let mut app = turn();
    app.apply(&start_bash("c1"));
    app.apply(&start_bash("c2"));
    app.apply(&stopped());
    app.apply(&AgentEvent::TurnIdle);

    let steps = steps(&app);
    assert_eq!(steps.len(), 2, "{steps:?}");
    let stopped_result = crate::present::unfinished_step(crate::present::STEP_STOPPED);
    for (call_id, status, result) in steps {
        assert_eq!(status, ToolStatus::Error, "{call_id}");
        assert_eq!(
            result.as_deref(),
            Some(stopped_result.as_str()),
            "{call_id}"
        );
    }
}
