//! Session tests of the capability lifecycle: reset, turn cleanup, shutdown, and a panic in one.

use capabilities_core::{Hooks, RecoverPoisonedLock};

use super::*;

struct PanickingLifecycleCap;

#[async_trait::async_trait]
impl capabilities_core::Capability for PanickingLifecycleCap {
    fn name(&self) -> &'static str {
        "panicking-lifecycle"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for PanickingLifecycleCap {
    async fn reset_session(&self, _source: SessionSource) {
        panic!("reset panic");
    }

    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        panic!("shutdown panic");
    }
}

struct FullLifecycleCountingCap {
    resets: Arc<std::sync::atomic::AtomicUsize>,
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl capabilities_core::Capability for FullLifecycleCountingCap {
    fn name(&self) -> &'static str {
        "full-lifecycle-counting"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for FullLifecycleCountingCap {
    async fn reset_session(&self, _source: SessionSource) {
        self.resets
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.shutdowns
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test]
async fn lifecycle_panics_do_not_skip_peer_reset_or_shutdown() {
    let resets = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let agent = test_agent_with_capabilities(vec![
        Arc::new(PanickingLifecycleCap),
        Arc::new(FullLifecycleCountingCap {
            resets: resets.clone(),
            shutdowns: shutdowns.clone(),
        }),
    ]);
    let (_op_tx, mut event_rx, agent_task) = agent.start();

    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    agent_task.request_shutdown();
    agent_task
        .await
        .expect("a panicking lifecycle peer must not fail AgentTask");

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
}

struct TurnCleanupOrderingCap {
    started: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    cleaned: Arc<std::sync::atomic::AtomicBool>,
    shutdown_before_cleanup: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl capabilities_core::Capability for TurnCleanupOrderingCap {
    fn name(&self) -> &'static str {
        "turn-cleanup-ordering"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::TurnHooks for TurnCleanupOrderingCap {
    async fn before_turn(
        &self,
        _ctx: &capabilities_core::CapabilityContext,
    ) -> Result<(), capabilities_core::TurnAbort> {
        if let Some(started) = self.started.lock().recover_poisoned().take() {
            let _ = started.send(());
        }
        Ok(())
    }

    async fn after_turn(&self, _ctx: &capabilities_core::CapabilityContext) {
        tokio::task::yield_now().await;
        self.cleaned
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for TurnCleanupOrderingCap {
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        if !self.cleaned.load(std::sync::atomic::Ordering::SeqCst) {
            self.shutdown_before_cleanup
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

#[tokio::test]
async fn out_of_band_shutdown_joins_turn_cleanup_before_capability_shutdown() {
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let cleaned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shutdown_before_cleanup = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let capability: Arc<dyn capabilities_core::Capability> = Arc::new(TurnCleanupOrderingCap {
        started: Mutex::new(Some(started_tx)),
        cleaned: cleaned.clone(),
        shutdown_before_cleanup: shutdown_before_cleanup.clone(),
    });
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(PendingModel))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let agent = Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "pending-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle is valid"),
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: "wait".to_string(),
            images: Vec::new(),
        })
        .await
        .expect("agent accepts turn");
    started_rx.await.expect("turn reaches before_turn");

    agent_task.request_shutdown();
    tokio::time::timeout(std::time::Duration::from_secs(2), agent_task)
        .await
        .expect("turn cancellation and cleanup are bounded")
        .expect("agent shutdown remains clean");

    assert!(cleaned.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!shutdown_before_cleanup.load(std::sync::atomic::Ordering::SeqCst));
}

struct BlockingTurnCleanupCap {
    before_started: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    after_started: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release_after: Arc<tokio::sync::Notify>,
    cleaned: Arc<std::sync::atomic::AtomicBool>,
    shutdown_before_cleanup: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl capabilities_core::Capability for BlockingTurnCleanupCap {
    fn name(&self) -> &'static str {
        "blocking-turn-cleanup"
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            lifecycle: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl capabilities_core::TurnHooks for BlockingTurnCleanupCap {
    async fn before_turn(
        &self,
        _ctx: &capabilities_core::CapabilityContext,
    ) -> Result<(), capabilities_core::TurnAbort> {
        if let Some(started) = self.before_started.lock().recover_poisoned().take() {
            let _ = started.send(());
        }
        Ok(())
    }

    async fn after_turn(&self, _ctx: &capabilities_core::CapabilityContext) {
        if let Some(started) = self.after_started.lock().recover_poisoned().take() {
            let _ = started.send(());
        }
        self.release_after.notified().await;
        self.cleaned
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl capabilities_core::Lifecycle for BlockingTurnCleanupCap {
    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        if !self.cleaned.load(std::sync::atomic::Ordering::SeqCst) {
            self.shutdown_before_cleanup
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

#[tokio::test]
async fn out_of_band_shutdown_preserves_blocked_normal_after_turn_cleanup() {
    let (after_started_tx, after_started_rx) = tokio::sync::oneshot::channel();
    let release_after = Arc::new(tokio::sync::Notify::new());
    let cleaned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shutdown_before_cleanup = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let capability: Arc<dyn capabilities_core::Capability> = Arc::new(BlockingTurnCleanupCap {
        before_started: Mutex::new(None),
        after_started: Mutex::new(Some(after_started_tx)),
        release_after: release_after.clone(),
        cleaned: cleaned.clone(),
        shutdown_before_cleanup: shutdown_before_cleanup.clone(),
    });
    let agent = test_agent_with_capability(capability);
    let (op_tx, mut event_rx, mut agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: "finish".to_string(),
            images: Vec::new(),
        })
        .await
        .expect("agent accepts turn");
    after_started_rx
        .await
        .expect("normal turn reaches after_turn");

    agent_task.request_shutdown();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut agent_task)
            .await
            .is_err(),
        "capability shutdown must remain behind blocked normal after_turn cleanup"
    );
    release_after.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(2), agent_task)
        .await
        .expect("turn cleanup and agent shutdown are bounded")
        .expect("agent shutdown remains clean");

    assert!(cleaned.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!shutdown_before_cleanup.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn out_of_band_shutdown_preserves_cleanup_after_ordinary_cancel() {
    let (before_started_tx, before_started_rx) = tokio::sync::oneshot::channel();
    let (after_started_tx, after_started_rx) = tokio::sync::oneshot::channel();
    let release_after = Arc::new(tokio::sync::Notify::new());
    let cleaned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shutdown_before_cleanup = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let capability: Arc<dyn capabilities_core::Capability> = Arc::new(BlockingTurnCleanupCap {
        before_started: Mutex::new(Some(before_started_tx)),
        after_started: Mutex::new(Some(after_started_tx)),
        release_after: release_after.clone(),
        cleaned: cleaned.clone(),
        shutdown_before_cleanup: shutdown_before_cleanup.clone(),
    });
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(Arc::new(PendingModel))
            .system_prompt("sys")
            .capabilities(vec![capability])
            .build()
            .expect("test agent has a model"),
    );
    let agent = Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "pending-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle is valid"),
    );
    let (op_tx, mut event_rx, mut agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: "wait".to_string(),
            images: Vec::new(),
        })
        .await
        .expect("agent accepts turn");
    before_started_rx.await.expect("turn reaches before_turn");
    op_tx.send(AgentOp::Cancel).await.expect("cancel is queued");
    after_started_rx
        .await
        .expect("cancel path reaches after_turn");

    agent_task.request_shutdown();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), &mut agent_task)
            .await
            .is_err(),
        "out-of-band shutdown must not steal the first cleanup waiter's ownership"
    );
    release_after.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(2), agent_task)
        .await
        .expect("turn cleanup and agent shutdown are bounded")
        .expect("agent shutdown remains clean");

    assert!(cleaned.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!shutdown_before_cleanup.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn agent_shutdown_awaits_capability_teardown() {
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let agent = test_agent_with_capability(Arc::new(ShutdownCountingCap {
        shutdowns: shutdowns.clone(),
    }));
    let (op_tx, mut event_rx, agent_task) = agent.start();

    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    op_tx.send(AgentOp::Shutdown).await.unwrap();
    agent_task.await.unwrap();
    assert!(event_rx.recv().await.is_none());
    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn out_of_band_shutdown_awaits_teardown_without_an_agent_op() {
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let agent = test_agent_with_capability(Arc::new(ShutdownCountingCap {
        shutdowns: shutdowns.clone(),
    }));
    let (_op_tx, _event_rx, agent_task) = agent.start();

    // Request immediately, before the op loop has to reach its ordinary FIFO.
    agent_task.request_shutdown();
    tokio::time::timeout(std::time::Duration::from_secs(1), agent_task)
        .await
        .expect("out-of-band shutdown must not wait for an AgentOp")
        .expect("agent task should finish cleanly");

    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn agent_start_establishes_a_capability_session_boundary() {
    let resets = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let agent = test_agent_with_capability(Arc::new(ResetCountingCap {
        resets: resets.clone(),
    }));

    let (op_tx, _event_rx, agent_task) = agent.start();
    op_tx.send(AgentOp::Shutdown).await.unwrap();
    agent_task.await.unwrap();

    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 1);
}
