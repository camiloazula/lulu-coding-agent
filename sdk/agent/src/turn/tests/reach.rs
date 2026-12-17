//! How far a rejected draft, a repeating reply and an unfinished turn's
//! narration reach is the transcript's, whatever a consumer took of the
//! blocks around them: each sequence runs through the three ways clients
//! take blocks, and comes out the same.

use super::support::*;
use crate::turn::Block;
use crate::{AgentEvent, IncompleteReason, TurnIncomplete};

/// How a client takes blocks as events arrive.
#[derive(Clone, Copy, Debug)]
enum Taking {
    /// Takes nothing until the end (one-shot's stdout).
    Nothing,
    /// Takes each settled step at once, as ACP sends its update.
    Steps,
    /// Prints everything that settled, and peels the streaming text (the TUI).
    Prints,
}

const ALL: [Taking; 3] = [Taking::Nothing, Taking::Steps, Taking::Prints];

fn feed(turn: &mut Turn, taking: Taking, event: &AgentEvent) {
    turn.apply(event);
    match taking {
        Taking::Nothing => {}
        Taking::Steps => {
            let _ = turn.take_steps();
        }
        Taking::Prints => print(turn),
    }
}

fn answer(turn: &Turn) -> String {
    shown_blocks(turn)
        .into_iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn rows(turn: &Turn) -> Vec<String> {
    shown_blocks(turn)
        .into_iter()
        .filter_map(|block| match block {
            Block::RejectedDraft { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Text streams after a call started, while it runs (`ToolStart`, `TextDelta`,
/// `ToolEnd`, `TextDelta`), then the reply is rejected whole: the draft is all
/// the text since the call started, as the event says, and no client keeps a
/// piece of it because its step settled between the pieces.
#[test]
fn a_whole_rejection_takes_the_text_since_the_last_call() {
    for taking in ALL {
        let mut turn = turn();
        let sequence = [
            text_delta("Before the call.\n\n"),
            start_bash("c1"),
            text_delta("partial"),
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: r#"{"code":"ok","summary":"done"}"#.to_string(),
                held: None,
            },
            text_delta(" draft"),
            draft_rejected(),
        ];
        for event in &sequence {
            feed(&mut turn, taking, event);
        }
        assert_eq!(rows(&turn), ["partial draft"], "{taking:?}");
        assert_eq!(answer(&turn), "Before the call.\n\n", "{taking:?}");
        assert!(turn.reply_so_far.last_response.is_empty(), "{taking:?}");
    }
}

/// A rejection of only the stream that was stopped counts that stream's
/// bytes from the end of the text since the call, and the same text is left.
#[test]
fn a_stopped_stream_takes_its_own_end_of_the_text() {
    for taking in ALL {
        let mut turn = turn();
        let sequence = [
            start_bash("c1"),
            text_delta("Hello wor"),
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: r#"{"code":"ok","summary":"done"}"#.to_string(),
                held: None,
            },
            text_delta("ld draft"),
            stream_rejected("ld draft"),
        ];
        for event in &sequence {
            feed(&mut turn, taking, event);
        }
        assert_eq!(rows(&turn), ["ld draft"], "{taking:?}");
        assert_eq!(answer(&turn), "Hello wor", "{taking:?}");
        assert_eq!(turn.reply_so_far.last_response, "Hello wor", "{taking:?}");
    }
}

fn incomplete() -> AgentEvent {
    AgentEvent::TurnIncomplete {
        ending: TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read the rest:".to_string(),
            recovery_spent: false,
        },
    }
}

/// An unfinished turn's narration is the text since the last call, in
/// whatever order the consumer took the blocks around it: the text before the
/// call is an answer, the text after it is not.
#[test]
fn the_narration_of_an_unfinished_turn_is_the_text_since_the_last_call() {
    for taking in ALL {
        let mut turn = turn();
        for event in [
            text_delta("Checking."),
            start_bash("c1"),
            text_delta("Let me read "),
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: r#"{"code":"ok","summary":"done"}"#.to_string(),
                held: None,
            },
            text_delta("the rest:"),
            incomplete(),
        ] {
            feed(&mut turn, taking, &event);
        }
        // What a client that took nothing earlier gets released now.
        let mut blocks = turn.release();
        let narration = turn.take_narration(&mut blocks);
        // A client that printed as it went has shown the narration already.
        let expected = match taking {
            Taking::Prints => "",
            _ => "Let me read the rest:",
        };
        assert_eq!(narration, expected, "{taking:?}");
        let said: String = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        // "Checking." is either still waiting (nothing was taken) or was
        // taken with the earlier blocks: never narration.
        assert!(said.is_empty() || said == "Checking.", "{taking:?}: {said}");
        let ended = |block: &Block| matches!(block, Block::Incomplete { .. });
        assert!(blocks.iter().any(ended) || shown_blocks(&turn).into_iter().any(ended));
        assert!(turn.reply_so_far.last_response.is_empty());
    }
}

/// A repeating reply is cut by the bytes the event says, the indentation of
/// its first looping line with them, when all the text is still here.
#[test]
fn a_repeat_cut_drops_the_bytes_it_names() {
    let mut turn = turn();
    turn.apply(&text_delta("List:\n  - item\n  - item\n  - item\n"));
    let loop_bytes = "  - item\n  - item\n".len();
    turn.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: loop_bytes,
    });
    assert_eq!(turn.reply_so_far.last_response, "List:\n  - item\n");
    let texts: String = shown_blocks(&turn)
        .into_iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, "List:\n  - item\n", "no indentation is left behind");
}

/// A loop in text a consumer took is found by its non-whitespace bytes, as
/// before, since what it took was trimmed.
#[test]
fn a_repeat_cut_in_taken_text_is_found_by_its_solid_bytes() {
    let mut turn = turn();
    turn.apply(&text_delta("answer\n\nLOOP\n\n"));
    print(&mut turn);
    turn.apply(&AgentEvent::RepeatCut {
        dropped: 600,
        bytes: 6,
    });
    assert!(turn.reprinted);
    assert_eq!(turn.reply_so_far.last_response, "answer\n\n");
}
