//! The thinking backstop on an engine that controls the thinking: where it is,
//! what a stop at it does (reasoning off where the engine has the switch),
//! and that a stop for a repeat keeps the ladder.

use super::*;

/// The backstop of the incident's request (10,240 tokens): three quarters of it.
const BACKSTOP: usize = 7_680;

/// `ThinkingCut` events as `(limit, recovery)`, in order.
fn backstop_cuts(run: &Run) -> Vec<(usize, ThinkingRecovery)> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingCut {
                thought,
                limit,
                recovery,
            } => {
                assert!(
                    thought > limit,
                    "a cut is past its limit: {thought} {limit}"
                );
                Some((*limit, *recovery))
            }
            _ => None,
        })
        .collect()
}

/// A reply of `text` that ends at the length limit.
fn stop_turn(text: &str, stop: StopReason) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(stop),
        },
    ]
}

/// Whether `request` carries a note of the nudge kind `kind`.
fn nudged(request: &CompletionRequest, kind: &str) -> bool {
    request
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.parts)
        .any(|part| matches!(part, Part::Text { content } if content.contains(&format!("kind=\"{kind}\""))))
}

/// A thought of 31 KB (7,750 tokens) on the incident's request, whose level
/// goes on the wire with one below it, is stopped at the backstop: the engine
/// had room for 2,490 tokens more and would have spent them all. The ladder
/// would ask a level down; the backstop asks for no thinking, for the turn.
#[tokio::test]
async fn a_thought_past_the_backstop_turns_reasoning_off_for_the_turn() {
    let model = ScriptedModel::new(vec![
        thinking(31_000),
        thinks_then_reads(100, 1),
        thinks_then_reads(100, 2),
        text_turn("alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(published_profile())
    .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests[0].max_tokens, Some(10_240));
    assert_eq!(
        backstop_cuts(&run),
        [(BACKSTOP, ThinkingRecovery::ReasoningOff)]
    );
    assert_eq!(
        reasoning_of(&run),
        [
            effort("xhigh"),
            Reasoning::Off,
            Reasoning::Off,
            Reasoning::Off
        ],
        "it sticks, and no level is tried first"
    );
    // The re-ask asks for the plain reply, and its backstop is lower.
    assert_eq!(run.requests[1].max_tokens, Some(8_192));
}

/// A loop-guard stop and a stop at the backstop recover differently on one
/// engine, in one turn: the loop (a block three times over) is stopped with
/// the ladder, a level down for the next request alone; a later thought of
/// 31 KB, past the backstop, turns reasoning off for the rest of the turn. The
/// two stops read their own recovery (`last_repeat_recovery` and
/// `last_thinking_recovery`), each from what `thinking_guard` returned.
#[tokio::test]
async fn a_loop_steps_down_a_level_and_a_later_backstop_stop_turns_reasoning_off() {
    let mut looping: Vec<StreamEvent> = (0..4)
        .map(|_| StreamEvent::ThinkingDelta(LOOP_BLOCK.to_string()))
        .collect();
    looping.extend(call_turn("r1", "read_big", "{\"n\":1}"));
    let model = ScriptedModel::new(vec![
        looping,
        thinks_then_reads(100, 2),
        thinking(31_000),
        thinks_then_reads(100, 3),
        text_turn("alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(published_profile())
    .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    let stops: Vec<(&str, ThinkingRecovery)> = run
        .events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingRepeat { recovery, .. } => Some(("repeat", *recovery)),
            RunEvent::ThinkingCut { recovery, .. } => Some(("cut", *recovery)),
            _ => None,
        })
        .collect();
    assert_eq!(
        stops,
        [
            ("repeat", ThinkingRecovery::SteppedDown { to: "high" }),
            ("cut", ThinkingRecovery::ReasoningOff),
        ]
    );
    assert_eq!(
        reasoning_of(&run),
        [
            effort("xhigh"),
            effort("high"),
            effort("xhigh"),
            Reasoning::Off,
            Reasoning::Off,
        ],
        "the loop lowers the next request only; the backstop stop sticks, off"
    );
}

/// A thought just inside the backstop is left to the engine.
#[tokio::test]
async fn a_thought_inside_the_backstop_is_left_alone() {
    let model = ScriptedModel::new(vec![thinks_then_answers(28_000, "alpha-marker")])
        .with_context_window(WINDOW)
        .with_engine_profile(published_profile())
        .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 1);
    assert!(backstop_cuts(&run).is_empty());
}

/// The backstop drops the stream before its `Done`, so no length
/// continuation is asked for or spent: a reply cut at the length limit after
/// it is still continued once.
#[tokio::test]
async fn a_backstop_stop_spends_no_length_continuation() {
    let model = ScriptedModel::new(vec![
        thinking(31_000),
        stop_turn("Hello wor", StopReason::MaxTokens),
        text_turn("ld!"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(published_profile())
    .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("Hello world!".into()));
    assert_eq!(run.requests.len(), 3);
    assert_eq!(
        backstop_cuts(&run),
        [(BACKSTOP, ThinkingRecovery::ReasoningOff)]
    );
    assert!(!nudged(&run.requests[1], "length_continue"));
    assert!(nudged(&run.requests[2], "length_continue"));
}

/// A continuation the backstop stops keeps the text carried from the reply
/// that was cut at the length limit, and the length continuation it spent.
#[tokio::test]
async fn a_continuation_stopped_at_the_backstop_keeps_its_carried_text() {
    let mut continuation = vec![StreamEvent::TextDelta("ld draft".into())];
    continuation.extend(thinking(31_000));
    let model = ScriptedModel::new(vec![
        stop_turn("Hello wor", StopReason::MaxTokens),
        continuation,
        text_turn("ld!"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(published_profile())
    .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("Hello world!".into()));
    assert_eq!(run.requests.len(), 3);
    assert_eq!(
        backstop_cuts(&run),
        [(BACKSTOP, ThinkingRecovery::ReasoningOff)]
    );
    // The first part stands in the history of the re-ask, and the draft of
    // the stopped stream does not.
    let kept = &run.requests[2].messages[run.requests[2].messages.len() - 2];
    assert_eq!(kept.role, Role::Assistant);
    assert_eq!(kept.text_content(), "Hello wor");
    assert!(
        nudged(&run.requests[2], "length_continue"),
        "the continuation it spent stays asked for"
    );
    assert_eq!(reasoning_of(&run)[2], Reasoning::Off);
}

/// Where the engine ends the reply first (its length limit, inside the
/// backstop) the answer nudge runs as it did: reasoning off, and the model
/// asked to answer.
#[tokio::test]
async fn an_engine_that_ends_first_gets_the_length_answer_nudge() {
    let mut turn = thinking(28_000);
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    });
    let model = ScriptedModel::new(vec![turn, text_turn("alpha-marker")])
        .with_context_window(WINDOW)
        .with_engine_profile(published_profile())
        .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert!(backstop_cuts(&run).is_empty());
    assert!(nudged(&run.requests[1], "length_answer"));
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::Off));
}
