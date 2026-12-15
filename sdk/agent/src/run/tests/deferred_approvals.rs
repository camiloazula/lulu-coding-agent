//! Approvals as data: a run with nobody to ask ends on the tool calls that
//! need a decision, and a second run resumes them with the caller's
//! decisions. Every test goes through the real permission capability with no
//! interactive `ApprovalProvider` installed; the context's default channel
//! defers.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use capabilities_core::ToolGates;
use capability_permission::{Mode, PermissionCapability};
use model::{CallDecision, DeferredCall, ResumeDecision};

type Calls = Arc<HookMutex<Vec<serde_json::Value>>>;

fn session_ctx(id: &str) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from(id);
    ctx
}

/// [`session_ctx`] with the session switched to `bypass`.
fn bypass_ctx(id: &str) -> CapabilityContext {
    let ctx = session_ctx(id);
    set_session_mode(&ctx, Mode::Bypass);
    ctx
}

/// A tool that records the arguments of every invocation.
fn recording(name: &str, calls: &Calls, read_only: bool) -> Tool<CapabilityContext> {
    let calls = calls.clone();
    let tool = Tool::from_def(
        ToolDef::new(
            name,
            "records its arguments",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |_ctx: CapabilityContext, args: serde_json::Value| {
            let calls = calls.clone();
            async move {
                calls.lock().expect("calls lock").push(args);
                Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
            }
        },
    );
    if read_only {
        tool.read_only()
    } else {
        tool
    }
}

/// An agent with a writable `save_note`, a read-only `peek`, and the real
/// permission capability. Built fresh for each run, so nothing but the
/// history carries from the first run to the second.
fn agent_with(
    model: ScriptedModel,
    saved: &Calls,
    peeked: &Calls,
) -> Arc<Runner<CapabilityContext, String>> {
    agent_with_gate(model, saved, peeked, None)
}

/// [`agent_with`] plus an optional extra gate capability, registered before
/// the permission capability.
fn agent_with_gate(
    model: ScriptedModel,
    saved: &Calls,
    peeked: &Calls,
    gate: Option<Arc<dyn Capability>>,
) -> Arc<Runner<CapabilityContext, String>> {
    let mut capabilities: Vec<Arc<dyn Capability>> = gate.into_iter().collect();
    capabilities.push(Arc::new(PermissionCapability::default()));
    Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording("save_note", saved, false))
            .tool(recording("peek", peeked, true))
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    )
}

/// One assistant turn issuing several tool calls.
fn calls_turn(calls: &[(&str, &str, &str)]) -> Vec<StreamEvent> {
    let mut frames = Vec::new();
    for (id, name, args) in calls {
        frames.extend([
            StreamEvent::ToolCallStart {
                id: (*id).into(),
                name: (*name).into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: (*id).into(),
                fragment: (*args).into(),
            },
            StreamEvent::ToolCallEnd { id: (*id).into() },
        ]);
    }
    frames.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    frames
}

fn roles(messages: &[Message]) -> Vec<Role> {
    messages.iter().map(|m| m.role.clone()).collect()
}

fn result_ids(message: &Message) -> Vec<&str> {
    message
        .parts
        .iter()
        .map(|part| match part {
            Part::ToolResult { call_id, .. } => call_id.as_str(),
            other => panic!("expected only tool results, got {other:?}"),
        })
        .collect()
}

fn result_body<'a>(message: &'a Message, id: &str) -> &'a str {
    message
        .parts
        .iter()
        .find_map(|part| match part {
            Part::ToolResult { call_id, content } if call_id == id => Some(content.as_ref()),
            _ => None,
        })
        .expect("a result for the call")
}

fn decide(call_id: &str, decision: ResumeDecision) -> CallDecision {
    CallDecision {
        call_id: call_id.into(),
        decision,
    }
}

fn deferred_ids(result: &RunResult<String>) -> Vec<&str> {
    result
        .deferred()
        .iter()
        .map(|call| call.call_id.as_str())
        .collect()
}

/// The calls a deferred run lists are exactly the calls its history leaves
/// unanswered: the ones the next resume has to answer.
fn assert_deferred_are_pending(result: &RunResult<String>) {
    let pending: Vec<String> = api::resume::pending_calls(&result.messages)
        .into_iter()
        .map(|call| call.id)
        .collect();
    assert_eq!(deferred_ids(result), pending);
}

/// Run one: a writable call with nobody to ask ends the run deferred.
async fn deferred_save(saved: &Calls, peeked: &Calls, prefix: &[Message]) -> RunResult<String> {
    let model = ScriptedModel::new(vec![call_turn("c1", "save_note", r#"{"path":"a"}"#)]);
    agent_with(model, saved, peeked)
        .run_request(
            session_ctx("s-1"),
            RunRequest::prompt("save it").history(prefix),
        )
        .await
        .expect("a deferred run is not an error")
}

/// An approval round trip with no
/// `ApprovalProvider` installed, purely through two runs.
#[tokio::test]
async fn an_approval_round_trips_through_two_runs_with_no_provider() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let prefix = vec![Message::user("earlier"), Message::assistant_text("reply")];

    let first = deferred_save(&saved, &peeked, &prefix).await;

    assert_eq!(
        first.end,
        RunEnd::Deferred(vec![DeferredCall {
            call_id: "c1".into(),
            tool_name: "save_note".into(),
            args: serde_json::json!({"path": "a"}),
            risks: Vec::new(),
        }])
    );
    assert!(first.output().is_none());
    assert!(
        saved.lock().unwrap().is_empty(),
        "a deferred call must not run"
    );
    assert_eq!(roles(&first.new_messages), [Role::User, Role::Assistant]);
    assert_messages_byte_identical(&first.messages[..prefix.len()], &prefix);

    // Run two: a fresh agent, the first run's messages, and the decision.
    let model = ScriptedModel::new(vec![text_turn("done")]);
    let requests = model.requests.clone();
    let second = agent_with(model, &saved, &peeked)
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![decide(
                "c1",
                ResumeDecision::ApproveWith {
                    args: serde_json::json!({"path": "b"}),
                },
            )])
            .history(&first.messages),
        )
        .await
        .expect("the resume succeeds");

    assert_eq!(second.end, RunEnd::Output("done".to_string()));
    assert_eq!(
        *saved.lock().unwrap(),
        [serde_json::json!({"path": "b"})],
        "the call runs once, with the edited arguments"
    );
    // The resumed run appends the result under the original call id, then
    // the answer; the first run's messages are left exactly as they were.
    assert_eq!(roles(&second.new_messages), [Role::User, Role::Assistant]);
    assert_eq!(result_ids(&second.new_messages[0]), ["c1"]);
    assert_messages_byte_identical(&second.messages[..first.messages.len()], &first.messages);
    assert_eq!(
        second.messages.len(),
        first.messages.len() + second.new_messages.len()
    );
    // The model saw the call answered before it spoke again.
    let seen = requests.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let last = seen[0].messages.last().expect("a request message");
    assert_eq!(result_ids(last), ["c1"]);
    // The resumed run is its own run in the same conversation.
    let first_run = first.new_messages[0].run_id.clone();
    for message in &second.new_messages {
        assert_eq!(message.conversation_id.as_deref(), Some("s-1"));
        assert!(message.run_id.is_some());
        assert_ne!(message.run_id, first_run);
    }
}

#[tokio::test]
async fn a_deny_decision_reaches_the_model_as_the_refusal() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let model = ScriptedModel::new(vec![text_turn("understood")]);
    let second = agent_with(model, &saved, &peeked)
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![decide(
                "c1",
                ResumeDecision::Deny {
                    reason: "not that file".into(),
                },
            )])
            .history(&first.messages),
        )
        .await
        .expect("the resume succeeds");

    assert!(
        saved.lock().unwrap().is_empty(),
        "a denied call must not run"
    );
    let body = result_body(&second.new_messages[0], "c1");
    assert!(body.contains("denied: not that file"), "{body}");
    assert_eq!(second.end, RunEnd::Output("understood".to_string()));
}

#[tokio::test]
async fn a_batch_stops_at_its_first_deferred_call_and_resumes_the_rest() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let model = ScriptedModel::new(vec![calls_turn(&[
        ("c1", "peek", r#"{"n":1}"#),
        ("c2", "save_note", r#"{"path":"a"}"#),
        ("c3", "peek", r#"{"n":3}"#),
        ("c4", "save_note", r#"{"path":"z"}"#),
        ("c5", "peek", "{not json"),
    ])]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let (first, events) = reading_events(
        agent_with(model, &saved, &peeked).run_request(
            session_ctx("s-1"),
            RunRequest::prompt("go").events(events_tx),
        ),
        &mut events_rx,
    )
    .await;
    let first = first.expect("a deferred run is not an error");

    // c1 ran; c2 deferred and nothing after it ran. c3 and c4 are listed
    // with c2: every unanswered call is, whatever a gate would say of it.
    // c5's arguments do not parse, so it is answered with the parse error
    // now: a resume could not carry them.
    assert_eq!(*peeked.lock().unwrap(), [serde_json::json!({"n": 1})]);
    assert!(saved.lock().unwrap().is_empty());
    assert_eq!(deferred_ids(&first), ["c2", "c3", "c4"]);
    assert_deferred_are_pending(&first);
    assert_eq!(
        roles(&first.new_messages),
        [Role::User, Role::Assistant, Role::User]
    );
    assert_eq!(result_ids(&first.new_messages[2]), ["c1", "c5"]);
    assert!(result_body(&first.new_messages[2], "c5").contains("invalid tool arguments"));

    // The event stream ends with the deferral; c2 got a `ToolStart` (it is
    // emitted before the gate) but no `ToolEnd`.
    let ended: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ToolEnd { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ended, ["c1", "c5"]);
    assert!(events.iter().any(|event| matches!(
        event,
        RunEvent::Deferred(calls) if calls.len() == 3
    )));

    let model = ScriptedModel::new(vec![text_turn("done")]);
    let second = agent_with(model, &saved, &peeked)
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![
                decide("c2", ResumeDecision::Approve),
                decide(
                    "c4",
                    ResumeDecision::Deny {
                        reason: "no".into(),
                    },
                ),
            ])
            .history(&first.messages),
        )
        .await
        .expect("the resume succeeds");

    assert_eq!(*saved.lock().unwrap(), [serde_json::json!({"path": "a"})]);
    assert_eq!(
        *peeked.lock().unwrap(),
        [serde_json::json!({"n": 1}), serde_json::json!({"n": 3})]
    );
    // The rest of the batch is answered in one new message, in call order.
    assert_eq!(result_ids(&second.new_messages[0]), ["c2", "c3", "c4"]);
    assert_eq!(second.end, RunEnd::Output("done".to_string()));
}

#[tokio::test]
async fn a_resume_without_a_decision_defers_again_without_asking_the_model() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let model = ScriptedModel::new(vec![text_turn("never sent")]);
    let model_calls = model.calls.clone();
    let second = agent_with(model, &saved, &peeked)
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(Vec::new()).history(&first.messages),
        )
        .await
        .expect("the resume succeeds");

    assert_eq!(second.deferred(), first.deferred());
    assert!(second.new_messages.is_empty());
    assert_eq!(model_calls.load(HookOrdering::SeqCst), 0);
    assert!(saved.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_deny_decision_holds_even_in_bypass_mode() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let model = ScriptedModel::new(vec![text_turn("ok")]);
    let second = agent_with(model, &saved, &peeked)
        .run_request(
            bypass_ctx("s-1"),
            RunRequest::resume(vec![decide(
                "c1",
                ResumeDecision::Deny {
                    reason: "the user said no".into(),
                },
            )])
            .history(&first.messages),
        )
        .await;

    let second = second.expect("the resume succeeds");
    assert!(saved.lock().unwrap().is_empty());
    assert!(result_body(&second.new_messages[0], "c1").contains("the user said no"));
}

#[tokio::test]
async fn an_invalid_resume_fails_before_anything_runs() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let model = ScriptedModel::new(Vec::new());
    let model_calls = model.calls.clone();
    let agent = agent_with(model, &saved, &peeked);

    let unknown = agent
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![decide("c9", ResumeDecision::Approve)])
                .history(&first.messages),
        )
        .await;
    assert!(matches!(unknown, Err(RunError::Resume(_))));

    let finished = [Message::user("hi"), Message::assistant_text("hello")];
    let nothing_pending = agent
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![decide("c1", ResumeDecision::Approve)]).history(&finished),
        )
        .await;
    assert!(matches!(nothing_pending, Err(RunError::Resume(_))));

    assert_eq!(model_calls.load(HookOrdering::SeqCst), 0);
    assert!(saved.lock().unwrap().is_empty());
}

/// Run one for the tests below: two writable calls, so both are pending.
async fn two_deferred_saves(saved: &Calls, peeked: &Calls) -> RunResult<String> {
    let model = ScriptedModel::new(vec![calls_turn(&[
        ("c2", "save_note", r#"{"path":"a"}"#),
        ("c4", "save_note", r#"{"path":"z"}"#),
    ])]);
    let first = agent_with(model, saved, peeked)
        .run_request(session_ctx("s-1"), RunRequest::prompt("go"))
        .await
        .expect("a deferred run is not an error");
    assert_eq!(deferred_ids(&first), ["c2", "c4"]);
    assert_deferred_are_pending(&first);
    first
}

/// A deny for a call behind a deferred one is settled at once: the call is
/// answered with the refusal and is no longer pending, so a later resume in
/// a more permissive mode can never run it.
#[tokio::test]
async fn a_deny_behind_a_deferred_call_is_answered_and_never_runs_later() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = two_deferred_saves(&saved, &peeked).await;

    let model = ScriptedModel::new(vec![text_turn("never sent")]);
    let second = agent_with(model, &saved, &peeked)
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![decide(
                "c4",
                ResumeDecision::Deny {
                    reason: "not that one".into(),
                },
            )])
            .history(&first.messages),
        )
        .await
        .expect("the resume succeeds");

    assert_eq!(deferred_ids(&second), ["c2"]);
    assert_deferred_are_pending(&second);
    assert_eq!(roles(&second.new_messages), [Role::User]);
    assert_eq!(result_ids(&second.new_messages[0]), ["c4"]);
    assert_eq!(
        result_body(&second.new_messages[0], "c4"),
        r#"{"code":"error","error":"denied: not that one"}"#
    );
    assert!(saved.lock().unwrap().is_empty());

    // Third run, in bypass mode: only c2 is still pending, so only c2 runs.
    let model = ScriptedModel::new(vec![text_turn("done")]);
    let third = agent_with(model, &saved, &peeked)
        .run_request(
            bypass_ctx("s-1"),
            RunRequest::resume(vec![decide("c2", ResumeDecision::Approve)])
                .history(&second.messages),
        )
        .await
        .expect("the resume succeeds");

    assert_eq!(third.end, RunEnd::Output("done".to_string()));
    assert_eq!(
        *saved.lock().unwrap(),
        [serde_json::json!({"path": "a"})],
        "the denied call must never run"
    );
    assert_eq!(result_ids(&third.new_messages[0]), ["c2"]);
}

/// An approval behind a deferred call does not jump the queue: the call
/// stays listed, with nothing run, until the call before it is answered.
#[tokio::test]
async fn an_approval_behind_a_deferred_call_waits_and_stays_listed() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = two_deferred_saves(&saved, &peeked).await;

    let model = ScriptedModel::new(vec![text_turn("never sent")]);
    let second = agent_with(model, &saved, &peeked)
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![decide("c4", ResumeDecision::Approve)])
                .history(&first.messages),
        )
        .await
        .expect("the resume succeeds");

    assert_eq!(deferred_ids(&second), ["c2", "c4"]);
    assert_deferred_are_pending(&second);
    assert!(second.new_messages.is_empty());
    assert!(saved.lock().unwrap().is_empty());
}

/// A risky shell line nobody can be asked about ends the run deferred with
/// the guard's findings on the call, as an inline question would show them;
/// the call listed behind it carries none, since no gate has seen it.
#[tokio::test]
async fn a_deferred_risky_line_lists_its_findings_and_the_call_behind_it_none() {
    let (ran, peeked) = (Calls::default(), Calls::default());
    let model = ScriptedModel::new(vec![calls_turn(&[
        ("c1", "bash", r#"{"command":"rm -rf ~"}"#),
        ("c2", "bash", r#"{"command":"rm -rf ~/.ssh"}"#),
    ])]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording("bash", &ran, false))
            .tool(recording("peek", &peeked, true))
            .capabilities(vec![Arc::new(PermissionCapability::default())])
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request(session_ctx("s-1"), RunRequest::prompt("clean up"))
        .await
        .expect("a deferred run is not an error");

    let [first, behind] = result.deferred() else {
        panic!("both calls are listed: {:?}", result.deferred());
    };
    assert_eq!(first.call_id, "c1");
    assert_eq!(first.risks.len(), 1, "{:?}", first.risks);
    assert_eq!(first.risks[0].rule, "delete");
    assert_eq!(first.risks[0].target.as_deref(), Some("~"));
    assert_eq!(behind.call_id, "c2");
    assert!(
        behind.risks.is_empty(),
        "no gate saw it: {:?}",
        behind.risks
    );
    assert!(ran.lock().unwrap().is_empty(), "nothing ran");
    assert_deferred_are_pending(&result);
}

/// The handler that runs a decided call sees the decision too, so a tool
/// that asks its own approval (a skill's trust check) can honour it.
#[tokio::test]
async fn the_handler_of_a_decided_call_sees_the_decision() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let seen: Arc<HookMutex<Vec<Option<ResumeDecision>>>> = Arc::default();
    let handler_seen = seen.clone();
    let tool = Tool::from_def(
        ToolDef::new(
            "save_note",
            "records the decision it runs under",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |ctx: CapabilityContext, _args: serde_json::Value| {
            let seen = handler_seen.clone();
            async move {
                seen.lock().expect("seen lock").push(ctx.call.decision);
                Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
            }
        },
    );
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![text_turn("done")])))
            .system_prompt("sys")
            .tool(tool)
            .capabilities(vec![Arc::new(PermissionCapability::default())])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(
            session_ctx("s-1"),
            RunRequest::resume(vec![decide("c1", ResumeDecision::Approve)])
                .history(&first.messages),
        )
        .await
        .expect("the resume succeeds");

    assert_eq!(*seen.lock().unwrap(), [Some(ResumeDecision::Approve)]);
}

type SeenArgs = Arc<HookMutex<Vec<(String, serde_json::Value)>>>;

/// A pure gate that records the arguments each call shows it, by call id.
struct ArgsSeenGate(SeenArgs);

impl Capability for ArgsSeenGate {
    fn name(&self) -> &'static str {
        "args-seen"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for ArgsSeenGate {
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        args: &mut serde_json::Value,
    ) -> ToolGate {
        self.0
            .lock()
            .expect("seen lock")
            .push((ctx.call.id.to_string(), args.clone()));
        ToolGate::Proceed
    }
}

#[tokio::test]
async fn a_pure_gate_sees_the_edited_arguments_of_an_approve_with() {
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = two_deferred_saves(&saved, &peeked).await;

    let seen = SeenArgs::default();
    let model = ScriptedModel::new(vec![text_turn("done")]);
    let second = agent_with_gate(
        model,
        &saved,
        &peeked,
        Some(Arc::new(ArgsSeenGate(seen.clone()))),
    )
    .run_request(
        session_ctx("s-1"),
        RunRequest::resume(vec![
            decide("c2", ResumeDecision::Approve),
            decide(
                "c4",
                ResumeDecision::ApproveWith {
                    args: serde_json::json!({"path": "edited"}),
                },
            ),
        ])
        .history(&first.messages),
    )
    .await
    .expect("the resume succeeds");

    assert_eq!(second.end, RunEnd::Output("done".to_string()));
    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("c2".to_string(), serde_json::json!({"path": "a"})),
            ("c4".to_string(), serde_json::json!({"path": "edited"})),
        ]
    );
    assert_eq!(
        *saved.lock().unwrap(),
        [
            serde_json::json!({"path": "a"}),
            serde_json::json!({"path": "edited"}),
        ]
    );
}
