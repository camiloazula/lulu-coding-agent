//! How a turn ends: the footer, and the problem that stands in its place.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::time::{Duration, Instant};

use super::support::*;
use crate::turn::{Block, Failure, Redo};
use crate::{AgentErrorSource, AgentEvent, IncompleteReason, TurnIncomplete};

fn incomplete(recovery_spent: bool) -> AgentEvent {
    AgentEvent::TurnIncomplete {
        ending: TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read the remaining crates:".to_string(),
            recovery_spent,
        },
    }
}

fn error(source: AgentErrorSource, message: &str) -> AgentEvent {
    AgentEvent::Error {
        message: message.to_string(),
        source,
    }
}

/// The model's output is done, the turn is not: the footer lands with `Done`
/// and the turn stays a turn until `TurnIdle`.
#[test]
fn done_adds_the_footer_and_the_turn_ends_with_turn_idle() {
    let mut turn = turn();
    turn.apply(&text_delta("answer"));
    turn.apply(&AgentEvent::Done {
        input_tokens: 2,
        output_tokens: 1,
    });
    assert!(turn.live.streaming);
    assert!(matches!(
        turn.pending_blocks.as_slice(),
        [
            Block::Text { text },
            Block::Stats {
                in_tok: 2,
                out_tok: 1,
                ..
            }
        ] if text == "answer"
    ));

    let applied = turn.apply(&AgentEvent::TurnIdle);
    assert!(applied.finished);
    assert!(!turn.live.streaming);
}

/// A turn with no tokens and no time has no footer.
#[test]
fn a_turn_that_took_nothing_has_no_footer() {
    let mut turn = idle();
    turn.apply(&AgentEvent::Done {
        input_tokens: 0,
        output_tokens: 0,
    });
    assert!(turn.pending_blocks.is_empty());
}

/// An incomplete turn keeps the narration it streamed, closes it with the
/// problem before the footer, and leaves the reply nothing to take as the
/// answer; `enter` resumes it until the next turn starts.
#[test]
fn an_incomplete_turn_ends_on_the_problem_not_on_its_narration() {
    let mut turn = turn();
    turn.apply(&text_delta("Let me read the remaining crates:"));

    let applied = turn.apply(&incomplete(false));
    turn.apply(&AgentEvent::Done {
        input_tokens: 2,
        output_tokens: 1,
    });

    assert_eq!(applied.redo, Some(Some(Redo::Resume)));
    assert!(
        matches!(
            turn.pending_blocks.as_slice(),
            [
                Block::Text { text: narration },
                Block::Incomplete { ending },
                Block::Stats { .. },
            ] if narration == "Let me read the remaining crates:"
                && ending.promised == "Let me read the remaining crates:"
                && !ending.recovery_spent
        ),
        "{:?}",
        turn.pending_blocks
    );
    assert!(
        turn.last_response.is_empty(),
        "the narration is not the answer"
    );
    assert_eq!(turn.live.redo, Some(Redo::Resume));
    turn.begin(None);
    assert_eq!(turn.live.redo, None, "the next turn answers it");
}

/// The second strike ends on the give-up notice, with nothing to resume.
#[test]
fn a_second_strike_offers_no_resume() {
    let mut turn = turn();
    let applied = turn.apply(&incomplete(true));
    assert_eq!(applied.redo, Some(None));
    assert_eq!(turn.live.redo, None, "nothing resumes it on its own");
    let Some(Block::Incomplete { ending }) = turn.pending_blocks.last() else {
        panic!("{:?}", turn.pending_blocks);
    };
    assert!(ending.recovery_spent);
}

/// A failed run is worth running again; a session-layer failure is not, and
/// neither is a turn you stopped.
#[test]
fn only_a_failed_run_offers_to_try_again() {
    let cases = [
        (
            AgentErrorSource::Run,
            Some(Failure::Run),
            Some(Redo::TryAgain),
        ),
        (
            AgentErrorSource::OutOfMemory,
            Some(Failure::OutOfMemory),
            Some(Redo::TryAgain),
        ),
        (AgentErrorSource::Agent, Some(Failure::Session), None),
        (AgentErrorSource::Cancel, None, None),
    ];
    for (source, failure, redo) in cases {
        let mut turn = turn();
        let applied = turn.apply(&error(source, "boom"));
        assert!(applied.finished, "{source:?}");
        assert!(!turn.live.streaming, "{source:?}");
        assert_eq!(turn.live.redo, redo, "{source:?}");
        match (failure, turn.pending_blocks.as_slice()) {
            (
                Some(expected),
                [Block::Failed {
                    failure: shown,
                    message,
                }],
            ) => {
                assert_eq!(*shown, expected, "{source:?}");
                assert_eq!(message, "boom");
            }
            (None, [Block::Cancelled { .. }]) => {}
            (_, blocks) => panic!("{source:?}: {blocks:?}"),
        }
    }
}

/// A stop closes the turn with how long it ran, in place of the footer: not
/// a failure.
#[test]
fn a_stop_says_how_long_the_turn_ran() {
    let mut turn = turn();
    let began = Instant::now().checked_sub(Duration::from_secs(12));
    turn.live.began = began;
    turn.apply(&stopped());
    let [Block::Cancelled { elapsed_ms }] = turn.pending_blocks.as_slice() else {
        panic!("{:?}", turn.pending_blocks);
    };
    assert!((12_000..13_000).contains(elapsed_ms), "{elapsed_ms}");
    assert_eq!(turn.live.redo, None);
}

/// The agent task exiting without a terminal event ends the turn on one typed
/// failure, and the steps still running are stopped.
#[test]
fn the_agent_going_away_ends_the_turn_on_a_problem() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.agent_gone();
    assert!(!turn.live.streaming);
    assert!(matches!(
        turn.pending_blocks.as_slice(),
        [Block::ToolCall { .. }, Block::AgentGone]
    ));
    assert!(turn.active_block.is_none());
}

/// A turn that ends while a step still runs (a `TurnIdle` before `Done`) never
/// hands the step over running: it settles as stopped.
#[test]
fn finishing_settles_the_steps_still_running_as_stopped() {
    for text_between in [false, true] {
        let mut turn = turn();
        turn.apply(&start_bash("c1"));
        turn.apply(&start_bash("c2"));
        if text_between {
            turn.apply(&text_delta("Waiting."));
        }
        let applied = turn.apply(&AgentEvent::TurnIdle);
        assert!(applied.finished);
        assert!(turn.running_steps.is_empty());
        assert!(turn
            .active_block
            .as_ref()
            .is_none_or(|b| !b.is_running_step()));
        let steps = steps(&turn);
        let ids: Vec<&str> = steps.iter().map(|(id, ..)| id.as_str()).collect();
        assert_eq!(ids, ["c1", "c2"], "start order: {steps:?}");
        for (id, status, result) in &steps {
            assert_eq!(*status, crate::turn::ToolStatus::Error, "{id}");
            assert_eq!(
                result.as_deref(),
                Some(crate::present::unfinished_step(crate::present::STEP_STOPPED).as_str())
            );
        }
        assert!(turn.started("c1").is_none());
    }
}
