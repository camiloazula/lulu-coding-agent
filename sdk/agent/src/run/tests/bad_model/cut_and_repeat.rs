//! Bad-model tests of replies cut off at the length limit and of text or thinking that repeats.

use super::*;

/// How many messages of `request` ask the model to continue a cut-off reply.
fn continue_nudges(request: &CompletionRequest) -> usize {
    request
        .messages
        .iter()
        .filter(|message| {
            message.role == Role::User
                && message.text_content()
                    == notice(
                        crate::NudgeKind::LengthContinue,
                        finish::MAX_TOKENS_CONTINUE_NUDGE,
                    )
        })
        .count()
}

/// A reply cut off at the length limit is not the answer: the model is asked
/// once to continue, and the answer is the cut-off text followed by the rest.
#[tokio::test]
async fn a_reply_cut_off_at_the_length_limit_is_continued_once() {
    let (result, requests) = run_stall(vec![
        stop_turn("notes.md says alpha", StopReason::MaxTokens),
        text_turn("-marker."),
        text_turn("never requested"),
    ])
    .await;

    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.len(), 2);
    assert_eq!(continue_nudges(&requests[0]), 0);
    assert_eq!(continue_nudges(&requests[1]), 1);
    assert_eq!(
        requests[1].tool_choice,
        ToolChoice::Auto,
        "a continuation does not force a call"
    );
    // The retry keeps what the model wrote before the nudge.
    let kept = &requests[1].messages[requests[1].messages.len() - 2];
    assert_eq!(kept.role, Role::Assistant);
    assert_eq!(kept.text_content(), "notes.md says alpha");
}

/// Run `turns` at effort `high` and return the result and every request.
async fn run_reasoning(
    turns: Vec<Vec<StreamEvent>>,
) -> (RunResult<String>, Vec<CompletionRequest>) {
    run_reasoning_on(ScriptedModel::new(turns)).await
}

/// A model that says one paragraph again and again is stopped on the
/// third copy: the model is not read to the length limit, the saved answer
/// holds the paragraph once, and the run goes on as with any finished reply.
#[tokio::test]
async fn a_model_that_repeats_a_paragraph_is_stopped_and_its_answer_keeps_it_once() {
    let paragraph = "The notes file says alpha-marker, and nothing else of use is in it at all.";
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let mut turn = vec![StreamEvent::TextDelta("What the file says:\n\n".into())];
    turn.extend((0..200).map(|_| StreamEvent::TextDelta(format!("{paragraph}\n\n"))));
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    });
    let model = ScriptedModel::new(vec![turn]);
    let requests = model.requests.clone();
    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");
    let RunEnd::Output(answer) = &result.end else {
        panic!("the reply is the answer: {:?}", result.end);
    };
    assert_eq!(answer.matches(paragraph).count(), 1, "{answer}");
    assert_eq!(requests.lock().unwrap().len(), 1, "no continuation request");
}

/// A model whose thinking says the same block again and again is stopped on
/// the third copy, long before its allowance, and asked again without
/// reasoning; the real call it then makes runs on the real tools, and its
/// answer is the turn's.
#[tokio::test]
async fn a_model_whose_thinking_repeats_is_stopped_and_its_next_try_runs_the_real_call() {
    let block = "Actually, the context tells me a lot. Let me look at what I actually did first.\n\
        Let me check the spilled outputs and my actual tool calls before I answer this.\n";
    let looping: Vec<StreamEvent> = (0..400)
        .map(|_| StreamEvent::ThinkingDelta(block.to_string()))
        .collect();
    let model = ScriptedModel::new(vec![
        looping,
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .with_context_window(8_192)
    .with_engine_profile(off_switch_profile());
    let (result, requests) = run_reasoning_on(model).await;
    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.len(), 3);
    assert!(requests[0]
        .reasoning
        .as_ref()
        .is_some_and(model::Reasoning::is_on));
    assert_eq!(requests[1].reasoning, Some(model::Reasoning::Off));
    // Stopped by the watch, not the limit: three copies of the block are
    // well under the 512-token allowance of this window.
    assert!(
        result.usage.output_tokens < 512,
        "{:?}: the thought ran to its limit",
        result.usage
    );
}

/// The same model on an engine whose thinking cannot be turned off (the
/// Ollama incident): stopped on the third copy all the same, and the same
/// request goes again with a note; the real call it then makes runs on the
/// real tools, and its answer is the turn's.
#[tokio::test]
async fn a_model_whose_thinking_repeats_with_no_off_switch_is_stopped_and_told() {
    let block = "Actually, the context tells me a lot. Let me look at what I actually did first.\n\
        Let me check the spilled outputs and my actual tool calls before I answer this.\n";
    let looping: Vec<StreamEvent> = (0..400)
        .map(|_| StreamEvent::ThinkingDelta(block.to_string()))
        .collect();
    let model = ScriptedModel::new(vec![
        looping,
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .with_context_window(8_192);
    let (result, requests) = run_reasoning_on(model).await;
    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.len(), 3);
    assert!(requests[0]
        .reasoning
        .as_ref()
        .is_some_and(model::Reasoning::is_on));
    assert_eq!(
        requests[1].reasoning, requests[0].reasoning,
        "there is no off switch to ask again with"
    );
    let told = |request: &CompletionRequest| {
        request
            .messages
            .iter()
            .flat_map(|message| &message.parts)
            .filter(|part| {
                matches!(part, Part::Text { content }
                    if content.contains("kind=\"thinking_stopped\""))
            })
            .count()
    };
    assert_eq!(told(&requests[0]), 0);
    assert_eq!(told(&requests[1]), 1, "told once");
    assert!(
        result.usage.output_tokens < 512,
        "{:?}: the thought ran to its limit",
        result.usage
    );
    assert!(
        tool_results(&result.new_messages)
            .iter()
            .any(|body| body.contains("alpha-marker")),
        "the call it made after being told ran"
    );
}

/// A thought that never ends and never says a thing twice: only its length
/// stops it.
fn endless_thought() -> Vec<StreamEvent> {
    (0..400)
        .map(|chunk| {
            let words: String = (0..64)
                .map(|word| format!("{} ", letters(chunk * 64 + word)))
                .collect::<Vec<String>>()
                .concat();
            StreamEvent::ThinkingDelta(words)
        })
        .collect()
}

/// A model that thinks without end is stopped at its allowance and
/// asked again without reasoning, for the rest of the turn; the real call it
/// then makes runs on the real tools, and its answer is the turn's.
#[tokio::test]
async fn a_model_that_thinks_without_end_is_stopped_and_stays_off_for_the_turn() {
    let model = ScriptedModel::new(vec![
        endless_thought(),
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .with_context_window(8_192)
    .with_engine_profile(off_switch_profile());
    let (result, requests) = run_reasoning_on(model).await;
    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.len(), 3);
    assert!(requests[0]
        .reasoning
        .as_ref()
        .is_some_and(model::Reasoning::is_on));
    assert_eq!(requests[1].reasoning, Some(model::Reasoning::Off));
    assert_eq!(
        requests[2].reasoning,
        Some(model::Reasoning::Off),
        "a cut sticks: the next step does not ask to think again"
    );
    assert!(
        tool_results(&result.new_messages)
            .iter()
            .any(|body| body.contains("alpha-marker")),
        "the call it made after the cut ran"
    );
}

/// An engine whose list publishes the levels and that has the off switch
/// puts the model's level on the wire, so the allowance is no cut of its own;
/// a thought with no repeat in it that never ends is stopped at the backstop
/// (three quarters of the reply: 1,920 of this window's 2,560 tokens) and the
/// real call it makes after is asked for with reasoning off, for the turn.
#[tokio::test]
async fn a_long_thought_with_no_repeat_is_stopped_at_the_backstop_and_the_call_runs_off() {
    let published = model::EngineProfile {
        thinking: model::ThinkingControl {
            toggle: model::Fact::Documented(true),
            off: model::Fact::Documented(true),
            effort: model::Fact::Documented(true),
            ..model::ThinkingControl::UNKNOWN
        },
        ..model::EngineProfile::UNKNOWN
    };
    let model = ScriptedModel::new(vec![
        endless_thought(),
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .with_context_window(8_192)
    .with_engine_profile(published)
    .with_effort_levels(vec!["low", "high"]);
    let (result, requests) = run_reasoning_on(model).await;
    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests[0].reasoning,
        Some(model::Reasoning::Effort("high".into())),
        "the level goes on the wire, so the allowance cuts nothing"
    );
    assert_eq!(requests[0].max_tokens, Some(2_560));
    assert_eq!(requests[1].reasoning, Some(model::Reasoning::Off));
    assert_eq!(
        requests[2].reasoning,
        Some(model::Reasoning::Off),
        "a cut sticks: the next step does not ask to think again"
    );
    // Cut at the backstop: past 1,920 tokens (not at the allowance of 512),
    // and the stream was not read to the end or to the length limit.
    let output = result.usage.output_tokens;
    assert!((1_920..2_560).contains(&output), "{:?}", result.usage);
    assert!(
        tool_results(&result.new_messages)
            .iter()
            .any(|body| body.contains("alpha-marker")),
        "the call it made after the cut ran"
    );
}

/// A reply that was only reasoning when the length limit cut it off has no
/// answer to continue: asking again at the same effort would spend the same
/// budget the same way. The retry asks without reasoning, and says to answer.
#[tokio::test]
async fn a_reply_cut_off_while_reasoning_is_retried_without_reasoning() {
    let (result, requests) = run_reasoning(vec![
        vec![
            StreamEvent::ThinkingDelta("hmm, let me think".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ],
        text_turn("notes.md says alpha-marker."),
    ])
    .await;

    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].reasoning,
        Some(model::Reasoning::Effort("high".into()))
    );
    assert_eq!(
        requests[1].reasoning,
        Some(model::Reasoning::Off),
        "the retry does not reason"
    );
    let last = requests[1].messages.last().expect("a nudge");
    assert_eq!(
        last.text_content(),
        notice(
            crate::NudgeKind::LengthAnswer,
            finish::MAX_TOKENS_ANSWER_NUDGE
        )
    );
}

/// A reply cut off in its answer keeps its effort: reasoning is not what ran
/// out, and the continuation is of the text.
#[tokio::test]
async fn a_reply_cut_off_in_its_answer_keeps_its_effort() {
    let (_, requests) = run_reasoning(vec![
        stop_turn("notes.md says alpha", StopReason::MaxTokens),
        text_turn("-marker."),
    ])
    .await;

    assert_eq!(
        requests[1].reasoning,
        Some(model::Reasoning::Effort("high".into()))
    );
    assert_eq!(continue_nudges(&requests[1]), 1);
}

/// Cut off again after the continuation, the turn ends incomplete instead of
/// accepting half an answer, and the journal says so.
#[tokio::test]
async fn a_reply_cut_off_twice_ends_incomplete() {
    let (workspace_dir, ctx, layout) = journaled_workspace("20260926-max-tokens");
    let model = ScriptedModel::new(vec![
        stop_turn("The first half", StopReason::MaxTokens),
        stop_turn(" and more of it", StopReason::MaxTokens),
        text_turn("never requested"),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &workspace_dir)
        .run_request(ctx, RunRequest::prompt("explain notes.md"))
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::MaxTokens,
            promised: String::new(),
            recovery_spent: false,
        })
    );
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "one continuation, no more");
    assert_eq!(continue_nudges(&requests[1]), 1);
    assert_eq!(
        journaled(
            &workspace_dir,
            &layout,
            history::HistoryKind::TurnIncomplete
        ),
        ["max_tokens"]
    );
}

/// A reply that turns into a flood of newlines is stopped as a loop, and the
/// flood never reaches the conversation: Nemotron on oMLX wrote 163,624
/// newlines over ten minutes until the length limit, and the run kept them as
/// text the estimate counted at 54k tokens while the server read none, so
/// every later report looked like a silent cut and shed the tool output.
#[tokio::test]
async fn a_flood_of_newlines_is_stopped_and_never_kept() {
    let (files, mut turns) = four_reads();
    // After the first read, a step that is nothing but newlines, as the
    // trial's was, until the length limit would have ended it.
    let flood_at = 1;
    turns.insert(
        flood_at,
        vec![
            StreamEvent::TextDelta("\n".repeat(200_000)),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ],
    );
    let steps = turns.len();
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns)
        .reporting(&(0..8).map(|call| (call, 1.0)).collect::<Vec<_>>())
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
            "the flood made a cut: {event:?}"
        );
    }
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), steps, "every scripted step was asked for");
    for (n, request) in requests.iter().enumerate() {
        let longest_blank = request
            .messages
            .iter()
            .flat_map(|message| &message.parts)
            .filter_map(|part| match part {
                Part::Text { content } => Some(content),
                _ => None,
            })
            .map(|text| {
                text.split(|ch: char| !ch.is_whitespace())
                    .map(str::len)
                    .max()
                    .unwrap_or(0)
            })
            .max()
            .unwrap_or(0);
        assert!(
            longest_blank < 2_048,
            "request {n} carries {longest_blank} blank bytes"
        );
    }
}
