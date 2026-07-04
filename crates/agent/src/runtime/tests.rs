//! Unit tests for the agent run-loop ([`super`]). Extracted from
//! `runtime.rs` to keep the production module readable; this is the
//! `#[cfg(test)] mod tests;` child, so `use super::*` still sees all
//! of runtime.rs's private items with no visibility changes.

use super::*;
use model::StopReason;

fn fake_anthropic_key() -> String {
    ["sk-ant-", "abcdefghijklmnopqrstuvwxyz", "0123"].concat()
}

fn fake_password_assignment() -> String {
    "password=fixture-secret-value".to_string()
}

fn assert_messages_byte_identical(actual: &[Message], expected: &[Message]) {
    let actual = serde_json::to_value(actual).expect("messages serialize");
    let expected = serde_json::to_value(expected).expect("messages serialize");
    assert_eq!(actual, expected);
}

#[test]
fn request_messages_prepends_system_without_mutating_history() {
    let history = TurnHistory::new(vec![Message::user("hi")]);
    let req = history.request_messages("SYS");
    assert_eq!(req.len(), 2);
    assert!(matches!(req[0].role, Role::System));
    assert_eq!(req[0].text_content(), "SYS");
    assert!(matches!(req[1].role, Role::User));
    assert_eq!(history.len(), 1);
    assert!(matches!(history.to_vec()[0].role, Role::User));
}

#[test]
fn request_messages_keeps_system_prompt_out_of_history() {
    let history = TurnHistory::new(vec![Message::user("hi")]);
    let req = history.request_messages("SYS");
    assert_eq!(req.len(), 2);
    assert!(matches!(req[0].role, Role::System));
    assert_messages_byte_identical(&history.to_vec(), &[Message::user("hi")]);
}

#[test]
fn request_messages_empty_prompt_is_passthrough() {
    let history = TurnHistory::new(vec![Message::user("hi")]);
    let req = history.request_messages("");
    assert_eq!(req.len(), 1);
    assert!(matches!(req[0].role, Role::User));
}

#[test]
fn transient_context_merges_into_tail_user_message() {
    let history = TurnHistory::new(vec![Message::user("hi")]);
    let mut req = history.request_messages("SYS");
    append_transient_user_context(&mut req, "LEDGER LINE");
    assert!(matches!(req[0].role, Role::System));
    let sys = req[0].text_content();
    assert!(sys.starts_with("SYS"), "base prompt must lead the block");
    assert!(
        !sys.contains("LEDGER LINE"),
        "changing ledger must not perturb the stable system prefix"
    );
    assert!(req.last().unwrap().text_content().contains("LEDGER LINE"));
    // History is never mutated by the injection.
    assert_eq!(history.len(), 1);
    assert!(matches!(history.to_vec()[0].role, Role::User));
}

#[test]
fn transient_context_empty_is_noop() {
    let history = TurnHistory::new(vec![Message::user("hi")]);
    let mut req = history.request_messages("SYS");
    append_transient_user_context(&mut req, "");
    assert_eq!(req[0].text_content(), "SYS");
    let req_none = history.request_messages("SYS");
    assert_eq!(req_none[0].text_content(), "SYS");
    assert_eq!(req.len(), req_none.len());
}

#[test]
fn gathering_tool_filter_comes_from_tool_identity_enum() {
    for tool in ToolIdentity::GATHERING {
        assert!(is_gathering_tool(tool.as_str()), "{tool:?}");
    }
    for tool in ToolIdentity::ALL
        .iter()
        .copied()
        .filter(|tool| !ToolIdentity::GATHERING.contains(tool))
    {
        assert!(!is_gathering_tool(tool.as_str()), "{tool:?}");
    }
    assert!(!is_gathering_tool("write"));
    assert!(!is_gathering_tool("detect_languages"));
    assert!(!is_gathering_tool("unknown_tool"));
}

#[test]
fn work_ledger_dedups_varied_args_and_skips_errors() {
    let mut led = WorkLedger::default();
    // Two trivially-varied repo_map calls returning the same summary must
    // collapse to a single ledger line (the arg-variation evasion defense).
    led.record(
        "repo_map",
        r#"{"path":"."}"#,
        r#"{"code":"ok","summary":"525 symbol(s) across 90 file(s)"}"#,
    );
    led.record(
        "repo_map",
        r#"{ "path": "." }"#, // whitespace-only difference
        r#"{"code":"ok","summary":"525 symbol(s) across 90 file(s)"}"#,
    );
    // An error envelope is not "work done" — must not appear.
    led.record(
        "text_search",
        r#"{"query":"x"}"#,
        r#"{"error":"bad pattern"}"#,
    );
    // `_return_output` is never a gather action.
    led.record("_return_output", "{}", r#"{"code":"ok","summary":"done"}"#);

    let rendered = led.render().unwrap_or_default();
    assert_eq!(
        rendered.matches("repo_map").count(),
        1,
        "varied-arg repo_map calls must collapse to one line"
    );
    assert!(rendered.contains("525 symbol(s) across 90 file(s)"));
    assert!(
        !rendered.contains("text_search"),
        "error calls must be skipped"
    );
    assert!(!rendered.contains("_return_output"));
}

#[test]
fn work_ledger_is_bounded() {
    let mut led = WorkLedger::default();
    for i in 0..(WORK_LEDGER_MAX_ENTRIES + 5) {
        led.record(
            "read",
            &format!(r#"{{"path":"f{i}.rs"}}"#),
            r#"{"code":"ok","summary":"read ok"}"#,
        );
    }
    let rendered = led.render().unwrap_or_default();
    let lines = rendered.lines().filter(|l| l.starts_with("- ")).count();
    assert_eq!(
        lines, WORK_LEDGER_MAX_ENTRIES,
        "ledger must cap at WORK_LEDGER_MAX_ENTRIES entries"
    );
}

#[test]
fn normalize_arg_digest_collapses_and_empties() {
    assert_eq!(normalize_arg_digest("{}"), "");
    assert_eq!(normalize_arg_digest("   "), "");
    // JSON formatting differences canonicalize to the same compact digest.
    assert_eq!(
        normalize_arg_digest("{ \"path\":  \".\" }"),
        "{\"path\":\".\"}"
    );
    assert_eq!(normalize_arg_digest("{\"path\":\".\"}"), "{\"path\":\".\"}");
}

/// A model that emits the exact same tool call on every turn — the
/// pathological "stuck" loop the repeated-call guard exists to break.
struct RepeatingToolModel;

#[async_trait::async_trait]
impl Model for RepeatingToolModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "repeating-mock"
    }
    async fn complete(
        &self,
        _req: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
        let events: Vec<Result<StreamEvent, model::ModelError>> = vec![
            Ok(StreamEvent::ToolCallStart {
                id: "call-1".into(),
                name: "noop".into(),
            }),
            Ok(StreamEvent::ToolCallArgsDelta {
                id: "call-1".into(),
                fragment: "{}".into(),
            }),
            Ok(StreamEvent::ToolCallEnd {
                id: "call-1".into(),
            }),
            Ok(StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            }),
        ];
        Box::pin(futures::stream::iter(events))
    }
}

/// Reports a tiny context window and tracks whether its stream was ever
/// driven, so the floor test can assert the model was never called.
struct TinyWindowModel(Arc<std::sync::atomic::AtomicBool>);

#[async_trait::async_trait]
impl Model for TinyWindowModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "tiny-window-mock"
    }
    fn context_window_tokens(&self) -> usize {
        1
    }
    async fn complete(
        &self,
        _req: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        Box::pin(futures::stream::iter(vec![Ok(StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        })]))
    }
}

/// Emits an empty terminal turn first, then real text on the next call —
/// exercising the one-shot nudge that recovers an otherwise-empty node.
struct EmptyThenTextModel(Arc<std::sync::atomic::AtomicU32>);

#[async_trait::async_trait]
impl Model for EmptyThenTextModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "empty-then-text-mock"
    }
    async fn complete(
        &self,
        _req: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
        let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut events: Vec<Result<StreamEvent, model::ModelError>> = Vec::new();
        if n > 0 {
            events.push(Ok(StreamEvent::TextDelta("final answer".into())));
        }
        events.push(Ok(StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        }));
        Box::pin(futures::stream::iter(events))
    }
}

#[tokio::test]
async fn empty_terminal_turn_is_nudged_and_recovers() {
    use std::sync::atomic::AtomicU32;

    let calls = Arc::new(AtomicU32::new(0));
    let agent = Arc::new(
        Agent::<(), String>::builder()
            .model_arc(Arc::new(EmptyThenTextModel(calls.clone())))
            .system_prompt("sys")
            .max_iterations(20)
            .build(),
    );

    let result = agent.run((), "go", &[]).await.expect("run should succeed");
    assert_eq!(
        result.output, "final answer",
        "nudge should recover the model's real answer instead of empty output"
    );
}

#[tokio::test]
async fn too_small_window_fails_fast_without_calling_model() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let streamed = Arc::new(AtomicBool::new(false));
    let agent = Arc::new(
        Agent::<(), String>::builder()
            .model_arc(Arc::new(TinyWindowModel(streamed.clone())))
            // System prompt alone dwarfs the 1-token window, so even with
            // empty history the request is irreducibly over budget.
            .system_prompt("x".repeat(400))
            .max_iterations(20)
            .build(),
    );

    let (mut rx, handle) = agent.run_stream((), "go", vec![]);
    let mut saw_window_error = false;
    while let Some(ev) = rx.recv().await {
        if let AgentEvent::Error(e) = ev {
            if matches!(e, AgentError::Budget(_))
                && e.to_string().contains("context window too small")
            {
                saw_window_error = true;
            }
        }
    }
    let _ = handle.await;

    assert!(saw_window_error, "expected a clear too-small-window error");
    assert!(
        !streamed.load(Ordering::SeqCst),
        "model must not be called when the window can't fit the request"
    );
}

#[tokio::test]
async fn iteration_cap_surfaces_typed_error_with_legacy_text() {
    let agent = Arc::new(
        Agent::<(), String>::builder()
            .model_arc(Arc::new(TinyWindowModel(Arc::new(
                std::sync::atomic::AtomicBool::new(false),
            ))))
            .system_prompt("sys")
            .max_iterations(0)
            .build(),
    );

    let Err(err) = agent.run((), "go", &[]).await else {
        panic!("zero iteration budget must stop the run");
    };
    assert!(matches!(
        &err,
        AgentError::IterationCap { max_iterations: 0 }
    ));
    assert_eq!(
        err.to_string(),
        "agent stopped: exceeded 0 iterations without completing"
    );
}

#[tokio::test]
async fn repeated_identical_tool_call_stops_executing() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let calls = Arc::new(AtomicU32::new(0));
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, _args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                Ok("ok".to_string())
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(RepeatingToolModel))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(20)
            .build(),
    );

    let (mut rx, handle) = agent.run_stream(calls.clone(), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    // The 1st call executes; the 2nd identical call (== the limit) and
    // every one after is short-circuited, so the tool runs exactly
    // REPEATED_TOOL_CALL_LIMIT - 1 times even though the model tried
    // far more.
    assert_eq!(
        calls.load(Ordering::SeqCst),
        REPEATED_TOOL_CALL_LIMIT - 1,
        "tool must stop executing after the repeat limit"
    );
}

#[tokio::test]
async fn redundant_result_is_swapped_for_a_nudge() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // Each turn calls `noop` with DIFFERENT args, so the (name, args)
    // signature guard never fires — isolating the result-equality guard,
    // which keys on the (constant) result body.
    fn noop_turn(call_id: &str, args: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallStart {
                id: call_id.into(),
                name: "noop".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: call_id.into(),
                fragment: args.into(),
            },
            StreamEvent::ToolCallEnd { id: call_id.into() },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            },
        ]
    }

    let turns = vec![
        noop_turn("c0", "{\"n\":0}"),
        noop_turn("c1", "{\"n\":1}"),
        vec![
            StreamEvent::TextDelta("done".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            },
        ],
    ];
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let calls = Arc::new(AtomicU32::new(0));
    // A constant body well above REDUNDANT_RESULT_MIN_BYTES so the
    // size-gated result-equality guard applies (small bodies are exempt —
    // see `small_identical_result_is_not_deduped`).
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, _args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                Ok("CONSTANT-RESULT-".repeat(40))
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(10)
            .build(),
    );

    let (mut rx, handle) = agent.run_stream(calls.clone(), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    // Varying args ⇒ the signature guard never fired, so BOTH calls
    // executed — proving the result guard swaps the body, it does NOT block.
    assert!(
        calls.load(Ordering::SeqCst) >= 2,
        "varying-arg calls must still execute"
    );

    // The 2nd identical RESULT was swapped for the redundancy nudge in the
    // history the model saw on a later request.
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let saw_nudge = reqs.iter().flat_map(|r| r.messages.iter()).any(|m| {
        m.parts.iter().any(|p| {
            matches!(p, Part::ToolResult { content, .. } if content.contains("redundant result"))
        })
    });
    assert!(
        saw_nudge,
        "redundant result must be replaced by the nudge in history"
    );
}

#[tokio::test]
async fn small_identical_result_is_not_deduped() {
    use std::sync::atomic::AtomicU32;

    // Models a real false-positive risk: two DISTINCT searches that both
    // return a small, byte-identical zero-hit envelope (the envelope encodes
    // scope, not the query). The size-gated result guard must NOT treat the
    // 2nd as redundant — "foo absent" and "bar absent" are distinct facts.
    fn search_turn(call_id: &str, args: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallStart {
                id: call_id.into(),
                name: "text_search".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: call_id.into(),
                fragment: args.into(),
            },
            StreamEvent::ToolCallEnd { id: call_id.into() },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            },
        ]
    }

    let turns = vec![
        search_turn("c0", "{\"pattern\":\"foo\"}"),
        search_turn("c1", "{\"pattern\":\"bar\"}"),
        vec![
            StreamEvent::TextDelta("done".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            },
        ],
    ];
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    // A small (< REDUNDANT_RESULT_MIN_BYTES) zero-hit body, identical
    // regardless of the (differing) query — exactly the collision the size
    // gate must let through.
    let search = Tool::from_def(
        ToolDef::new(
            "text_search",
            "test search",
            serde_json::json!({"type": "object"}),
        ),
        |_deps: Arc<AtomicU32>, _args| {
            Box::pin(async move { Ok("{\"code\":\"ok\",\"summary\":\"0 hit(s)\"}".to_string()) })
        },
    );

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(search)
            .max_iterations(10)
            .build(),
    );

    let (mut rx, handle) = agent.run_stream(Arc::new(AtomicU32::new(0)), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    // The 2nd distinct zero-hit search must reach the model UNCHANGED — no
    // "redundant result" nudge anywhere in the history it saw.
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let saw_nudge = reqs.iter().flat_map(|r| r.messages.iter()).any(|m| {
        m.parts.iter().any(|p| {
            matches!(p, Part::ToolResult { content, .. } if content.contains("redundant result"))
        })
    });
    assert!(
        !saw_nudge,
        "a small zero-hit result must never be deduped — distinct absences are distinct facts"
    );
}

#[tokio::test]
async fn convergence_nudge_injected_once_after_threshold_gathering_calls() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // CONVERGENCE_NUDGE_THRESHOLD distinct `read` turns (distinct paths, so
    // the signature repeat guard never trips and the read tool returns
    // distinct content per path so the result guard doesn't swap). Isolates
    // the convergence counter, which keys on gathering VOLUME.
    fn read_turn(call_id: &str, args: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallStart {
                id: call_id.into(),
                name: "read".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: call_id.into(),
                fragment: args.into(),
            },
            StreamEvent::ToolCallEnd { id: call_id.into() },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            },
        ]
    }

    let turns: Vec<Vec<StreamEvent>> = (0..CONVERGENCE_NUDGE_THRESHOLD)
        .map(|i| read_turn(&format!("call-{i}"), &format!("{{\"path\":\"f{i}.rs\"}}")))
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let calls = Arc::new(AtomicU32::new(0));
    let read = Tool::from_def(
        ToolDef::new("read", "test read", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                let path = args
                    .get("path")
                    .and_then(|p| p.as_str())
                    .unwrap_or("?")
                    .to_string();
                Ok(format!("contents of {path}"))
            })
        },
    );

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(read)
            .max_iterations(50)
            .build(),
    );

    let (mut rx, handle) = agent.run_stream(calls.clone(), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    // The reminder must appear exactly once in the LAST request's history —
    // proving it's injected (after the threshold) and latched (never twice;
    // a failed latch would leave two copies in the final history).
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let nudges = reqs.last().map_or(0, |r| {
        r.messages
            .iter()
            .filter(|m| {
                matches!(m.role, Role::User) && m.text_content().contains("Stop gathering now")
            })
            .count()
    });
    assert_eq!(
        nudges, 1,
        "convergence nudge must be injected exactly once after the threshold"
    );
}

/// H10: dropping the `AbortOnDrop` guard must abort the task it wraps.
/// A bare `JoinHandle` would detach and keep running — for a subagent
/// that wraps `Agent::run` in `tokio::time::timeout`, that meant the
/// background turn kept making model calls (and billing) after the
/// timeout fired. The canary's `Drop` only runs when the task's future
/// is dropped, which is exactly what `abort()` forces.
#[tokio::test]
async fn abort_on_drop_cancels_spawned_task() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Canary(Arc<AtomicBool>);
    impl Drop for Canary {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let aborted = Arc::new(AtomicBool::new(false));
    let flag = aborted.clone();
    let handle = tokio::spawn(async move {
        let _canary = Canary(flag);
        // Park forever — only an abort ends this task.
        std::future::pending::<()>().await;
    });

    let guard = AbortOnDrop::new(handle);
    // Let the spawned task start and park on `pending`.
    tokio::task::yield_now().await;
    assert!(
        !aborted.load(Ordering::SeqCst),
        "task should still be running before the guard drops"
    );

    // Dropping the guard aborts the task; the runtime then drops its
    // future (running the canary's destructor). Yield until that lands
    // — no wall-clock wait, so the test stays deterministic.
    drop(guard);
    for _ in 0..100 {
        if aborted.load(Ordering::SeqCst) {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(
        aborted.load(Ordering::SeqCst),
        "dropping AbortOnDrop must abort the spawned task (H10)"
    );
}

// ---- Structured-output repair ladder (max_repair_attempts) ----------

use std::sync::Mutex;

/// A small typed structured output. `O != String`, so the run-loop takes
/// the `_return_output` path and the repair ladder applies.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema, PartialEq)]
struct TestOutput {
    answer: String,
}

/// A structured output with an array field, to exercise the finish-call
/// coercion (a weak model stringifies the array).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema, PartialEq)]
struct ListOutput {
    items: Vec<String>,
}

/// One assistant turn's worth of frames, replayed in order across model
/// calls. The model also records every `CompletionRequest` it receives so
/// a test can assert that a repair user-message was injected before the
/// next call (the retry the model "saw").
struct ScriptedModel {
    turns: Mutex<std::collections::VecDeque<Vec<StreamEvent>>>,
    calls: Arc<std::sync::atomic::AtomicU32>,
    requests: Arc<Mutex<Vec<CompletionRequest>>>,
    context_window: usize,
}

impl ScriptedModel {
    fn new(turns: Vec<Vec<StreamEvent>>) -> Self {
        Self {
            turns: Mutex::new(turns.into_iter().collect()),
            calls: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
            context_window: 128_000,
        }
    }

    fn with_context_window(mut self, context_window: usize) -> Self {
        self.context_window = context_window;
        self
    }
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "scripted-mock"
    }
    fn context_window_tokens(&self) -> usize {
        self.context_window
    }
    async fn complete(
        &self,
        _req: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    fn stream(&self, req: CompletionRequest) -> model::BoxStream {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        #[allow(
            clippy::expect_used,
            reason = "test-only mock; lock can't be poisoned here"
        )]
        self.requests.lock().expect("requests lock").push(req);
        #[allow(
            clippy::expect_used,
            reason = "test-only mock; lock can't be poisoned here"
        )]
        let frames = self
            .turns
            .lock()
            .expect("turns lock")
            .pop_front()
            // A model that's asked for more turns than scripted ends the
            // turn cleanly with no output — the test asserts on what it
            // expected to happen before exhaustion.
            .unwrap_or_else(|| {
                vec![StreamEvent::Done {
                    usage: Usage::default(),
                    stop: Some(StopReason::EndTurn),
                }]
            });
        let events: Vec<Result<StreamEvent, model::ModelError>> =
            frames.into_iter().map(Ok).collect();
        Box::pin(futures::stream::iter(events))
    }
}

fn user_tool_result(call_id: &str, content: &str) -> Message {
    Message {
        role: Role::User,
        parts: vec![Part::ToolResult {
            call_id: call_id.into(),
            content: content.into(),
        }],
    }
}

#[test]
fn turn_history_shed_can_only_mutate_tail() {
    let prefix = vec![user_tool_result("prefix", "PREFIX-UNCHANGED")];
    let mut history = TurnHistory::new(prefix.clone());
    history.push(user_tool_result("tail-1", &"x".repeat(5000)));
    history.push(user_tool_result("tail-2", &"y".repeat(5000)));

    assert!(history.shed_tail_tool_results(1));
    let messages = history.to_vec();
    assert_messages_byte_identical(&messages[..prefix.len()], prefix.as_slice());
    assert!(
        matches!(&messages[1].parts[0], Part::ToolResult { content, .. } if content.as_ref() == capabilities_core::budget::SHED_STUB)
    );
    assert!(
        matches!(&messages[2].parts[0], Part::ToolResult { content, .. } if content.as_ref() != capabilities_core::budget::SHED_STUB)
    );
}

#[tokio::test]
async fn budget_shed_during_run_preserves_caller_prefix() {
    fn many_tool_calls_turn() -> Vec<StreamEvent> {
        let mut events = Vec::new();
        for n in 0..8 {
            let id = format!("call-{n}");
            events.push(StreamEvent::ToolCallStart {
                id: id.clone(),
                name: "make_context".into(),
            });
            events.push(StreamEvent::ToolCallArgsDelta {
                id: id.clone(),
                fragment: format!(r#"{{"n":{n}}}"#),
            });
            events.push(StreamEvent::ToolCallEnd { id });
        }
        events.push(StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        });
        events
    }

    let model = ScriptedModel::new(vec![
        many_tool_calls_turn(),
        vec![
            StreamEvent::TextDelta("done".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            },
        ],
    ])
    .with_context_window(2_000);

    let tool = Tool::from_def(
        ToolDef::new(
            "make_context",
            "return context",
            serde_json::json!({"type": "object"}),
        ),
        |(), args| {
            Box::pin(async move {
                let n = args
                    .get("n")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                Ok(format!("tail-result-{n}-{}", "x".repeat(880)))
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Agent::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .max_iterations(5)
            .build(),
    );

    let prefix = vec![
        Message::user("previous user"),
        user_tool_result("prefix-tool", "PREFIX-TOOL-RESULT-MUST-STAY-BYTE-IDENTICAL"),
    ];
    let result = agent
        .run((), "go", &prefix)
        .await
        .expect("run should complete after shedding only this turn's tail");

    assert_messages_byte_identical(&result.messages[..prefix.len()], prefix.as_slice());
    assert!(
        result.messages[prefix.len()..].iter().any(|message| {
            message.parts.iter().any(|part| {
                matches!(part, Part::ToolResult { content, .. } if content.starts_with("[earlier tool output elided"))
            })
        }),
        "the turn tail should have been shed to satisfy the budget"
    );
}

struct SecretInjectingCap;

#[async_trait::async_trait]
impl Capability for SecretInjectingCap {
    fn name(&self) -> &'static str {
        "secret-injecting-cap"
    }

    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        edit.messages.push(Message::user(format!(
            "session guide says api_key={}",
            fake_anthropic_key()
        )));
        edit.system_suffix.push_str("runtime suffix says ");
        edit.system_suffix.push_str(&fake_password_assignment());
    }
}

struct DropToolResultCap;

#[async_trait::async_trait]
impl Capability for DropToolResultCap {
    fn name(&self) -> &'static str {
        "drop-tool-result-cap"
    }

    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        for message in edit.messages.iter_mut() {
            message.parts.retain(
                |part| !matches!(part, Part::ToolResult { call_id, .. } if call_id == "c1"),
            );
        }
    }
}

fn request_contains_tool_call(messages: &[Message], id: &str) -> bool {
    messages.iter().any(|message| {
        message
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolCall { id: call_id, .. } if call_id == id))
    })
}

fn request_contains_tool_result(messages: &[Message], id: &str) -> bool {
    messages.iter().any(|message| {
        message
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolResult { call_id, .. } if call_id == id))
    })
}

#[tokio::test]
async fn before_request_orphaned_tool_result_edit_is_repaired_before_model() {
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(vec![Arc::new(DropToolResultCap)])
            .build(),
    );

    let out = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed after repairing request copy");
    assert_eq!(out.output, "done");

    let reqs = requests.lock().expect("requests lock");
    assert_eq!(reqs.len(), 2);
    let repaired = &reqs[1].messages;
    assert!(
        !request_contains_tool_call(repaired, "c1"),
        "orphaned ToolCall must be dropped from the outgoing request"
    );
    assert!(
        !request_contains_tool_result(repaired, "c1"),
        "the test capability deliberately removed the matching ToolResult"
    );
}

#[tokio::test]
async fn request_boundary_redacts_hook_messages_and_system_suffix() {
    let model = ScriptedModel::new(vec![vec![
        StreamEvent::TextDelta("ok".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ]]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("base system")
            .capabilities(vec![Arc::new(SecretInjectingCap)])
            .build(),
    );

    let result = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should complete");
    assert_eq!(result.output, "ok");

    #[allow(clippy::expect_used, reason = "test-only mock lock")]
    let reqs = requests.lock().expect("requests");
    assert_eq!(reqs.len(), 1);
    let wire_text = reqs[0]
        .messages
        .iter()
        .map(Message::text_content)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !wire_text.contains(&fake_anthropic_key()),
        "session-context-style injected message secret leaked to request"
    );
    assert!(
        !wire_text.contains("fixture-secret-value"),
        "system_suffix secret leaked to request"
    );
    assert!(
        wire_text.contains("[redacted:anthropic-key]") && wire_text.contains("[redacted:secret]"),
        "request should carry redaction markers instead of raw secrets: {wire_text}"
    );
}

/// One assistant turn that calls `_return_output` with the given raw args
/// string, then ends on `ToolUse`.
fn return_output_turn(args: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: "ret-1".into(),
            name: "_return_output".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "ret-1".into(),
            fragment: args.into(),
        },
        StreamEvent::ToolCallEnd { id: "ret-1".into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

/// Drain an agent stream into the `FinalOutput` (if any) and the list of
/// error strings emitted.
async fn drain<O: Clone>(mut rx: mpsc::Receiver<AgentEvent<O>>) -> (Option<O>, Vec<String>) {
    let mut output = None;
    let mut errors = Vec::new();
    while let Some(ev) = rx.recv().await {
        match ev {
            AgentEvent::FinalOutput(o) => output = Some(o),
            AgentEvent::Error(e) => errors.push(e.to_string()),
            _ => {}
        }
    }
    (output, errors)
}

#[tokio::test]
async fn valid_structured_output_yields_final_output_and_done() {
    let model = ScriptedModel::new(vec![return_output_turn(r#"{"answer":"hi"}"#)]);
    let agent = Arc::new(
        Agent::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build(),
    );
    let result = agent.run((), "go", &[]).await.expect("run should succeed");
    assert_eq!(
        result.output,
        TestOutput {
            answer: "hi".into()
        }
    );
}

#[tokio::test]
async fn invalid_then_valid_output_repairs_and_reinvokes_model() {
    // First turn: schema-invalid args (`answer` missing). Second turn:
    // valid. With a repair budget of 2 the loop must NOT abort — it should
    // re-invoke the model and inject a repair user-message in between.
    let model = ScriptedModel::new(vec![
        return_output_turn(r#"{"wrong":"field"}"#),
        return_output_turn(r#"{"answer":"fixed"}"#),
    ]);
    let calls = model.calls.clone();
    let requests = model.requests.clone();
    let agent = Arc::new(
        Agent::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_repair_attempts(2)
            .build(),
    );

    let result = agent
        .run((), "go", &[])
        .await
        .expect("repair should recover a valid output");
    assert_eq!(
        result.output,
        TestOutput {
            answer: "fixed".into()
        }
    );

    // The model was re-invoked (two calls, not one).
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the model must be re-invoked for the repair attempt"
    );

    // The SECOND request carried an injected repair user-message naming the
    // `_return_output` schema requirement.
    #[allow(clippy::expect_used, reason = "test-only mock lock")]
    let reqs = requests.lock().expect("requests");
    assert_eq!(reqs.len(), 2, "expected exactly two model requests");
    let second = &reqs[1];
    let injected = second.messages.iter().any(|m| {
        matches!(m.role, Role::User)
            && m.text_content().contains("_return_output")
            && m.text_content().contains("schema")
    });
    assert!(
        injected,
        "the retry request must contain a repair user-message about the schema"
    );
    // Transcript validity: the assistant turn's `_return_output` ToolCall is
    // paired with a ToolResult in the retry request (no orphaned tool_use).
    let paired = second.messages.iter().any(|m| {
        m.parts
            .iter()
            .any(|p| matches!(p, Part::ToolResult { call_id, .. } if call_id == "ret-1"))
    });
    assert!(
        paired,
        "the invalid _return_output call must be paired with a ToolResult"
    );
}

#[tokio::test]
async fn invalid_output_with_zero_budget_preserves_output_parse_error() {
    // Neutrality: with the default budget (0) an invalid `_return_output`
    // aborts with OutputParse exactly as before — no retry.
    let model = ScriptedModel::new(vec![return_output_turn(r#"{"wrong":"field"}"#)]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Agent::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build(),
    );

    let result = agent.run((), "go", &[]).await;
    match result {
        Err(AgentError::OutputParse(_)) => {}
        Ok(_) => panic!("invalid output with no budget must error, not succeed"),
        Err(other) => panic!("expected OutputParse, got {other:?}"),
    }
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "no repair budget → model called exactly once"
    );
}

#[tokio::test]
async fn finish_call_coerces_stringified_array_instead_of_repairing() {
    // A weak model emits the array field as a JSON-encoded STRING. The
    // finish-call coercion must parse it to a real array and accept the
    // output on the FIRST call — no wasted repair. (Strict serde would
    // otherwise reject "invalid type: string, expected a sequence".)
    let model = ScriptedModel::new(vec![return_output_turn(r#"{"items": "[\"a\", \"b\"]"}"#)]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Agent::<(), ListOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_repair_attempts(2)
            .build(),
    );
    let result = agent
        .run((), "go", &[])
        .await
        .expect("a stringified array must be coerced, not rejected");
    assert_eq!(
        result.output,
        ListOutput {
            items: vec!["a".into(), "b".into()]
        }
    );
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "coercion must accept on the first call — no repair round-trip"
    );
}

#[tokio::test]
async fn missing_return_output_call_repairs_then_aborts_by_budget() {
    // use_structured but the model ends a turn with NO `_return_output`
    // call (just text). With budget >= 1 a retry is injected; the scripted
    // model keeps emitting text-only turns, so once the budget is spent the
    // run falls back to today's "did not call _return_output" error.
    let text_turn = vec![
        StreamEvent::TextDelta("no tool here".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ];
    let model = ScriptedModel::new(vec![text_turn.clone(), text_turn.clone()]);
    let calls = model.calls.clone();
    let requests = model.requests.clone();
    let agent = Arc::new(
        Agent::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_repair_attempts(1)
            .build(),
    );

    let (rx, handle) = agent.run_stream((), "go", vec![]);
    let (output, errors) = drain(rx).await;
    let _ = handle.await;

    assert!(output.is_none(), "no valid output was ever produced");
    assert!(
        errors.iter().any(|e| e.contains("_return_output")),
        "after the budget is spent the legacy missing-_return_output error must surface"
    );
    // One retry injected → model invoked twice.
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "one repair attempt → two model calls"
    );
    #[allow(clippy::expect_used, reason = "test-only mock lock")]
    let reqs = requests.lock().expect("requests");
    let nudged = reqs[1]
        .messages
        .iter()
        .any(|m| matches!(m.role, Role::User) && m.text_content().contains("_return_output"));
    assert!(
        nudged,
        "the retry must nudge the model to call _return_output"
    );
}

#[tokio::test]
async fn missing_return_output_call_zero_budget_is_neutral() {
    let text_turn = vec![
        StreamEvent::TextDelta("no tool here".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ];
    let model = ScriptedModel::new(vec![text_turn]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Agent::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build(),
    );

    let (rx, handle) = agent.run_stream((), "go", vec![]);
    let (output, errors) = drain(rx).await;
    let _ = handle.await;

    assert!(output.is_none());
    assert!(
        errors
            .iter()
            .any(|e| e == "model did not call _return_output"),
        "zero budget preserves the exact legacy error string"
    );
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "no budget → exactly one call"
    );
}

#[tokio::test]
async fn real_tool_then_return_output_completes_normally() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // Turn 1: call a real tool. Turn 2: call `_return_output`. The normal
    // multi-turn tool-use-then-structured-output flow must stay intact: the
    // tool runs once and the structured output returns.
    let tool_turn = vec![
        StreamEvent::ToolCallStart {
            id: "call-1".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "call-1".into(),
            fragment: "{}".into(),
        },
        StreamEvent::ToolCallEnd {
            id: "call-1".into(),
        },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ];
    let model = ScriptedModel::new(vec![tool_turn, return_output_turn(r#"{"answer":"done"}"#)]);

    let tool_calls = Arc::new(AtomicU32::new(0));
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, _args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                Ok("ok".to_string())
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_repair_attempts(2)
            .build(),
    );

    let result = agent
        .run(tool_calls.clone(), "go", &[])
        .await
        .expect("tool-then-return flow should succeed");
    assert_eq!(
        result.output,
        TestOutput {
            answer: "done".into()
        }
    );
    assert_eq!(
        tool_calls.load(Ordering::SeqCst),
        1,
        "the real tool must run exactly once"
    );
}

// --- Lifecycle hook tests ------------------------------------------------

// Aliased imports so this block's `use` does not bring `Ordering` into the
// module scope (which would make the surrounding tests' fully-qualified
// `std::sync::atomic::Ordering::…` paths redundant under `unused_qualifications`).
use std::sync::atomic::AtomicU32 as HookU32;
use std::sync::atomic::Ordering as HookOrdering;
use std::sync::Mutex as HookMutex;

struct AgentWorkspaceGuard {
    _lock: tokio::sync::OwnedMutexGuard<()>,
    old: Vec<std::path::PathBuf>,
    root: std::path::PathBuf,
}

impl AgentWorkspaceGuard {
    async fn new(label: &str) -> Self {
        static WORKSPACE_LOCK: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> =
            std::sync::OnceLock::new();
        let lock = WORKSPACE_LOCK
            .get_or_init(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
            .lock_owned()
            .await;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root =
            std::env::temp_dir().join(format!("lulu-agent-{label}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let old = capabilities_core::workspace_dirs();
        capabilities_core::set_workspace_dirs(vec![root.clone()]);
        Self {
            _lock: lock,
            old,
            root,
        }
    }

    fn path(&self) -> &std::path::Path {
        &self.root
    }
}

impl Drop for AgentWorkspaceGuard {
    fn drop(&mut self) {
        capabilities_core::set_workspace_dirs(self.old.clone());
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A capability that records every lifecycle hook it receives (in order)
/// and can be configured to deny/rewrite a tool call or retry the final
/// output a fixed number of times. Used to assert the run loop fires the
/// hooks at the right points.
struct RecordingCap {
    log: Arc<HookMutex<Vec<String>>>,
    deny_tool: Option<&'static str>,
    inject_arg: bool,
    retries: Arc<HookU32>,
}

impl RecordingCap {
    fn new(log: Arc<HookMutex<Vec<String>>>) -> Self {
        Self {
            log,
            deny_tool: None,
            inject_arg: false,
            retries: Arc::new(HookU32::new(0)),
        }
    }
    fn push(&self, s: impl Into<String>) {
        self.log.lock().expect("log lock").push(s.into());
    }
}

#[async_trait::async_trait]
impl Capability for RecordingCap {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "recording"
    }
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        self.push("before_turn");
        Ok(())
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        self.push("after_turn");
    }
    async fn before_request(&self, _ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {
        self.push("before_request");
    }
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut serde_json::Value,
    ) -> ToolGate {
        self.push(format!("before_tool:{name}"));
        if self.inject_arg {
            if let Some(obj) = args.as_object_mut() {
                obj.insert("injected".to_string(), serde_json::json!(true));
            }
        }
        if self.deny_tool == Some(name) {
            return ToolGate::Deny("blocked by test".into());
        }
        ToolGate::Proceed
    }
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _args: &serde_json::Value,
        _result: &mut String,
    ) {
        self.push(format!("after_tool:{name}"));
    }
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        self.push("before_finish");
        let left = self.retries.load(HookOrdering::SeqCst);
        if left > 0 {
            self.retries.store(left - 1, HookOrdering::SeqCst);
            OutputVerdict::Retry("try again".into())
        } else {
            OutputVerdict::Accept
        }
    }
}

/// A model turn that emits a single tool call then stops on `ToolUse`.
fn call_turn(id: &str, name: &str, args: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: args.into(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

/// A model turn that emits plain text then ends the turn.
fn text_turn(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ]
}

/// A read-only tool that records the (possibly rewritten) args it was
/// dispatched with. Read-only so the run loop's fail-safe gate backstop
/// lets it run without an authorizing capability (these tests carry no
/// permission capability).
fn recording_tool(seen: Arc<HookMutex<Option<serde_json::Value>>>) -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let seen = seen.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(args);
                Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
            }
        },
    )
    .read_only()
}

#[tokio::test]
async fn lifecycle_hooks_fire_in_turn_order() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap::new(log.clone()));
    let model = ScriptedModel::new(vec![
        call_turn("c1", "do_it", "{}"),
        text_turn("final answer"),
    ]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(vec![cap])
            .build(),
    );
    let out = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");
    assert_eq!(out.output, "final answer");
    let events = log.lock().expect("log lock").clone();
    assert_eq!(
        events,
        vec![
            "before_turn",
            "before_request",
            "before_tool:do_it",
            "after_tool:do_it",
            "before_request",
            "before_finish",
            "after_turn",
        ]
    );
}

#[tokio::test]
async fn session_state_flows_from_hook_to_later_hook_and_tool() {
    const OWNER: &str = "state-test";
    const VALUE: &str = "value";

    struct StateCap;

    #[async_trait::async_trait]
    impl Capability for StateCap {
        fn name(&self) -> &'static str {
            OWNER
        }

        async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), String> {
            ctx.session_state
                .set(OWNER, VALUE, "from-before-turn".to_string());
            Ok(())
        }

        async fn before_tool(
            &self,
            ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            let got = ctx
                .session_state
                .get::<String>(OWNER, VALUE)
                .map(|v| v.as_str().to_string());
            assert_eq!(got.as_deref(), Some("from-before-turn"));
            ToolGate::Proceed
        }
    }

    let seen = Arc::new(HookMutex::new(None));
    let seen_for_tool = seen.clone();
    let tool = Tool::from_def(
        ToolDef::new(
            "state_tool",
            "reads state",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |ctx: CapabilityContext, _args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                *seen.lock().expect("seen lock") = ctx
                    .session_state
                    .get::<String>(OWNER, VALUE)
                    .map(|v| v.as_str().to_string());
                Ok::<String, String>("{}".to_string())
            }
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![call_turn("c1", "state_tool", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .capabilities(vec![Arc::new(StateCap)])
            .build(),
    );

    let ctx = CapabilityContext::detached();
    agent.run(ctx, "go", &[]).await.expect("run succeeds");
    assert_eq!(
        seen.lock().expect("seen lock").as_deref(),
        Some("from-before-turn")
    );
}

#[tokio::test]
async fn before_tool_deny_blocks_dispatch() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap {
        deny_tool: Some("do_it"),
        ..RecordingCap::new(log)
    });
    let model = ScriptedModel::new(vec![
        call_turn("c1", "do_it", "{}"),
        text_turn("after deny"),
    ]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![cap])
            .build(),
    );
    let out = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");
    assert_eq!(out.output, "after deny");
    assert!(
        seen.lock().expect("seen lock").is_none(),
        "a denied tool must not execute"
    );
}

#[tokio::test]
async fn writable_tool_denied_when_no_capability_authorizes() {
    // Fail-safe backstop: a capability is present but abstains (Proceed) on
    // a WRITABLE tool, and nothing else authorizes it — the run loop must
    // deny rather than run it.
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap::new(log)); // abstains on do_it
    let seen_for_tool = seen.clone();
    let writable = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(args);
                Ok::<String, String>("{}".to_string())
            }
        },
    ); // NOT read_only → writable
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .capabilities(vec![cap])
            .build(),
    );
    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");
    assert!(
        seen.lock().expect("seen lock").is_none(),
        "a writable tool with no authorizing gate must be denied"
    );
}

#[tokio::test]
async fn writable_tool_denied_without_capability_context() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let executed = Arc::new(AtomicU32::new(0));
    let executed_for_tool = executed.clone();
    let writable = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |counter: Arc<AtomicU32>, _args: serde_json::Value| {
            let executed = executed_for_tool.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                executed.fetch_add(1, Ordering::SeqCst);
                Ok::<String, String>("{}".to_string())
            }
        },
    );
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .build(),
    );

    let deps = Arc::new(AtomicU32::new(0));
    let out = agent
        .run(deps.clone(), "go", &[])
        .await
        .expect("run should succeed");
    assert_eq!(out.output, "done");
    assert_eq!(
        deps.load(Ordering::SeqCst),
        0,
        "the writable tool must not execute through generic deps"
    );
    assert_eq!(
        executed.load(Ordering::SeqCst),
        0,
        "the writable tool closure must not execute without CapabilityContext"
    );

    let reqs = requests.lock().expect("requests lock");
    assert_eq!(reqs.len(), 2, "denial should be fed back before retry");
    let second_request_text =
        serde_json::to_string(&reqs[1].messages).expect("second request serializes");
    assert!(
        second_request_text.contains("no capability context available")
            && second_request_text.contains("fail-safe deny"),
        "second request should include fail-safe denial, got: {second_request_text}"
    );
}

#[tokio::test]
async fn read_only_tool_runs_without_capability_context() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let readonly = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |counter: Arc<AtomicU32>, _args: serde_json::Value| async move {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok::<String, String>("{}".to_string())
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(readonly)
            .build(),
    );

    let deps = Arc::new(AtomicU32::new(0));
    let out = agent
        .run(deps.clone(), "go", &[])
        .await
        .expect("run should succeed");
    assert_eq!(out.output, "done");
    assert_eq!(
        deps.load(Ordering::SeqCst),
        1,
        "read-only tools should still run through generic deps"
    );
}

#[tokio::test]
async fn before_tool_can_rewrite_args() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let cap = Arc::new(RecordingCap {
        inject_arg: true,
        ..RecordingCap::new(log)
    });
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("ok")]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![cap])
            .build(),
    );
    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");
    let got = seen.lock().expect("seen lock").clone();
    assert_eq!(got, Some(serde_json::json!({"injected": true})));
}

#[tokio::test]
async fn pure_gate_deny_skips_interactive_and_egress_phases() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct PureDenyCap;

    #[async_trait::async_trait]
    impl Capability for PureDenyCap {
        fn name(&self) -> &'static str {
            "pure-deny"
        }

        async fn before_tool(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            ToolGate::Deny("blocked in pure phase".to_string())
        }
    }

    struct CountingPhaseCap {
        interactive: Arc<AtomicUsize>,
        egress: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Capability for CountingPhaseCap {
        fn name(&self) -> &'static str {
            "counting-phase"
        }

        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.interactive.fetch_add(1, Ordering::SeqCst);
            ToolGate::Allow
        }

        async fn before_tool_egress(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.egress.fetch_add(1, Ordering::SeqCst);
            ToolGate::Proceed
        }
    }

    let interactive = Arc::new(AtomicUsize::new(0));
    let egress = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen.clone()))
            .capabilities(vec![
                Arc::new(CountingPhaseCap {
                    interactive: interactive.clone(),
                    egress: egress.clone(),
                }),
                Arc::new(PureDenyCap),
            ])
            .build(),
    );

    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");

    assert!(seen.lock().expect("seen lock").is_none());
    assert_eq!(
        interactive.load(Ordering::SeqCst),
        0,
        "pure denial must preempt user-facing approval"
    );
    assert_eq!(
        egress.load(Ordering::SeqCst),
        0,
        "pure denial must preempt egress checks"
    );
}

#[tokio::test]
async fn interactive_deny_skips_egress_phase() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct InteractiveDenyCap {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Capability for InteractiveDenyCap {
        fn name(&self) -> &'static str {
            "interactive-deny"
        }

        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.calls.fetch_add(1, Ordering::SeqCst);
            ToolGate::Deny("blocked in interactive phase".to_string())
        }
    }

    struct EgressCap {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Capability for EgressCap {
        fn name(&self) -> &'static str {
            "egress"
        }

        async fn before_tool_egress(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.calls.fetch_add(1, Ordering::SeqCst);
            ToolGate::Proceed
        }
    }

    let interactive = Arc::new(AtomicUsize::new(0));
    let egress = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(HookMutex::new(None));
    let seen_for_tool = seen.clone();
    let writable = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(args);
                Ok::<String, String>("{}".to_string())
            }
        },
    );
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .capabilities(vec![
                Arc::new(EgressCap {
                    calls: egress.clone(),
                }),
                Arc::new(InteractiveDenyCap {
                    calls: interactive.clone(),
                }),
            ])
            .build(),
    );

    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");

    assert_eq!(interactive.load(Ordering::SeqCst), 1);
    assert_eq!(
        egress.load(Ordering::SeqCst),
        0,
        "egress must not run after an interactive denial"
    );
    assert!(seen.lock().expect("seen lock").is_none());
}

#[tokio::test]
async fn gate_phases_are_grouped_before_capability_order_advances_phase() {
    struct LogPhaseCap {
        name: &'static str,
        log: Arc<HookMutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Capability for LogPhaseCap {
        fn name(&self) -> &'static str {
            self.name
        }

        async fn before_tool(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.log
                .lock()
                .expect("phase log")
                .push(format!("pure:{}", self.name));
            ToolGate::Proceed
        }

        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.log
                .lock()
                .expect("phase log")
                .push(format!("interactive:{}", self.name));
            ToolGate::Allow
        }

        async fn before_tool_egress(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            self.log
                .lock()
                .expect("phase log")
                .push(format!("egress:{}", self.name));
            ToolGate::Proceed
        }
    }

    let log = Arc::new(HookMutex::new(Vec::new()));
    let seen = Arc::new(HookMutex::new(None));
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording_tool(seen))
            .capabilities(vec![
                Arc::new(LogPhaseCap {
                    name: "b",
                    log: log.clone(),
                }),
                Arc::new(LogPhaseCap {
                    name: "a",
                    log: log.clone(),
                }),
            ])
            .build(),
    );

    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");

    assert_eq!(
        *log.lock().expect("phase log"),
        vec![
            "pure:b",
            "pure:a",
            "interactive:b",
            "interactive:a",
            "egress:b",
            "egress:a",
        ]
    );
}

#[tokio::test]
async fn before_finish_retry_reinvokes_then_accepts() {
    let log = Arc::new(HookMutex::new(Vec::new()));
    let cap = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(1)),
        ..RecordingCap::new(log)
    });
    let model = ScriptedModel::new(vec![text_turn("first"), text_turn("second")]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![cap])
            .build(),
    );
    let out = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");
    assert_eq!(out.output, "second", "the retried answer should win");
    assert_eq!(
        calls.load(HookOrdering::SeqCst),
        2,
        "before_finish Retry must re-invoke the model"
    );
}

#[tokio::test]
async fn before_finish_retry_is_bounded() {
    // A validator that always retries is capped at FINISH_RETRY_LIMIT, after
    // which the loop accepts the output regardless (anti-runaway).
    let log = Arc::new(HookMutex::new(Vec::new()));
    let cap = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(u32::MAX)),
        ..RecordingCap::new(log)
    });
    let model = ScriptedModel::new(vec![
        text_turn("a1"),
        text_turn("a2"),
        text_turn("a3"),
        text_turn("a4"),
    ]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![cap])
            .build(),
    );
    let out = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");
    // 1 initial + FINISH_RETRY_LIMIT retries = FINISH_RETRY_LIMIT + 1 calls.
    assert_eq!(calls.load(HookOrdering::SeqCst), FINISH_RETRY_LIMIT + 1);
    assert_eq!(out.output, "a4");
}

#[tokio::test]
async fn before_finish_retry_never_resends_empty_assistant_message() {
    // Regression: a before_finish Retry on a 2nd+ empty terminal turn must
    // backfill the empty-parts assistant message before pushing the user
    // nudge — otherwise some providers 400 on the [Assistant{[]}, User] tail.
    fn empty_turn() -> Vec<StreamEvent> {
        vec![StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        }]
    }
    let log = Arc::new(HookMutex::new(Vec::new()));
    let cap = Arc::new(RecordingCap {
        retries: Arc::new(HookU32::new(u32::MAX)), // always Retry until the loop cap
        ..RecordingCap::new(log)
    });
    // Several empty turns: turn 1 trips the empty-turn nudge, turns 2+ reach
    // the before_finish Retry path. ScriptedModel returns empty Done frames
    // after the scripted turns are exhausted.
    let model = ScriptedModel::new(vec![empty_turn(), empty_turn(), empty_turn()]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![cap])
            .build(),
    );
    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("run should succeed");

    // No request may carry an empty-parts assistant message immediately
    // followed by a user message.
    let reqs = requests.lock().expect("requests lock");
    for req in reqs.iter() {
        for w in req.messages.windows(2) {
            let bad =
                w[0].role == Role::Assistant && w[0].parts.is_empty() && w[1].role == Role::User;
            assert!(
                !bad,
                "empty-parts assistant must never precede a user message"
            );
        }
    }
}

#[tokio::test]
async fn after_turn_runs_on_abort() {
    // A model whose stream never completes: the run loop hangs after
    // before_turn. Aborting the task drops the run-loop future; the
    // after_turn drop-guard must still fire (detached).
    struct HangingModel;
    #[async_trait::async_trait]
    impl Model for HangingModel {
        #[allow(clippy::unnecessary_literal_bound)]
        fn name(&self) -> &str {
            "hang"
        }
        async fn complete(
            &self,
            _req: CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            Err(model::ModelError::stream(
                model::StreamErrorKind::Provider,
                "unused",
                false,
            ))
        }
        fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
            Box::pin(futures::stream::pending::<
                Result<StreamEvent, model::ModelError>,
            >())
        }
    }

    let log = Arc::new(HookMutex::new(Vec::new()));
    let cap = Arc::new(RecordingCap::new(log.clone()));
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(HangingModel))
            .system_prompt("sys")
            .capabilities(vec![cap])
            .build(),
    );
    let (rx, handle) = agent.run_stream(CapabilityContext::detached(), "go", vec![]);

    // Let the loop run up to its hang (before_turn must have fired).
    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|e| e == "before_turn")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(log
        .lock()
        .expect("log lock")
        .iter()
        .any(|e| e == "before_turn"));

    drop(rx);
    handle.abort();

    // The detached after_turn should run shortly after the abort.
    let mut ran = false;
    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|e| e == "after_turn")
        {
            ran = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(ran, "after_turn must run on the abort path");
}

struct FailingStartCap {
    after_done: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl Capability for FailingStartCap {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "failing-start"
    }

    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        Err("start failed".to_string())
    }

    async fn after_turn(&self, _ctx: &CapabilityContext) {
        tokio::task::yield_now().await;
        self.after_done.store(true, HookOrdering::SeqCst);
    }
}

#[tokio::test]
async fn run_with_events_waits_for_error_teardown_and_journal() {
    let workspace = AgentWorkspaceGuard::new("f13-error").await;
    let session_id = "20260702-f13-error";
    let after_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![text_turn(
                "should not be called",
            )])))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(FailingStartCap {
                after_done: after_done.clone(),
            })])
            .build(),
    );
    let mut ctx = CapabilityContext::detached();
    ctx.session_id = Arc::from(session_id);

    let Err(err) = agent.run(ctx, "go", &[]).await else {
        panic!("before_turn failure should surface as the existing error");
    };
    assert!(
        matches!(&err, AgentError::Capability(message) if message.contains("capability 'failing-start' could not start the turn: start failed")),
        "unexpected error: {err}"
    );
    assert!(
        after_done.load(HookOrdering::SeqCst),
        "run_with_events must wait for awaited after_turn before returning Err"
    );

    let events = history::read_events_nofollow(workspace.path(), session_id)
        .expect("journal should be readable");
    assert!(
        events.iter().any(|event| {
            event.kind == history::HistoryKind::TurnErrored
                && event
                    .summary
                    .as_deref()
                    .is_some_and(|summary| summary.contains("failing-start"))
        }),
        "TurnErrored journal event should be written before Err returns: {events:?}"
    );
}

#[tokio::test]
async fn dropping_run_future_still_aborts_inner_task() {
    struct HangingModel;
    #[async_trait::async_trait]
    impl Model for HangingModel {
        #[allow(clippy::unnecessary_literal_bound)]
        fn name(&self) -> &str {
            "hang"
        }

        async fn complete(
            &self,
            _req: CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            Err(model::ModelError::stream(
                model::StreamErrorKind::Provider,
                "unused",
                false,
            ))
        }

        fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
            Box::pin(futures::stream::pending::<
                Result<StreamEvent, model::ModelError>,
            >())
        }
    }

    let log = Arc::new(HookMutex::new(Vec::new()));
    let cap = Arc::new(RecordingCap::new(log.clone()));
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(HangingModel))
            .system_prompt("sys")
            .capabilities(vec![cap])
            .build(),
    );
    let run_agent = agent.clone();
    let run_task = tokio::spawn(async move {
        run_agent
            .run(CapabilityContext::detached(), "go", &[])
            .await
    });

    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|e| e == "before_turn")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(log
        .lock()
        .expect("log lock")
        .iter()
        .any(|e| e == "before_turn"));

    run_task.abort();
    let _ = run_task.await;

    let mut ran = false;
    for _ in 0..100 {
        if log
            .lock()
            .expect("log lock")
            .iter()
            .any(|e| e == "after_turn")
        {
            ran = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(
        ran,
        "dropping the run future must still abort and run cleanup"
    );
}

/// A capability that panics in exactly one named hook (and behaves normally
/// in the others) — used to prove a hook panic is isolated, not fatal.
struct PanickyCap {
    at: &'static str,
}
#[async_trait::async_trait]
impl Capability for PanickyCap {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "panicky"
    }
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), String> {
        assert!(self.at != "before_turn", "boom");
        Ok(())
    }
    async fn before_request(&self, _ctx: &CapabilityContext, _e: &mut RequestEdit<'_>) {
        assert!(self.at != "before_request", "boom");
    }
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _ro: bool,
        _a: &mut serde_json::Value,
    ) -> ToolGate {
        assert!(self.at != "before_tool", "boom");
        ToolGate::Allow
    }
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _n: &str,
        _a: &serde_json::Value,
        _r: &mut String,
    ) {
        assert!(self.at != "after_tool", "boom");
    }
    async fn before_finish(&self, _ctx: &CapabilityContext, _o: &str) -> OutputVerdict {
        assert!(self.at != "before_finish", "boom");
        OutputVerdict::Accept
    }
    async fn after_turn(&self, _ctx: &CapabilityContext) {
        assert!(self.at != "after_turn", "boom");
    }
}

#[tokio::test]
async fn panicking_non_gate_hooks_are_isolated_turn_completes() {
    // A panic in any of these hooks must be caught and the turn must still
    // complete normally (not unwind the run-loop task into a silent end).
    for at in [
        "before_request",
        "after_tool",
        "before_finish",
        "after_turn",
    ] {
        let seen = Arc::new(HookMutex::new(None));
        let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
        let agent = Arc::new(
            Agent::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(model))
                .system_prompt("sys")
                .tool(recording_tool(seen.clone()))
                .capabilities(vec![Arc::new(PanickyCap { at })])
                .build(),
        );
        let out = agent
            .run(CapabilityContext::detached(), "go", &[])
            .await
            .unwrap_or_else(|e| panic!("hook `{at}` panic must not fail the turn: {e:?}"));
        assert_eq!(out.output, "done", "hook `{at}` panic must be isolated");
    }
}

#[tokio::test]
async fn panicking_before_turn_aborts_turn_before_model() {
    let model = ScriptedModel::new(vec![text_turn("should not reach")]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(PanickyCap { at: "before_turn" })])
            .build(),
    );
    let res = agent.run(CapabilityContext::detached(), "go", &[]).await;
    assert!(res.is_err(), "a panicking before_turn must abort the turn");
    assert_eq!(
        calls.load(HookOrdering::SeqCst),
        0,
        "the model must not be called after before_turn aborts"
    );
}

#[tokio::test]
async fn panicking_before_tool_denies_writable_tool() {
    // A panicking gate grants no authorization → the writable-tool backstop
    // denies (fail-safe), and the tool does not run.
    let seen = Arc::new(HookMutex::new(None));
    let seen_for_tool = seen.clone();
    let writable = Tool::from_def(
        ToolDef::new(
            "do_it",
            "does it",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let seen = seen_for_tool.clone();
            async move {
                *seen.lock().expect("seen lock") = Some(args);
                Ok::<String, String>("{}".to_string())
            }
        },
    ); // writable (not read_only)
    let model = ScriptedModel::new(vec![call_turn("c1", "do_it", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(writable)
            .capabilities(vec![Arc::new(PanickyCap { at: "before_tool" })])
            .build(),
    );
    agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("turn completes");
    assert!(
        seen.lock().expect("seen lock").is_none(),
        "a panicking gate must not authorize a writable tool"
    );
}

// ── Text-embedded tool-call recovery (item 2) ────────────────────────────────

#[cfg(test)]
mod recover {
    use super::*;
    use std::collections::HashSet;

    fn valid() -> HashSet<String> {
        ["read", "write", "bash"]
            .into_iter()
            .map(String::from)
            .collect()
    }

    #[test]
    fn recovers_tool_call_tag() {
        let text = "Sure, let me look.\n<tool_call>{\"name\": \"read\", \"arguments\": {\"path\": \"src/lib.rs\"}}</tool_call>";
        let (name, args) = recover_tool_call(text, &valid()).expect("recovered");
        assert_eq!(name, "read");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&args).unwrap(),
            serde_json::json!({ "path": "src/lib.rs" })
        );
    }

    #[test]
    fn recovers_fenced_json_block() {
        let text = "Here's the call:\n```json\n{\"name\": \"bash\", \"arguments\": {\"command\": \"ls\"}}\n```";
        let (name, _) = recover_tool_call(text, &valid()).expect("recovered");
        assert_eq!(name, "bash");
    }

    #[test]
    fn recovers_openai_function_shape_with_string_args() {
        // arguments is a JSON STRING (OpenAI tool-call shape)
        let text =
            "{\"function\": {\"name\": \"write\", \"arguments\": \"{\\\"path\\\": \\\"a\\\"}\"}}";
        let (name, args) = recover_tool_call(text, &valid()).expect("recovered");
        assert_eq!(name, "write");
        assert_eq!(args, "{\"path\": \"a\"}");
    }

    #[test]
    fn ignores_unknown_tool_name() {
        // valid JSON naming a NON-tool must not be hijacked into a dispatch
        let text = "{\"name\": \"deploy_to_prod\", \"arguments\": {}}";
        assert!(recover_tool_call(text, &valid()).is_none());
    }

    #[test]
    fn ignores_plain_prose() {
        assert!(recover_tool_call("I will read the file next.", &valid()).is_none());
    }

    #[test]
    fn balanced_object_handles_nested_and_strings() {
        let s = "noise {\"a\": {\"b\": \"}\"}} trailing";
        assert_eq!(balanced_object(s), Some("{\"a\": {\"b\": \"}\"}}"));
    }

    #[test]
    fn recovers_function_xml_dialect_with_typed_values() {
        // The exact leaked form Nemotron emitted (turn dead-ended on this before).
        let text = "<function=text_search> <parameter=limit> 50 </parameter> \
                    <parameter=path> crates/capabilities-core/src </parameter> \
                    <parameter=pattern> unwrap </parameter> \
                    <parameter=regex> False </parameter> </function>";
        let valid: HashSet<String> = ["text_search"].into_iter().map(String::from).collect();
        let (name, args) = recover_tool_call(text, &valid).expect("recovered");
        assert_eq!(name, "text_search");
        let v: serde_json::Value = serde_json::from_str(&args).unwrap();
        assert_eq!(v["limit"], serde_json::json!(50)); // typed as number
        assert_eq!(v["regex"], serde_json::json!(false)); // typed as bool
        assert_eq!(v["pattern"], serde_json::json!("unwrap"));
        assert_eq!(v["path"], serde_json::json!("crates/capabilities-core/src"));
    }

    #[test]
    fn function_xml_ignores_unknown_tool() {
        let valid: HashSet<String> = ["read"].into_iter().map(String::from).collect();
        assert!(recover_tool_call(
            "<function=deploy><parameter=x>1</parameter></function>",
            &valid
        )
        .is_none());
    }

    #[test]
    fn infer_json_value_types() {
        assert_eq!(infer_json_value("50"), serde_json::json!(50));
        assert_eq!(infer_json_value(" False "), serde_json::json!(false));
        assert_eq!(infer_json_value("true"), serde_json::json!(true));
        assert_eq!(infer_json_value("unwrap"), serde_json::json!("unwrap"));
        assert_eq!(infer_json_value("\"quoted\""), serde_json::json!("quoted"));
    }

    #[test]
    fn tool_alias_maps_known_hallucinations() {
        assert_eq!(tool_alias("str_replace_editor"), Some("edit"));
        assert_eq!(tool_alias("apply_patch"), Some("edit"));
        assert_eq!(tool_alias("grep"), Some("text_search"));
        assert_eq!(tool_alias("view"), Some("read"));
        assert_eq!(tool_alias("shell"), Some("bash"));
        assert_eq!(tool_alias("edit"), None); // a real tool isn't an alias
        assert_eq!(tool_alias("nonsense"), None);
    }

    #[test]
    fn recovery_aliases_a_hallucinated_tool_name() {
        // A leaked `<function=str_replace_editor>` recovers to the real `edit`.
        let valid: HashSet<String> = ["edit"].into_iter().map(String::from).collect();
        let text = "<function=str_replace_editor><parameter=path>a.rs</parameter>\
                    <parameter=old_str>x</parameter><parameter=new_str>y</parameter></function>";
        let (name, _) = recover_tool_call(text, &valid).expect("recovered+aliased");
        assert_eq!(name, "edit");
    }

    #[test]
    fn looks_like_tool_call_detects_attempts_not_prose() {
        assert!(looks_like_tool_call(
            "<function=read><parameter=path>x</parameter></function>"
        ));
        assert!(looks_like_tool_call(
            "<tool_call>{\"name\":\"read\"}</tool_call>"
        ));
        assert!(looks_like_tool_call(
            "{\"name\": \"read\", \"arguments\": {\"path\": \"x\"}}"
        ));
        // Plain prose — even if it mentions tools — is not an attempted call.
        assert!(!looks_like_tool_call("I will use the read tool next."));
        assert!(!looks_like_tool_call(
            "The repo has 24 crates and a clear structure."
        ));
    }
}
