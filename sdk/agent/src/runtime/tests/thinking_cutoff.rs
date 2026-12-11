//! The client-side thinking cut-off: a stream that thinks past its
//! limit is stopped and the half-reply is dropped (nothing of it is recorded,
//! no tool call it had begun is left in the history). On an engine whose
//! thinking can be turned off the plan's allowance is the limit and the run
//! asks again with reasoning off; on any other request the limit is the
//! backstop (the request's `max_tokens`) and the model is told.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::fmt::Write as _;

use model::{Message, Part, Reasoning, ToolChoice};

use crate::{IncompleteReason, ThinkingRecovery};

use super::*;

/// A window small enough that the plan's thinking allowance is 512 tokens
/// (a 2,048-token reply and a quarter of it), which the run counts at the
/// prose rate: 2,048 bytes of thinking.
const WINDOW: usize = 8_192;
const ALLOWANCE_TOKENS: usize = 512;

/// `bytes` bytes of thinking, in chunks, as a model streams it.
pub(super) fn thinking(bytes: usize) -> Vec<StreamEvent> {
    (0..bytes / 256)
        .map(|_| StreamEvent::ThinkingDelta("x".repeat(256)))
        .collect()
}

/// A turn that thinks `bytes`, then answers.
pub(super) fn thinks_then_answers(bytes: usize, answer: &str) -> Vec<StreamEvent> {
    let mut turn = thinking(bytes);
    turn.extend(text_turn(answer));
    turn
}

pub(super) struct Run {
    pub(super) result: AgentResult<String>,
    pub(super) requests: Vec<CompletionRequest>,
    pub(super) events: Vec<RunEvent<String>>,
}

/// Run `turns` on an engine with an off switch.
async fn run(turns: Vec<Vec<StreamEvent>>) -> Run {
    run_on(off_switch_profile(), turns).await
}

/// Run `turns` on a small window at effort `high` with a `read_big` tool, on
/// an engine with `profile`.
async fn run_on(profile: model::EngineProfile, turns: Vec<Vec<StreamEvent>>) -> Run {
    run_model(
        ScriptedModel::new(turns)
            .with_context_window(WINDOW)
            .with_engine_profile(profile),
    )
    .await
}

/// Run the scripted `model` the way [`run_on`] does.
async fn run_model(model: ScriptedModel) -> Run {
    run_model_after(model, &[]).await
}

/// Run the scripted `model` after the conversation `history`.
async fn run_model_after(model: ScriptedModel, history: &[Message]) -> Run {
    run_model_with_effort(
        model,
        history,
        LiveSetting::new("effort", vec!["low", "high"], "high"),
        None,
    )
    .await
}

/// What a test does each time the model's `read_big` call runs: with the
/// session's context and the call's number (0-based).
pub(super) type OnRead = Arc<dyn Fn(&CapabilityContext, usize) + Send + Sync>;

/// Run the scripted `model` after `history` with the effort setting `effort`
/// (whose current value is the session's level), and `on_read`, if any, called
/// with the session's state each time the model's `read_big` call runs: a
/// stand-in for the person choosing `/effort` mid-turn.
pub(super) async fn run_model_with_effort(
    model: ScriptedModel,
    history: &[Message],
    effort: LiveSetting,
    on_read: Option<OnRead>,
) -> Run {
    let requests = model.requests.clone();
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut builder = Runner::<CapabilityContext, String>::builder();
    if on_read.is_some() {
        // A session is what holds a `/effort` chosen mid-turn.
        builder = builder.capabilities(Vec::new());
    }
    let agent = Arc::new(
        builder
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(effort)
            .tool(
                Tool::from_def(
                    ToolDef::new(
                        "read_big",
                        "reads a file",
                        serde_json::json!({"type":"object","properties":{}}),
                    ),
                    move |ctx: CapabilityContext, _args: serde_json::Value| {
                        let nth = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if let Some(on_read) = &on_read {
                            on_read(&ctx, nth);
                        }
                        async { Ok::<String, String>("file contents".to_string()) }
                    },
                )
                .read_only(),
            )
            .build()
            .expect("test agent has a model"),
    );
    let (tx, mut rx) = mpsc::channel(256);
    let result = agent
        .run_with_events(CapabilityContext::detached(), "go", history, Some(tx))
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

pub(super) fn cuts(run: &Run) -> Vec<(usize, usize)> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingCut { thought, limit, .. } => Some((*thought, *limit)),
            _ => None,
        })
        .collect()
}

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
/// stopped past the request's `max_tokens`, and the same request goes again
/// with a note.
#[tokio::test]
async fn an_engine_without_an_off_switch_is_stopped_past_the_backstop_and_told() {
    // This window's request asks for 2,560 tokens: the thinking and the
    // answer together may not pass them (10,240 bytes of thinking).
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
    assert_eq!(cuts[0].1, 2_560, "{cuts:?}");
    assert_eq!(recoveries(&run), [ThinkingRecovery::Told]);
    let notices = told_in(&run.requests[1]);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains("it thought for about 2624 tokens without a tool call or an answer"),
        "{}",
        notices[0]
    );
    assert!(told_in(&run.requests[0]).is_empty());
}

/// What the model is told in `request` about its thinking being stopped.
pub(super) fn told_in(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content } if content.contains("kind=\"thinking_stopped\"") => {
                Some(content.to_string())
            }
            _ => None,
        })
        .collect()
}

/// How the run went on after each thinking stop, in order.
pub(super) fn recoveries(run: &Run) -> Vec<ThinkingRecovery> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingCut { recovery, .. } | RunEvent::ThinkingRepeat { recovery, .. } => {
                Some(*recovery)
            }
            _ => None,
        })
        .collect()
}

/// Thinking that does not repeat, `bytes` of it, in lines.
pub(super) fn varied_thinking(bytes: usize) -> Vec<StreamEvent> {
    let mut thought = String::new();
    let mut line = 0_u32;
    while thought.len() < bytes {
        let _ = writeln!(
            thought,
            "case {line} weighs the options: {:x}",
            line.wrapping_mul(2_654_435_761)
        );
        line += 1;
    }
    thought.truncate(bytes);
    vec![StreamEvent::ThinkingDelta(thought)]
}

/// Thinking within the backstop is left alone where the engine has no off
/// switch: a thousand tokens of it, in one request, with nothing said.
#[tokio::test]
async fn thinking_within_the_backstop_is_untouched_where_the_engine_has_no_off_switch() {
    let mut turn = varied_thinking(4_096);
    turn.extend(text_turn("alpha-marker"));
    let run = run_on(model::EngineProfile::UNKNOWN, vec![turn]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 1);
    assert!(recoveries(&run).is_empty());
    assert!(cuts(&run).is_empty());
}

/// Late in a turn the window leaves little for the reply: `max_tokens` shrinks
/// to little more than the answer's room. A healthy thought that fits in it,
/// with a call after it, is not a runaway (it ran to its end on main), on an
/// engine whose thinking cannot be turned off as on any other.
#[tokio::test]
async fn a_healthy_thought_late_in_a_turn_is_left_alone_where_the_engine_has_no_off_switch() {
    // A conversation that fills most of the small window.
    let earlier = vec![
        Message::user("x".repeat(19_000)),
        Message::assistant_text("Noted."),
    ];
    let mut turn = varied_thinking(3_600);
    turn.extend(call_turn("r1", "read_big", "{}"));
    let model = ScriptedModel::new(vec![turn, text_turn("alpha-marker")])
        .with_context_window(WINDOW)
        .with_engine_profile(model::EngineProfile::UNKNOWN);
    let run = run_model_after(model, &earlier).await;
    let max_tokens = run.requests[0].max_tokens.expect("a request sets it") as usize;
    // 900 tokens of thinking: more than the room `max_tokens` leaves beyond
    // the least answer (1,024), less than `max_tokens` itself.
    assert!(
        (900..1_900).contains(&max_tokens),
        "the late request's max_tokens: {max_tokens}"
    );
    assert!(max_tokens - 1_024 < 900, "{max_tokens}");
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(
        run.requests.len(),
        2,
        "the second is the answer to the call"
    );
    assert!(recoveries(&run).is_empty(), "{:?}", recoveries(&run));
    assert!(cuts(&run).is_empty());
}

/// What the guard does for a request, at the numbers of the incident (a
/// request for 10,240 tokens, a plan allowing 2,048 of thinking): where the
/// engine controls the thinking (a cap, or a level that goes on the wire) the
/// run adds no cut of its own, and its allowance is a fallback for a request
/// nothing controls; the person's `reasoning_budget` is held on any engine.
#[test]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn the_guard_picks_a_limit_and_a_recovery_for_each_request() {
    use super::super::iteration::{thinking_guard, ThinkingFacts};
    use capabilities_core::budget::WindowPlan;
    use model::EffortStep;
    use ThinkingRecovery::{ReasoningOff, SteppedDown, Told};

    let plan = WindowPlan {
        reply: 8_192,
        reasoning_allowance: 2_048,
        ..WindowPlan::new(65_536)
    };
    let budgeted = WindowPlan {
        reasoning_allowance: 1_000,
        reasoning_budget_set: true,
        ..plan
    };
    let effort = Reasoning::Effort("high".into());
    let capped = Reasoning::capped(1_000);
    let facts = |off_switch, step| ThinkingFacts { off_switch, step };
    let nothing = facts(false, None);
    let off = facts(true, None);
    let levels = |below| {
        facts(
            false,
            Some(EffortStep {
                sent: "high",
                below,
            }),
        )
    };

    // No off switch, no level on the wire: the backstop is the request's own
    // `max_tokens`, and the model is told.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    // Late in a turn `max_tokens` is little more than the answer's room, and
    // is still the backstop: a thought that fits in it is left alone.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, Some(1_692)),
        (Some(1_692), Told)
    );
    // A capped request has half as long again as its cap where that is more.
    assert_eq!(
        thinking_guard(Some(&capped), nothing, &plan, Some(800)),
        (Some(1_500), Told)
    );
    assert_eq!(
        thinking_guard(Some(&capped), nothing, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(Some(&capped), nothing, &plan, None),
        (Some(1_500), Told)
    );
    // An off switch and a request for an effort that goes nowhere: the
    // allowance is the fallback, asked again with reasoning off.
    assert_eq!(
        thinking_guard(Some(&effort), off, &plan, Some(10_240)),
        (Some(2_048), ReasoningOff)
    );
    // A capped request with an off switch: half as long again as its cap, and
    // off, never a level down.
    assert_eq!(
        thinking_guard(Some(&capped), off, &plan, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
    let stepped = facts(
        true,
        Some(EffortStep {
            sent: "high",
            below: Some("medium"),
        }),
    );
    assert_eq!(
        thinking_guard(Some(&capped), stepped, &plan, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
    // A level on the wire: the engine controls the thinking, the run adds no
    // allowance cut, and the recovery is the level below, else off, else told.
    assert_eq!(
        thinking_guard(Some(&effort), levels(Some("medium")), &plan, Some(10_240)),
        (Some(10_240), SteppedDown { to: "medium" })
    );
    assert_eq!(
        thinking_guard(Some(&effort), levels(None), &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(Some(&effort), stepped, &plan, Some(10_240)),
        (Some(10_240), SteppedDown { to: "medium" })
    );
    let weakest = facts(
        true,
        Some(EffortStep {
            sent: "low",
            below: None,
        }),
    );
    assert_eq!(
        thinking_guard(Some(&effort), weakest, &plan, Some(10_240)),
        (Some(10_240), ReasoningOff)
    );
    // The person's budget is held on any engine: cut at it, the recovery as
    // the engine allows (and told where nothing can be lowered).
    assert_eq!(
        thinking_guard(Some(&effort), stepped, &budgeted, Some(10_240)),
        (Some(1_000), SteppedDown { to: "medium" })
    );
    assert_eq!(
        thinking_guard(Some(&effort), off, &budgeted, Some(10_240)),
        (Some(1_000), ReasoningOff)
    );
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &budgeted, Some(10_240)),
        (Some(1_000), Told)
    );
    // The budget is the cap's own where the request is capped.
    assert_eq!(
        thinking_guard(Some(&capped), off, &budgeted, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
    // The re-ask itself (reasoning already off) and a request that never
    // reasoned: the backstop again, told.
    assert_eq!(
        thinking_guard(Some(&Reasoning::Off), off, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(Some(&Reasoning::Off), off, &budgeted, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(None, off, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    // No `max_tokens`: no length limit (the repeat watch still reads), but an
    // allowance still stands where the engine can be asked again.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, None),
        (None, Told)
    );
    assert_eq!(
        thinking_guard(Some(&effort), off, &plan, None),
        (Some(2_048), ReasoningOff)
    );
    assert_eq!(
        thinking_guard(Some(&effort), stepped, &plan, None),
        (None, SteppedDown { to: "medium" })
    );
    // No allowance and an off switch: the backstop stands in, asked again.
    let none = WindowPlan {
        reasoning_allowance: 0,
        ..plan
    };
    assert_eq!(
        thinking_guard(Some(&effort), off, &none, Some(10_240)),
        (Some(10_240), ReasoningOff)
    );
    // No room beyond the answer's: still `max_tokens`.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, Some(1_024)),
        (Some(1_024), Told)
    );
}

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
    let choices: Vec<_> = run.requests.iter().map(|r| r.tool_choice).collect();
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
    // The re-ask, with no reasoning to hold room for, asks for 2,048 tokens.
    assert_eq!(limits, [512, 2_048], "the allowance, then the backstop");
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
    profile.thinking.cap = model::Fact::Measured(true);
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
/// the continuation is stopped for thinking too long (#319): the rejection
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
        .run(CapabilityContext::detached(), "go", &[])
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
