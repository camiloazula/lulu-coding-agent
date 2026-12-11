//! Live settings through the running agent: `SetSessionSetting` reaches a
//! turn in flight, leaves a waiting prompt alone, keeps two sessions apart,
//! and is gone after that session's boundary, which leaves the others
//! alone. Every test runs the real permission capability behind the real op
//! loop.

use model::ProviderName;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use capability_permission::PermissionCapability;
use model::{StopReason, StreamEvent, ToolDef, Usage};
use tokio::sync::{mpsc, Notify};

use super::*;

/// The reasoning effort each request carried, in order.
pub(super) type SeenEfforts = Arc<Mutex<Vec<Option<model::Reasoning>>>>;

/// Every request the model was sent, in order.
pub(super) type SeenRequests = Arc<Mutex<Vec<model::CompletionRequest>>>;

/// A model that replays one scripted turn per request and records the
/// effort each request carried, and the request.
pub(super) struct ScriptedTurns {
    pub(super) turns: Mutex<VecDeque<Vec<StreamEvent>>>,
    pub(super) efforts: SeenEfforts,
    pub(super) requests: SeenRequests,
}

#[async_trait::async_trait]
impl model::Model for ScriptedTurns {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "scripted-turns"
    }

    /// An engine with a recorded off switch, so `thinking off` is honoured.
    fn engine_profile(&self) -> model::EngineProfile {
        model::EngineProfile {
            thinking: model::ThinkingControl {
                off: model::Fact::Documented(true),
                toggle: model::Fact::Documented(true),
                ..model::ThinkingControl::UNKNOWN
            },
            ..model::EngineProfile::UNKNOWN
        }
    }

    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(128_000, model::LimitSource::Engine)
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused",
            false,
        ))
    }

    fn stream(&self, req: model::CompletionRequest) -> model::BoxStream {
        self.efforts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(req.reasoning.clone());
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(req);
        let frames = self
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .unwrap_or_else(|| text("out of script"));
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

pub(super) fn write_call(id: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: "save".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: "{}".into(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

pub(super) fn bash_call(id: &str, command: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: "bash".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: serde_json::json!({ "command": command }).to_string(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

pub(super) fn text(answer: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(answer.into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ]
}

/// The writable `save` tool: counts its runs, and holds the first run until
/// `release` is notified when one is given.
struct SaveTool {
    runs: Arc<AtomicUsize>,
    release: Option<Arc<Notify>>,
}

/// What [`start`] and [`start_in`] return: the op sender, the event
/// receiver, the task, and the count of `save` runs.
pub(super) type Started = (
    mpsc::Sender<AgentOp>,
    mpsc::Receiver<AgentEvent>,
    AgentTask,
    Arc<AtomicUsize>,
);

/// A started agent whose model plays `turns`, with the `save` tool and the
/// real permission capability at the `manual` mode.
pub(super) fn start(turns: Vec<Vec<StreamEvent>>, release: Option<Arc<Notify>>) -> Started {
    start_in("manual", turns, release)
}

/// [`start`], with `default_mode` as the configured default.
fn start_in(
    default_mode: &str,
    turns: Vec<Vec<StreamEvent>>,
    release: Option<Arc<Notify>>,
) -> Started {
    start_recording(default_mode, turns, release).0
}

/// [`start_in`], also returning the effort each model request carries. The
/// agent's model is an `OpenAI` one at the default effort (`low`).
fn start_recording(
    default_mode: &str,
    turns: Vec<Vec<StreamEvent>>,
    release: Option<Arc<Notify>>,
) -> (Started, SeenEfforts) {
    let (started, efforts, _) = start_with(default_mode, turns, release, None);
    (started, efforts)
}

/// [`start_recording`], also returning every request the model is sent, in
/// `workspace` with its memory capability when one is given.
pub(super) fn start_with(
    default_mode: &str,
    turns: Vec<Vec<StreamEvent>>,
    release: Option<Arc<Notify>>,
    workspace: Option<&WorkspaceGuard>,
) -> (Started, SeenEfforts, SeenRequests) {
    let efforts = SeenEfforts::default();
    let requests = SeenRequests::default();
    let model = ScriptedTurns {
        turns: Mutex::new(turns.into()),
        efforts: efforts.clone(),
        requests: requests.clone(),
    };
    let save = SaveTool {
        runs: Arc::new(AtomicUsize::new(0)),
        release,
    };
    let runs = save.runs.clone();
    let tool = model::Tool::from_def(
        ToolDef::new(
            "save",
            "saves",
            serde_json::json!({"type": "object", "properties": {}}),
        ),
        move |_ctx: crate::CapabilityContext, _args: serde_json::Value| {
            let first = save.runs.fetch_add(1, Ordering::SeqCst) == 0;
            let release = save.release.clone().filter(|_| first);
            async move {
                if let Some(release) = release {
                    release.notified().await;
                }
                Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
            }
        },
    );
    // `bash`: a writable tool whose runs count with `save`'s.
    let bash_runs = runs.clone();
    let bash = model::Tool::from_def(
        ToolDef::new(
            "bash",
            "runs a command",
            serde_json::json!({"type": "object", "properties": {"command": {"type": "string"}}}),
        ),
        move |_ctx: crate::CapabilityContext, _args: serde_json::Value| {
            bash_runs.fetch_add(1, Ordering::SeqCst);
            async { Ok::<String, String>(r#"{"code":"ok"}"#.to_string()) }
        },
    );
    let mut capabilities: Vec<Arc<dyn capabilities_core::Capability>> =
        vec![permission_in(default_mode)];
    let mut workspace_dirs = test_workspace_dirs();
    if let Some(workspace) = workspace {
        capabilities.push(workspace.memory());
        workspace_dirs = vec![workspace.path().to_path_buf()];
    }
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .tool(bash)
            .capabilities(capabilities)
            .effort(
                crate::effort_setting(&config::Config::default(), &ProviderName::openai())
                    .expect("the protocol resolves"),
            )
            .thinking(
                crate::thinking_setting(&config::Config::default(), &ProviderName::openai())
                    .expect("the protocol resolves"),
            )
            .build()
            .expect("test agent has a model"),
    );
    let bundle = AgentBundle::new(
        runner,
        Arc::new(config::Config::default()),
        Some(ModelRef::new(ProviderName::openai(), "scripted-turns")),
        None,
        workspace_dirs,
    )
    .expect("a valid bundle");
    let (op_tx, event_rx, task) = Agent::new(bundle).start();
    ((op_tx, event_rx, task, runs), efforts, requests)
}

/// The real permission capability, configured with `default_mode` as the
/// default.
fn permission_in(default_mode: &str) -> Arc<PermissionCapability> {
    let mut cfg = config::Config::default();
    capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, default_mode);
    let permission = PermissionCapability::default();
    capabilities_core::Capability::configure(&permission, &cfg);
    Arc::new(permission)
}

pub(super) async fn set_mode(op_tx: &mpsc::Sender<AgentOp>, session_id: &str, mode: &str) {
    assert_eq!(
        set_setting(op_tx, session_id, "mode", mode).await,
        Ok(mode.to_string())
    );
}

async fn set_setting(
    op_tx: &mpsc::Sender<AgentOp>,
    session_id: &str,
    name: &str,
    value: &str,
) -> Result<String, String> {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetSessionSetting {
            session_id: session_id.to_string(),
            name: name.to_string(),
            value: value.to_string(),
            reply,
        })
        .await
        .unwrap();
    answer.await.unwrap()
}

pub(super) async fn chat(op_tx: &mpsc::Sender<AgentOp>, session_id: &str) {
    op_tx
        .send(AgentOp::Chat {
            session_id: session_id.to_string(),
            text: "save it".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
}

/// Read events until one matches `wanted`, returning it and the ones before.
pub(super) async fn until(
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    wanted: impl Fn(&AgentEvent) -> bool,
) -> (AgentEvent, Vec<AgentEvent>) {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut before = Vec::new();
        loop {
            let event = event_rx.recv().await.expect("the agent is running");
            if wanted(&event) {
                return (event, before);
            }
            before.push(event);
        }
    })
    .await
    .expect("the event arrives")
}

pub(super) fn is_approval(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::ApprovalRequest { .. })
}

pub(super) fn is_idle(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::TurnIdle)
}

pub(super) fn approval_id(event: &AgentEvent) -> u64 {
    match event {
        AgentEvent::ApprovalRequest { approval_id, .. } => *approval_id,
        other => panic!("expected an approval request, got {other:?}"),
    }
}

pub(super) async fn answer(
    op_tx: &mpsc::Sender<AgentOp>,
    approval_id: u64,
    answer: ApprovalAnswer,
) {
    op_tx
        .send(AgentOp::ApprovalResponse {
            approval_id,
            answer,
        })
        .await
        .unwrap();
}

pub(super) async fn stop(task: AgentTask) {
    task.request_shutdown();
    task.await.unwrap();
}

/// A running turn in `bypass` switched to `manual` asks on
/// its very next write. The first write runs unasked and is held open while
/// the mode changes; the second write of the same turn waits for approval.
#[tokio::test]
async fn a_running_turn_switched_out_of_bypass_asks_on_its_next_write() {
    let release = Arc::new(Notify::new());
    let (op_tx, mut event_rx, task, runs) = start(
        vec![write_call("c1"), write_call("c2"), text("done")],
        Some(release.clone()),
    );
    set_mode(&op_tx, "s-1", "bypass").await;
    chat(&op_tx, "s-1").await;

    let (_, before) = until(
        &mut event_rx,
        |event| matches!(event, AgentEvent::ToolStart { call_id, .. } if call_id == "c1"),
    )
    .await;
    assert!(!before.iter().any(is_approval), "bypass runs c1 unasked");
    // c1 is running (held by the tool); switch the session mid-turn.
    set_mode(&op_tx, "s-1", "manual").await;
    let (changed, _) = until(&mut event_rx, |event| {
        matches!(event, AgentEvent::SessionSettingChanged { .. })
    })
    .await;
    assert!(matches!(
        changed,
        AgentEvent::SessionSettingChanged { session_id, name, value, .. }
            if session_id == "s-1" && name == "mode" && value == "manual"
    ));
    release.notify_one();

    let (request, _) = until(&mut event_rx, is_approval).await;
    assert!(matches!(
        &request,
        AgentEvent::ApprovalRequest { call_id, .. } if call_id == "c2"
    ));
    answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
    until(&mut event_rx, is_idle).await;
    assert_eq!(runs.load(Ordering::SeqCst), 1, "only c1 ran; c2 was denied");
    stop(task).await;
}

/// A prompt already on screen stays until it is answered: switching to
/// `bypass` neither approves it nor withdraws it, and the user's deny holds.
#[tokio::test]
async fn a_waiting_prompt_survives_a_mode_change() {
    let (op_tx, mut event_rx, task, runs) = start(vec![write_call("c1"), text("done")], None);
    chat(&op_tx, "s-1").await;
    let (request, _) = until(&mut event_rx, is_approval).await;

    set_mode(&op_tx, "s-1", "bypass").await;
    let (_, _) = until(&mut event_rx, |event| {
        matches!(event, AgentEvent::SessionSettingChanged { .. })
    })
    .await;
    // Still waiting: nothing ran and the turn has not moved on.
    let quiet = tokio::time::timeout(Duration::from_millis(100), event_rx.recv()).await;
    assert!(quiet.is_err(), "the prompt still waits: {quiet:?}");
    assert_eq!(runs.load(Ordering::SeqCst), 0);

    answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
    let (_, during) = until(&mut event_rx, is_idle).await;
    assert!(
        !during.iter().any(is_approval),
        "the answer was the one asked"
    );
    assert_eq!(
        runs.load(Ordering::SeqCst),
        0,
        "a looser mode approves nothing unseen"
    );
    stop(task).await;
}

/// Two sessions of one agent keep their own mode: one in `bypass` writes
/// unasked, the other still asks.
#[tokio::test]
async fn two_sessions_in_one_agent_keep_their_own_mode() {
    let (op_tx, mut event_rx, task, runs) = start(
        vec![
            write_call("a1"),
            text("a done"),
            write_call("b1"),
            text("b done"),
        ],
        None,
    );
    set_mode(&op_tx, "session-a", "bypass").await;

    chat(&op_tx, "session-a").await;
    let (_, during) = until(&mut event_rx, is_idle).await;
    assert!(!during.iter().any(is_approval), "session a is in bypass");
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    chat(&op_tx, "session-b").await;
    let (request, _) = until(&mut event_rx, is_approval).await;
    answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
    until(&mut event_rx, is_idle).await;
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "session b asked, and was told no"
    );
    stop(task).await;
}

/// A loaded session starts at the configured default, whatever it chose
/// before.
#[tokio::test]
async fn a_loaded_session_starts_at_the_default() {
    let workspace = WorkspaceGuard::new("live-load");
    let memory = workspace.memory();
    let store = memory.handle();
    let permission = Arc::new(PermissionCapability::default());
    let agent = test_agent_with_text_model_and_capabilities(
        "ok",
        128_000,
        vec![workspace.path().to_path_buf()],
        vec![memory, permission.clone()],
    );
    let states = agent.bundle.session_states();
    let id = "20260926-live-load";
    store
        .save_transcript(id, &[Message::user("hi")], "text-test-model", ".")
        .await
        .unwrap();
    let (op_tx, _event_rx, task) = agent.start();
    set_mode(&op_tx, id, "bypass").await;
    let mut ctx = crate::CapabilityContext::detached();
    ctx.session_state = states.get(id);
    assert_eq!(permission.mode(&ctx), capability_permission::Mode::Bypass);

    let (reply, loaded) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
            session_id: id.to_string(),
            reply,
        })
        .await
        .unwrap();
    assert_eq!(loaded.await.unwrap(), Ok(None));
    ctx.session_state = states.get(id);
    assert_eq!(
        permission.mode(&ctx),
        capability_permission::Mode::Manual,
        "the default"
    );
    stop(task).await;
}

/// A boundary for one session leaves every other session's mode alone, even
/// when the configured default is looser than what that session chose:
/// with `bypass` configured, session A picks `manual`; resetting session B
/// must not put A back in `bypass`.
#[tokio::test]
async fn resetting_one_session_keeps_another_sessions_stricter_mode() {
    let (op_tx, mut event_rx, task, runs) = start_in(
        "bypass",
        vec![
            write_call("b1"),
            text("b done"),
            write_call("a1"),
            text("a done"),
        ],
        None,
    );
    set_mode(&op_tx, "session-a", "manual").await;
    set_mode(&op_tx, "session-b", "manual").await;

    let (reply, reset) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ResetSession {
            session_id: "session-b".to_string(),
            reply,
        })
        .await
        .unwrap();
    reset.await.unwrap();

    chat(&op_tx, "session-b").await;
    let (_, during) = until(&mut event_rx, is_idle).await;
    assert!(
        !during.iter().any(is_approval),
        "session b is back at the configured bypass"
    );
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    chat(&op_tx, "session-a").await;
    let (request, _) = until(&mut event_rx, is_approval).await;
    answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
    until(&mut event_rx, is_idle).await;
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "session a kept its own mode: it asked, and was told no"
    );
    stop(task).await;
}

/// Loading or clearing one session drops that session's settings only.
#[tokio::test]
async fn loading_or_clearing_one_session_keeps_the_others_modes() {
    let workspace = WorkspaceGuard::new("live-load-other");
    let memory = workspace.memory();
    let store = memory.handle();
    let permission = permission_in("bypass");
    let agent = test_agent_with_text_model_and_capabilities(
        "ok",
        128_000,
        vec![workspace.path().to_path_buf()],
        vec![memory, permission.clone()],
    );
    let states = agent.bundle.session_states();
    let loaded = "20260926-live-load-b";
    store
        .save_transcript(loaded, &[Message::user("hi")], "text-test-model", ".")
        .await
        .unwrap();
    let (op_tx, _event_rx, task) = agent.start();
    let mode_of = |id: &str| {
        let mut ctx = crate::CapabilityContext::detached();
        ctx.session_state = states.get(id);
        permission.mode(&ctx)
    };
    set_mode(&op_tx, "session-a", "manual").await;
    set_mode(&op_tx, loaded, "auto").await;
    set_mode(&op_tx, "session-c", "auto").await;

    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
            session_id: loaded.to_string(),
            reply,
        })
        .await
        .unwrap();
    assert_eq!(answer.await.unwrap(), Ok(None));
    assert_eq!(mode_of(loaded), capability_permission::Mode::Bypass);
    assert_eq!(mode_of("session-a"), capability_permission::Mode::Manual);

    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::Slash {
            session_id: "session-c".to_string(),
            verb: "clear".to_string(),
            arg: String::new(),
            reply,
        })
        .await
        .unwrap();
    assert!(answer.await.unwrap().is_ok());
    assert_eq!(mode_of("session-c"), capability_permission::Mode::Bypass);
    assert_eq!(mode_of("session-a"), capability_permission::Mode::Manual);
    stop(task).await;
}

/// The efforts `seen` so far.
fn efforts(seen: &SeenEfforts) -> Vec<Option<model::Reasoning>> {
    seen.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Two sessions of one agent keep their own reasoning effort and thinking
/// switch: each request carries its session's level while thinking is on,
/// `Off` while it is off (the level kept and back when it is turned on),
/// and a level the model's provider does not accept (`off` among them,
/// which is not a level) is rejected.
#[tokio::test]
async fn two_sessions_in_one_agent_keep_their_own_effort() {
    let ((op_tx, mut event_rx, task, _runs), seen) = start_recording(
        "manual",
        vec![text("a"), text("b"), text("b off"), text("b again")],
        None,
    );
    assert_eq!(
        set_setting(&op_tx, "session-a", "effort", "HIGH").await,
        Ok("high".to_string())
    );
    assert!(
        set_setting(&op_tx, "session-b", "effort", "max")
            .await
            .is_err_and(|reason| reason.contains("xhigh")),
        "`max` is Anthropic's; the reason lists OpenAI's levels"
    );

    chat(&op_tx, "session-a").await;
    until(&mut event_rx, is_idle).await;
    chat(&op_tx, "session-b").await;
    until(&mut event_rx, is_idle).await;
    assert!(
        set_setting(&op_tx, "session-b", "effort", "off")
            .await
            .is_err(),
        "`off` is not an effort level"
    );
    assert_eq!(
        set_setting(&op_tx, "session-b", "thinking", "off").await,
        Ok("off".to_string())
    );
    chat(&op_tx, "session-b").await;
    until(&mut event_rx, is_idle).await;
    // `/effort` while thinking is off is stored; turning thinking on
    // restores it.
    set_setting(&op_tx, "session-b", "effort", "high")
        .await
        .unwrap();
    set_setting(&op_tx, "session-b", "thinking", "on")
        .await
        .unwrap();
    chat(&op_tx, "session-b").await;
    until(&mut event_rx, is_idle).await;

    assert_eq!(
        efforts(&seen),
        vec![
            Some(model::Reasoning::Effort("high".into())),
            Some(model::Reasoning::Effort("low".into())),
            Some(model::Reasoning::Off),
            Some(model::Reasoning::Effort("high".into())),
        ],
        "a's own level, b's default, b's thinking off, then b's stored level back"
    );
    stop(task).await;
}

/// The `reasoning` row of `session_id`'s `/status` snapshot.
async fn status_reasoning(op_tx: &mpsc::Sender<AgentOp>, session_id: &str) -> String {
    let (reply, report) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::StatusSnapshot {
            session_id: session_id.to_string(),
            reply,
        })
        .await
        .unwrap();
    report
        .await
        .unwrap()
        .capabilities
        .into_iter()
        .find(|row| row.field == "reasoning")
        .map(|row| row.value)
        .expect("a model with a provider has a reasoning row")
}

/// `/status` shows the session's own reasoning effort, not the
/// configured default: the TUI's snapshot and the headless `/status` slash
/// ACP runs both read the session they name.
#[tokio::test]
async fn status_shows_the_sessions_own_effort() {
    let ((op_tx, _event_rx, task, _runs), _seen) = start_recording("manual", vec![], None);
    assert_eq!(
        set_setting(&op_tx, "session-a", "effort", "high").await,
        Ok("high".to_string())
    );

    // This engine has an off switch, so the row says thinking and effort in the
    // words every frontend uses.
    assert_eq!(
        status_reasoning(&op_tx, "session-a").await,
        "Thinking: on · Effort: high"
    );
    assert_eq!(
        status_reasoning(&op_tx, "session-b").await,
        "Thinking: on · Effort: low"
    );
    assert_eq!(
        status_reasoning(&op_tx, "").await,
        "Thinking: on · Effort: low"
    );
    assert_eq!(
        set_setting(&op_tx, "session-a", "thinking", "off").await,
        Ok("off".to_string())
    );
    assert_eq!(
        status_reasoning(&op_tx, "session-a").await,
        "Thinking: off",
        "the effort is kept but has none to show"
    );

    let slash_status = |session_id: &str| {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let op = AgentOp::Slash {
            session_id: session_id.to_string(),
            verb: "status".to_string(),
            arg: String::new(),
            reply,
        };
        let op_tx = op_tx.clone();
        async move {
            op_tx.send(op).await.unwrap();
            match answer.await.unwrap() {
                Ok(capabilities_core::SlashOutcome::SysMsg(text)) => text,
                other => panic!("`/status` answers with a message, got {other:?}"),
            }
        }
    };
    assert!(slash_status("session-a")
        .await
        .contains("| reasoning | Thinking: off |"));
    assert!(slash_status("session-b")
        .await
        .contains("| reasoning | Thinking: on · Effort: low |"));
    stop(task).await;
}

/// A running turn switched to a new effort sends it on its
/// very next model request. The first request's write is held open while
/// the level changes; the request after it carries the new level.
#[tokio::test]
async fn a_running_turn_switched_to_a_new_effort_sends_it_on_its_next_request() {
    let release = Arc::new(Notify::new());
    let ((op_tx, mut event_rx, task, runs), seen) = start_recording(
        "bypass",
        vec![write_call("c1"), text("done")],
        Some(release.clone()),
    );
    chat(&op_tx, "s-1").await;
    until(
        &mut event_rx,
        |event| matches!(event, AgentEvent::ToolStart { call_id, .. } if call_id == "c1"),
    )
    .await;
    assert_eq!(
        set_setting(&op_tx, "s-1", "effort", "xhigh").await,
        Ok("xhigh".to_string())
    );
    let (changed, _) = until(&mut event_rx, |event| {
        matches!(event, AgentEvent::SessionSettingChanged { .. })
    })
    .await;
    assert!(matches!(
        changed,
        AgentEvent::SessionSettingChanged { session_id, name, value, .. }
            if session_id == "s-1" && name == "effort" && value == "xhigh"
    ));
    release.notify_one();
    until(&mut event_rx, is_idle).await;

    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(
        efforts(&seen),
        vec![
            Some(model::Reasoning::Effort("low".into())),
            Some(model::Reasoning::Effort("xhigh".into())),
        ]
    );
    stop(task).await;
}

/// Allowing `cargo test` for the session lets the next `cargo test` run
/// without asking, while `cargo build` still asks, and another session still
/// asks for `cargo test`. Each request names the rule an allow for the
/// session would keep.
#[tokio::test]
async fn an_allow_for_the_session_covers_the_same_program_in_that_session_only() {
    let (op_tx, mut event_rx, task, runs) = start(
        vec![
            bash_call("c1", "cargo test --lib"),
            bash_call("c2", "cargo test"),
            bash_call("c3", "cargo build"),
            text("done"),
            bash_call("c4", "cargo test"),
            text("done"),
        ],
        None,
    );
    chat(&op_tx, "s-1").await;
    let (request, _) = until(&mut event_rx, is_approval).await;
    assert!(matches!(
        &request,
        AgentEvent::ApprovalRequest { call_id, session_rule, .. }
            if call_id == "c1" && session_rule.as_deref() == Some("cargo test")
    ));
    answer(
        &op_tx,
        approval_id(&request),
        ApprovalAnswer::AllowForSession,
    )
    .await;

    let (request, _) = until(&mut event_rx, is_approval).await;
    assert!(
        matches!(
            &request,
            AgentEvent::ApprovalRequest { call_id, session_rule, .. }
                if call_id == "c3" && session_rule.as_deref() == Some("cargo build")
        ),
        "c2 ran unasked; c3 asks: {request:?}"
    );
    answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
    until(&mut event_rx, is_idle).await;
    assert_eq!(
        runs.load(Ordering::SeqCst),
        2,
        "c1 and c2 ran; c3 was denied"
    );

    chat(&op_tx, "s-2").await;
    let (request, _) = until(&mut event_rx, is_approval).await;
    assert!(
        matches!(&request, AgentEvent::ApprovalRequest { call_id, .. } if call_id == "c4"),
        "another session asks"
    );
    answer(&op_tx, approval_id(&request), ApprovalAnswer::AllowOnce).await;
    until(&mut event_rx, is_idle).await;
    assert_eq!(runs.load(Ordering::SeqCst), 3);
    stop(task).await;
}

/// `Deny, and tell Lulu why` (a deny, then a stop, as the TUI sends them)
/// stops the turn like `esc`, and the deny covers that one call: the user's
/// next message is a normal unfinished-turn resume (the journal note, the
/// question, and a free choice of tool: the reason is a new message, not a
/// "continue"), and the same call asks again.
#[tokio::test]
async fn a_denied_and_stopped_turn_resumes_as_unfinished_and_asks_again() {
    let workspace = WorkspaceGuard::new("deny-why");
    let ((op_tx, mut event_rx, task, runs), _, requests) = start_with(
        "manual",
        // The call; on the resume, the same call; then the answer. The stop
        // lands before the run sends the first deny back to the model.
        vec![
            bash_call("c1", "rm -rf target"),
            bash_call("c2", "rm -rf target"),
            text("Understood."),
        ],
        None,
        Some(&workspace),
    );
    let say = |text: &str| AgentOp::Chat {
        session_id: "s-deny".to_string(),
        text: text.to_string(),
        images: Vec::new(),
    };
    op_tx.send(say("clean up the build")).await.unwrap();
    let (request, _) = until(&mut event_rx, is_approval).await;
    answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
    op_tx.send(AgentOp::Cancel).await.unwrap();
    until(&mut event_rx, is_idle).await;

    op_tx.send(say("no, that wipes my cache")).await.unwrap();
    let (request, _) = until(&mut event_rx, is_approval).await;
    assert!(
        matches!(&request, AgentEvent::ApprovalRequest { call_id, .. } if call_id == "c2"),
        "the deny covered one call: the same call asks again: {request:?}"
    );
    answer(&op_tx, approval_id(&request), ApprovalAnswer::Deny).await;
    until(&mut event_rx, is_idle).await;
    assert_eq!(runs.load(Ordering::SeqCst), 0, "the denied calls never ran");
    let resumed = requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(1)
        .cloned()
        .expect("the reason reached the model");
    let asked = resumed
        .messages
        .iter()
        .rev()
        .find(|message| message.role == model::Role::User)
        .map(Message::text_content)
        .unwrap_or_default();
    assert!(asked.contains("the user cancelled it"), "{asked}");
    assert!(
        asked.contains("answer it, and make a tool call only if it needs one"),
        "a normal resume, told to answer the reason: {asked}"
    );
    assert!(
        asked.contains("clean up the build"),
        "the question: {asked}"
    );
    assert!(
        asked.contains("</lulu_notice>\n\nno, that wipes my cache"),
        "{asked}"
    );
    assert_eq!(
        resumed.tool_choice,
        model::ToolChoice::Auto,
        "the reason is not a \"continue\": the model chooses its first move"
    );
    stop(task).await;
}
