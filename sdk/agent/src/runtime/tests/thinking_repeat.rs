//! A thought that repeats itself is stopped early: the thinking limit's
//! `RepeatWatch` on the thinking drops the stream once a block has come
//! round a third time, the half-reply is thrown away as after a thinking
//! cut-off, and the run asks again without reasoning (the 2026-11-06
//! session, where three sentences came round for the whole allowance). A
//! thought that only quotes itself is read as it comes, and so is every
//! thought on an engine whose thinking has no off switch.

use model::{Message, Part, Reasoning};

use super::*;

/// The sentences the 2026-11-06 session's model said again and again while
/// it thought, as the live area showed them.
const BLOCK: &str = "Actually, the context tells me a lot. Let me look at what I actually did.\n\
    I used `web_fetch` to fetch specific URLs. Let me check the spilled outputs and my actual tool calls.\n\
    Let me be honest about what I did. I didn't actually run searches, I used `web_fetch` to fetch specific URLs.\n";

/// A window small enough that the plan's thinking allowance is 512 tokens
/// (2,048 bytes at the prose rate): a loop found under it is the watch's,
/// not the limit's.
const WINDOW: usize = 8_192;
const ALLOWANCE_TOKENS: usize = 512;

/// A thought that says `BLOCK` `copies` times, then an answer.
fn repeats_then_answers(copies: usize, answer: &str) -> Vec<StreamEvent> {
    let mut turn: Vec<StreamEvent> = (0..copies)
        .map(|_| StreamEvent::ThinkingDelta(BLOCK.to_string()))
        .collect();
    turn.extend(text_turn(answer));
    turn
}

struct Run {
    result: AgentResult<String>,
    requests: Vec<CompletionRequest>,
    events: Vec<RunEvent<String>>,
}

/// Run `turns` on a small window at effort `high`, on an engine with
/// `profile`.
async fn run_on(profile: model::EngineProfile, turns: Vec<Vec<StreamEvent>>) -> Run {
    let model = ScriptedModel::new(turns)
        .with_context_window(WINDOW)
        .with_engine_profile(profile);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(LiveSetting::new("effort", vec!["low", "high"], "high"))
            .build()
            .expect("test agent has a model"),
    );
    let (tx, mut rx) = mpsc::channel(256);
    let result = agent
        .run_with_events(CapabilityContext::detached(), "go", &[], Some(tx))
        .await
        .expect("the run ends");
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    let requests = requests.lock().unwrap().clone();
    Run {
        result,
        requests,
        events,
    }
}

fn repeats(run: &Run) -> Vec<(usize, usize)> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingRepeat { thought, looped } => Some((*thought, *looped)),
            _ => None,
        })
        .collect()
}

fn thinking_cuts(run: &Run) -> usize {
    run.events
        .iter()
        .filter(|event| matches!(event, RunEvent::ThinkingCut { .. }))
        .count()
}

fn streamed_thinking(run: &Run) -> usize {
    run.events
        .iter()
        .filter(|event| matches!(event, RunEvent::ThinkingDelta(_)))
        .count()
}

/// A thought that says a block a third time is stopped there, well under the
/// allowance: the run asks again without reasoning, nothing of the half-reply
/// is kept, and the stop is named once with the size of the loop.
#[tokio::test]
async fn a_thought_that_repeats_a_block_is_stopped_and_asked_again_with_reasoning_off() {
    let run = run_on(
        off_switch_profile(),
        vec![
            // Two hundred copies are scripted; the run reads three.
            repeats_then_answers(200, "never read"),
            text_turn("alpha-marker"),
        ],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(
        endings(&run.events),
        [(1, RequestEnding::Stopped), (2, RequestEnding::Answered)]
    );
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
        "the stopped thinking is not recorded"
    );
    let repeats = repeats(&run);
    assert_eq!(repeats.len(), 1, "{repeats:?}");
    let (thought, looped) = repeats[0];
    assert!(looped > 0 && looped <= thought, "{repeats:?}");
    assert!(
        thought < ALLOWANCE_TOKENS,
        "the watch stopped the thought before its limit would have: {repeats:?}"
    );
    assert_eq!(thinking_cuts(&run), 0, "the limit was not reached");
    assert_eq!(streamed_thinking(&run), 3, "stopped on the third copy");
    // What the stopped stream spent on thinking is counted, though it never
    // reached its `Done`.
    assert!(
        run.result.usage.output_tokens as usize >= thought,
        "{:?} for {thought} thought",
        run.result.usage
    );
}

/// A thought that says a block twice is quoting itself, not looping: it is
/// read to its answer and nothing is asked again.
#[tokio::test]
async fn a_thought_that_quotes_itself_once_is_read_as_it_comes() {
    let run = run_on(
        off_switch_profile(),
        vec![repeats_then_answers(2, "alpha-marker")],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 1, "no second request");
    assert!(repeats(&run).is_empty());
    assert_eq!(streamed_thinking(&run), 2);
}

/// On an engine whose thinking cannot be turned off the re-ask would be the
/// request that was stopped, so the thinking is not watched there, as it is
/// not counted against a limit: the thought is read as it comes.
#[tokio::test]
async fn a_thought_is_not_watched_where_the_engine_has_no_off_switch() {
    let run = run_on(
        scripted_profile(),
        vec![repeats_then_answers(6, "alpha-marker")],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 1, "no second request");
    assert!(repeats(&run).is_empty());
    assert_eq!(streamed_thinking(&run), 6, "read to the end");
}

/// The thinking and the text are two streams: a block a thought said twice
/// and the answer then says once is not a loop of either.
#[tokio::test]
async fn the_thinking_watch_and_the_text_watch_read_apart() {
    let mut turn: Vec<StreamEvent> = (0..2)
        .map(|_| StreamEvent::ThinkingDelta(BLOCK.to_string()))
        .collect();
    turn.push(StreamEvent::TextDelta(BLOCK.to_string()));
    turn.push(StreamEvent::TextDelta("alpha-marker".to_string()));
    turn.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::EndTurn),
    });
    let run = run_on(off_switch_profile(), vec![turn]).await;
    let RunEnd::Output(answer) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert!(answer.ends_with("alpha-marker"), "{answer}");
    assert_eq!(run.requests.len(), 1);
    assert!(repeats(&run).is_empty());
    assert!(
        run.events
            .iter()
            .all(|event| !matches!(event, RunEvent::RepeatCut { .. })),
        "the text was not cut"
    );
}

/// Pasted output in a thought (a build's warning, once per call site) is a
/// log, not a loop: its lines differ in a path or a number, so no block of
/// them comes round, and the reasoning around it is read on to the answer.
#[tokio::test]
async fn a_thought_that_pastes_a_build_s_warnings_is_read_as_it_comes() {
    let mut turn = vec![StreamEvent::ThinkingDelta("The build said:\n".to_string())];
    turn.extend((1..=3).map(|n| {
        StreamEvent::ThinkingDelta(format!(
            "warning: unused variable `tail` in sdk/agent/src/runtime/stream.rs:{}, at the call site\n",
            n * 40
        ))
    }));
    turn.push(StreamEvent::ThinkingDelta(
        "So the variable is unused in three places; I will remove it and run the build again.\n"
            .to_string(),
    ));
    turn.extend(text_turn("alpha-marker"));
    let run = run_on(off_switch_profile(), vec![turn]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 1, "no second request");
    assert!(repeats(&run).is_empty(), "{:?}", repeats(&run));
    assert_eq!(streamed_thinking(&run), 5, "read to the end");
}

/// The rule is the text watch's, so one line of sixty characters said three
/// times running is a loop in a thought as it is in an answer: the thought
/// is stopped and the step asked again without reasoning, where the same
/// line in an answer is cut back to its first copy. Pinned so that a change
/// to the rule for one stream is a decision about both.
#[tokio::test]
async fn one_long_line_said_three_times_is_a_loop_in_a_thought_as_in_an_answer() {
    let line =
        "warning: unused variable `tail` in sdk/agent/src/runtime/stream.rs, at the call site\n";
    let mut thought: Vec<StreamEvent> = (0..3)
        .map(|_| StreamEvent::ThinkingDelta(line.to_string()))
        .collect();
    thought.extend(text_turn("never read"));
    let run = run_on(
        off_switch_profile(),
        vec![thought, text_turn("alpha-marker")],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(repeats(&run).len(), 1);

    let mut answer = vec![StreamEvent::TextDelta(
        "Here is the answer.\n\n".to_string(),
    )];
    answer.extend((0..3).map(|_| StreamEvent::TextDelta(line.to_string())));
    answer.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::EndTurn),
    });
    let run = run_on(off_switch_profile(), vec![answer]).await;
    let RunEnd::Output(text) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(text.matches("warning:").count(), 1, "{text}");
    assert!(
        run.events
            .iter()
            .any(|event| matches!(event, RunEvent::RepeatCut { .. })),
        "the same line is cut from an answer"
    );
}

/// Session 1ead766d's thought: a list of names to search for whose last
/// bullet, ``- `eval` ``, came round until the length limit (40,960 tokens,
/// 226 seconds). It is stopped at its hundredth copy, well before the
/// thinking limit, and the step asked again without reasoning; the same
/// bullet in an answer is cut back to its first copy.
#[tokio::test]
async fn a_short_bullet_said_again_and_again_is_stopped_in_a_thought_or_an_answer() {
    let list = "Let me think about what \"fishy\" patterns to look for:\n\
                - `eval`, `eval_command`, `eval_string`\n- `system()`\n";
    let mut thought = vec![StreamEvent::ThinkingDelta(list.to_string())];
    thought.extend((0..5_000).map(|_| StreamEvent::ThinkingDelta("- `eval`\n".to_string())));
    thought.extend(text_turn("never read"));
    let run = run_on(
        off_switch_profile(),
        vec![thought, text_turn("alpha-marker")],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::Off));
    let repeats = repeats(&run);
    assert_eq!(repeats.len(), 1, "{repeats:?}");
    assert!(repeats[0].0 < ALLOWANCE_TOKENS, "{repeats:?}");
    assert_eq!(thinking_cuts(&run), 0, "the limit was not reached");
    assert_eq!(
        streamed_thinking(&run),
        101,
        "stopped on the hundredth copy"
    );

    let mut answer = vec![StreamEvent::TextDelta(list.to_string())];
    answer.extend((0..5_000).map(|_| StreamEvent::TextDelta("- `eval`\n".to_string())));
    answer.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    });
    let run = run_on(off_switch_profile(), vec![answer]).await;
    let RunEnd::Output(text) = &run.result.end else {
        panic!("the reply is the answer: {:?}", run.result.end);
    };
    assert_eq!(text, &format!("{list}- `eval`\n"));
    assert_eq!(run.requests.len(), 1, "a cut reply is a finished one");
    assert!(
        run.events
            .iter()
            .any(|event| matches!(event, RunEvent::RepeatCut { .. })),
        "{:?}",
        run.events.len()
    );
}
