use super::support::*;
use crate::turn::Block;
use crate::AgentEvent;

/// A turn that starts compacting to make room says so (§9.9) before the
/// summary's model call.
#[test]
fn compacting_renders_as_a_notice() {
    let mut app = turn();
    app.apply(&AgentEvent::Compacting);
    assert!(matches!(
        app.pending_blocks.as_slice(),
        [Block::System { text }] if text == crate::present::COMPACTING
    ));
}

/// An automatic compaction, after a turn or inside one, reads as the
/// manual `/compact`'s notice (§9.9), never as a tool row. ACP relays the
/// same words as a notice; one-shot prints the in-turn one on stderr and
/// skips the rest (stdout carries only the answer).
#[test]
fn compacted_renders_as_a_notice() {
    for in_turn in [false, true] {
        let mut app = idle();
        if in_turn {
            app.begin(None);
        }

        app.apply(&AgentEvent::Compacted {
            before: 42,
            after: 6,
            in_turn,
            summary: None,
        });

        assert!(
            matches!(
                app.pending_blocks.as_slice(),
                [Block::System { text }] if text == "Compacted 42 messages → 6"
            ),
            "in_turn {in_turn}"
        );
    }
}

/// A silent cut is a notice (§9.9) in the turn, like a compaction.
#[test]
fn a_silent_cut_is_a_notice() {
    let mut app = turn();
    app.apply(&AgentEvent::PromptCut {
        expected: 9_100,
        reported: 4_000,
    });
    assert!(
        matches!(
            app.pending_blocks.as_slice(),
            [Block::System { text }] if text
                == "The server read 4k of 9.1k tokens and dropped the rest; old tool output was shed to fit"
        ),
        "{:?}",
        app.pending_blocks
    );
}

/// A thought stopped for repeating itself is a notice (§9.9) in the turn,
/// like a thinking cut-off.
#[test]
fn a_repeating_thought_is_a_notice() {
    let mut app = turn();
    app.apply(&AgentEvent::ThinkingRepeat {
        thought: 1_200,
        looped: 300,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });
    assert!(
        matches!(
            app.pending_blocks.as_slice(),
            [Block::System { text }] if text
                == "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking"
        ),
        "{:?}",
        app.pending_blocks
    );
}

/// Where the engine's thinking cannot be turned off, the notice says the
/// model was told instead of asked again without thinking.
#[test]
fn a_stopped_thought_the_model_was_told_of_says_so() {
    let mut app = turn();
    app.apply(&AgentEvent::ThinkingRepeat {
        thought: 1_200,
        looped: 300,
        recovery: crate::ThinkingRecovery::Told,
    });
    assert!(
        matches!(
            app.pending_blocks.as_slice(),
            [Block::System { text }] if text
                == "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; stopped it and told the model to act or answer"
        ),
        "{:?}",
        app.pending_blocks
    );
}

/// A thinking cut-off is a notice (§9.9) in the turn, like a silent cut.
#[test]
fn a_thinking_cut_off_is_a_notice() {
    let mut app = turn();
    app.apply(&AgentEvent::ThinkingCut {
        thought: 2_500,
        limit: 2_000,
        recovery: crate::ThinkingRecovery::ReasoningOff,
    });
    assert!(
        matches!(
            app.pending_blocks.as_slice(),
            [Block::System { text }] if text
                == "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn"
        ),
        "{:?}",
        app.pending_blocks
    );
}
