//! A thought that repeats itself is stopped early: the `RepeatWatch` on the
//! thinking drops the stream once a block has come round a third time, the
//! half-reply is thrown away as after a thinking cut-off, and the run goes on
//! as the engine allows (the 2026-11-06 session, where three sentences came
//! round for the whole allowance). With an off switch the step is asked again
//! with reasoning off; without one, or when the request already had it off,
//! the same request goes again with a note that its thinking was stopped, and
//! a second stop in a row ends the turn. A thought that only quotes itself is
//! read as it comes, on every engine.
use model::{Message, Part, Reasoning};

use super::*;
use crate::{IncompleteReason, NudgeKind, ThinkingRecovery, TurnIncomplete};

mod jittery;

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
    result: RunResult<String>,
    requests: Vec<CompletionRequest>,
    events: Vec<RunEvent<String>>,
}

/// Run `turns` on a small window at effort `high`, on an engine with
/// `profile`.
async fn run_on(profile: model::EngineProfile, turns: Vec<Vec<StreamEvent>>) -> Run {
    run_capped(profile, turns, None).await
}

/// [`run_on`] with the turn's steps capped at `max_iterations`, when given.
async fn run_capped(
    profile: model::EngineProfile,
    turns: Vec<Vec<StreamEvent>>,
    max_iterations: Option<u32>,
) -> Run {
    run_in_window(profile, turns, max_iterations, WINDOW).await
}

/// [`run_capped`] on a window of `window` tokens.
async fn run_in_window(
    profile: model::EngineProfile,
    turns: Vec<Vec<StreamEvent>>,
    max_iterations: Option<u32>,
    window: usize,
) -> Run {
    let model = ScriptedModel::new(turns)
        .with_context_window(window)
        .with_engine_profile(profile);
    let requests = model.requests.clone();
    let mut builder = Runner::<CapabilityContext, String>::builder();
    if let Some(steps) = max_iterations {
        builder = builder.max_iterations(steps);
    }
    let agent = Arc::new(
        builder
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(LiveSetting::new("effort", vec!["low", "high"], "high"))
            .tool(
                Tool::from_def(
                    ToolDef::new(
                        "read_big",
                        "reads a file",
                        serde_json::json!({"type":"object","properties":{}}),
                    ),
                    |_ctx: CapabilityContext, _args: serde_json::Value| async {
                        Ok::<String, String>("file contents".to_string())
                    },
                )
                .read_only(),
            )
            .build()
            .expect("test agent has a model"),
    );
    let (tx, mut rx) = mpsc::channel(256);
    let result = agent
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("go").events(tx),
        )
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
            RunEvent::ThinkingRepeat {
                thought, looped, ..
            } => Some((*thought, *looped)),
            _ => None,
        })
        .collect()
}

/// How the run went on after each thinking stop it named, in order.
fn recoveries(run: &Run) -> Vec<ThinkingRecovery> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingRepeat { recovery, .. } | RunEvent::ThinkingCut { recovery, .. } => {
                Some(*recovery)
            }
            _ => None,
        })
        .collect()
}

/// The kinds of nudge the run sent, in order.
fn nudges(run: &Run) -> Vec<NudgeKind> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::Nudged { kind, .. } => Some(*kind),
            _ => None,
        })
        .collect()
}

/// What the run tells the model when it stopped a loop in its thinking.
const TOLD_OF_A_LOOP: &str = "Your last reply was stopped: its thinking repeated the same passage \
    over and over, and none of it was kept. Do not go over it again. Make the next tool call \
    now, or give your answer.";

/// The notices of kind `thinking_stopped` in the user-role messages of
/// `request`.
fn stopped_notices(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content }
                if content.contains("<lulu_notice kind=\"thinking_stopped\">") =>
            {
                Some(content.to_string())
            }
            _ => None,
        })
        .collect()
}

/// Whether `request` has two user-role messages in a row, which strict
/// alternating-role chat templates reject.
fn has_two_user_messages_in_a_row(request: &CompletionRequest) -> bool {
    request
        .messages
        .windows(2)
        .any(|pair| pair[0].role == Role::User && pair[1].role == Role::User)
}

/// The thought of the incident: one paragraph said again and again, as the
/// fixture of `recorded_loop.rs` has it, in the deltas of a stream.
fn incident_loop() -> Vec<StreamEvent> {
    const LOOP: &str = include_str!("looping_replies/thinking_paragraph_loop.txt");
    let lead_end = LOOP.find("Let me look").expect("the loop starts");
    let (lead, looped) = LOOP.split_at(lead_end);
    let paragraph = &looped[..looped.len() / 8];
    std::iter::once(lead)
        .chain(std::iter::repeat_n(paragraph, 8))
        .map(|delta| StreamEvent::ThinkingDelta(delta.to_string()))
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
    assert!(
        stopped_notices(&run.requests[1]).is_empty(),
        "the model that was asked again without reasoning is not told"
    );
    assert_eq!(recoveries(&run), [ThinkingRecovery::ReasoningOff]);
    assert!(nudges(&run).is_empty());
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

/// The incident: an engine whose thinking has no off switch (Ollama) looped
/// on one paragraph, and nothing stopped it. The watch reads the thought on
/// every engine: the stream is dropped at the third copy, and the same
/// request goes again, with reasoning as it was and a note, so that the model
/// acts or answers.
#[tokio::test]
async fn a_thought_that_loops_where_the_engine_has_no_off_switch_is_stopped_and_told() {
    let run = run_on(
        scripted_profile(),
        vec![
            incident_loop(),
            call_turn("r1", "read_big", "{}"),
            text_turn("alpha-marker"),
        ],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 3);
    assert_eq!(
        run.requests[0].reasoning,
        Some(Reasoning::Effort("high".into()))
    );
    assert_eq!(
        run.requests[1].reasoning, run.requests[0].reasoning,
        "the engine cannot turn thinking off: the request is the same"
    );
    assert!(stopped_notices(&run.requests[0]).is_empty());
    let told = stopped_notices(&run.requests[1]);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(TOLD_OF_A_LOOP), "{}", told[0]);
    // Nothing of the half-reply is kept: the conversation is the same plus
    // an assistant message that says so and the note, so that no two user
    // messages follow each other.
    assert_eq!(
        run.requests[1].messages.len(),
        run.requests[0].messages.len() + 2
    );
    for request in &run.requests {
        assert!(
            !has_two_user_messages_in_a_row(request),
            "{:?}",
            request.messages
        );
    }
    assert_eq!(recoveries(&run), [ThinkingRecovery::Told]);
    assert_eq!(repeats(&run).len(), 1);
    assert_eq!(nudges(&run), [NudgeKind::ThinkingStopped]);
    assert_eq!(streamed_thinking(&run), 4, "the lead and three copies");
    assert!(
        run.result
            .new_messages
            .iter()
            .flat_map(|message| message.parts.iter())
            .all(|part| !matches!(part, Part::Thinking { .. })),
        "the stopped thinking is not recorded"
    );
}

/// A thought stopped twice in a row ends the turn incomplete, with what ran
/// before it kept: the model is told once, and when it loops again the run
/// does not go round again.
#[tokio::test]
async fn a_second_stopped_thought_in_a_row_ends_the_turn_incomplete() {
    let run = run_on(
        scripted_profile(),
        vec![
            call_turn("r1", "read_big", "{}"),
            incident_loop(),
            incident_loop(),
            text_turn("never read"),
        ],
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
    assert_eq!(run.requests.len(), 3, "the fourth reply is never asked for");
    // The second stop is the ending one, and says so.
    assert_eq!(
        recoveries(&run),
        [ThinkingRecovery::Told, ThinkingRecovery::Ended]
    );
    assert_eq!(nudges(&run), [NudgeKind::ThinkingStopped]);
    for request in &run.requests {
        assert!(
            !has_two_user_messages_in_a_row(request),
            "{:?}",
            request.messages
        );
    }
    assert!(
        run.result
            .new_messages
            .iter()
            .flat_map(|message| message.parts.iter())
            .any(|part| matches!(part, Part::ToolResult { content, .. } if content.contains("file contents"))),
        "the result of the call that ran is kept"
    );
}

/// While the model is asked for its final report nothing is told, counted or
/// ended by a stopped thought: the note would say "tool call" with the tools
/// withdrawn, and an ending would skip the summary the run writes. The request
/// goes again as it was, and the report's own request limit ends the turn on
/// that summary.
#[tokio::test]
async fn a_stopped_thought_while_the_report_is_asked_for_is_asked_again_and_bounded() {
    let run = run_capped(
        scripted_profile(),
        vec![
            call_turn("r1", "read_big", "{}"),
            incident_loop(),
            incident_loop(),
            text_turn("never read"),
        ],
        Some(1),
    )
    .await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the turn is incomplete: {:?}", run.result.end);
    };
    assert_eq!(
        ending.reason,
        IncompleteReason::IterationCap,
        "the report's own ending, not the thinking's"
    );
    assert_eq!(run.requests.len(), 3);
    assert_eq!(
        recoveries(&run),
        [ThinkingRecovery::Again, ThinkingRecovery::Again]
    );
    assert_eq!(nudges(&run), [NudgeKind::FinalReport]);
    assert!(
        run.requests
            .iter()
            .all(|request| stopped_notices(request).is_empty()),
        "no note about a tool call while the tools are withdrawn"
    );
    let summary = run
        .result
        .new_messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .expect("the run wrote its summary")
        .text_content();
    assert!(summary.contains("gave no report"), "{summary}");
}

/// A reply cut while a call was written, then a stopped thought, are two
/// cuts of different kinds: the turn ends as `CutOff`, whose words do not
/// say the thought was a call.
#[tokio::test]
async fn a_cut_call_then_a_stopped_thought_end_the_turn_as_a_mixed_cut() {
    let cut_call = vec![
        StreamEvent::ToolCallStart {
            id: "r1".into(),
            name: "read_big".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "r1".into(),
            fragment: r#"{"path": "no"#.into(),
        },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let run = run_on(
        scripted_profile(),
        vec![cut_call, incident_loop(), text_turn("never read")],
    )
    .await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the turn is incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::CutOff);
    assert_eq!(run.requests.len(), 2);
    assert!(
        !ending.detail().contains("while it was writing a tool call"),
        "{}",
        ending.detail()
    );
}

/// A thought stopped after a reply that was cut at the length limit and asked
/// to continue does not say the reply was dropped: its text stands, and the
/// note says so.
#[tokio::test]
async fn the_note_of_a_stopped_thought_says_what_stands_of_a_continued_reply() {
    let cut_off = vec![
        StreamEvent::TextDelta("The notes say alpha".to_string()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let run = run_on(
        scripted_profile(),
        vec![cut_off, incident_loop(), text_turn("-marker.")],
    )
    .await;
    assert_eq!(run.requests.len(), 3);
    let told = stopped_notices(&run.requests[2]);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("none of that thinking was kept. What you wrote before it stands."),
        "{}",
        told[0]
    );
    assert!(!told[0].contains("none of it was kept"), "{}", told[0]);
}

/// A whole reply between two stops resets the count: the model that loops,
/// acts, and loops again is told each time.
#[tokio::test]
async fn a_whole_reply_between_two_stopped_thoughts_resets_the_count() {
    let run = run_on(
        scripted_profile(),
        vec![
            incident_loop(),
            call_turn("r1", "read_big", "{}"),
            incident_loop(),
            text_turn("alpha-marker"),
        ],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 4);
    assert_eq!(recoveries(&run), [ThinkingRecovery::Told; 2]);
    assert_eq!(
        nudges(&run),
        [NudgeKind::ThinkingStopped, NudgeKind::ThinkingStopped]
    );
}

/// Where the thinking has an off switch the first stop asks again with
/// reasoning off and says nothing to the model; a model that loops anyway
/// with it off is told on the next request, and a third reply is the
/// answer.
#[tokio::test]
async fn a_model_that_loops_with_reasoning_off_is_told() {
    let run = run_on(
        off_switch_profile(),
        vec![incident_loop(), incident_loop(), text_turn("alpha-marker")],
    )
    .await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 3);
    assert_eq!(
        run.requests[0].reasoning,
        Some(Reasoning::Effort("high".into()))
    );
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::Off));
    assert!(stopped_notices(&run.requests[1]).is_empty());
    assert_eq!(run.requests[2].reasoning, Some(Reasoning::Off));
    assert_eq!(stopped_notices(&run.requests[2]).len(), 1);
    assert_eq!(
        recoveries(&run),
        [ThinkingRecovery::ReasoningOff, ThinkingRecovery::Told]
    );
    assert_eq!(nudges(&run), [NudgeKind::ThinkingStopped]);
}

/// A model that loops with reasoning off, again after it was told, ends the
/// turn: the re-ask with reasoning off, the told one, and no more.
#[tokio::test]
async fn a_model_that_keeps_looping_with_reasoning_off_ends_the_turn() {
    let run = run_on(
        off_switch_profile(),
        vec![
            incident_loop(),
            incident_loop(),
            incident_loop(),
            text_turn("never read"),
        ],
    )
    .await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the turn is incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::ThinkingStopped);
    assert_eq!(run.requests.len(), 3);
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
