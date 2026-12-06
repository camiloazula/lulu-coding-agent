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
    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(1, model::LimitSource::Engine)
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
        Runner::<(), String>::builder()
            .model_arc(Arc::new(EmptyThenTextModel(calls.clone())))
            .system_prompt("sys")
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent.run((), "go", &[]).await.expect("run should succeed");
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
    while let Some(ev) = rx.recv().await {
        if let RunEvent::Error(e) = ev {
            if matches!(e, AgentError::Budget(_)) && e.to_string().contains("context full") {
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
        .run((), "go", &[])
        .await
        .expect("unknown window must defer the limit to the provider");
    assert_eq!(*result.output().expect("the run finished"), "accepted");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A turn at its step limit does not end in an error: a model that gives no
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

    let result = agent.run((), "go", &[]).await.expect("the run ends");
    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete, not an error: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(ending.summary(), "iteration_cap: 0");
    let last = result.new_messages.last().expect("a last message");
    assert_eq!(last.role, Role::Assistant);
    assert!(
        last.text_content().contains("used all 0 steps of this turn and gave no report"),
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
                Ok("ok".to_string())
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
                Ok("ok".to_string())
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

    assert!(stopped_for_repeat, "the run must end incomplete with RepeatLoop");
    // One real execution, then exactly the streak's worth of refusals.
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(refused_results, REFUSED_CALL_STREAK_LIMIT);
}

#[tokio::test]
async fn a_successful_mutation_resets_the_repeat_guard() {
    use std::sync::atomic::{AtomicU32, Ordering};

    struct AllowAll;
    #[async_trait::async_trait]
    impl Capability for AllowAll {
        fn name(&self) -> &'static str {
            "allow-all"
        }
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
        move |_deps: CapabilityContext, _args| {
            let counter = counter.clone();
            Box::pin(async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(r#"{"code":"ok","summary":"noop ran"}"#.to_string())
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
        |_deps: CapabilityContext, _args| {
            Box::pin(async move { Ok(r#"{"code":"ok","summary":"EDITED f.rs"}"#.to_string()) })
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

/// One request with a question of `bytes` bytes to a scripted model with a
/// 32k window: what it was sent, or `None` when the run refused it, and
/// whether the run ended "context full".
async fn ask_with_a_32k_window(bytes: usize) -> (Option<CompletionRequest>, bool) {
    let model = ScriptedModel::new(vec![]).with_context_window(32_768);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(4)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream((), &"q".repeat(bytes), vec![]);
    let mut full = false;
    while let Some(event) = rx.recv().await {
        if let RunEvent::Error(error) = event {
            full |= error.to_string().contains("context full");
        }
    }
    let _ = handle.await;
    let first = requests.lock().unwrap().first().cloned();
    (first, full)
}

/// A request holds back room for the reply: the whole reply while the prompt
/// leaves room, what the window has left near its end, and no request at all
/// once even a minimal answer would not fit ("context full").
#[tokio::test]
async fn max_tokens_hold_the_reply_and_shrink_near_the_end_of_the_window() {
    let plan = capabilities_core::budget::WindowPlan::new(32_768);

    let (request, full) = ask_with_a_32k_window(30_000).await;
    let request = request.expect("a prompt that fits is sent");
    assert!(!full);
    assert_eq!(request.max_tokens, Some(8_192), "the whole reply");

    // About 28k tokens at 3 bytes a token: past the input budget, inside
    // the hard limit.
    let (request, full) = ask_with_a_32k_window(84_000).await;
    let request = request.expect("a prompt that leaves a minimal answer is sent");
    assert!(!full);
    let prompt = request::post_hook_request_tokens(&request.messages, &request.tools);
    assert!(
        prompt > plan.usable_input && prompt <= plan.hard_input,
        "{prompt}"
    );
    let max_tokens = request.max_tokens.expect("always named") as usize;
    assert_eq!(max_tokens, 32_768 - prompt, "what the window has left");
    assert!((1_024..8_192).contains(&max_tokens), "{max_tokens}");

    // About 32k tokens: no room for a minimal answer.
    let (request, full) = ask_with_a_32k_window(96_000).await;
    assert!(request.is_none(), "never sent");
    assert!(full, "the turn ends context full");
}

/// One request with a question sized `fill` times the 32k window's refusal
/// limit (`hard_input`), to a model that counts `factor` times lulu's
/// estimate: whether it was sent, whether the run ended "context full", and
/// how many counts were asked for.
async fn ask_near_the_limit(fill: f64, factor: f64) -> (bool, bool, u32) {
    let plan = capabilities_core::budget::WindowPlan::new(32_768);
    let model = ScriptedModel::new(vec![])
        .with_context_window(32_768)
        .counting(factor);
    let requests = model.requests.clone();
    let counts = model.counts.clone();
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(4)
            .build()
            .expect("test agent has a model"),
    );
    // About 3 bytes a token.
    let bytes = (plan.hard_input as f64 * fill * 3.0) as usize;
    let (mut rx, handle) = agent.run_stream((), &"q".repeat(bytes), vec![]);
    let mut full = false;
    while let Some(event) = rx.recv().await {
        if let RunEvent::Error(error) = event {
            full |= error.to_string().contains("context full");
        }
    }
    let _ = handle.await;
    let sent = !requests.lock().unwrap().is_empty();
    (sent, full, counts.load(std::sync::atomic::Ordering::SeqCst))
}

/// Near the refusal limit the engine's own count decides: a request the
/// estimate puts over it that the engine counts under it is sent, and the
/// reverse is refused. Far from any threshold, no count is asked for.
#[tokio::test]
async fn near_the_limit_the_exact_count_decides() {
    let (sent, full, counts) = ask_near_the_limit(1.04, 0.9).await;
    assert!(sent && !full, "over by the estimate, under by the count");
    // Before and after the capabilities' edits, then again for the nudge
    // that follows the scripted model's empty turn.
    assert!(counts >= 2, "{counts}");

    let (sent, full, counts) = ask_near_the_limit(0.96, 1.1).await;
    assert!(!sent && full, "under by the estimate, over by the count");
    assert_eq!(counts, 1);

    let (sent, full, counts) = ask_near_the_limit(0.1, 1.1).await;
    assert!(sent && !full);
    assert_eq!(counts, 0, "no count far from a threshold");
}
