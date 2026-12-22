//! Bad-model tests of a turn that reasons: never a silent cut, its reply's room, and the off retry.

use super::*;

/// A turn that reasons at length is no cut: its thinking never goes
/// back to an `OpenAI` server, so a report of what the server received,
/// however far below the turn's history with its thinking, is honest. Before
/// the estimate left unsigned thinking out, the second step of this run was
/// named a cut and every later one shed the tool output. Each thought is a
/// step, a case and a hash in every line, 400 lines of it: the thought watch
/// does not mistake it for a loop (a loop is cut and asked again, which would
/// show as a request more).
#[tokio::test]
async fn a_turn_that_reasons_at_length_is_not_a_silent_cut() {
    let (files, mut turns) = four_reads();
    for (step, frames) in turns.iter_mut().enumerate() {
        let mut thought = String::new();
        for line in 0..400 {
            let _ = writeln!(
                thought,
                "step {step} weighs case {line}: {:x}",
                (step * 1_000 + line).wrapping_mul(2_654_435_761)
            );
        }
        frames.insert(0, StreamEvent::ThinkingDelta(thought));
    }
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns)
        .reporting(&[(0, 1.0), (1, 1.0), (2, 1.0), (3, 1.0), (4, 1.0)])
        .reporting_the_wire();
    let requests = model.requests.clone();
    let (events_tx, mut events_rx) = mpsc::channel(256);
    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read the notes").events(events_tx))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("Read them all.".into()));
    while let Ok(event) = events_rx.try_recv() {
        assert!(
            !matches!(event, RunEvent::PromptCut { .. }),
            "an honest report named a cut: {event:?}"
        );
    }
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 5);
    assert!(
        requests.iter().all(|request| !stubbed(request)),
        "nothing is shed"
    );
    // The thinking is in what the run sent the model, so the old estimate
    // would have counted it: the last request carries more thinking than all
    // else.
    let thinking: usize = requests[4]
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .map(|part| match part {
            Part::Thinking { content, .. } => content.len(),
            _ => 0,
        })
        .sum();
    assert!(
        thinking / model::estimate::BYTES_PER_TOKEN
            > request::post_hook_request_tokens(&requests[4].messages, &requests[4].tools),
        "the thinking outweighs the rest of the request"
    );
}

/// A request that reasons asks for the answer's room plus the thinking
/// allowance, since thinking counts against `max_tokens`; the retry after a reasoning-only
/// reply, which is `Off`, asks for the plain reply.
#[tokio::test]
async fn a_request_that_reasons_asks_for_the_reasoning_reply_and_the_off_retry_does_not() {
    let model = ScriptedModel::new(vec![
        vec![
            StreamEvent::ThinkingDelta("hmm".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ],
        text_turn("notes.md says alpha-marker."),
    ])
    .with_context_window(200_000)
    .with_output_cap(64_000);
    let plan = capabilities_core::budget::WindowPlan::compute(
        &model.limits(),
        &model::EngineProfile::UNKNOWN,
    );
    assert!(
        plan.reasoning_reply > plan.reply,
        "the cap sets the two replies apart"
    );
    let (_, requests) = run_reasoning_on(model).await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].max_tokens, Some(plan.reasoning_reply as u32));
    assert_eq!(requests[1].reasoning, Some(model::Reasoning::Off));
    assert_eq!(requests[1].max_tokens, Some(plan.reply as u32));
}

/// The retry after a reasoning-only cut-off is `Off` on a runner that has no
/// effort setting too, and its first request carries no instruction.
#[tokio::test]
async fn the_reasoning_only_retry_is_off_without_an_effort_setting() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        vec![
            StreamEvent::ThinkingDelta("hmm".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ],
        text_turn("notes.md says alpha-marker."),
    ]);
    let requests = model.requests.clone();
    runner_with_effort(model, &dir, Vec::new(), None)
        .run_request(ctx, RunRequest::prompt("explain notes.md"))
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].reasoning, None);
    assert_eq!(requests[1].reasoning, Some(model::Reasoning::Off));
}
