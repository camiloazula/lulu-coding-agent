//! A thought that loops without copying a block line for line is stopped
//! too: the stale meter reads the words, and the wordless run reads a flood
//! of nothing, and the run goes on as for any stopped thought.

use super::super::jittery_thought::{flooding_thought, jittery_thought};
use super::*;

/// A window whose thinking allowance is far past what the meter reads (the
/// loop is cut about 4 KB into its copies; the allowance of this window is
/// several times that), so that it is the meter that stops the thought and
/// not the limit.
const WIDE_WINDOW: usize = 32_768;

/// The deltas of a thought, then a reply that is never read.
fn thought_then(deltas: Vec<String>, answer: &str) -> Vec<StreamEvent> {
    let mut turn: Vec<StreamEvent> = deltas.into_iter().map(StreamEvent::ThinkingDelta).collect();
    turn.extend(text_turn(answer));
    turn
}

/// On an engine that can only be told, a jittery loop is stopped and the
/// same request goes again with a note; the second stop in a row ends the
/// turn, and its reply is never asked for.
#[tokio::test]
async fn a_jittery_loop_where_the_engine_can_only_be_told_is_stopped_then_ends_the_turn() {
    let run = run_in_window(
        scripted_profile(),
        vec![
            thought_then(jittery_thought(), "never read"),
            thought_then(jittery_thought(), "never read"),
            text_turn("never asked for"),
        ],
        None,
        WIDE_WINDOW,
    )
    .await;
    assert_eq!(
        run.result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::ThinkingStopped,
            promised: String::new(),
            recovery_spent: false,
        })
    );
    assert_eq!(run.requests.len(), 2);
    assert_eq!(
        recoveries(&run),
        [ThinkingRecovery::Told, ThinkingRecovery::Ended]
    );
    assert_eq!(nudges(&run), [NudgeKind::ThinkingStopped]);
    assert_eq!(
        run.requests[1].reasoning, run.requests[0].reasoning,
        "the engine cannot turn thinking off: the request is the same"
    );
    let told = stopped_notices(&run.requests[1]);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(TOLD_OF_A_LOOP), "{}", told[0]);
    // The loop was read only as far as the meter needed: most of the 40
    // copies of each thought were never taken from the stream.
    assert!(
        streamed_thinking(&run) < 2 * 30,
        "{}",
        streamed_thinking(&run)
    );
    let looped = repeats(&run);
    assert_eq!(looped.len(), 2, "{looped:?}");
    assert!(looped
        .iter()
        .all(|(thought, looped)| *looped > 0 && looped <= thought));
}

/// On an engine with an off switch, a jittery loop is stopped and the next
/// request asks with reasoning off, for that request only, and answers.
#[tokio::test]
async fn a_jittery_loop_where_the_engine_has_an_off_switch_is_asked_again_with_reasoning_off() {
    let run = run_in_window(
        off_switch_profile(),
        vec![
            thought_then(jittery_thought(), "never read"),
            text_turn("alpha-marker"),
        ],
        None,
        WIDE_WINDOW,
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(
        run.requests[0].reasoning,
        Some(Reasoning::Effort("high".into()))
    );
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::Off));
    assert!(
        stopped_notices(&run.requests[1]).is_empty(),
        "the model that was asked again without reasoning is not told"
    );
    assert_eq!(recoveries(&run), [ThinkingRecovery::ReasoningOff]);
    assert!(nudges(&run).is_empty());
    assert_eq!(repeats(&run).len(), 1);
    assert_eq!(thinking_cuts(&run), 0, "the limit was not reached");
}

/// A thought that floods with dots, nothing else, is stopped the same way.
#[tokio::test]
async fn a_flood_of_dots_in_a_thought_is_stopped_and_asked_again_with_reasoning_off() {
    let run = run_in_window(
        off_switch_profile(),
        vec![
            thought_then(flooding_thought(), "never read"),
            text_turn("alpha-marker"),
        ],
        None,
        WIDE_WINDOW,
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(recoveries(&run), [ThinkingRecovery::ReasoningOff]);
    assert_eq!(repeats(&run).len(), 1);
    // 2 KB of dots is 16 deltas of 128 (the lead's last newline is one of the 2,048),
    // after the lead's four.
    assert_eq!(streamed_thinking(&run), 4 + 16);
}

/// A thought that goes on looping once the model has begun a native call is
/// stopped all the same, and the half-reply is dropped whole: the call it had
/// begun is not run, and is not in what the model is asked again with.
#[tokio::test]
async fn a_jittery_loop_after_a_call_began_is_stopped_and_the_call_is_not_run() {
    let mut deltas = jittery_thought();
    let looping = deltas.split_off(4);
    let mut turn: Vec<StreamEvent> = deltas.into_iter().map(StreamEvent::ThinkingDelta).collect();
    turn.push(StreamEvent::ToolCallStart {
        id: "r1".into(),
        name: "read_big".into(),
    });
    turn.push(StreamEvent::ToolCallArgsDelta {
        id: "r1".into(),
        fragment: r#"{"path": "notes.md"}"#.into(),
    });
    turn.extend(looping.into_iter().map(StreamEvent::ThinkingDelta));
    turn.push(StreamEvent::ToolCallEnd { id: "r1".into() });
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    let run = run_in_window(
        off_switch_profile(),
        vec![turn, text_turn("alpha-marker")],
        None,
        WIDE_WINDOW,
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2, "the call was not run");
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::Off));
    assert_eq!(recoveries(&run), [ThinkingRecovery::ReasoningOff]);
    assert_eq!(repeats(&run).len(), 1);
    assert!(
        run.requests[1]
            .messages
            .iter()
            .flat_map(|message| &message.parts)
            .all(|part| !matches!(part, Part::ToolCall { .. } | Part::ToolResult { .. })),
        "nothing of the call is kept"
    );
}
