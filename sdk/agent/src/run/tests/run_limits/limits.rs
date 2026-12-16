//! Run-limit tests: an empty reply, a window too small, the iteration cap and the repeat guard.

use super::*;
use capabilities_core::ToolGates;

/// A model that emits the exact same tool call on every turn — the
/// pathological "stuck" loop the repeated-call guard exists to break.
struct RepeatingToolModel;

#[async_trait::async_trait]
impl Model for RepeatingToolModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "repeating-mock"
    }
    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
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
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "tiny-window-mock"
    }
    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(1, model::LimitSource::Engine)
    }
    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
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
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "empty-then-text-mock"
    }
    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }
    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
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
        Runner::<(), String>::builder()
            .model_arc(Arc::new(EmptyThenTextModel(calls.clone())))
            .system_prompt("sys")
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request((), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(
        *result.output().expect("the run finished"),
        "final answer",
        "nudge should recover the model's real answer instead of empty output"
    );
}

/// The empty-reply nudge is said, with what the model was sent, after the
/// request it answered and before the one it asked: the trace's node. The
/// nudge itself is the guard's, unchanged.
#[tokio::test]
async fn the_empty_reply_nudge_is_said_between_its_requests() {
    use std::sync::atomic::AtomicU32;

    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(EmptyThenTextModel(Arc::new(AtomicU32::new(0)))))
            .system_prompt("sys")
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream((), "go", vec![]);
    let mut said = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::RequestStart { n, .. } => said.push(format!("start {n}")),
            RunEvent::RequestEnd { n, .. } => said.push(format!("end {n}")),
            RunEvent::Nudged { kind, text, calls } => {
                assert_eq!(kind, crate::NudgeKind::EmptyReply);
                assert_eq!(text.as_deref(), Some(finish::EMPTY_REPLY_NUDGE));
                assert!(calls.is_empty());
                said.push("nudge".to_string());
            }
            _ => {}
        }
    }
    let _ = handle.await;
    assert_eq!(said, ["start 1", "end 1", "nudge", "start 2", "end 2"]);
}

#[tokio::test]
async fn too_small_window_fails_fast_without_calling_model() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let streamed = Arc::new(AtomicBool::new(false));
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(TinyWindowModel(streamed.clone())))
            // System prompt alone dwarfs the 1-token window, so even with
            // empty history the request is irreducibly over budget.
            .system_prompt("x".repeat(400))
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream((), "go", vec![]);
    let mut saw_window_error = false;
    while let Some(event) = rx.recv().await {
        if let RunEvent::Error(error) = event {
            if matches!(error, RunError::Budget(_)) && error.to_string().contains("context full") {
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
async fn unknown_window_does_not_trigger_a_guessed_local_limit() {
    let model = ScriptedModel::new(vec![text_turn("accepted")]).with_context_window(0);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            // Deliberately exceeds the former custom-endpoint 4k guess.
            .system_prompt("x".repeat(20_000))
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request((), RunRequest::prompt("go"))
        .await
        .expect("unknown window must defer the limit to the provider");
    assert_eq!(*result.output().expect("the run finished"), "accepted");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A turn at its iteration limit does not end in an error: a model that gives no
/// report (this one keeps calling a tool) gets one written from what ran, and
/// the turn is incomplete with the reason `iteration_cap`.
#[tokio::test]
async fn the_iteration_cap_ends_incomplete_with_a_written_report_when_the_model_gives_none() {
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(RepeatingToolModel))
            .system_prompt("sys")
            .max_iterations(0)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request((), RunRequest::prompt("go"))
        .await
        .expect("the run ends");
    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete, not an error: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(ending.summary(), "iteration_cap: 0");
    let last = result.new_messages.last().expect("a last message");
    assert_eq!(last.role, Role::Assistant);
    assert!(
        last.text_content()
            .contains("used all 0 steps of this turn and gave no report"),
        "{}",
        last.text_content()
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
                Ok::<_, String>("ok".to_string())
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(RepeatingToolModel))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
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
async fn a_model_stuck_on_a_refused_call_is_stopped_before_the_iteration_cap() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let calls = Arc::new(AtomicU32::new(0));
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, _args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                Ok::<_, String>("ok".to_string())
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(RepeatingToolModel))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(50)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream(calls.clone(), "go", vec![]);
    let mut stopped_for_repeat = false;
    let mut refused_results = 0;
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::TurnIncomplete(ending) => {
                assert_eq!(ending.reason, IncompleteReason::RepeatLoop);
                stopped_for_repeat = true;
            }
            RunEvent::ToolEnd { result, .. } if result.contains("repeated call:") => {
                refused_results += 1;
            }
            _ => {}
        }
    }
    let _ = handle.await;

    assert!(
        stopped_for_repeat,
        "the run must end incomplete with RepeatLoop"
    );
    // One real execution, then exactly the streak's worth of refusals.
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(refused_results, REFUSED_CALL_STREAK_LIMIT);
}

#[tokio::test]
async fn a_successful_mutation_resets_the_repeat_guard() {
    use std::sync::atomic::{AtomicU32, Ordering};

    struct AllowAll;
    impl Capability for AllowAll {
        fn name(&self) -> &'static str {
            "allow-all"
        }
        fn hooks(&self) -> Hooks<'_> {
            Hooks {
                gates: Some(self),
                ..Hooks::none()
            }
        }
    }

    #[async_trait::async_trait]
    impl ToolGates for AllowAll {
        async fn before_tool_interactive(
            &self,
            _ctx: &CapabilityContext,
            _name: &str,
            _read_only: bool,
            _args: &mut serde_json::Value,
        ) -> ToolGate {
            ToolGate::Allow
        }
    }

    let noop_calls = Arc::new(AtomicU32::new(0));
    let counter = noop_calls.clone();
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        move |_ctx: CapabilityContext, _args| {
            let counter = counter.clone();
            Box::pin(async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok::<_, String>(r#"{"code":"ok","summary":"noop ran"}"#.to_string())
            })
        },
    )
    .read_only();
    let mutate = Tool::from_def(
        ToolDef::new(
            "mutate",
            "writes something",
            serde_json::json!({"type": "object"}),
        ),
        |_ctx: CapabilityContext, _args| {
            Box::pin(async move {
                Ok::<_, String>(r#"{"code":"ok","summary":"EDITED f.rs"}"#.to_string())
            })
        },
    );

    // Turn 1: `noop`. Turn 2: `mutate` (writable). Turn 3: `noop` again, the
    // identical call the repeat guard would refuse unless the mutation in
    // between reset it. Turn 4: a plain answer.
    let model = ScriptedModel::new(vec![
        call_turn("c1", "noop", "{}"),
        call_turn("c2", "mutate", "{}"),
        call_turn("c3", "noop", "{}"),
        text_turn("done"),
    ]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .tool(mutate)
            .capabilities(vec![Arc::new(AllowAll) as Arc<dyn Capability>])
            .max_iterations(10)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream(CapabilityContext::detached(), "go", vec![]);
    let mut refused = 0;
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolEnd { result, .. } = event {
            if result.contains("repeated call:") {
                refused += 1;
            }
        }
    }
    let _ = handle.await;

    assert_eq!(refused, 0, "the noop after a mutation must not be refused");
    assert_eq!(
        noop_calls.load(Ordering::SeqCst),
        2,
        "noop runs before and after the mutation"
    );
}
