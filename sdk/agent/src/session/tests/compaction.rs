use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::{
    Capability, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger, SessionMemory,
};

use model::{Part, Role};

use super::*;

// --- Test maintainer doubles ------------------------------------------------
//
// Each exercises one branch of `run_history_maintenance` without a real model
// call. The agent owns neither compaction policy nor the conversation, so
// these doubles stand in for the capability's decisions (Replaced / Unchanged
// / Failed / slow-and-cancellable) and let us assert the agent's part: the
// context it hands over, event emission, and cancel/shutdown responsiveness.

/// Rewrites the stored conversation to its first two messages, as a real
/// maintainer does: load from the store, save the rewrite back.
struct ReplaceMaintainer;
#[async_trait::async_trait]
impl HistoryMaintainer for ReplaceMaintainer {
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        let messages = ctx
            .memory
            .load_transcript(&ctx.session_id)
            .await
            .expect("the seeded conversation loads");
        let kept: Vec<Message> = messages.iter().take(2).cloned().collect();
        ctx.memory
            .save_transcript(&ctx.session_id, &kept, &ctx.model_label, &ctx.cwd)
            .await
            .expect("the rewrite saves");
        HistoryMaintenanceOutcome::Replaced {
            before: messages.len(),
            after: kept.len(),
        }
    }
}
struct ReplaceCap;
impl Capability for ReplaceCap {
    fn name(&self) -> &'static str {
        "test-replace-maintainer"
    }
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(ReplaceMaintainer))
    }
}

struct TestWorkspaceCap(std::path::PathBuf);

impl Capability for TestWorkspaceCap {
    fn name(&self) -> &'static str {
        "test-workspace"
    }

    fn workspace_dirs(&self) -> Option<Vec<std::path::PathBuf>> {
        Some(vec![self.0.clone()])
    }
}

/// Declines to change history.
struct UnchangedMaintainer;
#[async_trait::async_trait]
impl HistoryMaintainer for UnchangedMaintainer {
    async fn maintain(&self, _ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        HistoryMaintenanceOutcome::Unchanged
    }
}
struct UnchangedCap;
impl Capability for UnchangedCap {
    fn name(&self) -> &'static str {
        "test-unchanged-maintainer"
    }
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(UnchangedMaintainer))
    }
}

/// Reports a failure with a specific reason string.
struct FailedMaintainer;
#[async_trait::async_trait]
impl HistoryMaintainer for FailedMaintainer {
    async fn maintain(&self, _ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        HistoryMaintenanceOutcome::Failed("maintainer said no".to_string())
    }
}
struct FailedCap;
impl Capability for FailedCap {
    fn name(&self) -> &'static str {
        "test-failed-maintainer"
    }
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(FailedMaintainer))
    }
}

/// Never resolves — stands in for a slow summarization so cancel/shutdown can
/// interrupt it.
struct BlockingMaintainer;
#[async_trait::async_trait]
impl HistoryMaintainer for BlockingMaintainer {
    async fn maintain(&self, _ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        std::future::pending::<HistoryMaintenanceOutcome>().await
    }
}
struct BlockingCap;
impl Capability for BlockingCap {
    fn name(&self) -> &'static str {
        "test-blocking-maintainer"
    }
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(BlockingMaintainer))
    }
}

/// Records the context the agent built, then declines — proves the agent
/// hands the maintainer the run state its policy and store access need.
#[derive(Clone)]
struct Captured {
    trigger: HistoryMaintenanceTrigger,
    session_id: Arc<str>,
    model_label: Arc<str>,
    stored_messages: usize,
    context_window: usize,
    used_tokens: usize,
}
struct CapturingMaintainer {
    captured: Arc<Mutex<Option<Captured>>>,
}
#[async_trait::async_trait]
impl HistoryMaintainer for CapturingMaintainer {
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        let stored_messages = ctx
            .memory
            .load_transcript(&ctx.session_id)
            .await
            .map_or(0, |messages| messages.len());
        *self.captured.lock().unwrap_or_else(PoisonError::into_inner) = Some(Captured {
            trigger: ctx.trigger,
            session_id: ctx.session_id.clone(),
            model_label: ctx.model_label.clone(),
            stored_messages,
            context_window: ctx.context_window(),
            used_tokens: ctx.used_tokens,
        });
        HistoryMaintenanceOutcome::Unchanged
    }
}
struct CapturingCap {
    captured: Arc<Mutex<Option<Captured>>>,
}
impl Capability for CapturingCap {
    fn name(&self) -> &'static str {
        "test-capturing-maintainer"
    }
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(CapturingMaintainer {
            captured: self.captured.clone(),
        }))
    }
}

// --- Helpers ----------------------------------------------------------------

const SESSION: &str = "20260925-compaction-store";

/// A window-1 agent on a temp workspace whose session memory holds 8 short
/// messages under [`SESSION`], the id every pass names. The guard owns the directory, so it must live
/// as long as the test.
struct Fixture {
    agent: Agent,
    store: Arc<dyn SessionMemory>,
    _workspace: WorkspaceGuard,
}

impl Fixture {
    async fn stored(&self) -> usize {
        self.store
            .load_transcript(SESSION)
            .await
            .expect("the session is saved")
            .len()
    }
}

/// Build a [`Fixture`] whose bundle loads `maintainer` (if any), a workspace
/// root, and (when `with_memory`) the memory capability.
async fn fixture(maintainer: Option<Arc<dyn Capability>>, with_memory: bool) -> Fixture {
    let workspace = WorkspaceGuard::new("compaction");
    let registry = Arc::new(capabilities_core::Registry::new());
    if let Some(maintainer) = maintainer {
        capabilities_core::register_capability(&registry, move |_cfg| maintainer.clone());
    }
    let workspace_root = workspace.path().to_path_buf();
    capabilities_core::register_capability(&registry, move |_cfg| {
        Arc::new(TestWorkspaceCap(workspace_root.clone())) as Arc<dyn Capability>
    });
    let memory = workspace.memory();
    let store = memory.handle();
    if with_memory {
        capabilities_core::register_capability(&registry, move |_cfg| {
            memory.clone() as Arc<dyn Capability>
        });
    }
    let seeded: Vec<Message> = (0..8).map(|i| Message::user(format!("m{i}"))).collect();
    store
        .save_transcript(SESSION, &seeded, "test-model", ".")
        .await
        .expect("seed the conversation");
    let agent = test_agent_with_window_and_registry(1, Some(registry));
    Fixture {
        agent,
        store,
        _workspace: workspace,
    }
}

fn channels() -> (
    mpsc::Sender<AgentOp>,
    mpsc::Receiver<AgentOp>,
    mpsc::Sender<AgentEvent>,
    mpsc::Receiver<AgentEvent>,
) {
    let (op_tx, op_rx) = mpsc::channel::<AgentOp>(8);
    let (event_tx, event_rx) = mpsc::channel::<AgentEvent>(32);
    (op_tx, op_rx, event_tx, event_rx)
}

fn saw_compacted(rx: &mut mpsc::Receiver<AgentEvent>) -> bool {
    let mut seen = false;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, AgentEvent::Compacted { .. }) {
            seen = true;
        }
    }
    seen
}

// --- Tests ------------------------------------------------------------------

/// A `Replaced` from the maintainer is relayed: the store holds the rewrite
/// (written by the maintainer, not the agent), and the agent emits
/// `Compacted` plus a `ContextUsage` gauge refresh measured against the store.
/// Same path for the auto and manual triggers, so we assert both.
#[tokio::test]
async fn replaced_is_relayed_and_the_store_holds_the_rewrite() {
    for trigger in [
        HistoryMaintenanceTrigger::Manual,
        HistoryMaintenanceTrigger::AutoAfterTurn,
    ] {
        let mut fixture = fixture(Some(Arc::new(ReplaceCap)), true).await;
        let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

        let outcome = fixture
            .agent
            .run_history_maintenance(SESSION, trigger, &mut op_rx, &event_tx)
            .await;

        assert!(
            matches!(
                outcome,
                CompactOutcome::Applied {
                    before: 8,
                    after: 2
                }
            ),
            "{trigger:?}: a Replaced must relay as Applied",
        );
        assert_eq!(fixture.stored().await, 2, "{trigger:?}: store rewritten");

        let mut got_compacted = false;
        let mut got_usage = false;
        while let Ok(ev) = event_rx.try_recv() {
            match ev {
                AgentEvent::Compacted { .. } => got_compacted = true,
                AgentEvent::ContextUsage { .. } => got_usage = true,
                _ => {}
            }
        }
        assert!(
            got_compacted,
            "{trigger:?}: a Compacted event must be emitted"
        );
        assert!(got_usage, "{trigger:?}: the gauge must be refreshed");
    }
}

/// With no compaction capability loaded there is no maintainer to ask —
/// `Unavailable`, history untouched.
#[tokio::test]
async fn unavailable_without_capability() {
    let mut fixture = fixture(None, true).await;
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = fixture
        .agent
        .run_history_maintenance(
            SESSION,
            HistoryMaintenanceTrigger::Manual,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(outcome, CompactOutcome::Unavailable));
    assert_eq!(fixture.stored().await, 8, "history untouched");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A maintainer with no session memory has no conversation to compact: the
/// agent reports a failure naming the missing store instead of calling it.
#[tokio::test]
async fn without_session_memory_maintenance_fails_before_the_maintainer_runs() {
    let captured: Arc<Mutex<Option<Captured>>> = Arc::new(Mutex::new(None));
    let mut fixture = fixture(
        Some(Arc::new(CapturingCap {
            captured: captured.clone(),
        })),
        false,
    )
    .await;
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = fixture
        .agent
        .run_history_maintenance(
            SESSION,
            HistoryMaintenanceTrigger::Manual,
            &mut op_rx,
            &event_tx,
        )
        .await;

    let CompactOutcome::Failed { reason } = outcome else {
        panic!("a memory-less bundle must fail maintenance");
    };
    assert!(reason.contains("session memory"), "{reason}");
    assert!(
        captured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none(),
        "the maintainer is never called"
    );
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// The maintainer declining (`Unchanged`) leaves history untouched and emits no
/// event — not an error.
#[tokio::test]
async fn unchanged_leaves_history_and_emits_no_event() {
    let mut fixture = fixture(Some(Arc::new(UnchangedCap)), true).await;
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = fixture
        .agent
        .run_history_maintenance(
            SESSION,
            HistoryMaintenanceTrigger::AutoAfterTurn,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(outcome, CompactOutcome::Unchanged));
    assert_eq!(fixture.stored().await, 8, "history untouched");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A maintainer `Failed` is passed through verbatim (the agent surfaces the
/// maintainer's own wording); history is untouched.
#[tokio::test]
async fn failed_passes_through_reason() {
    let mut fixture = fixture(Some(Arc::new(FailedCap)), true).await;
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = fixture
        .agent
        .run_history_maintenance(
            SESSION,
            HistoryMaintenanceTrigger::Manual,
            &mut op_rx,
            &event_tx,
        )
        .await;

    let CompactOutcome::Failed { reason } = outcome else {
        panic!("expected a Failed outcome carrying the maintainer's reason");
    };
    assert_eq!(reason, "maintainer said no");
    assert_eq!(fixture.stored().await, 8, "history untouched");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A `Cancel` arriving mid-pass drops the (blocked) maintainer future and
/// leaves history untouched.
#[tokio::test]
async fn cancel_leaves_history_untouched() {
    let mut fixture = fixture(Some(Arc::new(BlockingCap)), true).await;
    let (op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    // Queue the Cancel first; the biased busy-loop polls ops before the future,
    // so the never-resolving maintainer is interrupted rather than awaited.
    op_tx.send(AgentOp::Cancel).await.expect("send cancel op");

    let outcome = fixture
        .agent
        .run_history_maintenance(
            SESSION,
            HistoryMaintenanceTrigger::AutoAfterTurn,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(outcome, CompactOutcome::Cancelled));
    assert_eq!(fixture.stored().await, 8, "history untouched on cancel");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A `Shutdown` arriving mid-pass drops the maintainer future, leaves history
/// untouched, and asks the caller to end the run loop.
#[tokio::test]
async fn shutdown_leaves_history_untouched() {
    let mut fixture = fixture(Some(Arc::new(BlockingCap)), true).await;
    let (op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    op_tx
        .send(AgentOp::Shutdown)
        .await
        .expect("send shutdown op");

    let outcome = fixture
        .agent
        .run_history_maintenance(
            SESSION,
            HistoryMaintenanceTrigger::Manual,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(outcome, CompactOutcome::Shutdown));
    assert_eq!(fixture.stored().await, 8, "history untouched on shutdown");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// The agent hands the maintainer the run state its policy needs — the
/// trigger, the authoritative window, a request-shaped `used_tokens` measured
/// against the store — plus the session id and the store itself, so the
/// maintainer reads the conversation from memory rather than from the agent.
#[tokio::test]
async fn agent_populates_maintenance_context() {
    let captured: Arc<Mutex<Option<Captured>>> = Arc::new(Mutex::new(None));
    let mut fixture = fixture(
        Some(Arc::new(CapturingCap {
            captured: captured.clone(),
        })),
        true,
    )
    .await;
    let (_op_tx, mut op_rx, event_tx, _event_rx) = channels();

    let outcome = fixture
        .agent
        .run_history_maintenance(
            SESSION,
            HistoryMaintenanceTrigger::AutoAfterTurn,
            &mut op_rx,
            &event_tx,
        )
        .await;
    assert!(matches!(outcome, CompactOutcome::Unchanged));

    let seen = captured
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .expect("maintain was called");
    assert_eq!(seen.trigger, HistoryMaintenanceTrigger::AutoAfterTurn);
    assert_eq!(&*seen.session_id, SESSION);
    assert_eq!(&*seen.model_label, "openai:test-model");
    assert_eq!(seen.stored_messages, 8, "the store the agent hands over");
    assert_eq!(seen.context_window, 1, "the agent's authoritative window");
    assert!(
        seen.used_tokens > 0,
        "a request-shaped estimate of the 8 stored messages",
    );
}

/// `ShedToolOutput` through the agent's own loop: the saved conversation
/// comes back with its old results stubbed, the gauge is refreshed, and the
/// reply says what was shed.
#[tokio::test]
async fn shed_tool_output_stubs_old_results_and_refreshes_the_gauge() {
    let fixture = fixture(None, true).await;
    let mut history = vec![Message::user("question")];
    for call in 0..5 {
        history.push(Message::new(
            Role::Assistant,
            vec![Part::ToolCall {
                id: format!("c{call}"),
                name: "read".into(),
                args: serde_json::json!({}),
            }],
        ));
        history.push(Message::new(
            Role::User,
            vec![Part::ToolResult {
                call_id: format!("c{call}"),
                content: "z".repeat(900).into(),
            }],
        ));
    }
    fixture
        .store
        .save_transcript(SESSION, &history, "test-model", ".")
        .await
        .unwrap();
    let store = fixture.store.clone();
    let (op_tx, mut event_rx, _task) = fixture.agent.start();

    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ShedToolOutput {
            session_id: SESSION.to_string(),
            reply,
        })
        .await
        .unwrap();
    let shed = answer.await.unwrap().expect("shed");
    assert_eq!(shed.sheddable, 2);
    let saved = store.load_transcript(SESSION).await.unwrap();
    assert_eq!(saved.len(), history.len());
    assert!(
        matches!(&saved[2].parts[0], Part::ToolResult { content, .. }
            if content.starts_with("[earlier tool output elided")),
        "the oldest result is a stub"
    );
    assert!(
        matches!(&saved[10].parts[0], Part::ToolResult { content, .. } if content.len() == 900),
        "the latest result is whole"
    );
    let mut refreshed = false;
    while let Ok(Some(event)) =
        tokio::time::timeout(std::time::Duration::from_millis(200), event_rx.recv()).await
    {
        refreshed |= matches!(event, AgentEvent::ContextUsage { .. });
    }
    assert!(refreshed, "the meter follows");
}
