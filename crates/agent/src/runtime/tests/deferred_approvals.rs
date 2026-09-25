//! Approvals as data: a run with nobody to ask ends on the tool calls that
//! need a decision, and a second run resumes them with the caller's
//! decisions. Every test goes through the real permission capability with no
//! interactive `ApprovalProvider` installed; the context's default channel
//! defers.

use super::*;
use capability_permission::{set_mode, Mode, PermissionCapability};
use model::{CallDecision, Decision, DeferredCall};

/// The permission mode is process-global; every test here holds this lock
/// and starts from `Default`, so a test that switches modes cannot leak into
/// another.
static MODE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

type Calls = Arc<HookMutex<Vec<serde_json::Value>>>;

fn session_ctx(id: &str) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session_id = Arc::from(id);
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
) -> Arc<Agent<CapabilityContext, String>> {
    Arc::new(
        Agent::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(recording("save_note", saved, false))
            .tool(recording("peek", peeked, true))
            .capabilities(vec![Arc::new(PermissionCapability)])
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

fn decide(call_id: &str, decision: Decision) -> CallDecision {
    CallDecision {
        call_id: call_id.into(),
        decision,
    }
}

/// Run one: a writable call with nobody to ask ends the run deferred.
async fn deferred_save(saved: &Calls, peeked: &Calls, prefix: &[Message]) -> AgentResult<String> {
    let model = ScriptedModel::new(vec![call_turn("c1", "save_note", r#"{"path":"a"}"#)]);
    agent_with(model, saved, peeked)
        .run(session_ctx("s-1"), "save it", prefix)
        .await
        .expect("a deferred run is not an error")
}

/// Roadmap PR 7's acceptance test: an approval round trip with no
/// `ApprovalProvider` installed, purely through two runs.
#[tokio::test]
async fn an_approval_round_trips_through_two_runs_with_no_provider() {
    let _mode = MODE_LOCK.lock().await;
    set_mode(Mode::Default);
    let (saved, peeked) = (Calls::default(), Calls::default());
    let prefix = vec![Message::user("earlier"), Message::assistant_text("reply")];

    let first = deferred_save(&saved, &peeked, &prefix).await;

    assert_eq!(
        first.end,
        RunEnd::Deferred(vec![DeferredCall {
            call_id: "c1".into(),
            tool_name: "save_note".into(),
            args: serde_json::json!({"path": "a"}),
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
        .resume(
            session_ctx("s-1"),
            vec![decide(
                "c1",
                Decision::ApproveWith {
                    args: serde_json::json!({"path": "b"}),
                },
            )],
            &first.messages,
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
    let _mode = MODE_LOCK.lock().await;
    set_mode(Mode::Default);
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let model = ScriptedModel::new(vec![text_turn("understood")]);
    let second = agent_with(model, &saved, &peeked)
        .resume(
            session_ctx("s-1"),
            vec![decide(
                "c1",
                Decision::Deny {
                    reason: "not that file".into(),
                },
            )],
            &first.messages,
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
    let _mode = MODE_LOCK.lock().await;
    set_mode(Mode::Default);
    let (saved, peeked) = (Calls::default(), Calls::default());
    let model = ScriptedModel::new(vec![calls_turn(&[
        ("c1", "peek", r#"{"n":1}"#),
        ("c2", "save_note", r#"{"path":"a"}"#),
        ("c3", "peek", r#"{"n":3}"#),
        ("c4", "save_note", r#"{"path":"z"}"#),
        ("c5", "peek", "{not json"),
    ])]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let first = agent_with(model, &saved, &peeked)
        .run_with_events(session_ctx("s-1"), "go", &[], Some(events_tx))
        .await
        .expect("a deferred run is not an error");

    // c1 ran; c2 deferred and nothing after it ran. c4 needs a decision too
    // and is collected in the same round; c3 would be allowed, so it simply
    // waits for the resume. c5's arguments do not parse, so it is answered
    // with the parse error now: a resume could not carry them.
    assert_eq!(*peeked.lock().unwrap(), [serde_json::json!({"n": 1})]);
    assert!(saved.lock().unwrap().is_empty());
    let deferred: Vec<&str> = first
        .deferred()
        .iter()
        .map(|c| c.call_id.as_str())
        .collect();
    assert_eq!(deferred, ["c2", "c4"]);
    assert_eq!(
        roles(&first.new_messages),
        [Role::User, Role::Assistant, Role::User]
    );
    assert_eq!(result_ids(&first.new_messages[2]), ["c1", "c5"]);
    assert!(result_body(&first.new_messages[2], "c5").contains("invalid tool arguments"));

    // The event stream ends with the deferral; c2 got a `ToolStart` (it is
    // emitted before the gate) but no `ToolEnd`.
    let mut events = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        events.push(event);
    }
    let ended: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolEnd { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ended, ["c1", "c5"]);
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Deferred(calls) if calls.len() == 2
    )));

    let model = ScriptedModel::new(vec![text_turn("done")]);
    let second = agent_with(model, &saved, &peeked)
        .resume(
            session_ctx("s-1"),
            vec![
                decide("c2", Decision::Approve),
                decide(
                    "c4",
                    Decision::Deny {
                        reason: "no".into(),
                    },
                ),
            ],
            &first.messages,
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
    let _mode = MODE_LOCK.lock().await;
    set_mode(Mode::Default);
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let model = ScriptedModel::new(vec![text_turn("never sent")]);
    let model_calls = model.calls.clone();
    let second = agent_with(model, &saved, &peeked)
        .resume(session_ctx("s-1"), Vec::new(), &first.messages)
        .await
        .expect("the resume succeeds");

    assert_eq!(second.deferred(), first.deferred());
    assert!(second.new_messages.is_empty());
    assert_eq!(model_calls.load(HookOrdering::SeqCst), 0);
    assert!(saved.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_deny_decision_holds_even_in_bypass_mode() {
    let _mode = MODE_LOCK.lock().await;
    set_mode(Mode::Default);
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    set_mode(Mode::Bypass);
    let model = ScriptedModel::new(vec![text_turn("ok")]);
    let second = agent_with(model, &saved, &peeked)
        .resume(
            session_ctx("s-1"),
            vec![decide(
                "c1",
                Decision::Deny {
                    reason: "the user said no".into(),
                },
            )],
            &first.messages,
        )
        .await;
    set_mode(Mode::Default);

    let second = second.expect("the resume succeeds");
    assert!(saved.lock().unwrap().is_empty());
    assert!(result_body(&second.new_messages[0], "c1").contains("the user said no"));
}

#[tokio::test]
async fn an_invalid_resume_fails_before_anything_runs() {
    let _mode = MODE_LOCK.lock().await;
    set_mode(Mode::Default);
    let (saved, peeked) = (Calls::default(), Calls::default());
    let first = deferred_save(&saved, &peeked, &[]).await;

    let model = ScriptedModel::new(Vec::new());
    let model_calls = model.calls.clone();
    let agent = agent_with(model, &saved, &peeked);

    let unknown = agent
        .resume(
            session_ctx("s-1"),
            vec![decide("c9", Decision::Approve)],
            &first.messages,
        )
        .await;
    assert!(matches!(unknown, Err(AgentError::Resume(_))));

    let finished = [Message::user("hi"), Message::assistant_text("hello")];
    let nothing_pending = agent
        .resume(
            session_ctx("s-1"),
            vec![decide("c1", Decision::Approve)],
            &finished,
        )
        .await;
    assert!(matches!(nothing_pending, Err(AgentError::Resume(_))));

    assert_eq!(model_calls.load(HookOrdering::SeqCst), 0);
    assert!(saved.lock().unwrap().is_empty());
}
