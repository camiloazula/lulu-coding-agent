//! Where the engine controls the thinking, the run adds no cut of its own, and
//! its own cut is a sticky, bounded fallback. A request whose effort level
//! really goes on the wire (the model's own `effort_step`) or that carries a
//! cap is left to the engine; one nothing controls is cut at the plan's
//! allowance, and what the cut did lasts the turn: a level down, else off. The
//! person's `reasoning_budget` is held on every engine. A third stop that
//! lowered the reasoning ends the turn. The incident these pin: a model whose
//! Ollama list publishes `low`..`xhigh` was cut at the 2,048-token allowance on
//! five requests in a row, each asked again at full effort, and never finished.

use model::{EngineProfile, Fact, Message, Part, Reasoning, Role, StopReason, ThinkingControl};
use tokio::sync::mpsc;

use crate::{IncompleteReason, ThinkingRecovery};

use super::thinking_cutoff::{
    cuts, recoveries, run_model_with_effort, thinking, varied_thinking, OnRead, Run,
};
use super::*;

/// Ollama's `qwen4:latest` as its list published it: the levels the protocol
/// names of `false, low, medium, high, xhigh, max`.
const LEVELS: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// The window of the incident: a reply of 8,192 tokens, an allowance of 2,048
/// of thinking, and a request for 10,240.
const WINDOW: usize = 40_960;

/// A block of thought that comes round and round, as the loop guard reads it.
const LOOP_BLOCK: &str = "Actually, the context tells me a lot. Let me look at what I actually did.\n\
    I used `web_fetch` to fetch specific URLs. Let me check the spilled outputs and my actual tool calls.\n\
    Let me be honest about what I did. I didn't actually run searches, I used `web_fetch` to fetch specific URLs.\n";

/// What the model's own profile says: an off switch and a level, documented;
/// no cap fact.
fn published_profile() -> EngineProfile {
    EngineProfile {
        thinking: ThinkingControl {
            toggle: Fact::Documented(true),
            off: Fact::Documented(true),
            effort: Fact::Documented(true),
            ..ThinkingControl::UNKNOWN
        },
        ..EngineProfile::UNKNOWN
    }
}

/// An engine that takes a level and no switch to turn thinking off.
fn levels_only_profile() -> EngineProfile {
    EngineProfile {
        thinking: ThinkingControl {
            effort: Fact::Documented(true),
            ..ThinkingControl::UNKNOWN
        },
        ..EngineProfile::UNKNOWN
    }
}

/// An engine that takes a cap on its thinking, and can turn it off.
fn capped_profile() -> EngineProfile {
    EngineProfile {
        thinking: ThinkingControl {
            toggle: Fact::Documented(true),
            off: Fact::Documented(true),
            token_limit: Fact::Documented(true),
            ..ThinkingControl::UNKNOWN
        },
        ..EngineProfile::UNKNOWN
    }
}

/// `bytes` of thinking that does not repeat, then a call to `read_big` with
/// arguments of its own (no two calls are a repeat).
fn thinks_then_reads(bytes: usize, n: usize) -> Vec<StreamEvent> {
    let mut turn = varied_thinking(bytes);
    turn.extend(call_turn(
        &format!("r{n}"),
        "read_big",
        &format!("{{\"n\":{n}}}"),
    ));
    turn
}

/// `bytes` of thinking that does not repeat, then an answer.
fn thinks_then_answers(bytes: usize, answer: &str) -> Vec<StreamEvent> {
    let mut turn = varied_thinking(bytes);
    turn.extend(text_turn(answer));
    turn
}

/// The effort setting of a provider whose levels are `LEVELS`, at `level`.
fn effort_at(level: &'static str) -> LiveSetting {
    LiveSetting::new("effort", LEVELS.to_vec(), level)
}

async fn run_at(model: ScriptedModel, level: &'static str) -> Run {
    run_model_with_effort(model, &[], effort_at(level), None).await
}

/// What each request carried for reasoning, in order (every request here
/// carries an instruction).
fn reasoning_of(run: &Run) -> Vec<Reasoning> {
    run.requests
        .iter()
        .map(|request| request.reasoning.clone().expect("an instruction"))
        .collect()
}

fn effort(level: &str) -> Reasoning {
    Reasoning::Effort(level.into())
}

/// The incident, replayed: the model's level goes on the wire, so thinking of
/// 3,250 tokens (past the 2,048 allowance, well inside the request's 10,240)
/// is left to the engine, five times over, and the turn finishes.
#[tokio::test]
async fn a_level_the_engine_takes_is_not_cut_at_the_allowance() {
    let mut turns: Vec<_> = (1..=5).map(|n| thinks_then_reads(13_000, n)).collect();
    turns.push(text_turn("alpha-marker"));
    let model = ScriptedModel::new(turns)
        .with_context_window(WINDOW)
        .with_engine_profile(published_profile())
        .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 6);
    assert_eq!(run.requests[0].max_tokens, Some(10_240));
    assert!(
        reasoning_of(&run)
            .iter()
            .all(|reasoning| *reasoning == effort("xhigh")),
        "{:?}",
        reasoning_of(&run)
    );
    assert!(cuts(&run).is_empty(), "{:?}", cuts(&run));
    assert!(recoveries(&run).is_empty());
}

/// The same model with no level on the wire (nothing says its list is read, so
/// no step): the allowance is the fallback. It cuts once, and the cut sticks:
/// every later request of the turn is off, so the thinking that followed the
/// first cut five times over in the incident is not asked for again.
#[tokio::test]
async fn without_a_level_on_the_wire_one_cut_turns_thinking_off_for_the_turn() {
    let model = ScriptedModel::new(vec![
        varied_thinking(13_000),
        thinks_then_reads(13_000, 1),
        thinks_then_reads(13_000, 2),
        text_turn("alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(published_profile());
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(
        reasoning_of(&run),
        [
            effort("xhigh"),
            Reasoning::Off,
            Reasoning::Off,
            Reasoning::Off
        ]
    );
    assert_eq!(cuts(&run).len(), 1, "{:?}", cuts(&run));
    assert_eq!(cuts(&run)[0].1, 2_048);
    assert_eq!(recoveries(&run), [ThinkingRecovery::ReasoningOff]);
}

/// A cut sticks where the engine has the off switch and no levels: the
/// later steps of the turn are off too, not only the re-ask.
#[tokio::test]
async fn a_cut_sticks_for_the_rest_of_the_turn() {
    let model = ScriptedModel::new(vec![
        varied_thinking(8_192),
        call_turn("r1", "read_big", "{\"n\":1}"),
        call_turn("r2", "read_big", "{\"n\":2}"),
        text_turn("alpha-marker"),
    ])
    .with_context_window(8_192)
    .with_engine_profile(published_profile());
    let run = run_at(model, "high").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    let off = Reasoning::Off;
    assert_eq!(
        reasoning_of(&run),
        [effort("high"), off.clone(), off.clone(), off]
    );
    assert_eq!(cuts(&run).len(), 1);
    assert_eq!(recoveries(&run), [ThinkingRecovery::ReasoningOff]);
}

/// A new turn starts unlowered: the ceiling is the turn's.
#[tokio::test]
async fn the_next_turn_asks_for_the_session_s_effort_again() {
    let model = ScriptedModel::new(vec![varied_thinking(8_192), text_turn("first")])
        .with_context_window(8_192)
        .with_engine_profile(published_profile());
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(effort_at("high"))
            .build()
            .expect("test agent has a model"),
    );
    let ctx = CapabilityContext::detached();
    let first = agent
        .run_request(ctx.clone(), RunRequest::prompt("go"))
        .await
        .expect("it ends");
    assert_eq!(first.end, RunEnd::Output("first".into()));
    let second = agent
        .run_request(
            ctx,
            RunRequest::prompt("again").history(&first.new_messages),
        )
        .await
        .expect("it ends");
    assert_eq!(second.end, RunEnd::Output(String::new()));
    let seen = requests.lock().unwrap();
    assert_eq!(seen[1].reasoning, Some(Reasoning::Off), "the re-ask");
    assert_eq!(seen[2].reasoning, Some(effort("high")), "the next turn");
}

/// The third stop that lowered the thinking ends the turn, however well the
/// requests between them went: a level down at a time, then no more.
#[tokio::test]
async fn the_third_stop_that_lowers_the_effort_ends_the_turn() {
    let model = ScriptedModel::new(vec![
        // 1,500 tokens, past the person's budget of 1,000.
        thinks_then_reads(6_000, 1),
        thinks_then_reads(100, 2),
        thinks_then_reads(6_000, 3),
        thinks_then_reads(100, 4),
        thinks_then_reads(6_000, 5),
        text_turn("never asked for"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(levels_only_profile())
    .with_effort_levels(LEVELS.to_vec())
    .with_reasoning_budget(1_000);
    let run = run_at(model, "xhigh").await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the turn is incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::ThinkingStopped);
    assert_eq!(
        recoveries(&run),
        [
            ThinkingRecovery::SteppedDown { to: "high" },
            ThinkingRecovery::SteppedDown { to: "medium" },
            ThinkingRecovery::Ended,
        ]
    );
    // The stops are at 0, 2 and 4; the third asks for nothing more.
    assert_eq!(run.requests.len(), 5);
    assert_eq!(
        reasoning_of(&run),
        [
            effort("xhigh"),
            effort("high"),
            effort("high"),
            effort("medium"),
            effort("medium"),
        ]
    );
    assert!(cuts(&run).iter().all(|(_, limit)| *limit == 1_000));
}

/// The third stop that lowers the thinking ends the turn as `ThinkingStopped`
/// even when a cut call came just before it: the stop is not counted with the
/// cuts, so the reason is not the mixed `CutOff`.
#[tokio::test]
async fn the_third_stop_is_thinking_stopped_even_after_a_cut_call() {
    let cut_call = vec![
        StreamEvent::ToolCallStart {
            id: "c1".into(),
            name: "read_big".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c1".into(),
            fragment: r#"{"path": "no"#.into(),
        },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let model = ScriptedModel::new(vec![
        varied_thinking(6_000),
        varied_thinking(6_000),
        cut_call,
        varied_thinking(6_000),
        text_turn("never asked for"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(levels_only_profile())
    .with_effort_levels(LEVELS.to_vec())
    .with_reasoning_budget(1_000);
    let run = run_at(model, "xhigh").await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the turn is incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::ThinkingStopped);
    assert_eq!(run.requests.len(), 4);
    assert_eq!(recoveries(&run).last(), Some(&ThinkingRecovery::Ended));
    assert!(
        ending.detail().contains("its last attempt made no call"),
        "{}",
        ending.detail()
    );
}

/// Three cuts one after another end the turn on the third, with no request
/// after it.
#[tokio::test]
async fn three_cuts_in_a_row_are_three_requests() {
    let model = ScriptedModel::new(vec![
        varied_thinking(6_000),
        varied_thinking(6_000),
        varied_thinking(6_000),
        text_turn("never asked for"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(levels_only_profile())
    .with_effort_levels(LEVELS.to_vec())
    .with_reasoning_budget(1_000);
    let run = run_at(model, "xhigh").await;
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the turn is incomplete: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::ThinkingStopped);
    assert_eq!(run.requests.len(), 3);
    assert_eq!(
        reasoning_of(&run),
        [effort("xhigh"), effort("high"), effort("medium")]
    );
    assert_eq!(
        recoveries(&run).last(),
        Some(&ThinkingRecovery::Ended),
        "{:?}",
        recoveries(&run)
    );
}

/// The person's `reasoning_budget` on an engine that takes levels and no
/// budget is held here: the request asks for the answer's room and the budget,
/// is cut at the budget, and goes a level down; thinking inside the budget is
/// left alone.
#[tokio::test]
async fn a_budget_is_held_client_side_where_the_engine_takes_levels_only() {
    let model = ScriptedModel::new(vec![
        varied_thinking(6_000),
        thinks_then_answers(3_200, "alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(levels_only_profile())
    .with_effort_levels(LEVELS.to_vec())
    .with_reasoning_budget(1_000);
    let run = run_at(model, "xhigh").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(run.requests[0].max_tokens, Some(8_192 + 1_000));
    assert_eq!(cuts(&run).len(), 1, "{:?}", cuts(&run));
    assert_eq!(cuts(&run)[0].1, 1_000);
    assert_eq!(reasoning_of(&run), [effort("xhigh"), effort("high")]);
    assert_eq!(
        recoveries(&run),
        [ThinkingRecovery::SteppedDown { to: "high" }]
    );
}

/// With a budget and no level, no switch and no cap there is nothing to lower:
/// the thought is cut at the budget and the model is told.
#[tokio::test]
async fn a_budget_on_an_engine_with_no_control_cuts_and_tells() {
    let model = ScriptedModel::new(vec![
        varied_thinking(6_000),
        thinks_then_answers(3_200, "alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(EngineProfile::UNKNOWN)
    .with_reasoning_budget(1_000);
    let run = run_at(model, "high").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 2);
    assert_eq!(cuts(&run)[0].1, 1_000);
    assert_eq!(recoveries(&run), [ThinkingRecovery::Told]);
    assert_eq!(reasoning_of(&run), [effort("high"), effort("high")]);
}

/// On an engine that takes the budget as a cap the budget is sent, not held a
/// second time: the run's own count waits half as long again, and a cut there
/// turns thinking off for the turn.
#[tokio::test]
async fn a_budget_on_an_engine_with_a_cap_is_sent_and_not_cut_twice() {
    let model = ScriptedModel::new(vec![
        // 1,300 tokens: past the cap, inside half as long again.
        thinks_then_reads(5_200, 1),
        // 1,700 tokens: past even that.
        varied_thinking(6_800),
        thinks_then_reads(100, 2),
        text_turn("alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(capped_profile())
    .with_reasoning_budget(1_000);
    let run = run_at(model, "high").await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(
        run.requests[0].reasoning,
        Some(Reasoning::capped(1_000)),
        "the budget goes to the engine as its cap"
    );
    assert_eq!(run.requests[1].reasoning, Some(Reasoning::capped(1_000)));
    assert_eq!(cuts(&run).len(), 1, "{:?}", cuts(&run));
    assert_eq!(cuts(&run)[0].1, 1_500);
    assert_eq!(recoveries(&run), [ThinkingRecovery::ReasoningOff]);
    assert_eq!(run.requests.len(), 4);
    assert_eq!(run.requests[2].reasoning, Some(Reasoning::Off));
    assert_eq!(run.requests[3].reasoning, Some(Reasoning::Off), "it sticks");
}

/// A mid-turn `/effort` to a weaker level is used; a stronger one does not
/// lift what the turn has lowered.
#[tokio::test]
async fn an_effort_chosen_mid_turn_is_held_at_the_ceiling() {
    let effort_setting = effort_at("xhigh");
    let chosen = effort_setting.clone();
    let on_read: OnRead = Arc::new(move |ctx, nth| {
        // The first read comes after the stop (which lowered to `high`):
        // the person picks `low`; the second, `xhigh` again.
        chosen.set(&ctx.session.state, if nth == 0 { "low" } else { "xhigh" });
    });
    let model = ScriptedModel::new(vec![
        varied_thinking(6_000),
        thinks_then_reads(100, 1),
        thinks_then_reads(100, 2),
        text_turn("alpha-marker"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(levels_only_profile())
    .with_effort_levels(LEVELS.to_vec())
    .with_reasoning_budget(1_000);
    let run = run_model_with_effort(model, &[], effort_setting, Some(on_read)).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(
        reasoning_of(&run),
        [
            effort("xhigh"),
            effort("high"),
            effort("low"),
            effort("high"),
        ],
        "the stop lowers to high; the weaker choice is used; the stronger one is held"
    );
}

/// A stop of the loop guard lowers the request after it and no more: the
/// next thought starts from the session's effort again, and the stop counts
/// toward the three.
#[tokio::test]
async fn a_repeating_thought_lowers_the_next_request_only() {
    let looping = |n: usize| {
        let mut turn: Vec<StreamEvent> = (0..4)
            .map(|_| StreamEvent::ThinkingDelta(LOOP_BLOCK.to_string()))
            .collect();
        turn.extend(call_turn(
            &format!("r{n}"),
            "read_big",
            &format!("{{\"n\":{n}}}"),
        ));
        turn
    };
    let model = ScriptedModel::new(vec![
        looping(1),
        thinks_then_reads(100, 2),
        looping(3),
        thinks_then_reads(100, 4),
        looping(5),
        text_turn("never asked for"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(levels_only_profile())
    .with_effort_levels(LEVELS.to_vec());
    let run = run_at(model, "xhigh").await;
    // Each loop is stopped; the request after it is a level down, the one
    // after that the session's again.
    assert_eq!(
        reasoning_of(&run)[..4],
        [
            effort("xhigh"),
            effort("high"),
            effort("xhigh"),
            effort("high")
        ]
    );
    let RunEnd::Incomplete(ending) = &run.result.end else {
        panic!("the third stop ends the turn: {:?}", run.result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::ThinkingStopped);
    assert_eq!(recoveries(&run).last(), Some(&ThinkingRecovery::Ended));
    assert_eq!(run.requests.len(), 5);
}

/// While the turn is asked for its report the stops are not counted and never
/// end it on the thinking count: the bound is the report's own request limit.
/// Two stops lowered the effort in the turn's three steps; a third while the
/// report is written would have ended the turn if it counted, and the report
/// is still written.
#[tokio::test]
async fn a_stop_while_the_report_is_written_is_not_counted() {
    let model = ScriptedModel::new(vec![
        // Two stops and a call use the turn's three steps up.
        varied_thinking(6_000),
        varied_thinking(6_000),
        call_turn("r1", "read_big", "{\"n\":1}"),
        // The report is asked for: this thought is stopped too.
        varied_thinking(6_000),
        text_turn("the report"),
    ])
    .with_context_window(WINDOW)
    .with_engine_profile(levels_only_profile())
    .with_effort_levels(LEVELS.to_vec())
    .with_reasoning_budget(1_000);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(effort_at("xhigh"))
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
            .max_iterations(3)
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
    let mut recovered = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let RunEvent::ThinkingCut { recovery, .. } = event {
            recovered.push(recovery);
        }
    }
    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("the step limit ends it incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(
        recovered,
        [
            ThinkingRecovery::SteppedDown { to: "high" },
            ThinkingRecovery::SteppedDown { to: "medium" },
            ThinkingRecovery::SteppedDown { to: "low" },
        ]
    );
    assert_eq!(requests.lock().unwrap().len(), 5);
    assert_eq!(
        result
            .new_messages
            .last()
            .map(Message::text_content)
            .as_deref(),
        Some("the report")
    );
}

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
