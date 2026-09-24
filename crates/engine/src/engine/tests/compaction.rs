use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::{
    Capability, HistoryMaintainer, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger,
};

use super::*;

// --- Test maintainer doubles ------------------------------------------------
//
// Each exercises one branch of `run_history_maintenance` without a real model
// call. The engine no longer owns compaction policy, so these doubles stand in
// for the capability's decisions (Replace / Unchanged / Failed / empty-wipe /
// slow-and-cancellable) and let us assert the engine's orchestration around
// them: commit-on-Replace, atomic history swap, event emission, and
// cancel/shutdown responsiveness.

/// Replaces history with its first two messages — asserts a `Replace` commits.
struct ReplaceMaintainer;
#[async_trait::async_trait]
impl HistoryMaintainer for ReplaceMaintainer {
    async fn maintain(
        &self,
        _ctx: &HistoryMaintenanceContext,
        messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome {
        HistoryMaintenanceOutcome::Replace(messages.into_iter().take(2).collect())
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
    async fn maintain(
        &self,
        _ctx: &HistoryMaintenanceContext,
        _messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome {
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
    async fn maintain(
        &self,
        _ctx: &HistoryMaintenanceContext,
        _messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome {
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

/// A buggy maintainer that would wipe the conversation — the engine's
/// transaction-boundary guard must refuse it.
struct EmptyMaintainer;
#[async_trait::async_trait]
impl HistoryMaintainer for EmptyMaintainer {
    async fn maintain(
        &self,
        _ctx: &HistoryMaintenanceContext,
        _messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome {
        HistoryMaintenanceOutcome::Replace(Vec::new())
    }
}
struct EmptyCap;
impl Capability for EmptyCap {
    fn name(&self) -> &'static str {
        "test-empty-maintainer"
    }
    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(EmptyMaintainer))
    }
}

/// Never resolves — stands in for a slow summarization so cancel/shutdown can
/// interrupt it.
struct BlockingMaintainer;
#[async_trait::async_trait]
impl HistoryMaintainer for BlockingMaintainer {
    async fn maintain(
        &self,
        _ctx: &HistoryMaintenanceContext,
        _messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome {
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

/// Records the context the engine built, then declines — proves the engine
/// hands the maintainer the run state its policy needs.
#[derive(Clone, Copy)]
struct Captured {
    trigger: HistoryMaintenanceTrigger,
    context_window: usize,
    used_tokens: usize,
}
struct CapturingMaintainer {
    captured: Arc<Mutex<Option<Captured>>>,
}
#[async_trait::async_trait]
impl HistoryMaintainer for CapturingMaintainer {
    async fn maintain(
        &self,
        ctx: &HistoryMaintenanceContext,
        _messages: Vec<Message>,
    ) -> HistoryMaintenanceOutcome {
        *self.captured.lock().unwrap_or_else(PoisonError::into_inner) = Some(Captured {
            trigger: ctx.trigger,
            context_window: ctx.context_window,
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

/// A window-1 engine whose only capability is `cap`, pre-seeded with 8 short
/// messages. Window 1 puts the (tiny) conversation over any bounded threshold,
/// but the engine no longer decides that — the maintainer does.
fn engine_with<F>(make: F) -> Engine
where
    F: Fn(&config::Config) -> Arc<dyn Capability> + Send + Sync + 'static,
{
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability_in(&registry, make);
    let mut engine = test_engine_with_window_and_registry(1, Some(registry));
    engine.messages = (0..8).map(|i| Message::user(format!("m{i}"))).collect();
    engine
}

fn channels() -> (
    mpsc::Sender<EngineOp>,
    mpsc::Receiver<EngineOp>,
    mpsc::Sender<EngineEvent>,
    mpsc::Receiver<EngineEvent>,
) {
    let (op_tx, op_rx) = mpsc::channel::<EngineOp>(8);
    let (event_tx, event_rx) = mpsc::channel::<EngineEvent>(32);
    (op_tx, op_rx, event_tx, event_rx)
}

fn saw_compacted(rx: &mut mpsc::Receiver<EngineEvent>) -> bool {
    let mut seen = false;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, EngineEvent::Compacted { .. }) {
            seen = true;
        }
    }
    seen
}

// --- Tests ------------------------------------------------------------------

/// The other half of the commit path — persist + gauge refresh. A committed
/// `Replace` writes the compacted history to the durable session (so a restart
/// can't resurrect the pre-compaction transcript) and emits a `ContextUsage`
/// gauge refresh alongside `Compacted`. The other tests leave `session_id` unset
/// (so `persist_maintained_session` early-returns); this one sets it and points
/// the session store at a temp workspace.
#[tokio::test]
async fn applied_persists_session_and_refreshes_gauge() {
    // Point the session store at a temp workspace for the duration of the test
    // (the RAII guard restores it on drop).
    let workspace = WorkspaceGuard::new("compact-persist");
    let session_id = "20260708-compact-persist";
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability_in(&registry, |_cfg| {
        Arc::new(ReplaceCap) as Arc<dyn Capability>
    });
    let workspace_root = workspace.path().to_path_buf();
    capabilities_core::register_capability_in(&registry, move |_cfg| {
        Arc::new(TestWorkspaceCap(workspace_root.clone())) as Arc<dyn Capability>
    });
    let memory = workspace.memory();
    let store = memory.handle();
    capabilities_core::register_capability_in(&registry, move |_cfg| {
        memory.clone() as Arc<dyn Capability>
    });
    let mut engine = test_engine_with_window_and_registry(1, Some(registry));
    engine.session_id = Some(session_id.into());
    engine.messages = (0..8).map(|i| Message::user(format!("m{i}"))).collect();

    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();
    let outcome = engine
        .run_history_maintenance(HistoryMaintenanceTrigger::Manual, &mut op_rx, &event_tx)
        .await;
    assert!(matches!(
        outcome,
        CompactOutcome::Applied {
            before: 8,
            after: 2
        }
    ));

    // Persisted: the durable session on disk is the COMPACTED history.
    let saved = store
        .load_transcript(session_id)
        .await
        .expect("compacted session must be persisted");
    assert_eq!(saved.len(), 2, "the persisted history is the compacted one");

    // Emitted: the Applied arm refreshes the gauge (ContextUsage) as well as
    // emitting Compacted.
    let mut got_compacted = false;
    let mut got_usage = false;
    while let Ok(ev) = event_rx.try_recv() {
        match ev {
            EngineEvent::Compacted { .. } => got_compacted = true,
            EngineEvent::ContextUsage { .. } => got_usage = true,
            _ => {}
        }
    }
    assert!(got_compacted, "a Compacted event must be emitted");
    assert!(got_usage, "the gauge must be refreshed via ContextUsage");
}

/// A `Replace` from the maintainer is committed: `self.messages` is swapped
/// atomically and a `Compacted` event is emitted. Same path for the auto and
/// manual triggers, so we assert both.
#[tokio::test]
async fn replace_commits_and_emits_compacted() {
    for trigger in [
        HistoryMaintenanceTrigger::Manual,
        HistoryMaintenanceTrigger::AutoAfterTurn,
    ] {
        let mut engine = engine_with(|_cfg| Arc::new(ReplaceCap) as Arc<dyn Capability>);
        let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

        let outcome = engine
            .run_history_maintenance(trigger, &mut op_rx, &event_tx)
            .await;

        assert!(
            matches!(
                outcome,
                CompactOutcome::Applied {
                    before: 8,
                    after: 2
                }
            ),
            "{trigger:?}: a Replace must commit as Applied",
        );
        assert_eq!(engine.messages.len(), 2, "{trigger:?}: history swapped");
        assert!(
            saw_compacted(&mut event_rx),
            "{trigger:?}: a Compacted event must be emitted",
        );
    }
}

/// With no compaction capability loaded there is no maintainer to ask —
/// `Unavailable`, history untouched.
#[tokio::test]
async fn unavailable_without_capability() {
    let registry = Arc::new(capabilities_core::Registry::new());
    let mut engine = test_engine_with_window_and_registry(1, Some(registry));
    engine.messages = (0..8).map(|i| Message::user(format!("m{i}"))).collect();
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = engine
        .run_history_maintenance(HistoryMaintenanceTrigger::Manual, &mut op_rx, &event_tx)
        .await;

    assert!(matches!(outcome, CompactOutcome::Unavailable));
    assert_eq!(engine.messages.len(), 8, "history untouched");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// The maintainer declining (`Unchanged`) leaves history untouched and emits no
/// event — not an error.
#[tokio::test]
async fn unchanged_leaves_history_and_emits_no_event() {
    let mut engine = engine_with(|_cfg| Arc::new(UnchangedCap) as Arc<dyn Capability>);
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = engine
        .run_history_maintenance(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(outcome, CompactOutcome::Unchanged));
    assert_eq!(engine.messages.len(), 8, "history untouched");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A maintainer `Failed` is passed through verbatim (the engine surfaces the
/// maintainer's own wording); history is untouched.
#[tokio::test]
async fn failed_passes_through_reason() {
    let mut engine = engine_with(|_cfg| Arc::new(FailedCap) as Arc<dyn Capability>);
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = engine
        .run_history_maintenance(HistoryMaintenanceTrigger::Manual, &mut op_rx, &event_tx)
        .await;

    let CompactOutcome::Failed { reason } = outcome else {
        panic!("expected a Failed outcome carrying the maintainer's reason");
    };
    assert_eq!(reason, "maintainer said no");
    assert_eq!(engine.messages.len(), 8, "history untouched");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A maintainer that returns an empty `Replace` (a bug) is refused by the
/// engine's transaction-boundary guard — `Failed`, history never wiped, no
/// event.
#[tokio::test]
async fn empty_replace_is_refused_by_engine_guard() {
    let mut engine = engine_with(|_cfg| Arc::new(EmptyCap) as Arc<dyn Capability>);
    let (_op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    let outcome = engine
        .run_history_maintenance(HistoryMaintenanceTrigger::Manual, &mut op_rx, &event_tx)
        .await;

    assert!(
        matches!(outcome, CompactOutcome::Failed { .. }),
        "an empty replacement must be refused, not committed",
    );
    assert_eq!(engine.messages.len(), 8, "conversation never wiped");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A `Cancel` arriving mid-pass drops the (blocked) maintainer future and
/// leaves history untouched — nothing is committed until a Replace lands.
#[tokio::test]
async fn cancel_leaves_history_untouched() {
    let mut engine = engine_with(|_cfg| Arc::new(BlockingCap) as Arc<dyn Capability>);
    let (op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    // Queue the Cancel first; the biased busy-loop polls ops before the future,
    // so the never-resolving maintainer is interrupted rather than awaited.
    op_tx.send(EngineOp::Cancel).await.expect("send cancel op");

    let outcome = engine
        .run_history_maintenance(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            &mut op_rx,
            &event_tx,
        )
        .await;

    assert!(matches!(outcome, CompactOutcome::Cancelled));
    assert_eq!(engine.messages.len(), 8, "history untouched on cancel");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// A `Shutdown` arriving mid-pass drops the maintainer future, leaves history
/// untouched, and asks the caller to end the run loop.
#[tokio::test]
async fn shutdown_leaves_history_untouched() {
    let mut engine = engine_with(|_cfg| Arc::new(BlockingCap) as Arc<dyn Capability>);
    let (op_tx, mut op_rx, event_tx, mut event_rx) = channels();

    op_tx
        .send(EngineOp::Shutdown)
        .await
        .expect("send shutdown op");

    let outcome = engine
        .run_history_maintenance(HistoryMaintenanceTrigger::Manual, &mut op_rx, &event_tx)
        .await;

    assert!(matches!(outcome, CompactOutcome::Shutdown));
    assert_eq!(engine.messages.len(), 8, "history untouched on shutdown");
    assert!(!saw_compacted(&mut event_rx), "no Compacted event");
}

/// The engine hands the maintainer the run state its policy needs: the trigger,
/// the authoritative context window, and a request-shaped `used_tokens`.
#[tokio::test]
async fn engine_populates_maintenance_context() {
    let captured: Arc<Mutex<Option<Captured>>> = Arc::new(Mutex::new(None));
    let for_cap = captured.clone();
    let mut engine = engine_with(move |_cfg| {
        Arc::new(CapturingCap {
            captured: for_cap.clone(),
        }) as Arc<dyn Capability>
    });
    let (_op_tx, mut op_rx, event_tx, _event_rx) = channels();

    let outcome = engine
        .run_history_maintenance(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            &mut op_rx,
            &event_tx,
        )
        .await;
    assert!(matches!(outcome, CompactOutcome::Unchanged));

    let seen = captured
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .expect("maintain was called");
    assert_eq!(seen.trigger, HistoryMaintenanceTrigger::AutoAfterTurn);
    assert_eq!(seen.context_window, 1, "the engine's authoritative window");
    assert!(
        seen.used_tokens > 0,
        "a request-shaped estimate of the 8-message history",
    );
}
