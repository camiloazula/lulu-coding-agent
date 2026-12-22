//! Thinking cut-off tests of the cut itself: asked again with reasoning off, or told.

use super::*;

/// A model that thinks past its allowance is stopped: the run asks again
/// without reasoning, the half-reply is not in the answer or the history, and
/// the cut is named once.
#[tokio::test]
async fn a_stream_past_the_allowance_is_stopped_and_asked_again_with_reasoning_off() {
    let run = run(vec![
        // Four times the allowance, then an answer that is never read.
        thinks_then_answers(8_192, "never read"),
        text_turn("alpha-marker"),
    ])
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    // The cut request ended stopped by the run, and its input (a stream
    // cut before any frame reported it) is the run's estimate, with no
    // cache known; the re-ask answered.
    assert_eq!(
        endings(&run.events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
    let cut = run
        .events
        .iter()
        .find_map(|event| match event {
            RunEvent::RequestEnd {
                n: 1,
                usage,
                cache_reported,
                ..
            } => Some((usage.input_tokens, *cache_reported)),
            _ => None,
        })
        .expect("the cut request ended");
    assert!(cut.0 > 0, "the estimate of what was sent");
    assert!(!cut.1, "no closing frame reported the cache");
    assert_eq!(
        run.requests[0].reasoning,
        Some(Reasoning::Effort("high".into()))
    );
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::Off));
    // The same conversation both times: nothing of the half-reply was kept.
    assert_eq!(
        run.requests[0].messages.len(),
        run.requests[1].messages.len()
    );
    let all_text: String = run
        .result
        .new_messages
        .iter()
        .map(Message::text_content)
        .collect();
    assert!(!all_text.contains("never read"), "{all_text}");
    assert!(
        run.result
            .new_messages
            .iter()
            .flat_map(|message| message.parts.iter())
            .all(|part| !matches!(part, Part::Thinking { .. })),
        "the cut thinking is not recorded"
    );
    let cuts = cuts(&run);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    let (thought, allowance) = cuts[0];
    assert_eq!(allowance, ALLOWANCE_TOKENS);
    assert!(thought > allowance && thought < 2 * allowance, "{cuts:?}");
    // No text came first, so there is no draft to reject.
    assert!(
        run.events
            .iter()
            .all(|event| !matches!(event, RunEvent::FinishRejected { .. })),
        "nothing was drafted"
    );
    // What the cut stream spent on thinking is counted, though it never
    // reached its `Done`.
    assert!(
        run.result.usage.output_tokens as usize >= thought,
        "{:?} for {thought} thought",
        run.result.usage
    );
}

/// A Messages stream reports its input at `message_start`, before the cut: it
/// is counted once, with the thinking at the prose rate on top.
#[tokio::test]
async fn the_input_a_stream_reported_before_the_cut_is_counted_once() {
    let mut turn = vec![StreamEvent::UsageUpdate {
        input: 150,
        output: 0,
    }];
    turn.extend(thinking(8_192));
    let run = run(vec![turn, text_turn("alpha-marker")]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    // The re-ask reports none and was not cut: only the 150 reported.
    assert_eq!(run.result.usage.input_tokens, 150, "{:?}", run.result.usage);
    let (thought, _) = cuts(&run)[0];
    assert!(run.result.usage.output_tokens as usize >= thought);
}

/// What lulu estimates of a request, as the run does.
fn estimate(request: &CompletionRequest) -> usize {
    request::post_hook_request_tokens(&request.messages, &request.tools)
}

/// A Chat Completions stream reports usage at the end, which a cut never
/// reaches: the turn's usage takes the estimate of what was sent for the cut
/// request, on top of the re-ask's own (here none reported).
#[tokio::test]
async fn a_cut_with_no_reported_input_counts_the_estimate_of_the_request() {
    let run = run(vec![thinking(8_192), text_turn("alpha-marker")]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    let sent = u32::try_from(estimate(&run.requests[0])).unwrap();
    assert!(sent > 0);
    assert_eq!(
        run.result.usage.input_tokens, sent,
        "{:?}",
        run.result.usage
    );
}

/// The estimate is the corrected one: once a response has reported a size
/// the run scales what it sent by the ratio learned.
#[tokio::test]
async fn the_estimate_a_cut_adds_is_corrected_by_what_the_server_reported() {
    let model = ScriptedModel::new(vec![
        call_turn("c1", "read_big", "{}"),
        thinking(8_192),
        call_turn("c2", "read_big", "{}"),
        text_turn("alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(off_switch_profile())
    .reporting(&[(0, 1.15)]);
    let run = run_model(model).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 4);
    let first_estimate = estimate(&run.requests[0]);
    let first = (first_estimate as f64 * 1.15).ceil() as u32;
    // What the server reported of the first request, over what lulu thought.
    let ratio = f64::from(first) / first_estimate as f64;
    let cut = (estimate(&run.requests[1]) as f64 * ratio).ceil() as u32;
    assert_eq!(
        run.result.usage.input_tokens,
        first + cut,
        "the first reported, the cut one estimated at the ratio learned, the re-asks reported none"
    );
    // The estimate is no report: the ratio stays the one the server taught,
    // so a later, larger request is counted by it (taken for a report, the cut request
    // would have taught its own rounding back).
    let counted: Vec<usize> = run
        .events
        .iter()
        .filter_map(|event| match event {
            RunEvent::RequestCounted { tokens, .. } => Some(*tokens),
            _ => None,
        })
        .collect();
    let reask = (estimate(&run.requests[3]) as f64 * ratio).ceil() as usize;
    assert_eq!(counted.last(), Some(&reask), "{counted:?}");
}

/// A repeat cut is a stream stopped before its `Done` too: the same fold.
#[tokio::test]
async fn a_repeat_cut_with_no_reported_input_counts_the_estimate_too() {
    let paragraph = "The configuration file is read once at startup and never reloaded, so a change needs a restart.";
    let mut turn = vec![StreamEvent::TextDelta("Here is the answer.\n\n".into())];
    turn.extend((0..6).map(|_| StreamEvent::TextDelta(format!("{paragraph}\n\n"))));
    let run = run(vec![turn]).await;
    assert!(
        run.events
            .iter()
            .any(|event| matches!(event, RunEvent::RepeatCut { .. })),
        "the loop was cut"
    );
    let sent = u32::try_from(estimate(&run.requests[0])).unwrap();
    assert_eq!(
        run.result.usage.input_tokens, sent,
        "{:?}",
        run.result.usage
    );
}

/// An engine with no recorded off switch is not left to think without end
/// (the Ollama incident): a re-ask would be the same request, so the stream is
/// stopped past the backstop (three quarters of the request's `max_tokens`),
/// and the same request goes again with a note.
#[tokio::test]
async fn an_engine_without_an_off_switch_is_stopped_past_the_backstop_and_told() {
    // This window's request asks for 2,560 tokens: the thinking and the
    // answer together may not pass them, and the thinking may not pass 1,920
    // of them (7,680 bytes).
    let run = run_on(
        model::EngineProfile::UNKNOWN,
        vec![
            thinks_then_answers(12_288, "never read"),
            text_turn("alpha-marker"),
        ],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(run.requests[0].max_tokens, Some(2_560));
    assert_eq!(run.requests[1].reasoning, run.requests[0].reasoning);
    let cuts = cuts(&run);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0].1, 1_920, "{cuts:?}");
    assert_eq!(recoveries(&run), [ThinkingRecovery::Told]);
    let notices = told_in(&run.requests[1]);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains(&format!(
            "it thought for about {} tokens without a tool call or an answer",
            cuts[0].0
        )),
        "{}",
        notices[0]
    );
    assert!(told_in(&run.requests[0]).is_empty());
}
