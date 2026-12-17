//! What the live line says, from the events that prove it.

use super::support::*;
use crate::turn::Phase;
use crate::AgentEvent;

/// A turn walks the phases its events name, and the transcript reports each
/// move to its consumer.
#[test]
fn the_phase_follows_the_events() {
    let mut turn = turn();
    assert_eq!(turn.live.phase, Phase::Reading);
    let applied = turn.apply(&thinking("hmm"));
    assert_eq!(applied.phase.map(|(phase, _)| phase), Some(Phase::Thinking));
    turn.apply(&text_delta("ok"));
    assert_eq!(turn.live.phase, Phase::Writing);
    turn.apply(&start_bash("c1"));
    assert_eq!(turn.live.phase, Phase::Running);
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c1".to_string(),
        result: "{}".to_string(),
        held: None,
    });
    assert_eq!(turn.live.phase, Phase::Reading, "no call runs: the read");
    turn.apply(&done());
    turn.apply(&AgentEvent::TurnIdle);
    assert_eq!(turn.live.phase, Phase::Working);
}

/// A call ending while another runs leaves the turn running.
#[test]
fn a_call_ending_beside_another_leaves_the_turn_running() {
    let mut turn = turn();
    turn.apply(&start_bash("c1"));
    turn.apply(&start_bash("c2"));
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "c2".to_string(),
        result: "{}".to_string(),
        held: None,
    });
    assert_eq!(turn.live.phase, Phase::Running);
}

/// A call being written shows as the phase until it starts; the model
/// writing it settles what it wrote before.
#[test]
fn a_call_being_written_settles_what_came_before() {
    let mut turn = turn();
    turn.apply(&thinking("plan"));
    turn.apply(&AgentEvent::ToolCalling {
        verb: Some("Edit".to_string()),
    });
    assert!(turn.active_block.is_none());
    assert!(matches!(
        turn.pending_blocks.as_slice(),
        [crate::turn::Block::Thinking { .. }]
    ));
    assert_eq!(
        turn.live.phase.pending_call().map(|(verb, _)| verb),
        Some("Edit")
    );
}

/// The streamed token count follows the usage the provider reports, and a
/// new turn starts it over.
#[test]
fn the_token_count_follows_usage() {
    let mut turn = turn();
    let applied = turn.apply(&AgentEvent::UsageUpdate {
        input_tokens: 10,
        output_tokens: 3_100,
    });
    assert_eq!(applied.out_tokens, Some(3_100));
    assert_eq!(turn.live.out_tokens, 3_100);
    turn.begin(None);
    assert_eq!(turn.live.out_tokens, 0);
}

/// A thought is stamped with how long it ran when it settles.
#[test]
fn a_settled_thought_says_how_long_it_ran() {
    let mut turn = turn();
    turn.apply(&thinking("hmm"));
    turn.apply(&text_delta("answer"));
    assert!(matches!(
        turn.pending_blocks.as_slice(),
        [crate::turn::Block::Thinking {
            elapsed_ms: Some(_),
            ..
        }]
    ));
}

/// The front of the active text can be taken as it closes; the rest stays
/// active and the reply keeps all of it.
#[test]
fn the_front_of_the_active_text_can_be_taken() {
    let mut turn = turn();
    turn.apply(&text_delta("First.\n\nSecond"));
    assert_eq!(turn.take_text_front(8).as_deref(), Some("First.\n\n"));
    assert!(matches!(
        &turn.active_block,
        Some(crate::turn::Block::Text { text }) if text == "Second"
    ));
    assert_eq!(turn.reply_so_far.last_response, "First.\n\nSecond");
    assert_eq!(turn.take_text_front(99), None);
}

/// A split inside a character takes nothing; one where it ends takes it.
#[test]
fn the_front_of_the_active_text_is_taken_only_where_a_character_ends() {
    let mut turn = turn();
    turn.apply(&text_delta("aé😀b"));
    assert_eq!(turn.take_text_front(2), None);
    assert_eq!(turn.take_text_front(4), None);
    assert_eq!(turn.take_text_front(3).as_deref(), Some("aé"));
    assert_eq!(turn.take_text_front(2), None);
    assert_eq!(turn.take_text_front(4).as_deref(), Some("😀"));
}
