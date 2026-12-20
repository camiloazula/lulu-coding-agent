//! Thinking cut-off tests of what follows a cut: the re-ask, the dropped call, the draft.

use super::*;

/// The re-ask asks for the same kind of reply: a request that had to call a
/// tool still has to.
#[tokio::test]
async fn the_re_ask_keeps_the_tool_choice() {
    let run = run(vec![
        // A stall: the model announces a read and stops, so it is nudged.
        text_turn("Let me read the remaining notes:\n\n\n"),
        thinking(8_192),
        text_turn("alpha-marker"),
    ])
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    let choices: Vec<_> = run
        .requests
        .iter()
        .map(|request| request.tool_choice)
        .collect();
    assert_eq!(
        choices,
        [ToolChoice::Auto, ToolChoice::Required, ToolChoice::Required],
        "the cut request and its re-ask both require a call"
    );
    assert_eq!(cuts(&run).len(), 1);
}

/// Thinking within the allowance is left alone: one request, no cut.
#[tokio::test]
async fn thinking_within_the_allowance_is_untouched() {
    let run = run(vec![thinks_then_answers(1_024, "alpha-marker")]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 1);
    assert!(cuts(&run).is_empty());
}

/// A call the stream had begun when the thinking passed the allowance never
/// runs and never reaches the history: no assistant message holds a call
/// without its result, and the re-ask carries the same conversation.
#[tokio::test]
async fn a_tool_call_begun_before_the_cut_is_dropped_whole() {
    let mut half_call = vec![
        StreamEvent::ToolCallStart {
            id: "c1".into(),
            name: "read_big".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c1".into(),
            fragment: "{".into(),
        },
    ];
    half_call.extend(thinking(8_192));
    let run = run(vec![half_call, text_turn("alpha-marker")]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(
        run.requests[0].messages.len(),
        run.requests[1].messages.len(),
        "the re-ask has the history the first request had"
    );
    assert!(
        run.requests[1].messages.iter().all(|message| message
            .parts
            .iter()
            .all(|part| !matches!(part, Part::ToolCall { .. }))),
        "no half-made call in the history"
    );
    assert!(
        run.events
            .iter()
            .all(|event| !matches!(event, RunEvent::ToolStart { .. })),
        "the call never started"
    );
}

/// Text the stream showed before it was cut is marked a draft, as a broken
/// stream's is, so a frontend does not leave it standing as the answer.
#[tokio::test]
async fn text_shown_before_the_cut_is_marked_a_draft() {
    let mut turn = vec![StreamEvent::TextDelta("let me think ".into())];
    turn.extend(thinking(8_192));
    let run = run(vec![turn, text_turn("alpha-marker")]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    let rejections: Vec<&String> = run
        .events
        .iter()
        .filter_map(|event| match event {
            RunEvent::FinishRejected { reason, .. } => Some(reason),
            _ => None,
        })
        .collect();
    assert_eq!(rejections.len(), 1, "{rejections:?}");
    assert!(rejections[0].contains("still thinking"), "{rejections:?}");
}

/// The re-ask is `Off` and the engine thinks anyway: it is stopped at the
/// backstop, with the model told, so the cut-off cannot loop; the third
/// request is the answer.
#[tokio::test]
async fn an_engine_that_ignores_off_is_stopped_at_the_backstop_and_told() {
    let run = run(vec![
        thinks_then_answers(12_288, "never read"),
        thinks_then_answers(12_288, "never read either"),
        text_turn("alpha-marker"),
    ])
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 3);
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::Off));
    assert_eq!(run.requests[2].reasoning, Some(Reasoning::Off));
    assert!(told_in(&run.requests[1]).is_empty());
    assert_eq!(told_in(&run.requests[2]).len(), 1);
    let limits: Vec<usize> = cuts(&run).iter().map(|(_, limit)| *limit).collect();
    // The re-ask, with no reasoning to hold room for, asks for 2,048 tokens,
    // and its backstop is three quarters of them.
    assert_eq!(limits, [512, 1_536], "the allowance, then the backstop");
    assert_eq!(
        recoveries(&run),
        [ThinkingRecovery::ReasoningOff, ThinkingRecovery::Told]
    );
}

/// A model that thinks past every limit it is given ends the turn after the
/// request that was told: three requests, and no answer.
#[tokio::test]
async fn an_engine_that_thinks_past_every_limit_ends_the_turn() {
    let run = run(vec![
        thinks_then_answers(12_288, "never read"),
        thinks_then_answers(12_288, "never read"),
        thinks_then_answers(12_288, "never read"),
        text_turn("never read"),
    ])
    .await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the turn is incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::ThinkingStopped);
    assert_eq!(run.requests.len(), 3);
    assert_eq!(cuts(&run).len(), 3);
}

/// An engine that caps the thinking itself is given half as long again, and
/// the cut names the limit that was applied, not the plan's allowance.
#[tokio::test]
async fn a_capped_request_is_cut_at_half_as_long_again_and_names_that_limit() {
    let mut profile = off_switch_profile();
    profile.thinking.token_limit = model::Fact::Measured(true);
    // 640 tokens: past the 512 cap, within the 768 the run waits for.
    let within = run_on(profile, vec![thinks_then_answers(2_560, "alpha-marker")]).await;
    assert_eq!(within.requests.len(), 1);
    assert_eq!(
        within.requests[0].reasoning,
        Some(Reasoning::capped(ALLOWANCE_TOKENS))
    );
    assert!(cuts(&within).is_empty());

    let past = run_on(
        profile,
        vec![
            thinks_then_answers(12_288, "never read"),
            text_turn("alpha-marker"),
        ],
    )
    .await;
    let cuts = cuts(&past);
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0].1, ALLOWANCE_TOKENS + ALLOWANCE_TOKENS / 2);
}

/// A reply cut at the length limit and continued keeps its first part when
/// the continuation is stopped for thinking too long: the rejection
/// says the draft is only the stopped stream's own text, so a frontend that
/// joined the two leaves the first part standing, and the answer the run
/// records has both.
#[tokio::test]
async fn a_cut_after_a_continuation_rejects_only_the_streams_own_text() {
    let mut continuation = vec![StreamEvent::TextDelta("ld draft".into())];
    continuation.extend(thinking(8_192));
    let run = run(vec![
        vec![
            StreamEvent::TextDelta("Hello wor".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ],
        continuation,
        text_turn("ld!"),
    ])
    .await;
    assert_eq!(run.result.end, RunEnd::Output("Hello world!".into()));

    let mut streamed = String::new();
    let mut sizes = Vec::new();
    for event in &run.events {
        match event {
            RunEvent::TextDelta(text) if sizes.is_empty() => streamed.push_str(text),
            RunEvent::FinishRejected { draft_bytes, .. } => sizes.push(*draft_bytes),
            _ => {}
        }
    }
    assert_eq!(streamed, "Hello world draft");
    assert_eq!(sizes, [Some("ld draft".len())]);
    let kept = streamed.len() - sizes[0].expect("the draft is one stream's text");
    assert_eq!(
        &streamed[..kept],
        "Hello wor",
        "what a frontend keeps is the first part of the recorded answer"
    );
}

/// An announcement the run nudged stays in the history and on screen like the
/// first part of a continued reply, so a cut of the stream after it rejects
/// only that stream's own text.
#[tokio::test]
async fn a_cut_after_a_nudged_announcement_rejects_only_the_streams_own_text() {
    let mut cut = vec![StreamEvent::TextDelta("partial".into())];
    cut.extend(thinking(8_192));
    let announcement = "Let me read the remaining notes:\n\n\n";
    let run = run(vec![
        text_turn(announcement),
        cut,
        text_turn("alpha-marker"),
    ])
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    let sizes: Vec<Option<usize>> = run
        .events
        .iter()
        .filter_map(|event| match event {
            RunEvent::FinishRejected { draft_bytes, .. } => Some(*draft_bytes),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [Some("partial".len())]);
}

/// The re-ask after a cut spends an iteration of the turn's cap, as every
/// retry in the run loop does: with a cap of one, the re-ask is a second
/// iteration, past the cap, so what it answers is the turn's report.
#[tokio::test]
async fn the_re_ask_after_a_cut_spends_an_iteration_of_the_cap() {
    let model = ScriptedModel::new(vec![
        thinks_then_answers(12_288, "never read"),
        text_turn("alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(off_switch_profile());
    let requests = model.requests.clone();
    let agent = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .effort(LiveSetting::new("effort", vec!["low", "high"], "high"))
        .max_iterations(1)
        .build()
        .expect("test agent has a model");

    let result = Arc::new(agent)
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("the cap ends the turn incomplete");

    assert!(
        matches!(
            &result.end,
            RunEnd::Incomplete(ending) if ending.reason == IncompleteReason::IterationCap
        ),
        "{:?}",
        result.end
    );
    assert_eq!(
        requests.lock().unwrap().len(),
        2,
        "the re-ask is the report"
    );
}
