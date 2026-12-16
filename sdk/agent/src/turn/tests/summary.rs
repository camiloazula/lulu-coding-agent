//! A turn in one line (`Transcript::turn_summary`): where it stands, its
//! frame's title and the first line of your message, read without its
//! nodes.

use super::support::{ask_bash, request_end, request_start, start_bash, stopped, Held};
use crate::turn::trace::{TurnStanding, TurnStatus, TurnSummary};
use crate::{AgentErrorSource, AgentEvent, IncompleteReason, TurnIncomplete};

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

fn totals(input: u32, output: u32) -> AgentEvent {
    AgentEvent::Done {
        input_tokens: input,
        output_tokens: output,
    }
}

fn summary(held: &Held, turn: usize) -> TurnSummary {
    held.transcript.turn_summary(turn).expect("the turn")
}

/// A turn that runs says `running` for its time and stands as running;
/// once it ends it has its time and tokens, stands quiet and is kept.
#[test]
fn a_turn_runs_then_ends_with_its_time_and_tokens() {
    let mut held = Held::new();
    held.begin(0, "explain the reducer\nin a few words");
    held.on(10, &request_start(1));
    held.on(900, &request_end(1, 1_200, 40, 600, 290));
    let running = summary(&held, 0);
    assert_eq!(running.n, 1);
    assert_eq!(running.standing, TurnStanding::Running);
    assert_eq!(running.outcome, TurnStatus::Running);
    assert!(!running.ended());
    assert_eq!(running.title, "Turn 1 · running · 1.2k → 40");
    assert_eq!(running.message, "explain the reducer", "its first line");

    held.on(950, &totals(1_200, 40));
    held.on(1_000, &idle());
    let ended = summary(&held, 0);
    assert_eq!(ended.standing, TurnStanding::Quiet);
    assert!(ended.ended());
    assert_eq!(ended.title, "Turn 1 · 1s · 1.2k → 40");
    // The same words as the turn's frame in the trace.
    assert_eq!(ended.title, held.trace(5_000).turns[0].title());
    assert_eq!(held.transcript.turn_summary(1), None, "no second turn");
}

/// A question on a call stands the turn as waiting on you until it is
/// answered.
#[test]
fn a_question_stands_the_turn_as_waiting() {
    let mut held = Held::new();
    held.begin(0, "run the tests");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_bash("c1"));
    held.on(1_010, &ask_bash("c1"));
    assert_eq!(summary(&held, 0).standing, TurnStanding::Waiting);
    assert_eq!(TurnStanding::Waiting.words(), "waiting on you");
    assert_eq!(summary(&held, 0).title, "Turn 1 · running · 900 → 60");
    let at = held.at(2_000);
    held.transcript
        .answered_at("c1", crate::ApprovalAnswer::AllowOnce, at);
    assert_eq!(summary(&held, 0).standing, TurnStanding::Running);
}

/// A turn that failed, or that the model left unfinished, stands as
/// failed; one you stopped, and a saved one, are quiet.
#[test]
fn a_failed_or_unfinished_turn_stands_apart_and_a_stopped_one_does_not() {
    let ended = |last_event: AgentEvent| {
        let mut held = Held::new();
        held.begin(0, "go");
        held.on(10, &request_start(1));
        held.on(500, &last_event);
        held.on(600, &idle());
        summary(&held, 0)
    };
    let failed = ended(AgentEvent::Error {
        source: AgentErrorSource::Run,
        message: "the model went away".to_string(),
    });
    assert_eq!(failed.outcome, TurnStatus::Failed);
    assert_eq!(failed.standing, TurnStanding::Failed);
    let unfinished = ended(AgentEvent::TurnIncomplete {
        ending: TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read the rest:".to_string(),
            recovery_spent: false,
        },
    });
    assert_eq!(unfinished.outcome, TurnStatus::Incomplete);
    assert_eq!(unfinished.standing, TurnStanding::Failed);
    assert_eq!(TurnStanding::Failed.words(), "failed");
    assert_eq!(TurnStanding::Running.words(), "running");
    assert_eq!(TurnStanding::Quiet.words(), "", "a quiet turn says nothing");
    let stopped = ended(stopped());
    assert_eq!(stopped.outcome, TurnStatus::Cancelled);
    assert_eq!(stopped.standing, TurnStanding::Quiet);

    let mut held = Held::new();
    held.transcript
        .replay_saved("what is this?".to_string(), "A reducer.".to_string());
    let saved = summary(&held, 0);
    assert!(saved.saved && saved.ended());
    assert_eq!(saved.standing, TurnStanding::Quiet);
    assert_eq!(saved.title, "Turn 1", "a saved turn kept no time or tokens");
    assert_eq!(saved.message, "what is this?");
}

/// A turn nobody asked for has no message to say.
#[test]
fn a_turn_nobody_asked_for_has_no_message() {
    let mut held = Held::new();
    held.transcript.begin_at(None, held.at(0));
    assert_eq!(summary(&held, 0).message, "");
}
