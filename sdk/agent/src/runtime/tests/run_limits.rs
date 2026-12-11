#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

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
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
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

/// A tool that returns `body` each time, and counts how often it ran.
fn fixed_tool(
    name: &'static str,
    read_only: bool,
    body: String,
    ran: Arc<std::sync::atomic::AtomicU32>,
) -> Tool<CapabilityContext> {
    let tool = Tool::from_def(
        ToolDef::new(name, "test tool", serde_json::json!({"type": "object"})),
        move |_deps: CapabilityContext, _args| {
            let (body, ran) = (body.clone(), ran.clone());
            Box::pin(async move {
                ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(body)
            })
        },
    );
    if read_only {
        tool.read_only()
    } else {
        tool
    }
}

/// An envelope that is over the redundant-result guard's size floor.
fn big_ok(summary: &str) -> String {
    serde_json::json!({
        "code": "ok",
        "summary": summary,
        "data": { "output": "line of output\n".repeat(60) },
    })
    .to_string()
}

/// A capability that allows every call, so a writable tool runs.
struct AllowEverything;
#[async_trait::async_trait]
impl Capability for AllowEverything {
    fn name(&self) -> &'static str {
        "allow-everything"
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

fn tool_results_of(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect()
}

/// A poll of a running job returns the same output twice with nothing changed
/// between (a `bash` line that only prints is no change): the second body is
/// replaced with a nudge that says nothing changed and, for a `bash` call, to
/// `wait` for it. The call ran, and a poll whose body differs is delivered
/// whole.
#[tokio::test]
async fn the_same_poll_returning_the_same_body_with_no_change_gets_the_nudge() {
    use std::sync::atomic::AtomicU32;
    let polled = Arc::new(AtomicU32::new(0));
    let poll = fixed_tool(
        "bash",
        false,
        big_ok("exit=0: still running"),
        polled.clone(),
    );
    let poll_call = r#"{"command":"sleep 1; tail -n 5 job.log"}"#;
    let model = ScriptedModel::new(vec![
        call_turn("c1", "bash", poll_call),
        call_turn("c2", "bash", poll_call),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(poll)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run(CapabilityContext::detached(), "poll", &[])
        .await
        .expect("the run ends");
    assert_eq!(result.output().map(String::as_str), Some("done"));
    assert_eq!(
        polled.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the nudge replaces a result; the call still runs"
    );
    let requests = requests.lock().unwrap();
    let results = tool_results_of(requests.last().expect("a last request"));
    let polls: Vec<&String> = results
        .iter()
        .filter(|body| body.contains("still running") || body.contains("unchanged result"))
        .collect();
    assert_eq!(polls.len(), 2, "{results:?}");
    assert!(polls[0].contains("still running"), "the first is whole");
    assert!(polls[1].contains("unchanged result"), "{}", polls[1]);
    assert!(
        polls[1].contains("call `wait` for it") && !polls[1].contains("job_wait"),
        "{}",
        polls[1]
    );
}

/// The same body after a change of the workspace is not "nothing changed": a
/// check that fails the same way after an edit keeps its result, its code
/// included, and says it is the same output as before the change.
#[tokio::test]
async fn the_same_failing_result_after_a_change_keeps_its_code_and_gets_a_note() {
    use std::sync::atomic::AtomicU32;
    let failing = serde_json::json!({
        "code": "error",
        "summary": "exit=101: test failed",
        "error": "exit 101",
        "data": { "exit": 101, "output": "test result: FAILED\n".repeat(60) },
    })
    .to_string();
    let check = fixed_tool("bash", false, failing, Arc::default());
    let edit = fixed_tool(
        "build",
        false,
        r#"{"code":"ok","summary":"BUILT"}"#.into(),
        Arc::new(AtomicU32::new(0)),
    );
    let check_call = r#"{"command":"cargo test"}"#;
    let model = ScriptedModel::new(vec![
        call_turn("c1", "bash", check_call),
        call_turn("c2", "build", "{}"),
        call_turn("c3", "bash", check_call),
        call_turn("c4", "build", "{}"),
        call_turn("c5", "bash", check_call),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(check)
            .tool(edit)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run(CapabilityContext::detached(), "fix it", &[])
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap();
    // The request after each check: its result is the last the model reads.
    for (request, first) in [(1, true), (3, false), (5, false)] {
        let results = tool_results_of(&requests[request]);
        let last = results
            .iter()
            .rev()
            .find(|body| body.contains("test result: FAILED"))
            .unwrap_or_else(|| panic!("the failure is whole in request {request}: {results:?}"));
        assert!(!results.iter().any(|body| body.contains("unchanged result")));
        let envelope: serde_json::Value = serde_json::from_str(last).expect("an envelope");
        assert_eq!(envelope["code"], "error", "{last}");
        assert_eq!(envelope["data"]["exit"], 101, "{last}");
        if first {
            assert!(envelope.get("note").is_none(), "{last}");
        } else {
            assert_eq!(envelope["note"], "same output as before your last change");
        }
    }
}

/// A body that differs from the call's last one is delivered whole.
#[tokio::test]
async fn a_poll_whose_body_changed_is_delivered_whole() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let n = Arc::new(AtomicU32::new(0));
    let counter = n.clone();
    let poll = Tool::from_def(
        ToolDef::new("poll", "test tool", serde_json::json!({"type": "object"})),
        move |_deps: CapabilityContext, _args| {
            let step = counter.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { Ok(big_ok(&format!("progress {step}"))) })
        },
    );
    let build = fixed_tool(
        "build",
        false,
        r#"{"code":"ok","summary":"BUILT"}"#.into(),
        Arc::default(),
    );
    let model = ScriptedModel::new(vec![
        call_turn("c1", "poll", "{}"),
        call_turn("c2", "build", "{}"),
        call_turn("c3", "poll", "{}"),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(poll)
            .tool(build)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run(CapabilityContext::detached(), "poll", &[])
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap();
    let results = tool_results_of(requests.last().expect("a last request"));
    assert!(results.iter().any(|body| body.contains("progress 0")));
    assert!(results.iter().any(|body| body.contains("progress 1")));
    assert!(!results.iter().any(|body| body.contains("unchanged result")));
}

/// A `bash` line that only prints runs after a read: the work ledger still
/// lists the read on the next request. A line that builds wipes it.
#[tokio::test]
async fn a_line_that_only_prints_does_not_wipe_the_work_ledger() {
    async fn ledger_after(command: &str) -> bool {
        let read = fixed_tool(
            "noop",
            true,
            r#"{"code":"ok","summary":"noop ran"}"#.into(),
            Arc::default(),
        );
        let bash = fixed_tool(
            "bash",
            false,
            r#"{"code":"ok","summary":"exit=0: ok"}"#.into(),
            Arc::default(),
        );
        let model = ScriptedModel::new(vec![
            call_turn("c1", "noop", "{}"),
            call_turn(
                "c2",
                "bash",
                &serde_json::json!({ "command": command }).to_string(),
            ),
            text_turn("done"),
        ]);
        let requests = model.requests.clone();
        let agent = Arc::new(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(model))
                .system_prompt("sys")
                .tool(read)
                .tool(bash)
                .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
                .build()
                .expect("test agent has a model"),
        );
        agent
            .run(CapabilityContext::detached(), "go", &[])
            .await
            .expect("the run ends");
        let requests = requests.lock().unwrap();
        let last = requests.last().expect("a last request");
        last.messages
            .iter()
            .map(Message::text_content)
            .any(|text| text.contains("noop -> noop ran"))
    }
    assert!(ledger_after("echo '== poll =='; sleep 5; tail -n 5 job.log").await);
    assert!(!ledger_after("cargo build").await);
}

/// The report the run writes when the model gives none lists the gates a long
/// audit ran, though thirty polls came after them: what only looked goes out of
/// the record before what ran.
#[tokio::test]
async fn the_written_report_keeps_the_gates_when_many_polls_follow() {
    let bash = fixed_tool(
        "bash",
        false,
        r#"{"code":"ok","summary":"exit=0: ok"}"#.into(),
        Arc::default(),
    );
    let mut turns = Vec::new();
    for gate in ["cargo clippy", "cargo deny check", "cargo test"] {
        turns.push(call_turn(
            &format!("g{}", turns.len()),
            "bash",
            &serde_json::json!({ "command": gate }).to_string(),
        ));
    }
    for poll in 0..30 {
        turns.push(call_turn(
            &format!("p{poll}"),
            "bash",
            &serde_json::json!({ "command": format!("sleep 1; tail -n {} job.log", poll + 1) })
                .to_string(),
        ));
    }
    // After the cap the model still calls instead of reporting.
    for held in 0..3 {
        turns.push(call_turn(
            &format!("h{held}"),
            "bash",
            r#"{"command":"ls"}"#,
        ));
    }
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(turns)))
            .system_prompt("sys")
            .tool(bash)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .max_iterations(33)
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run(CapabilityContext::detached(), "audit", &[])
        .await
        .expect("the run ends");
    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    let report = result
        .new_messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    for gate in ["cargo clippy", "cargo deny check", "cargo test"] {
        assert!(report.contains(gate), "{gate} is in the report: {report}");
    }
    assert!(report.contains("tail -n 30"), "the newest poll: {report}");
}

/// At the step limit the model is asked for a report with a message at the
/// end of the request and keeps its tools. A call it makes anyway is held
/// (answered, not run), it is asked again, and what it then writes is the
/// turn's last message.
#[tokio::test]
async fn at_the_step_limit_the_model_reports_and_a_call_it_still_makes_is_held() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let ran = Arc::new(AtomicU32::new(0));
    let noop = fixed_tool(
        "noop",
        true,
        r#"{"code":"ok","summary":"noop ran"}"#.into(),
        ran.clone(),
    );
    let model = ScriptedModel::new(vec![
        call_turn("c1", "noop", "{}"),
        call_turn("c2", "noop", r#"{"again":true}"#),
        text_turn("\n\nFound: noop ran. Left: nothing.\n\n"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(1)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("the run ends");

    assert_eq!(ran.load(Ordering::SeqCst), 1, "the held call did not run");
    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(ending.promised, "1");
    let last = result.new_messages.last().expect("the report");
    assert_eq!(
        last.text_content().trim(),
        "Found: noop ran. Left: nothing."
    );

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(
        requests[1].tools.iter().any(|tool| tool.name == "noop"),
        "the schemas stay, so the start of the request does"
    );
    let told = requests[1]
        .messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    assert!(
        told.starts_with(
            "<lulu_notice kind=\"final_report\">\nYou have used all 1 steps of this turn"
        ),
        "{told}"
    );
    assert!(
        tool_results_of(&requests[2])
            .iter()
            .any(|body| body.contains("step limit reached, report now")),
        "the held call is answered"
    );
}

/// The calls and results of a request, as ids.
fn call_and_result_ids(request: &CompletionRequest) -> (Vec<String>, Vec<String>) {
    let parts = request.messages.iter().flat_map(|message| &message.parts);
    let calls = parts
        .clone()
        .filter_map(|part| match part {
            Part::ToolCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    let results = parts
        .filter_map(|part| match part {
            Part::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    (calls, results)
}

/// A step-limit run with a `noop` tool whose second request (the report's)
/// is `report`, then the `rest`.
async fn report_run(
    report: Vec<StreamEvent>,
    rest: Vec<Vec<StreamEvent>>,
    silent: bool,
) -> (AgentResult<String>, Vec<CompletionRequest>) {
    use std::sync::atomic::AtomicU32;
    let noop = fixed_tool(
        "noop",
        true,
        r#"{"code":"ok","summary":"noop ran"}"#.into(),
        Arc::new(AtomicU32::new(0)),
    );
    let mut turns = vec![call_turn("c1", "noop", "{}"), report];
    turns.extend(rest);
    let mut model = ScriptedModel::new(turns);
    if silent {
        model = model
            .with_stream_watchdog(model::StreamWatchdog {
                silence_secs: Some(5),
                hard_limit_secs: None,
            })
            .silent_after(1);
    }
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(1)
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run(CapabilityContext::detached(), "go", &[])
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap().clone();
    (result, requests)
}

/// The report is cut at the length limit while a second call is half written:
/// the whole call is held and answered as any call after the report was
/// asked for, and the half-written one is not sent back (with arguments it
/// never finished).
#[tokio::test]
async fn a_report_cut_in_a_call_holds_the_whole_calls_and_drops_the_half_written_one() {
    let mut report = vec![
        StreamEvent::ToolCallStart {
            id: "c2".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c2".into(),
            fragment: "{}".into(),
        },
        StreamEvent::ToolCallEnd { id: "c2".into() },
        StreamEvent::ToolCallStart {
            id: "c3".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c3".into(),
            fragment: r#"{"again": ""#.into(),
        },
    ];
    report.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    });
    let (result, requests) = report_run(
        report,
        vec![text_turn("Found: noop ran. Left: nothing.")],
        false,
    )
    .await;

    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(requests.len(), 3, "the report is asked for again");
    let (calls, results) = call_and_result_ids(&requests[2]);
    assert_eq!(
        calls,
        ["c1", "c2"],
        "the half-written call is not sent back"
    );
    assert_eq!(results, ["c1", "c2"]);
    assert!(
        tool_results_of(&requests[2])
            .iter()
            .any(|body| body.contains("step limit reached, report now")),
        "the whole call is held"
    );
    assert_eq!(
        result.new_messages.last().unwrap().text_content().trim(),
        "Found: noop ran. Left: nothing."
    );
}

/// A report cut at the length limit with a half-written call and nothing
/// whole: no call is recorded, and the turn ends on the run's own summary
/// (the half report is not the report).
#[tokio::test]
async fn a_report_cut_with_no_whole_call_ends_on_the_written_summary() {
    let report = vec![
        StreamEvent::TextDelta("Found so far: ".into()),
        StreamEvent::ToolCallStart {
            id: "c2".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c2".into(),
            fragment: r#"{"again": ""#.into(),
        },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let (result, requests) = report_run(report, Vec::new(), false).await;

    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(requests.len(), 2, "no further request");
    let ids: Vec<String> = result
        .new_messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, ["c1"], "the cut call is not in the conversation");
    let last = result.new_messages.last().expect("a last message");
    assert!(
        last.text_content().contains("gave no report"),
        "the run's own summary closes the turn: {}",
        last.text_content()
    );
}

/// A report whose stream goes silent partway is cut by the watchdog; the
/// words that arrived are not taken for the report.
#[tokio::test(start_paused = true)]
async fn a_report_cut_by_silence_is_not_taken_as_the_report() {
    let report = vec![StreamEvent::TextDelta("Found: the first half of".into())];
    let (result, requests) = report_run(report, Vec::new(), true).await;

    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(requests.len(), 2);
    let last = result.new_messages.last().expect("a last message");
    assert!(
        last.text_content().contains("gave no report"),
        "{}",
        last.text_content()
    );
}
