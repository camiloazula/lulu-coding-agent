#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::{Arc, Mutex, PoisonError};

use crate::{build_agent, AgentBundle};
use model::{Message, ModelRef, ProviderName};
use tokio::sync::mpsc;

use super::support::{build_main_agent_options, BusyDisposition, CompactOutcome, TurnFlow};
use super::*;

// A real bundle built offline: `build_agent` only constructs a provider
// client (no network) and discovers the built-in capabilities, so this is
// a fast, deterministic way to get an `Agent` for the busy-op tests.
fn test_agent() -> Agent {
    let bundle = build_agent(build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    ))
    .expect("valid test bundle");
    Agent::new(bundle)
}

/// An agent whose model reports the given context window — set via the
/// per-model `context_window` config (there's no runtime override anymore).
#[expect(dead_code, reason = "no test calls it")]
fn test_agent_with_window(window: usize) -> Agent {
    test_agent_with_window_and_registry(window, None)
}

fn test_agent_with_window_and_registry(
    window: usize,
    registry: Option<Arc<capabilities_core::Registry>>,
) -> Agent {
    let mut cfg = config::Config::default();
    cfg.set_model_settings(
        &"openai:test-model".parse().unwrap(),
        model::ModelSettings {
            context_window: Some(window),
            ..model::ModelSettings::default()
        },
    );
    let mut opts = build_main_agent_options(Some("openai:test-model".parse().unwrap()), cfg, None);
    opts.registry = registry;
    let bundle = build_agent(opts).expect("valid test bundle");
    Agent::new(bundle)
}

struct TextModel {
    text: String,
    context_window: usize,
}

struct PendingModel;

#[async_trait::async_trait]
impl model::Model for PendingModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "pending-test-model"
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::pending())
    }
}

#[async_trait::async_trait]
impl model::Model for TextModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "text-test-model"
    }

    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(self.context_window, model::LimitSource::Engine)
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Ok(model::CompletionResponse {
            message: Message::assistant_text(self.text.clone()),
            usage: model::Usage::default(),
            stop_reason: model::StopReason::EndTurn,
        })
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        let events = vec![
            Ok(model::StreamEvent::TextDelta(self.text.clone())),
            Ok(model::StreamEvent::Done {
                usage: model::Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ];
        Box::pin(futures::stream::iter(events))
    }
}

struct ResetCountingCap {
    resets: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl capabilities_core::Capability for ResetCountingCap {
    fn name(&self) -> &'static str {
        "reset-counting"
    }
    async fn reset_session(&self, _source: SessionSource) {
        tokio::task::yield_now().await;
        self.resets
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

struct ShutdownCountingCap {
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
}

struct PanickingLifecycleCap;

#[async_trait::async_trait]
impl capabilities_core::Capability for PanickingLifecycleCap {
    fn name(&self) -> &'static str {
        "panicking-lifecycle"
    }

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

    async fn reset_session(&self, _source: SessionSource) {
        self.resets
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.shutdowns
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl capabilities_core::Capability for ShutdownCountingCap {
    fn name(&self) -> &'static str {
        "shutdown-counting"
    }

    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        tokio::task::yield_now().await;
        self.shutdowns
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn test_agent_with_capability(capability: Arc<dyn capabilities_core::Capability>) -> Agent {
    test_agent_with_capabilities(vec![capability])
}

fn test_agent_with_capabilities(
    capabilities: Vec<Arc<dyn capabilities_core::Capability>>,
) -> Agent {
    let model = Arc::new(TextModel {
        text: "ok".to_string(),
        context_window: 8_192,
    });
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
            None,
            test_workspace_dirs(),
        )
        .expect("test bundle has unambiguous singleton resources"),
    )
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

    async fn before_turn(&self, _ctx: &capabilities_core::CapabilityContext) -> Result<(), String> {
        if let Some(started) = self
            .started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = started.send(());
        }
        Ok(())
    }

    async fn after_turn(&self, _ctx: &capabilities_core::CapabilityContext) {
        tokio::task::yield_now().await;
        self.cleaned
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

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

    async fn before_turn(&self, _ctx: &capabilities_core::CapabilityContext) -> Result<(), String> {
        if let Some(started) = self
            .before_started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = started.send(());
        }
        Ok(())
    }

    async fn after_turn(&self, _ctx: &capabilities_core::CapabilityContext) {
        if let Some(started) = self
            .after_started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = started.send(());
        }
        self.release_after.notified().await;
        self.cleaned
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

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

    // Request immediately, before the reactor has to reach its ordinary FIFO.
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

/// A capability that records the source of every boundary it is told of.
struct SourceLogCap(Arc<Mutex<Vec<SessionSource>>>);

#[async_trait::async_trait]
impl capabilities_core::Capability for SourceLogCap {
    fn name(&self) -> &'static str {
        "source-log"
    }
    async fn reset_session(&self, source: SessionSource) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(source);
    }
}

#[tokio::test]
async fn only_loading_a_session_is_a_resume_boundary() {
    let workspace = WorkspaceGuard::new("session-source");
    let sources = Arc::new(Mutex::new(Vec::new()));
    let memory = workspace.memory();
    memory
        .handle()
        .save_transcript(
            "20260926-saved",
            &[Message::user("hi")],
            "text-test-model",
            ".",
        )
        .await
        .unwrap();
    let agent = test_agent_with_text_model_and_capabilities(
        "ok",
        8_192,
        vec![workspace.path().to_path_buf()],
        vec![memory, Arc::new(SourceLogCap(sources.clone()))],
    );
    let (op_tx, mut event_rx, agent_task) = agent.start();

    let (reply, loaded) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::LoadSession {
            session_id: "20260926-saved".to_string(),
            reply,
        })
        .await
        .unwrap();
    loaded.await.unwrap().expect("the session loads");
    op_tx.send(AgentOp::NewSession).await.unwrap();
    let (reply, reset) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ResetSession {
            session_id: "20260926-saved".to_string(),
            reply,
        })
        .await
        .unwrap();
    reset.await.unwrap();
    op_tx.send(AgentOp::Shutdown).await.unwrap();
    while event_rx.recv().await.is_some() {}
    agent_task.await.unwrap();

    assert_eq!(
        *sources.lock().unwrap_or_else(PoisonError::into_inner),
        vec![
            SessionSource::New,
            SessionSource::Resume,
            SessionSource::New,
            SessionSource::New
        ],
        "the agent starting, a load, a new session, a reset"
    );
}

#[tokio::test]
async fn only_current_model_metadata_completion_refreshes_context_usage() {
    let agent = test_agent_with_text_model("ok", 32_768);
    let (op_tx, mut event_rx, agent_task) = agent.start();

    let initial = event_rx
        .recv()
        .await
        .expect("startup usage should be emitted");
    assert!(matches!(
        initial,
        AgentEvent::ContextUsage {
            window_tokens: 32_768,
            ..
        }
    ));

    op_tx
        .send(AgentOp::ModelMetadataReady {
            generation: 0,
            session_id: String::new(),
        })
        .await
        .unwrap();
    op_tx
        .send(AgentOp::ModelMetadataReady {
            generation: 1,
            session_id: String::new(),
        })
        .await
        .unwrap();

    let event = tokio::time::timeout(std::time::Duration::from_secs(1), event_rx.recv())
        .await
        .expect("current metadata completion should refresh usage")
        .expect("agent event channel should remain open");
    assert!(matches!(
        event,
        AgentEvent::ContextUsage {
            window_tokens: 32_768,
            ..
        }
    ));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(25), event_rx.recv())
            .await
            .is_err(),
        "stale metadata completion must not emit a second refresh"
    );

    op_tx.send(AgentOp::Shutdown).await.unwrap();
    agent_task.await.unwrap();
}

fn test_agent_with_text_model(text: impl Into<String>, context_window: usize) -> Agent {
    test_agent_with_text_model_in(text, context_window, test_workspace_dirs())
}

/// A workspace root for agents whose tests save nothing: one fixed directory
/// under the system temp dir, so no test depends on (or writes under) the
/// working directory. Tests that persist use a [`WorkspaceGuard`] instead.
fn test_workspace_dirs() -> Vec<std::path::PathBuf> {
    let root = std::env::temp_dir().join("lulu-agent-session-tests");
    std::fs::create_dir_all(&root).expect("create shared test workspace");
    vec![root]
}

fn test_agent_with_text_model_in(
    text: impl Into<String>,
    context_window: usize,
    workspace_dirs: Vec<std::path::PathBuf>,
) -> Agent {
    test_agent_with_text_model_and_capabilities(text, context_window, workspace_dirs, Vec::new())
}

/// A text-model agent whose bundle loads `capabilities`, e.g. a memory
/// capability on a temporary transcript directory.
fn test_agent_with_text_model_and_capabilities(
    text: impl Into<String>,
    context_window: usize,
    workspace_dirs: Vec<std::path::PathBuf>,
    capabilities: Vec<Arc<dyn capabilities_core::Capability>>,
) -> Agent {
    let model = Arc::new(TextModel {
        text: text.into(),
        context_window,
    });
    test_agent_with_model_and_capabilities(model, workspace_dirs, capabilities)
}

fn test_agent_with_model_and_capabilities(
    model: Arc<dyn model::Model>,
    workspace_dirs: Vec<std::path::PathBuf>,
    capabilities: Vec<Arc<dyn capabilities_core::Capability>>,
) -> Agent {
    let runner = Arc::new(
        crate::Runner::<crate::CapabilityContext, String>::builder()
            .model_arc(model)
            .system_prompt("sys")
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    Agent::new(
        AgentBundle::new(
            runner,
            Arc::new(config::Config::default()),
            Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
            None,
            workspace_dirs,
        )
        .expect("test bundle has unambiguous singleton resources"),
    )
}

#[tokio::test]
async fn status_slash_is_listed_and_renders_report() {
    let mut agent = test_agent_with_text_model("ok", 8192);
    let (event_tx, _event_rx) = mpsc::channel(1);
    let (_op_tx, mut op_rx) = mpsc::channel(1);

    assert!(agent
        .slash_command_list("")
        .iter()
        .any(|command| command.name == "status"));

    let outcome = agent
        .run_slash("", "status", "", &mut op_rx, &event_tx)
        .await
        .expect("status slash succeeds");
    let capabilities_core::SlashOutcome::SysMsg(text) = outcome else {
        panic!("status should render a system message");
    };

    assert!(text.contains("## Project"));
    assert!(text.contains("## Model"));
    assert!(text.contains("## Checks"));
    assert!(!text.contains("# /status"));
}

#[tokio::test]
async fn status_snapshot_op_reads_the_live_bundle_workspace_and_model() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let root =
        std::env::temp_dir().join(format!("lulu-agent-status-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let agent = test_agent_with_text_model_in("ok", 8192, vec![root.clone()]);
    let (op_tx, _event_rx, _agent_task) = agent.start();
    let (reply, response) = tokio::sync::oneshot::channel();

    op_tx
        .send(AgentOp::StatusSnapshot {
            session_id: String::new(),
            reply,
        })
        .await
        .unwrap();
    let report = response.await.unwrap();

    let row = |field: &str| {
        report
            .workspace
            .iter()
            .find(|row| row.field == field)
            .map(|row| row.value.as_str())
    };
    assert_eq!(
        row("cwd"),
        root.file_name().and_then(std::ffi::OsStr::to_str)
    );
    // `id` is the canonical `provider:id` rendering of the selection; the bare
    // name is reported separately as `model`.
    assert!(report
        .model
        .iter()
        .any(|row| row.field == "id" && row.value == "openai:text-test-model"));
    assert!(report
        .model
        .iter()
        .any(|row| row.field == "model" && row.value == "text-test-model"));

    op_tx.send(AgentOp::Shutdown).await.unwrap();
    std::fs::remove_dir_all(root).ok();
}

/// Reports the provider the agent's detached context carried, proving
/// `/status` rows come from the bundle with live run state.
struct StatusRowCap;

impl capabilities_core::Capability for StatusRowCap {
    fn name(&self) -> &'static str {
        "status-row-test"
    }

    fn status_rows(
        &self,
        ctx: &capabilities_core::CapabilityContext,
    ) -> Vec<capabilities_core::StatusRow> {
        vec![capabilities_core::StatusRow::new(
            "seen provider",
            ctx.provider.as_ref().map_or("none", ProviderName::as_str),
        )]
    }
}

#[tokio::test]
async fn status_snapshot_includes_capability_rows_from_the_bundle() {
    let agent = test_agent_with_capability(Arc::new(StatusRowCap));
    let report = agent.bundle.status_report("").await;

    assert_eq!(
        report.capabilities,
        vec![
            capabilities_core::StatusRow::new("profile", "agents"),
            capabilities_core::StatusRow::new("seen provider", "none")
        ]
    );
    let markdown = report.to_markdown();
    assert!(markdown.contains("## Capabilities"));
    assert!(markdown.contains("| seen provider | none |"));
}

/// `/context`, the text a headless frontend (ACP, one-shot) shows, carries
/// the plan beside the breakdown, from the bundle's own model.
#[tokio::test]
async fn the_context_text_shows_what_each_part_of_a_request_may_take() {
    let agent = test_agent();
    let markdown = agent.bundle.context_breakdown("").await.to_markdown();
    assert!(markdown.contains("| Plan | May take |"), "{markdown}");
    for field in ["Reply room", "Thinking allowance", "Tool result cap"] {
        assert!(
            markdown.contains(&format!("| {field} |")),
            "{field} in {markdown}"
        );
    }
}

const MOCK_SLASH: &[capabilities_core::SlashCmd] = &[capabilities_core::SlashCmd {
    name: "mock",
    desc: "Run the mock command",
    aliases: &["m"],
    input_hint: Some("value"),
    starts_model_turn: false,
}];

struct DynamicSlashCap;

#[async_trait::async_trait]
impl capabilities_core::Capability for DynamicSlashCap {
    fn name(&self) -> &'static str {
        "dynamic-slash-test"
    }

    fn kind(&self) -> capabilities_core::CapabilityKind {
        capabilities_core::CapabilityKind::Mandatory
    }

    fn slash_commands(&self) -> &[capabilities_core::SlashCmd] {
        MOCK_SLASH
    }

    fn dynamic_slash_commands(
        &self,
        _ctx: &capabilities_core::CapabilityContext,
    ) -> Vec<capabilities_core::SlashCommandSpec> {
        vec![
            capabilities_core::SlashCommandSpec::new("dynamic", "Run a dynamic command")
                .input_hint("optional instructions")
                .model_turn(),
        ]
    }

    async fn handle_slash(
        &self,
        verb: &str,
        arg: &str,
        _ctx: &capabilities_core::CapabilityContext,
    ) -> capabilities_core::SlashOutcome {
        match verb {
            "mock" => capabilities_core::SlashOutcome::SysMsg(format!("mock: {arg}")),
            "dynamic" => capabilities_core::SlashOutcome::Chat(format!("chat: {arg}")),
            _ => capabilities_core::SlashOutcome::Unhandled,
        }
    }
}

#[tokio::test]
async fn headless_slash_metadata_and_chat_outcome_are_preserved() {
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability(&registry, |_| Arc::new(DynamicSlashCap));
    let mut agent = test_agent_with_window_and_registry(8_192, Some(registry));
    let commands = agent.slash_command_list("");

    let mock = commands
        .iter()
        .find(|command| command.name == "mock")
        .expect("static command should be listed");
    assert_eq!(mock.aliases, ["m"]);
    assert_eq!(mock.input_hint.as_deref(), Some("value"));
    let dynamic = commands
        .iter()
        .find(|command| command.name == "dynamic")
        .expect("dynamic command should be listed");
    assert_eq!(dynamic.input_hint.as_deref(), Some("optional instructions"));
    assert!(dynamic.starts_model_turn);
    assert!(!mock.starts_model_turn);

    let (event_tx, _event_rx) = mpsc::channel(1);
    let (_op_tx, mut op_rx) = mpsc::channel(1);
    let outcome = agent
        .run_slash("", "dynamic", "details", &mut op_rx, &event_tx)
        .await
        .expect("dynamic slash should succeed");
    assert!(matches!(
        outcome,
        capabilities_core::SlashOutcome::Chat(ref text) if text == "chat: details"
    ));

    let outcome = agent
        .run_slash("", "m", "alias", &mut op_rx, &event_tx)
        .await
        .expect("static alias should resolve to its canonical handler");
    assert!(matches!(
        outcome,
        capabilities_core::SlashOutcome::SysMsg(ref text) if text == "mock: alias"
    ));
}

#[tokio::test]
async fn model_swap_emits_context_usage_for_the_new_window() {
    let agent = test_agent();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    let model_id: ModelRef = "openai:new-window-model".parse().unwrap();
    let mut cfg = config::Config::default();
    cfg.set_model_settings(
        &model_id,
        model::ModelSettings {
            context_window: Some(65_536),
            ..model::ModelSettings::default()
        },
    );
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();

    op_tx
        .send(AgentOp::SetModel {
            session_id: String::new(),
            model: model_id.clone(),
            cfg: Some(cfg),
            reply: reply_tx,
        })
        .await
        .expect("model swap op should send");

    assert_eq!(
        reply_rx
            .await
            .expect("model swap reply should arrive")
            .expect("model swap should succeed"),
        Some(model_id.clone())
    );
    let mut events = Vec::new();
    for _ in 0..2 {
        events.push(
            tokio::time::timeout(std::time::Duration::from_secs(2), event_rx.recv())
                .await
                .expect("context refresh should not wait for another turn")
                .expect("agent event channel should stay open"),
        );
    }
    let event = events.pop().expect("two events");
    // The switch is said first, with the model it replaced, for the trace.
    assert!(
        matches!(
            &events[0],
            AgentEvent::ModelChanged { is: Some(is), was }
                if *is == model_id && was.as_ref() != Some(is)
        ),
        "{events:?}"
    );
    assert!(matches!(
        event,
        AgentEvent::ContextUsage {
            window_tokens: 65_536,
            ..
        }
    ));

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

/// A selection names a provider by a free-form name, so a typo parses: the
/// swap is refused with the providers that exist, and the agent keeps its model.
#[tokio::test]
async fn a_swap_to_an_unconfigured_provider_is_refused_naming_the_configured_ones() {
    let agent = test_agent();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::SetModel {
            session_id: String::new(),
            model: "opneai:gpt-5".parse().unwrap(),
            cfg: Some({
                let mut cfg = config::Config::default();
                cfg.provider_mut(&ProviderName::openai());
                cfg
            }),
            reply: reply_tx,
        })
        .await
        .expect("model swap op should send");
    let error = reply_rx
        .await
        .expect("a reply arrives")
        .expect_err("an unknown provider is refused");
    assert!(error.contains("no provider named \"opneai\""), "{error}");
    assert!(
        error.contains("openai"),
        "the configured names are listed: {error}"
    );
    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

// The former invalid-model-request test is gone. `AgentOp::SetModel` carries a
// `ModelRef`, so "", "openai:" and "model with spaces" cannot be sent to the
// agent at all — each is rejected by `ModelRef`'s parse at the frontend that
// accepted the text. A well-formed name no provider answers to parses, and is
// refused by `SetModel` itself (below). See `model::provider`'s parse tests.

// `rebuild_preserves_typed_model_resolution_error_details` is gone: a rebuild
// cannot fail on provider routing any more. `build_main_agent_options` takes an
// `Option<ModelRef>`; a provider the config does not know resolves to a handle
// that names the problem on every request (`providers::resolver::protocol_for`).

#[tokio::test]
async fn rebuild_awaits_shutdown_for_a_disabled_capability() {
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let capability: Arc<dyn capabilities_core::Capability> = Arc::new(ShutdownCountingCap {
        shutdowns: shutdowns.clone(),
    });
    let registry = Arc::new(capabilities_core::Registry::new());
    let registered = capability.clone();
    capabilities_core::register_capability(&registry, move |_| registered.clone());

    let mut initial = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    );
    initial.registry = Some(registry.clone());
    let bundle = build_agent(initial).expect("initial capability bundle builds");
    let mut agent = Agent::new(bundle);

    let mut disabled = config::Config::default();
    disabled
        .capabilities
        .entry(capability.name().to_string())
        .or_default()
        .enabled = false;
    let mut replacement = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        disabled,
        Some(&agent.bundle),
    );
    replacement.registry = Some(registry);

    agent
        .rebuild_and_adopt(replacement, "test rebuild", "")
        .await
        .expect("disabling a capability rebuilds successfully");
    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
}

struct BlockingConfigureCap {
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    shutdowns: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl capabilities_core::Capability for BlockingConfigureCap {
    fn name(&self) -> &'static str {
        "blocking-configure"
    }

    fn kind(&self) -> capabilities_core::CapabilityKind {
        capabilities_core::CapabilityKind::Open
    }

    fn configure(&self, _cfg: &config::Config) {
        if let Some(entered) = self
            .entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = entered.send(());
        }
        let _ = self
            .release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv();
    }

    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        self.shutdowns
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test]
async fn shutdown_joins_and_retires_an_in_progress_candidate_build() {
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let shutdowns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let capability: Arc<dyn capabilities_core::Capability> = Arc::new(BlockingConfigureCap {
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(release_rx),
        shutdowns: shutdowns.clone(),
    });
    let registry = Arc::new(capabilities_core::Registry::new());
    let registered = capability.clone();
    capabilities_core::register_capability(&registry, move |_| registered.clone());

    let mut initial_cfg = config::Config::default();
    initial_cfg
        .capabilities
        .entry(capability.name().to_string())
        .or_default()
        .enabled = false;
    let mut initial = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        initial_cfg,
        None,
    );
    initial.registry = Some(registry);
    let agent = Agent::new(build_agent(initial).expect("disabled initial bundle builds"));
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let mut enabled_cfg = config::Config::default();
    enabled_cfg
        .capabilities
        .entry(capability.name().to_string())
        .or_default()
        .enabled = true;
    let (reply, _reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReloadConfig {
            session_id: String::new(),
            cfg: enabled_cfg,
            renames: Vec::new(),
            reply,
        })
        .await
        .expect("agent accepts candidate rebuild");
    entered_rx
        .await
        .expect("candidate configure reaches its barrier");

    agent_task.request_shutdown();
    release_tx.send(()).expect("release candidate configure");
    tokio::time::timeout(std::time::Duration::from_secs(2), agent_task)
        .await
        .expect("shutdown joins the build and candidate lifecycle")
        .expect("agent shutdown remains clean");

    assert_eq!(shutdowns.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A reload that drops the selected model's provider (the user deleted it)
/// leaves the agent with no model, not with a handle that fails every turn
/// naming a provider that is gone; a reload that keeps it keeps the model.
#[tokio::test]
async fn a_reload_without_the_models_provider_leaves_no_model() {
    let groq = ProviderName::new("Groq").unwrap();
    let mut with_groq = config::Config {
        model: Some("Groq:llama".parse().unwrap()),
        ..config::Config::default()
    };
    with_groq.providers.insert(
        groq.clone(),
        config::schema::ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            ..Default::default()
        },
    );
    let initial =
        build_main_agent_options(Some("Groq:llama".parse().unwrap()), with_groq.clone(), None);
    let agent = Agent::new(build_agent(initial).expect("the initial bundle builds"));
    let (op_tx, mut event_rx, agent_task) = agent.start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let reload = |cfg: config::Config| {
        let op_tx = op_tx.clone();
        async move {
            let (reply, reply_rx) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::ReloadConfig {
                    session_id: String::new(),
                    cfg,
                    renames: Vec::new(),
                    reply,
                })
                .await
                .expect("the agent takes the reload");
            reply_rx.await.expect("a reply arrives")
        }
    };

    // Another change keeps the selection.
    let kept = reload(with_groq.clone()).await.expect("the reload applies");
    assert_eq!(
        kept.map(|model| model.to_string()).as_deref(),
        Some("Groq:llama")
    );

    // Deleting its provider (and the model with it) leaves none.
    let mut without = with_groq;
    without.providers.remove(&groq);
    without.model = None;
    let after = reload(without).await.expect("the reload applies");
    assert_eq!(after, None, "no model, not the deleted provider's");

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn rebuild_distinguishes_unexpected_capability_panics() {
    let registry = Arc::new(capabilities_core::Registry::new());
    capabilities_core::register_capability(
        &registry,
        |_| -> Arc<dyn capabilities_core::Capability> {
            panic!("broken capability factory");
        },
    );
    let mut agent = test_agent();
    let mut opts = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        config::Config::default(),
        None,
    );
    opts.registry = Some(registry);

    let error = agent
        .rebuild_and_adopt(opts, "failed to apply config change", "")
        .await
        .expect_err("capability panic must fail the rebuild task");

    assert!(error.starts_with("agent build task failed unexpectedly: "));
    assert!(!error.starts_with("failed to apply config change: "));
    assert_eq!(agent.bundle.model_label(), "openai:test-model");
}

struct WorkspaceGuard {
    root: std::path::PathBuf,
}

impl WorkspaceGuard {
    fn new(label: &str) -> Self {
        // The clock alone is not unique: parallel tests with one label can
        // read the same coarse timestamp and share (then delete) a directory.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "lulu-agent-{label}-{}-{nanos}-{serial}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }

    fn path(&self) -> &std::path::Path {
        &self.root
    }

    /// The memory capability on this workspace's private transcript
    /// directory, never the user's home.
    fn memory(&self) -> Arc<capability_memory::MemoryCapability> {
        Arc::new(capability_memory::MemoryCapability::with_file_backend(
            self.root.join("session-records"),
        ))
    }

    /// A text-model agent on this workspace whose bundle loads its memory.
    fn agent_with_memory(
        &self,
        text: impl Into<String>,
        context_window: usize,
    ) -> (Agent, Arc<dyn capabilities_core::SessionMemory>) {
        let memory = self.memory();
        let handle = memory.handle();
        let agent = test_agent_with_text_model_and_capabilities(
            text,
            context_window,
            vec![self.root.clone()],
            vec![memory],
        );
        (agent, handle)
    }
}

impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

mod busy;
mod compaction;
mod denials;
mod first_reading;
mod limits_reread;
mod live_settings;
mod memory_limit;
mod record;
mod registries;
mod rename_effort;
mod shell;
mod stopped_jobs;
mod turns;
mod working_set;

/// A saved default reaches new sessions only: a rebuild with another default
/// profile leaves a running session that never chose one where it was, says
/// so, and keeps the choice of one that did.
#[tokio::test]
async fn a_new_default_reaches_new_sessions_and_a_running_one_keeps_its_own() {
    let mut agent = test_agent();
    let was = config::Config::default().profile();
    let new = *config::Profile::ALL
        .iter()
        .find(|profile| **profile != was)
        .expect("another profile");
    let chosen = *config::Profile::ALL
        .iter()
        .find(|profile| **profile != was && **profile != new)
        .expect("a third profile");
    let states = agent.bundle.session_states();
    let _ = states.get("running");
    states
        .get("chose")
        .set_live_setting(capabilities_core::PROFILE_SETTING, chosen.as_str());

    let mut cfg = config::Config::default();
    cfg.set_profile(new);
    let opts = build_main_agent_options(
        Some("openai:test-model".parse().unwrap()),
        cfg,
        Some(&agent.bundle),
    );
    agent
        .rebuild_and_adopt(opts, "failed to apply config change", "")
        .await
        .expect("the rebuild applies");

    let profile = |session: &str| agent.bundle.session_setting(session, "profile");
    assert_eq!(
        profile("running"),
        Some(was.as_str()),
        "kept what it ran at"
    );
    assert_eq!(profile("chose"), Some(chosen.as_str()), "its own choice");
    assert_eq!(
        profile("new"),
        Some(new.as_str()),
        "a new session: the new default"
    );
    let kept: Vec<_> = agent
        .after_rebuild
        .iter()
        .map(|event| match event {
            AgentEvent::SessionSettingKept {
                session_id,
                name,
                value,
                provider,
            } => (
                session_id.as_str(),
                name.as_str(),
                value.as_str(),
                provider.clone(),
            ),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kept, [("running", "profile", was.as_str(), None)]);
}

/// A capability whose tools are found after the bundle is built, as an MCP
/// server's are: `late` is empty until a test publishes some and moves the
/// generation.
struct LateToolsCap {
    late: Arc<Mutex<Vec<String>>>,
    generation: Arc<AtomicU64>,
    /// How many bundle builds configured it: one per build.
    builds: Arc<AtomicU64>,
}

impl LateToolsCap {
    fn publish(late: &Mutex<Vec<String>>, generation: &AtomicU64, name: &str) {
        late.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(name.to_string());
        generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl capabilities_core::Capability for LateToolsCap {
    fn name(&self) -> &'static str {
        "late-tools"
    }

    fn tools(&self) -> Vec<model::Tool<capabilities_core::CapabilityContext>> {
        self.late
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|name| {
                model::Tool::from_def(
                    model::ToolDef::new(
                        name.clone(),
                        "A tool found late.",
                        serde_json::json!({"type": "object", "properties": {}}),
                    )
                    .deferred(),
                    |_ctx, _args| async { Ok("done".to_string()) },
                )
            })
            .collect()
    }

    fn tools_generation(&self) -> u64 {
        self.generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn configure(&self, _cfg: &config::Config) {
        self.builds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A model that answers every request with a line and records the names of the
/// tools the request carried. `on_first` runs while the first request is in
/// flight.
struct ToolRecordingModel {
    seen: Arc<Mutex<Vec<Vec<String>>>>,
    on_first: Box<dyn Fn() + Send + Sync>,
}

#[async_trait::async_trait]
impl model::Model for ToolRecordingModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "tool-recording-model"
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::request("streamed only"))
    }

    fn stream(&self, req: model::CompletionRequest) -> model::BoxStream {
        let first = {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            seen.push(req.tools.iter().map(|tool| tool.name.clone()).collect());
            seen.len() == 1
        };
        if first {
            (self.on_first)();
        }
        Box::pin(futures::stream::iter(vec![
            Ok(model::StreamEvent::TextDelta("ok".to_string())),
            Ok(model::StreamEvent::Done {
                usage: model::Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ]))
    }
}

async fn chat_until_idle(
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    text: &str,
) {
    op_tx
        .send(AgentOp::Chat {
            session_id: String::new(),
            text: text.to_string(),
            images: Vec::new(),
        })
        .await
        .expect("agent accepts the turn");
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while let Some(event) = event_rx.recv().await {
            if matches!(event, AgentEvent::TurnIdle) {
                return;
            }
        }
        panic!("the agent ended before the turn went idle");
    })
    .await
    .expect("the turn settles");
}

/// Tools a capability finds after the bundle was built (every MCP server's, as
/// discovery runs in the background) reach the next request, with no other
/// rebuild. The turn that was in flight when they were found keeps the list it
/// started with.
#[tokio::test]
async fn tools_found_after_the_build_reach_the_next_turn_not_the_one_in_flight() {
    let late = Arc::new(Mutex::new(Vec::<String>::new()));
    let generation = Arc::new(AtomicU64::new(0));
    let builds = Arc::new(AtomicU64::new(0));
    let seen = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let model = Arc::new(ToolRecordingModel {
        seen: seen.clone(),
        on_first: {
            let late = late.clone();
            let generation = generation.clone();
            Box::new(move || {
                LateToolsCap::publish(&late, &generation, "mcp__lulu-chrome__navigate_page");
            })
        },
    });
    let registry = Arc::new(capabilities_core::Registry::new());
    {
        let (late, generation, builds) = (late.clone(), generation.clone(), builds.clone());
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(LateToolsCap {
                late: late.clone(),
                generation: generation.clone(),
                builds: builds.clone(),
            })
        });
    }
    let mut opts = build_main_agent_options(None, config::Config::default(), None);
    opts.model_impl = Some(model);
    opts.registry = Some(registry);
    let bundle = build_agent(opts).expect("valid test bundle");
    assert!(!bundle.tools_are_stale());
    let (op_tx, mut event_rx, agent_task) = Agent::new(bundle).start();
    assert!(matches!(
        event_rx.recv().await,
        Some(AgentEvent::ContextUsage { .. })
    ));

    let builds_now = || builds.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(builds_now(), 1);
    // The first turn finds a tool while its request is in flight.
    chat_until_idle(&op_tx, &mut event_rx, "first").await;
    assert_eq!(builds_now(), 1, "nothing was stale before the first turn");
    // The second starts, finds the list out of date, and rebuilds first.
    chat_until_idle(&op_tx, &mut event_rx, "second").await;
    assert_eq!(builds_now(), 2, "one rebuild for the tool found");
    // The third finds nothing new and does not rebuild again.
    chat_until_idle(&op_tx, &mut event_rx, "third").await;
    assert_eq!(builds_now(), 2, "no rebuild while nothing changed");

    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    let navigate = "mcp__lulu-chrome__navigate_page".to_string();
    assert!(!seen[0].contains(&navigate), "in flight: {:?}", seen[0]);
    assert!(seen[1].contains(&navigate), "next turn: {:?}", seen[1]);
    assert!(seen[2].contains(&navigate), "after: {:?}", seen[2]);

    op_tx.send(AgentOp::Shutdown).await.ok();
    agent_task.await.unwrap();
}
