//! Live settings through the running agent: `SetSessionSetting` reaches a
//! turn in flight, leaves a waiting prompt alone, keeps two sessions apart,
//! and is gone after a session boundary. Every test runs the real
//! permission capability behind the real op loop.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use capability_permission::PermissionCapability;
use model::{StopReason, StreamEvent, ToolDef, Usage};
use tokio::sync::{mpsc, Notify};

use super::*;

/// A model that replays one scripted turn per request.
struct ScriptedTurns(Mutex<VecDeque<Vec<StreamEvent>>>);

#[async_trait::async_trait]
impl model::Model for ScriptedTurns {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "scripted-turns"
    }

    fn context_window_tokens(&self) -> usize {
        128_000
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

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        let frames = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .unwrap_or_else(|| text("out of script"));
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

fn write_call(id: &str) -> Vec<StreamEvent> {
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

fn text(answer: &str) -> Vec<StreamEvent> {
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

/// A started agent whose model plays `turns`, with the `save` tool and the
/// real permission capability. Returns the op sender, the event receiver,
/// the task, and the count of `save` runs.
fn start(
    turns: Vec<Vec<StreamEvent>>,
    release: Option<Arc<Notify>>,
) -> (
    mpsc::Sender<AgentOp>,
    mpsc::Receiver<AgentEvent>,
    AgentTask,
    Arc<AtomicUsize>,
) {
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
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedTurns(Mutex::new(turns.into()))))
            .system_prompt("sys")
            .tool(tool)
            .capabilities(vec![
                Arc::new(PermissionCapability::default()) as Arc<dyn capabilities_core::Capability>
            ])
            .build()
            .expect("test agent has a model"),
    );
    let bundle = AgentBundle::new(
        runner,
        Arc::new(config::Config::default()),
        Some(ModelRef::new(Provider::OpenAi, "scripted-turns")),
        None,
        test_workspace_dirs(),
    )
    .expect("a valid bundle");
    let (op_tx, event_rx, task) = Agent::new(bundle).start();
    (op_tx, event_rx, task, runs)
}

async fn set_mode(op_tx: &mpsc::Sender<AgentOp>, session_id: &str, mode: &str) {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetSessionSetting {
            session_id: session_id.to_string(),
            name: "mode".to_string(),
            value: mode.to_string(),
            reply,
        })
        .await
        .unwrap();
    assert_eq!(answer.await.unwrap(), Ok(mode.to_string()));
}

async fn chat(op_tx: &mpsc::Sender<AgentOp>, session_id: &str) {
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
async fn until(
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

fn is_approval(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::ApprovalRequest { .. })
}

fn is_idle(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::TurnIdle)
}

fn approval_id(event: &AgentEvent) -> u64 {
    match event {
        AgentEvent::ApprovalRequest { approval_id, .. } => *approval_id,
        other => panic!("expected an approval request, got {other:?}"),
    }
}

async fn answer(op_tx: &mpsc::Sender<AgentOp>, approval_id: u64, allow: bool) {
    op_tx
        .send(AgentOp::ApprovalResponse { approval_id, allow })
        .await
        .unwrap();
}

async fn stop(task: AgentTask) {
    task.request_shutdown();
    task.await.unwrap();
}

/// Roadmap PR 4: a running turn in `bypass` switched to `default` asks on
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
    set_mode(&op_tx, "s-1", "default").await;
    let (changed, _) = until(&mut event_rx, |event| {
        matches!(event, AgentEvent::SessionSettingChanged { .. })
    })
    .await;
    assert!(matches!(
        changed,
        AgentEvent::SessionSettingChanged { session_id, name, value }
            if session_id == "s-1" && name == "mode" && value == "default"
    ));
    release.notify_one();

    let (request, _) = until(&mut event_rx, is_approval).await;
    assert!(matches!(
        &request,
        AgentEvent::ApprovalRequest { call_id, .. } if call_id == "c2"
    ));
    answer(&op_tx, approval_id(&request), false).await;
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

    answer(&op_tx, approval_id(&request), false).await;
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
    answer(&op_tx, approval_id(&request), false).await;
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
    assert_eq!(loaded.await.unwrap(), Ok(()));
    ctx.session_state = states.get(id);
    assert_eq!(permission.mode(&ctx), capability_permission::Mode::Default);
    stop(task).await;
}
