//! What the conversation is doing, as a frontend shows it outside the
//! transcript: working, waiting on the person, or stopped early and how.

use std::time::{Duration, Instant};

use super::support::*;
use crate::turn::{Activity, Signal, Signaller, TurnStop, UserMessage, FAILED_FOR};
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
        (error(AgentErrorSource::Run), TurnStop::Failed),
        (error(AgentErrorSource::OutOfMemory), TurnStop::Failed),
        (error(AgentErrorSource::Agent), TurnStop::Failed),
        (incomplete(), TurnStop::Failed),
        (stopped(), TurnStop::ByYou),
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
    assert_eq!(turn.activity(false), Activity::Stopped(TurnStop::Failed));
}

/// The turn's end keeps how it stopped; the next turn, or a new session,
/// clears it.
#[test]
fn a_stop_survives_finish_and_is_cleared_by_begin_and_clear() {
    let mut turn = turn();
    turn.apply(&error(AgentErrorSource::Run));
    assert!(!turn.live.streaming);
    turn.finish();
    assert_eq!(turn.live.stopped, Some(TurnStop::Failed));

    turn.begin(Some(UserMessage {
        text: "again".to_string(),
        verb_len: None,
    }));
    assert_eq!(turn.live.stopped, None);
    assert_eq!(turn.activity(false), Activity::Working);

    turn.apply(&stopped());
    assert_eq!(turn.live.stopped, Some(TurnStop::ByYou));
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
    assert_eq!(turn.activity(true), Activity::Stopped(TurnStop::Failed));
    turn.clear();
    assert_eq!(turn.activity(true), Activity::Idle);
    let turn = idle();
    assert_eq!(turn.activity(true), Activity::Idle);
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Each activity has its signal: a running turn works, a question waits, a
/// failure is red, and a stop by you and an idle conversation show nothing.
#[test]
fn each_activity_has_its_signal() {
    let now = Instant::now();
    for (activity, signal) in [
        (Activity::Idle, Signal::Off),
        (Activity::Working, Signal::Working),
        (Activity::Waiting, Signal::Waiting),
        (Activity::Stopped(TurnStop::ByYou), Signal::Off),
        (Activity::Stopped(TurnStop::Failed), Signal::Failed),
    ] {
        assert_eq!(
            Signaller::default().next(activity, now),
            signal,
            "{activity:?}"
        );
    }
}

/// A failure is red for 5 s from its first sight, then goes out, and the same
/// failure never shows red again however long it stands.
#[test]
fn a_failure_shows_red_for_five_seconds_from_first_sight_then_never_again() {
    let mut rule = Signaller::default();
    let start = Instant::now();
    let failed = Activity::Stopped(TurnStop::Failed);
    assert_eq!(rule.next(Activity::Working, start), Signal::Working);
    assert_eq!(rule.goes_out_at(), None);
    assert_eq!(rule.next(failed, start + secs(1)), Signal::Failed);
    assert_eq!(rule.goes_out_at(), Some(start + secs(1) + FAILED_FOR));
    assert_eq!(
        rule.next(failed, start + secs(3)),
        Signal::Failed,
        "seen again, the same time"
    );
    assert_eq!(
        rule.next(failed, start + Duration::from_millis(5_999)),
        Signal::Failed
    );
    assert_eq!(
        rule.next(failed, start + secs(6)),
        Signal::Off,
        "5 s after first sight"
    );
    for n in 7..30 {
        assert_eq!(
            rule.next(failed, start + secs(n)),
            Signal::Off,
            "no second red"
        );
    }
}

/// Any other activity forgets the failure: the next one gets its own 5 s.
#[test]
fn other_activity_clears_a_failure_and_a_new_one_gets_its_own_five_seconds() {
    let failed = Activity::Stopped(TurnStop::Failed);
    for between in [
        Activity::Working,
        Activity::Waiting,
        Activity::Idle,
        Activity::Stopped(TurnStop::ByYou),
    ] {
        let mut rule = Signaller::default();
        let start = Instant::now();
        rule.next(failed, start);
        assert_eq!(rule.next(failed, start + secs(6)), Signal::Off);
        rule.next(between, start + secs(7));
        assert_eq!(rule.goes_out_at(), None, "{between:?}");
        assert_eq!(
            rule.next(failed, start + secs(8)),
            Signal::Failed,
            "the time began again after {between:?}"
        );
    }
}

/// Reading the rule moves nothing: a failure never seen shows nothing, and one
/// seen reads the same as `next` would.
#[test]
fn reading_the_rule_sees_nothing_new() {
    let failed = Activity::Stopped(TurnStop::Failed);
    let start = Instant::now();
    let mut rule = Signaller::default();
    assert_eq!(rule.at(failed, start), Signal::Off, "a failure never seen");
    rule.see(failed, start);
    assert_eq!(rule.at(failed, start + secs(2)), Signal::Failed);
    assert_eq!(rule.at(failed, start + secs(5)), Signal::Off);
    assert_eq!(rule.at(Activity::Working, start), Signal::Working);
    assert_eq!(
        rule.goes_out_at(),
        Some(start + FAILED_FOR),
        "reading kept it"
    );
}
