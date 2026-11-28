//! What the conversation is doing, as a frontend shows it outside the
//! transcript: working, waiting on the person, or stopped early and how.

use super::support::*;
use crate::turn::{Activity, Stop, UserMessage};
use crate::{AgentErrorSource, AgentEvent, IncompleteReason, TurnIncomplete};

fn incomplete() -> AgentEvent {
    AgentEvent::TurnIncomplete {
        ending: TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read the remaining crates:".to_string(),
            recovery_spent: false,
        },
    }
}

fn error(source: AgentErrorSource) -> AgentEvent {
    AgentEvent::Error {
        message: "boom".to_string(),
        source,
    }
}

/// A conversation that has done nothing is idle, and a running turn works.
#[test]
fn a_fresh_conversation_is_idle_and_a_running_turn_works() {
    let mut turn = idle();
    assert_eq!(turn.activity(false), Activity::Idle);
    turn.begin(None);
    assert_eq!(turn.activity(false), Activity::Working);
    turn.apply(&AgentEvent::TurnIdle);
    assert_eq!(turn.activity(false), Activity::Idle);
}

/// Each way a turn fails is a failure, and a cancel is the person's own stop.
#[test]
fn each_ending_gives_its_stop() {
    let cases = [
        (error(AgentErrorSource::Run), Stop::Failed),
        (error(AgentErrorSource::OutOfMemory), Stop::Failed),
        (error(AgentErrorSource::Agent), Stop::Failed),
        (incomplete(), Stop::Failed),
        (stopped(), Stop::ByYou),
    ];
    for (event, stop) in cases {
        let mut turn = turn();
        turn.apply(&event);
        turn.apply(&AgentEvent::TurnIdle);
        assert_eq!(turn.activity(false), Activity::Stopped(stop), "{event:?}");
    }
}

/// The agent going away is a failure too.
#[test]
fn the_agent_going_away_is_a_failure() {
    let mut turn = turn();
    turn.agent_gone();
    assert_eq!(turn.activity(false), Activity::Stopped(Stop::Failed));
}

/// The turn's end keeps how it stopped; the next turn, or a new session,
/// clears it.
#[test]
fn a_stop_survives_finish_and_is_cleared_by_begin_and_clear() {
    let mut turn = turn();
    turn.apply(&error(AgentErrorSource::Run));
    assert!(!turn.live.streaming);
    turn.finish();
    assert_eq!(turn.live.stopped, Some(Stop::Failed));

    turn.begin(Some(UserMessage {
        text: "again".to_string(),
        verb_len: None,
    }));
    assert_eq!(turn.live.stopped, None);
    assert_eq!(turn.activity(false), Activity::Working);

    turn.apply(&stopped());
    assert_eq!(turn.live.stopped, Some(Stop::ByYou));
    turn.clear();
    assert_eq!(turn.live.stopped, None);
    assert_eq!(turn.activity(false), Activity::Idle);
}

/// A question is the person's move: it beats a running turn.
#[test]
fn a_question_beats_a_running_turn() {
    let turn = turn();
    assert_eq!(turn.activity(false), Activity::Working);
    assert_eq!(turn.activity(true), Activity::Waiting);
}

/// A card left open after its turn ended asks nothing of anyone: it never
/// reads as waiting, on a stop, an idle conversation or a new session.
#[test]
fn a_card_left_open_after_its_turn_ended_is_not_waiting() {
    let mut turn = turn();
    turn.apply(&error(AgentErrorSource::Run));
    assert_eq!(turn.activity(true), Activity::Stopped(Stop::Failed));
    turn.clear();
    assert_eq!(turn.activity(true), Activity::Idle);
    let turn = idle();
    assert_eq!(turn.activity(true), Activity::Idle);
}
