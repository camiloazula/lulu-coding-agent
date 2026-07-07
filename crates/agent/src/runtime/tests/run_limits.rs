use super::*;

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
