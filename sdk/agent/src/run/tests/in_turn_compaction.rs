//! Compaction inside a turn: a request that would be
//! refused "context full", whose carried conversation is the larger part,
//! has the saved conversation compacted once and is sent.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::Arc;

use capabilities_core::{
    CapabilityContext, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger, SessionMemory,
};

use super::*;

const SESSION: &str = "20261002-in-turn";

/// A maintainer that rewrites the saved conversation as `summary_pairs`
/// question/answer pairs of 400 words a message followed by its last two
/// messages kept as they are (as the compactor keeps its recent turns), or
/// declines with `None`, or fails (`failing`), and notes each pass's trigger.
#[derive(Default)]
struct Maintainer {
    summary_pairs: Option<usize>,
    failing: bool,
    passes: Mutex<Vec<HistoryMaintenanceTrigger>>,
    /// The engine profile each pass was handed.
    profiles: Mutex<Vec<model::EngineProfile>>,
}

#[async_trait::async_trait]
impl HistoryMaintainer for Maintainer {
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        self.passes.lock().unwrap().push(ctx.trigger);
        self.profiles.lock().unwrap().push(ctx.engine_profile);
        if self.failing {
            return HistoryMaintenanceOutcome::Failed("the summary model refused".into());
        }
        let Some(pairs) = self.summary_pairs else {
            return HistoryMaintenanceOutcome::Unchanged;
        };
        let saved = ctx.memory.load_transcript(&ctx.session_id).await.unwrap();
        let before = saved.len();
        let mut summary = conversation(pairs);
        summary.extend_from_slice(&saved[before - 2..]);
        ctx.memory
            .save_transcript(&ctx.session_id, &summary, &ctx.model_label, &ctx.cwd)
            .await
            .unwrap();
        HistoryMaintenanceOutcome::Replaced {
            before,
            after: summary.len(),
            summary: Some(capabilities_core::SummaryCall {
                model: "summarizer".to_string(),
                input_tokens: 1200,
                output_tokens: 80,
                took_ms: 0,
            }),
        }
    }
}

fn maintainer(summary_pairs: Option<usize>) -> Arc<Maintainer> {
    Arc::new(Maintainer {
        summary_pairs,
        ..Maintainer::default()
    })
}

/// A one-pair summary, and one that leaves an eight-pair conversation as
/// large as it was.
const SHORT: Option<usize> = Some(1);
const LONG: Option<usize> = Some(8);

/// `pairs` question/answer pairs of 400 words a message.
fn conversation(pairs: usize) -> Vec<Message> {
    (0..pairs)
        .flat_map(|turn| {
            [
                Message::user(format!("question {turn}: {}", "word ".repeat(400))),
                Message::assistant_text(format!("answer {turn}: {}", "word ".repeat(400))),
            ]
        })
        .collect()
}

/// A read-only tool whose result is `words` words long.
fn large_tool(words: usize) -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            "read_big",
            "reads a large file",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, _args: serde_json::Value| async move {
            Ok::<String, String>(format!("contents: {}", "line ".repeat(words)))
        },
    )
    .read_only()
}

struct Outcome {
    sent: usize,
    full: bool,
    compacted: Option<(usize, usize)>,
    passes: Vec<HistoryMaintenanceTrigger>,
    /// The engine profile each pass was handed.
    profiles: Vec<model::EngineProfile>,
    /// The compaction events and the refusal, in the order they came.
    order: Vec<&'static str>,
    /// The last error the run ended with, if any.
    error: Option<String>,
    /// Why the run ended incomplete, if it did.
    incomplete: Option<IncompleteReason>,
    /// Each request's number and how it ended.
    endings: Vec<(u32, RequestEnding)>,
    /// The text of every message the last request sent.
    last_sent: String,
    /// The body of every tool result the last request sent.
    last_results: Vec<String>,
    /// What each request was sent, as the run said it.
    requests_sent: Vec<Arc<crate::conversation::sent::RequestSent>>,
}

/// One turn over `carried` (with `saved` in the store) on a 16k window, with
/// `maintainer` on the context. The model answers `script` in order; a
/// `read_big` call returns `tool_words` words.
async fn run_turn(
    carried: Vec<Message>,
    saved: &[Message],
    maintainer: Option<Arc<Maintainer>>,
    script: Vec<Vec<StreamEvent>>,
    tool_words: usize,
) -> Outcome {
    let model = ScriptedModel::new(script).with_context_window(16_384);
    run_turn_on(model, carried, saved, maintainer, tool_words).await
}

/// [`run_turn`] on a scripted model the test prepared (one that overflows,
/// say).
async fn run_turn_on(
    model: ScriptedModel,
    carried: Vec<Message>,
    saved: &[Message],
    maintainer: Option<Arc<Maintainer>>,
    tool_words: usize,
) -> Outcome {
    run_turn_with(
        model,
        carried,
        saved,
        maintainer,
        tool_words,
        Turn::default(),
    )
    .await
}

/// What a turn is asked and how many iterations it may take.
struct Turn {
    prompt: String,
    max_iterations: u32,
}

impl Default for Turn {
    fn default() -> Self {
        Self {
            prompt: "and now?".to_string(),
            max_iterations: 4,
        }
    }
}

/// [`run_turn_on`] with the turn's prompt and iteration cap chosen.
async fn run_turn_with(
    model: ScriptedModel,
    carried: Vec<Message>,
    saved: &[Message],
    maintainer: Option<Arc<Maintainer>>,
    tool_words: usize,
    turn: Turn,
) -> Outcome {
    let dir = tempfile::tempdir().expect("a temp dir");
    let memory: Arc<dyn SessionMemory> = Arc::new(capability_memory::FileMemory::at(
        dir.path().join("sessions"),
    ));
    memory
        .save_transcript(SESSION, saved, "openai:scripted-mock", ".")
        .await
        .unwrap();
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(Vec::new())
            .tool(large_tool(tool_words))
            .max_iterations(turn.max_iterations)
            .build()
            .expect("test agent has a model"),
    );
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(SESSION);
    ctx.session.memory = Some(memory);
    ctx.session.history_maintainer = maintainer
        .clone()
        .map(|maintainer| maintainer as Arc<dyn HistoryMaintainer>);
    let (mut rx, handle) = agent.run_stream(ctx, &turn.prompt, carried);
    let (mut full, mut compacted, mut order, mut last_error) = (false, None, Vec::new(), None);
    let mut endings = Vec::new();
    let mut incomplete = None;
    let mut requests_sent = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::RequestStart { sent, .. } => requests_sent.push(sent),
            RunEvent::RequestEnd { n, ending, .. } => endings.push((n, ending)),
            RunEvent::Error(error) => {
                last_error = Some(error.to_string());
                if error.to_string().contains("context full") {
                    full = true;
                    order.push("refused");
                }
            }
            RunEvent::TurnIncomplete(ending) => incomplete = Some(ending.reason),
            RunEvent::Compacting => order.push("compacting"),
            RunEvent::Compacted {
                before,
                after,
                summary,
            } => {
                assert!(compacted.is_none(), "one compaction a turn");
                assert_eq!(
                    summary.map(|call| call.model).as_deref(),
                    Some("summarizer"),
                    "the summary call is said"
                );
                compacted = Some((before, after));
                order.push("compacted");
            }
            _ => {}
        }
    }
    if let Ok(Err(failed)) = handle.await {
        last_error = Some(failed.to_string());
    }
    let (sent, last_sent, last_results) = {
        let requests = requests.lock().unwrap();
        let last_sent = requests.last().map_or_else(String::new, |request| {
            request.messages.iter().map(Message::text_content).collect()
        });
        let last_results = requests.last().map_or_else(Vec::new, |request| {
            request
                .messages
                .iter()
                .flat_map(|message| &message.parts)
                .filter_map(|part| match part {
                    Part::ToolResult { content, .. } => Some(content.to_string()),
                    _ => None,
                })
                .collect()
        });
        (requests.len(), last_sent, last_results)
    };
    Outcome {
        sent,
        full,
        compacted,
        order,
        error: last_error,
        incomplete,
        endings,
        passes: maintainer
            .as_ref()
            .map_or_else(Vec::new, |m| m.passes.lock().unwrap().clone()),
        profiles: maintainer.map_or_else(Vec::new, |m| m.profiles.lock().unwrap().clone()),
        last_sent,
        last_results,
        requests_sent,
    }
}

/// A turn whose first request fits and whose large tool result pushes the
/// second over the limit: the saved conversation is compacted once, inside
/// the turn, and the request is sent.
#[tokio::test]
async fn a_large_tool_result_compacts_the_saved_conversation_and_the_turn_goes_on() {
    let saved = conversation(8);
    let script = vec![call_turn("c1", "read_big", "{}"), text_turn("done")];
    let outcome = run_turn(
        saved.clone(),
        &saved,
        Some(maintainer(SHORT)),
        script,
        4_000,
    )
    .await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert_eq!(outcome.compacted, Some((16, 4)));
    assert_eq!(
        outcome.profiles,
        [scripted_profile()],
        "the pass is handed the model's engine profile"
    );
    assert!(!outcome.full, "the turn is not refused");
    assert_eq!(
        outcome.order,
        ["compacting", "compacted"],
        "the notice first"
    );
    assert_eq!(outcome.sent, 2, "the compacted request is sent");
    // The request built again after the compaction is the one recorded: one
    // start each, and the system prompt and tools it shares with the first
    // are not carried again.
    let [first, second] = outcome.requests_sent.as_slice() else {
        panic!("one start a request sent: {:#?}", outcome.requests_sent);
    };
    assert!(first.system.text.is_some());
    assert_eq!(second.system.version, first.system.version);
    assert!(second.system.text.is_none());
    assert!(second.tools.iter().all(|tool| tool.tool.is_none()));
}

/// A compaction that leaves the request over the limit: the turn ends
/// "context full" on the second refusal, with no second compaction.
#[tokio::test]
async fn a_second_refusal_ends_the_turn_without_a_second_compaction() {
    let saved = conversation(8);
    let script = vec![call_turn("c1", "read_big", "{}"), text_turn("done")];
    let outcome = run_turn(saved.clone(), &saved, Some(maintainer(LONG)), script, 4_000).await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert_eq!(outcome.compacted, Some((16, 18)));
    assert!(outcome.full);
    assert!(
        outcome
            .error
            .as_deref()
            .is_some_and(|error| error.contains(crate::present::COMPACTED_STILL_FULL)),
        "{:?}",
        outcome.error
    );
    assert_eq!(outcome.order, ["compacting", "compacted", "refused"]);
    assert_eq!(outcome.sent, 1, "only the request before the tool result");
}

/// Over the window from the first request: compacted before anything is
/// sent.
#[tokio::test]
async fn a_turn_too_large_from_the_start_compacts_and_goes_on() {
    let saved = conversation(15);
    let script = vec![text_turn("done")];
    let outcome = run_turn(saved.clone(), &saved, Some(maintainer(SHORT)), script, 0).await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert_eq!(outcome.compacted, Some((30, 4)));
    assert!(!outcome.full);
    assert_eq!(outcome.sent, 1);
}

/// A maintainer that cannot shrink it: the turn is refused as before, after
/// one pass, never two.
#[tokio::test]
async fn a_compaction_that_does_not_help_refuses_the_turn_once() {
    let saved = conversation(15);
    let script = vec![text_turn("done")];
    let outcome = run_turn(saved.clone(), &saved, Some(maintainer(None)), script, 0).await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert!(outcome.full);
    assert_eq!(outcome.compacted, None);
    assert_eq!(
        outcome.order,
        ["compacting", "refused"],
        "the notice, then the refusal"
    );
    assert_eq!(outcome.sent, 0);
}

/// No maintainer, or a turn that carries a conversation of its own (neither
/// the saved one nor a view of it): refused "context full" as before, the
/// store untouched.
#[tokio::test]
async fn without_a_maintainer_or_the_saved_conversation_the_turn_is_refused() {
    let saved = conversation(15);
    let outcome = run_turn(saved.clone(), &saved, None, vec![text_turn("done")], 0).await;
    assert!(outcome.full);
    assert_eq!(
        outcome.order,
        ["refused"],
        "no notice without a pass to run"
    );
    assert_eq!(outcome.sent, 0);

    let mut view = saved.clone();
    view.push(Message::user("a note only the resumed turn carries"));
    let outcome = run_turn(
        view,
        &saved,
        Some(maintainer(SHORT)),
        vec![text_turn("done")],
        0,
    )
    .await;
    assert!(outcome.passes.is_empty(), "nothing safe to swap");
    assert!(outcome.full);
    assert_eq!(
        outcome.order,
        ["refused"],
        "no notice when nothing can be swapped"
    );
    // No pass ran, so the refusal does not say one did.
    let error = outcome.error.unwrap_or_default();
    assert!(
        !error.contains(crate::present::COMPACTION_TRIED)
            && !error.contains(crate::present::COMPACTED_STILL_FULL),
        "{error}"
    );
}

/// A turn after a cancelled one carries the saved conversation without the
/// cancelled run: it is compacted all the same, and the compacted one is
/// carried without that run too.
#[tokio::test]
async fn a_resumed_turn_compacts_and_still_leaves_the_cancelled_run_out() {
    let carried = conversation(15);
    let cancelled: Arc<str> = Arc::from("run-cancelled");
    let mut saved = carried.clone();
    saved.push(Message::user("the cancelled question").stamped(Some(&cancelled), None));
    saved.push(Message::assistant_text("[cancelled]").stamped(Some(&cancelled), None));
    let script = vec![text_turn("done")];
    let outcome = run_turn(carried, &saved, Some(maintainer(SHORT)), script, 0).await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert_eq!(outcome.compacted, Some((32, 4)));
    assert!(!outcome.full);
    assert_eq!(outcome.sent, 1);
    assert!(
        outcome.last_sent.contains("question 0"),
        "the summary is sent"
    );
    assert!(
        !outcome.last_sent.contains("the cancelled question"),
        "the cancelled run stays out"
    );
}

/// A carried conversation of `reads` file reads of `words` words each: the
/// old tool output a request may shed.
fn reads(reads: usize, words: usize) -> Vec<Message> {
    (0..reads)
        .flat_map(|read| {
            let call_id = format!("old-{read}");
            [
                Message::user(format!("read file {read}")),
                Message::new(
                    Role::Assistant,
                    vec![Part::ToolCall {
                        id: call_id.clone(),
                        name: "read".into(),
                        args: serde_json::json!({ "path": format!("{read}.rs") }),
                    }],
                ),
                Message::new(
                    Role::User,
                    vec![Part::ToolResult {
                        call_id,
                        content: format!("{read}: {}", format!("{read} ").repeat(words)).into(),
                    }],
                ),
                Message::assistant_text(format!("File {read} is long.")),
            ]
        })
        .collect()
}

/// A carried conversation over the limit only because of many old reads: the
/// floor measures the request as the working copy will send it, shed, so it
/// is sent with the old output stubbed; without a maintainer it is not
/// refused, with one it is not compacted.
#[tokio::test]
async fn carried_tool_output_is_shed_rather_than_refused() {
    let saved = reads(6, 8_000);
    for maintainer in [None, Some(maintainer(SHORT))] {
        let with = maintainer.is_some();
        let outcome = run_turn(
            saved.clone(),
            &saved,
            maintainer,
            vec![text_turn("done")],
            0,
        )
        .await;
        assert!(!outcome.full, "not refused (maintainer: {with})");
        assert!(outcome.passes.is_empty(), "no compaction");
        assert_eq!(outcome.sent, 1);
        assert_eq!(outcome.last_results.len(), 6);
        // The oldest first, only as far as the request needs.
        let shed = |body: &String| body.starts_with("[earlier tool output elided");
        assert!(
            shed(&outcome.last_results[0]) && !shed(&outcome.last_results[5]),
            "the oldest output was shed, the newest kept: {:?}",
            outcome
                .last_results
                .iter()
                .map(String::len)
                .collect::<Vec<_>>()
        );
    }
}

/// The server refuses a request lulu thought fits, with nothing left to
/// shed: the saved conversation is compacted
/// once and the request sent again, and the turn finishes.
#[tokio::test]
async fn a_server_overflow_compacts_and_retries_once() {
    let saved = conversation(8);
    let model = ScriptedModel::new(vec![text_turn("unused"), text_turn("done")])
        .with_context_window(16_384)
        .erroring(0, || model::ModelError::ContextOverflow { window: None });
    let outcome = run_turn_on(model, saved.clone(), &saved, Some(maintainer(SHORT)), 0).await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert_eq!(outcome.order, ["compacting", "compacted"]);
    assert_eq!(outcome.error, None, "the turn finishes");
    assert_eq!(
        outcome.sent, 2,
        "the refused request, then the compacted one"
    );
    assert_eq!(outcome.compacted, Some((16, 4)));
    assert!(
        !outcome.last_sent.contains("question 3:"),
        "the retry carries the compacted conversation"
    );
    assert_eq!(
        outcome.endings,
        [(1, RequestEnding::Failed), (2, RequestEnding::Answered)],
        "the refused request failed; the retry is the next request"
    );
}

/// A second overflow after the compaction ends the turn, with no second
/// compaction; without a maintainer the first one ends it, as before.
#[tokio::test]
async fn a_second_server_overflow_or_no_maintainer_ends_the_turn() {
    let saved = conversation(8);
    let overflowing = |calls: &[u32]| {
        let mut model =
            ScriptedModel::new(vec![text_turn("unused"); 3]).with_context_window(16_384);
        for call in calls {
            model = model.erroring(*call, || model::ModelError::ContextOverflow {
                window: None,
            });
        }
        model
    };

    let outcome = run_turn_on(
        overflowing(&[0, 1]),
        saved.clone(),
        &saved,
        Some(maintainer(SHORT)),
        0,
    )
    .await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn], "once");
    // The turn ends with what became of the pass, not a bare overflow.
    let error = outcome.error.unwrap_or_default();
    assert!(
        error.contains("context full") && error.contains(crate::present::COMPACTED_STILL_FULL),
        "the second overflow ends it, saying so: {error}"
    );
    assert!(
        error.contains("Run /clear for a new conversation"),
        "{error}"
    );
    assert_eq!(outcome.sent, 2);

    // A pass that failed, or changed nothing, ends the turn saying it was tried.
    for (what, maintainer) in [
        (
            "failed",
            Arc::new(Maintainer {
                failing: true,
                ..Maintainer::default()
            }),
        ),
        ("changed nothing", maintainer(None)),
    ] {
        let outcome = run_turn_on(
            overflowing(&[0]),
            saved.clone(),
            &saved,
            Some(maintainer),
            0,
        )
        .await;
        assert_eq!(outcome.passes.len(), 1, "{what}");
        let error = outcome.error.unwrap_or_default();
        assert!(
            error.contains("context full") && error.contains(crate::present::COMPACTION_TRIED),
            "{what}: {error}"
        );
        assert_eq!(outcome.sent, 1, "{what}");
    }

    let outcome = run_turn_on(overflowing(&[0]), saved.clone(), &saved, None, 0).await;
    assert!(outcome.passes.is_empty());
    let error = outcome.error.unwrap_or_default();
    assert!(
        error.contains("context overflow") && !error.contains("context full"),
        "ends as before, with nothing said of a pass: {error}"
    );
    assert_eq!(outcome.sent, 1);
}

/// The server refuses a request lulu thought fit (a window of 256k), and
/// nothing sheds the carried conversation's old tool output on the retry, so
/// the carried conversation is weighed as it was sent: it is the larger part,
/// the pass runs and the retry is a smaller request. Weighed on the shed copy,
/// the pass would be skipped and the retry would be the same request again.
#[tokio::test]
async fn an_overflow_weighs_the_carried_conversation_as_it_was_sent() {
    let saved = reads(60, 600);
    let model = ScriptedModel::new(vec![text_turn("unused"), text_turn("done")])
        .with_context_window(262_144)
        .erroring(0, || model::ModelError::ContextOverflow { window: None });
    let turn = Turn {
        prompt: "word ".repeat(10_000),
        ..Turn::default()
    };
    let outcome = run_turn_with(
        model,
        saved.clone(),
        &saved,
        Some(maintainer(SHORT)),
        0,
        turn,
    )
    .await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert_eq!(
        outcome.sent, 2,
        "the refused request, then the compacted one"
    );
    assert_eq!(outcome.error, None, "the turn finishes");
}

/// The refusal after a pass that ran says what became of it: tried and did
/// not help when the pass failed or changed nothing, compacted and still too
/// large when it did compact; both lead with the other ways out. One that ran
/// no pass says nothing of it.
#[tokio::test]
async fn a_refusal_after_a_pass_says_what_became_of_it() {
    let saved = conversation(15);
    let (tried, compacted) = (
        crate::present::COMPACTION_TRIED,
        crate::present::COMPACTED_STILL_FULL,
    );
    let failing = Arc::new(Maintainer {
        failing: true,
        ..Maintainer::default()
    });
    for (what, maintainer, says, not) in [
        ("failed", failing, tried, compacted),
        ("changed nothing", maintainer(None), tried, compacted),
        ("left it too large", maintainer(Some(15)), compacted, tried),
    ] {
        let outcome = run_turn(
            saved.clone(),
            &saved,
            Some(maintainer),
            vec![text_turn("done")],
            0,
        )
        .await;
        assert!(outcome.full, "{what}: refused");
        assert_eq!(outcome.passes.len(), 1, "{what}: one pass");
        let error = outcome.error.unwrap_or_default();
        assert!(error.contains(says), "{what}: {error}");
        assert!(!error.contains(not), "{what}: {error}");
        assert!(
            error.contains("Run /clear for a new conversation, run /compact"),
            "{what}: the other ways out lead: {error}"
        );
    }

    // No pass to try: the words of a refusal that tried nothing.
    let outcome = run_turn(saved.clone(), &saved, None, vec![text_turn("done")], 0).await;
    let error = outcome.error.unwrap_or_default();
    assert!(
        error.contains("context full") && !error.contains(tried) && !error.contains(compacted),
        "{error}"
    );
    assert!(error.contains("Run /compact, or raise"), "{error}");
}

/// Shedding frees the carried conversation's old tool output, so it is not
/// "the larger part" because of it: a turn whose own messages are the larger
/// part, once the old output is shed, is refused without spending its one
/// summary on a conversation that would not make room.
#[tokio::test]
async fn old_tool_output_that_shedding_frees_does_not_spend_the_summary() {
    let saved = reads(60, 600);
    // Carried unshed (60 reads, each short enough that the store keeps it whole)
    // is the larger part; shed, the prompt is.
    let prompt = "word ".repeat(10_000);
    let model = ScriptedModel::new(vec![text_turn("done")]).with_context_window(16_384);
    let turn = Turn {
        prompt,
        ..Turn::default()
    };
    let outcome = run_turn_with(
        model,
        saved.clone(),
        &saved,
        Some(maintainer(SHORT)),
        0,
        turn,
    )
    .await;
    assert!(outcome.full, "the prompt alone does not fit");
    assert!(
        outcome.passes.is_empty(),
        "no summary of a conversation that is the smaller part"
    );
    assert_eq!(outcome.order, ["refused"]);
}

/// The server's overflow retry spends an iteration of the turn's cap, as the
/// shed and the broken-stream retries do: every retry goes round the run
/// loop again. With a cap of two, the refused request and its retry are the
/// two iterations, and a tool call's answer would be a third.
#[tokio::test]
async fn an_overflow_retry_spends_an_iteration_of_the_cap() {
    let saved = conversation(8);
    let turn = || Turn {
        max_iterations: 2,
        ..Turn::default()
    };

    // The retry that follows the in-turn compaction.
    let model = ScriptedModel::new(vec![
        text_turn("unused"),
        call_turn("c1", "read_big", "{}"),
        text_turn("done"),
    ])
    .with_context_window(16_384)
    .erroring(0, || model::ModelError::ContextOverflow { window: None });
    let outcome = run_turn_with(
        model,
        saved.clone(),
        &saved,
        Some(maintainer(SHORT)),
        0,
        turn(),
    )
    .await;
    assert_eq!(outcome.passes, [HistoryMaintenanceTrigger::InTurn]);
    assert_eq!(
        outcome.sent, 3,
        "the refused request, the retry, and the request for the report"
    );
    assert_eq!(
        outcome.incomplete,
        Some(IncompleteReason::IterationCap),
        "the cap ends the turn incomplete, with the model's report"
    );
    assert_eq!(outcome.error, None);

    // The retry that follows shedding the turn's tool output.
    let model = ScriptedModel::new(vec![
        call_turn("c1", "read_big", "{}"),
        text_turn("unused"),
        text_turn("done"),
    ])
    .with_context_window(16_384)
    .erroring(1, || model::ModelError::ContextOverflow { window: None });
    let outcome = run_turn_with(model, saved.clone(), &saved, None, 0, turn()).await;
    assert_eq!(
        outcome.sent, 3,
        "the call, the refused request, and the request for the report"
    );
    assert_eq!(outcome.incomplete, Some(IncompleteReason::IterationCap));
}
