use std::collections::{HashMap, VecDeque};
use std::sync::{atomic::AtomicU64, Arc, Mutex};

use agent::{build_agent, AgentBundle, BuildAgentOptions};
use model::{ApprovalProvider, Message, ModelRef};
use tokio::sync::{mpsc, watch};
use tracing::{debug, warn};

use crate::{
    approval::{ApprovalSenders, EngineApprovalProvider},
    events::EngineEvent,
    ops::EngineOp,
};

mod busy;
mod compaction;
mod context;
mod slash;
mod support;
mod turn_flow;

use support::{build_main_agent_options, CompactOutcome, TurnFlow};

const CAPABILITY_LIFECYCLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Awaitable engine task with an out-of-band shutdown lane.
///
/// Ordinary [`EngineOp`] traffic is intentionally bounded, but process
/// teardown must never wait for space in that FIFO. `request_shutdown` wakes
/// the engine supervisor directly, cancelling whichever operation currently
/// owns the reactor before capability cleanup begins.
pub struct EngineTask {
    shutdown_tx: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl EngineTask {
    /// Request graceful teardown without entering the ordinary operation FIFO.
    pub fn request_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Abort the supervisor immediately. Reserved for a repeated termination
    /// signal or an expired graceful-shutdown deadline.
    pub fn abort(&self) {
        self.task.abort();
    }

    /// Obtain an abort handle that remains usable while this task is borrowed
    /// by a graceful-cleanup future.
    pub fn abort_handle(&self) -> tokio::task::AbortHandle {
        self.task.abort_handle()
    }
}

impl std::future::Future for EngineTask {
    type Output = Result<(), tokio::task::JoinError>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::pin::Pin::new(&mut self.task).poll(cx)
    }
}

impl Drop for EngineTask {
    fn drop(&mut self) {
        // Dropping a Tokio JoinHandle normally detaches its task. Requesting
        // shutdown here keeps accidental handle loss from silently orphaning
        // the engine and its capability resources.
        self.request_shutdown();
    }
}

enum AgentBuildThreadResult {
    Finished(Result<AgentBundle, agent::BuildAgentError>),
    Panicked(String),
}

type AgentBuildReceiver = tokio::sync::oneshot::Receiver<AgentBuildThreadResult>;

fn spawn_agent_build(opts: BuildAgentOptions) -> std::io::Result<AgentBuildReceiver> {
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-agent-build".to_string())
        .spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_agent(opts)));
            let result = match result {
                Ok(result) => AgentBuildThreadResult::Finished(result),
                Err(payload) => {
                    AgentBuildThreadResult::Panicked(panic_payload_message(payload.as_ref()))
                }
            };
            let _ = result_tx.send(result);
        })?;
    Ok(result_rx)
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|message| (*message).to_string())
        })
        .unwrap_or_else(|| "unknown panic payload".to_string())
}

pub struct Engine {
    bundle: Arc<AgentBundle>,
    messages: Vec<Message>,
    session_id: Option<String>,
    /// Exclusive claim held from the first turn's pre-minted identity until
    /// its transcript is durably published. Loaded/previously-saved sessions
    /// update by explicit id and keep this empty.
    session_reservation: Option<sessions::SessionIdReservation>,
    /// Pending interactive-approval slots. The agent's approval gateway
    /// inserts a `oneshot::Sender<bool>` under a fresh id, then awaits
    /// the receiver. When the CLI responds with an `ApprovalResponse`
    /// op, the engine looks up the sender here and fires it.
    approval_pending: ApprovalSenders,
    /// Engine-lifetime approval id source shared by every per-turn approval
    /// provider, so stale prompt responses cannot collide with a later turn.
    approval_next_id: Arc<AtomicU64>,
    /// Ops that arrived mid-turn (or mid-compaction) and can't run while
    /// the engine is busy, but must NOT be dropped — e.g. a `/clear`
    /// (`NewSession`) typed during a streaming turn. The outer loop
    /// drains this before reading the channel, so a deferred op is
    /// applied through its normal handler at the next safe boundary
    /// (M1).
    deferred: VecDeque<EngineOp>,
    /// Session-scoped capability state. Cloned into every `CapabilityContext`
    /// and replaced on session boundaries so absent state always means default.
    session_state: capabilities_core::SessionState,
    /// Injectable transcript store. Production uses the user-global default;
    /// tests use an explicit temporary directory.
    session_store: sessions::SessionStore,
    /// Generation and tracked task for optional model metadata discovery.
    /// Discovery never blocks construction; completion comes back through the
    /// normal op queue so only the live bundle may refresh context accounting.
    metadata_generation: u64,
    metadata_task: Option<tokio::task::JoinHandle<()>>,
    internal_op_tx: Option<mpsc::WeakSender<EngineOp>>,
    /// A bundle build remains engine-owned while its blocking task runs. Tokio
    /// cannot abort a `spawn_blocking` closure once it starts; retaining the
    /// handle here lets out-of-band shutdown join and explicitly retire a
    /// candidate whose adoption future was cancelled.
    pending_build: Option<AgentBuildReceiver>,
    /// Completed, configured candidate held across every awaited retirement
    /// step until it is either adopted or explicitly shut down.
    pending_candidate: Option<AgentBundle>,
    /// Completion and cancellation cleanup for the active turn task. These
    /// live on Engine rather than the reactor stack so out-of-band supervisor
    /// cancellation can still join the entire turn boundary.
    active_turn_completion: Option<tokio::sync::oneshot::Receiver<()>>,
    active_turn_cleanup: Option<capabilities_core::AsyncCleanupTracker>,
}

impl Engine {
    pub fn new(bundle: AgentBundle) -> Self {
        Self {
            bundle: Arc::new(bundle),
            messages: Vec::new(),
            session_id: None,
            session_reservation: None,
            approval_pending: Arc::new(Mutex::new(HashMap::new())),
            approval_next_id: Arc::new(AtomicU64::new(1)),
            deferred: VecDeque::new(),
            session_state: capabilities_core::SessionState::new(),
            session_store: sessions::SessionStore::default(),
            metadata_generation: 0,
            metadata_task: None,
            internal_op_tx: None,
            pending_build: None,
            pending_candidate: None,
            active_turn_completion: None,
            active_turn_cleanup: None,
        }
    }

    async fn schedule_model_metadata_preload(&mut self) {
        if let Some(task) = self.metadata_task.take() {
            task.abort();
            let _ = task.await;
        }
        self.metadata_generation = self.metadata_generation.wrapping_add(1).max(1);
        let generation = self.metadata_generation;
        // The bundle's own selection wins; fall back to config when the engine
        // started without one.
        let Some(model) = self
            .bundle
            .model
            .clone()
            .or_else(|| self.bundle.config.model.clone())
        else {
            return;
        };
        let Some(op_tx) = self.internal_op_tx.clone() else {
            return;
        };
        let cfg = (*self.bundle.config).clone();
        self.metadata_task = Some(tokio::spawn(async move {
            if agent::preload_model_metadata(Some(&model), &cfg)
                .await
                .is_some()
            {
                if let Some(op_tx) = op_tx.upgrade() {
                    let _ = op_tx
                        .send(EngineOp::ModelMetadataReady { generation })
                        .await;
                }
            }
        }));
    }

    async fn stop_model_metadata_preload(&mut self) {
        self.metadata_generation = self.metadata_generation.wrapping_add(1).max(1);
        if let Some(task) = self.metadata_task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    async fn reset_capability_session_state(&mut self) {
        self.session_state = capabilities_core::SessionState::new();
        futures::future::join_all(self.bundle.capabilities().iter().cloned().map(
            |capability| async move {
                use futures::FutureExt as _;
                let name = capability.name();
                let reset = std::panic::AssertUnwindSafe(capability.reset_session()).catch_unwind();
                match tokio::time::timeout(CAPABILITY_LIFECYCLE_TIMEOUT, reset).await {
                    Err(_) => warn!(
                        capability = name,
                        timeout_seconds = CAPABILITY_LIFECYCLE_TIMEOUT.as_secs(),
                        "capability session reset timed out"
                    ),
                    Ok(Err(payload)) => warn!(
                        capability = name,
                        panic = %panic_payload_message(payload.as_ref()),
                        "capability session reset panicked"
                    ),
                    Ok(Ok(())) => {}
                }
            },
        ))
        .await;
    }

    async fn shutdown_capabilities(&self) {
        futures::future::join_all(
            self.bundle
                .capabilities()
                .iter()
                .cloned()
                .map(|capability| Self::shutdown_capability(capability, "engine shutdown")),
        )
        .await;
    }

    async fn shutdown_capability(
        capability: Arc<dyn capabilities_core::Capability>,
        boundary: &'static str,
    ) {
        use futures::FutureExt as _;
        let name = capability.name();
        let shutdown = std::panic::AssertUnwindSafe(capability.shutdown()).catch_unwind();
        match tokio::time::timeout(CAPABILITY_LIFECYCLE_TIMEOUT, shutdown).await {
            Err(_) => warn!(
                capability = name,
                lifecycle.boundary = boundary,
                timeout_seconds = CAPABILITY_LIFECYCLE_TIMEOUT.as_secs(),
                "capability shutdown timed out"
            ),
            Ok(Err(payload)) => warn!(
                capability = name,
                lifecycle.boundary = boundary,
                panic = %panic_payload_message(payload.as_ref()),
                "capability shutdown panicked"
            ),
            Ok(Ok(())) => {}
        }
    }

    // `level = "debug"`: this runs once at startup with no parent span, so at
    // info it surfaces in the trace backend as its own standalone root trace
    // (null request/response) next to the real `session.turn` — noise. Demoting
    // keeps it in the local debug log but below the OTLP export's info floor.
    #[tracing::instrument(skip(self), fields(session.id = ?session_id), level = "debug")]
    pub async fn with_session(mut self, session_id: Option<String>) -> Self {
        if let Some(ref id) = session_id {
            match self.session_store.load_session(id).await {
                Ok(msgs) => {
                    self.messages = msgs;
                    self.session_id = Some(id.clone());
                }
                Err(e) => {
                    warn!(session.id = %id, error = %e, "failed to load session");
                }
            }
        }
        self
    }

    /// Install a session that the caller already loaded and validated. This is
    /// the CLI startup path: it avoids a second interruptible filesystem await
    /// after capability configuration but before [`EngineTask`] supervision.
    pub fn with_loaded_session(mut self, session_id: String, messages: Vec<Message>) -> Self {
        self.session_id = Some(session_id);
        self.messages = messages;
        self
    }

    /// Build the interactive approval channel for a turn: an
    /// [`EngineApprovalProvider`] that turns a gate's Ask into
    /// `EngineEvent::ApprovalRequest` and waits for the matching op response.
    /// Injected onto each turn's [`CapabilityContext`] (the permission
    /// capability calls it), so a bundle rebuild needs no re-install — the
    /// channel is rebuilt fresh per turn from the engine's stable `event_tx`
    /// and pending map.
    fn approval_channel(&self, event_tx: &mpsc::Sender<EngineEvent>) -> Arc<dyn ApprovalProvider> {
        Arc::new(EngineApprovalProvider::new(
            event_tx.clone(),
            self.approval_pending.clone(),
            self.approval_next_id.clone(),
        ))
    }

    /// Build a fresh bundle off the reactor and adopt it. Expected model/config
    /// failures are returned by `build_agent` and retain their details; a
    /// programming panic remains a distinct blocking-task failure. Adoption —
    /// replacing `self.bundle` — happens in exactly one place. Approval needs no
    /// re-wiring on rebuild: the interactive channel is injected per turn (see
    /// [`Self::approval_channel`]). Returns the resolved model name.
    async fn rebuild_and_adopt(
        &mut self,
        opts: BuildAgentOptions,
        err_label: &str,
    ) -> Result<Option<ModelRef>, String> {
        let label = err_label.to_string();
        debug_assert!(self.pending_build.is_none());
        self.pending_build = Some(
            spawn_agent_build(opts)
                .map_err(|error| format!("{label}: failed to start build thread: {error}"))?,
        );
        let result = match self.pending_build.as_mut() {
            Some(build) => build.await,
            None => return Err(format!("{label}: internal build tracking failed")),
        };
        // The completed JoinHandle yielded its output above and no longer owns
        // it. Clear the slot before adopting or reporting that result.
        self.pending_build = None;
        match result {
            Ok(AgentBuildThreadResult::Finished(Ok(new_bundle))) => {
                self.pending_candidate = Some(new_bundle);
                let candidate = self
                    .pending_candidate
                    .as_ref()
                    .ok_or_else(|| format!("{label}: candidate tracking failed"))?;
                let resolved = candidate.model.clone();
                let retired: Vec<_> = self
                    .bundle
                    .capabilities()
                    .iter()
                    .filter(|capability| {
                        !candidate
                            .capabilities()
                            .iter()
                            .any(|next| Arc::ptr_eq(next, capability))
                    })
                    .cloned()
                    .collect();
                futures::future::join_all(
                    retired
                        .into_iter()
                        .map(|capability| Self::shutdown_capability(capability, "bundle rebuild")),
                )
                .await;
                // The compactor is taken from the bundle's capabilities on
                // demand and the model is passed per call, so a model swap
                // needs no compactor rebuild here.
                let candidate = self
                    .pending_candidate
                    .take()
                    .ok_or_else(|| format!("{label}: candidate disappeared before adoption"))?;
                self.bundle = Arc::new(candidate);
                self.schedule_model_metadata_preload().await;
                Ok(resolved)
            }
            Ok(AgentBuildThreadResult::Finished(Err(error))) => Err(format!("{label}: {error}")),
            Ok(AgentBuildThreadResult::Panicked(error)) => {
                Err(format!("agent build task failed unexpectedly: {error}"))
            }
            Err(error) => Err(format!("agent build task stopped unexpectedly: {error}")),
        }
    }

    async fn retire_cancelled_build(&mut self) {
        if let Some(build) = self.pending_build.take() {
            match build.await {
                Ok(AgentBuildThreadResult::Finished(Ok(candidate))) => {
                    self.pending_candidate = Some(candidate);
                }
                Ok(AgentBuildThreadResult::Finished(Err(error))) => {
                    debug!(%error, "cancelled bundle build settled with an expected error");
                }
                Ok(AgentBuildThreadResult::Panicked(error)) => {
                    warn!(%error, "cancelled bundle build task failed while settling shutdown");
                }
                Err(error) => {
                    warn!(%error, "cancelled bundle build channel closed unexpectedly");
                }
            }
        }
        if let Some(candidate) = self.pending_candidate.take() {
            // The cancelled adoption future never installed this bundle, but
            // synchronous configuration may have opened shared or
            // candidate-owned async resources. Retire every candidate before
            // shutting down the live bundle; hooks are idempotent for shared
            // Arcs present in both.
            futures::future::join_all(
                candidate.capabilities().iter().cloned().map(|capability| {
                    Self::shutdown_capability(capability, "cancelled bundle build")
                }),
            )
            .await;
        }
    }

    async fn settle_cancelled_turn(&mut self) {
        if let Some(completion) = self.active_turn_completion.as_mut() {
            let _ = completion.await;
        }
        self.active_turn_completion = None;
        if let Some(cleanup) = self.active_turn_cleanup.clone() {
            cleanup.wait().await;
        }
        self.active_turn_cleanup = None;
    }

    /// Rebuild the agent bundle from a freshly-edited `cfg`, preserving the
    /// current model selection (falling back to `cfg.model` when the engine
    /// started without one). Shared by `ReloadConfig` (reply-bearing) and
    /// `RefreshConfig` (fire-and-forget).
    async fn reload_from_config(
        &mut self,
        cfg: config::Config,
    ) -> Result<Option<ModelRef>, String> {
        let model = self.bundle.model.clone().or_else(|| cfg.model.clone());
        let opts = build_main_agent_options(model, cfg, Some(&self.bundle));
        self.rebuild_and_adopt(opts, "failed to apply config change")
            .await
    }

    /// Build a frontend-friendly status snapshot from the live bundle. This
    /// keeps the capability count, code-intelligence backend, model/config,
    /// and workspace root on one engine-authoritative boundary.
    async fn status_snapshot(&self) -> crate::status_report::StatusReport {
        crate::status_report::status_report(
            &self.bundle.config,
            self.bundle.model.as_ref(),
            self.bundle.capabilities().len(),
            self.bundle.code_intelligence(),
            self.bundle.workspace_dirs().first().cloned(),
        )
        .await
    }

    /// Start the engine loop on a background task. The returned task resolves
    /// only after every bounded capability-teardown attempt has settled;
    /// frontends should await it during shutdown so owned async resources do
    /// not silently outlive the process boundary.
    pub fn start(
        mut self,
    ) -> (
        mpsc::Sender<EngineOp>,
        mpsc::Receiver<EngineEvent>,
        EngineTask,
    ) {
        let (op_tx, op_rx) = mpsc::channel::<EngineOp>(32);
        let (event_tx, event_rx) = mpsc::channel::<EngineEvent>(1024);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        self.internal_op_tx = Some(op_tx.downgrade());

        let task = tokio::spawn(self.run(op_rx, event_tx, shutdown_rx));
        (op_tx, event_rx, EngineTask { shutdown_tx, task })
    }

    async fn run(
        mut self,
        op_rx: mpsc::Receiver<EngineOp>,
        event_tx: mpsc::Sender<EngineEvent>,
        mut shutdown_rx: watch::Receiver<bool>,
    ) {
        // Supervise the whole reactor rather than only its idle receive. This
        // lane can cancel initial lifecycle hooks, a rebuild, a slash command,
        // or any other in-progress operation that is not multiplexing the
        // ordinary op channel. The borrowed reactor future is dropped before
        // `self` is used for bounded teardown below.
        {
            let reactor = self.run_reactor(op_rx, event_tx);
            tokio::pin!(reactor);
            tokio::select! {
                biased;
                () = shutdown_requested(&mut shutdown_rx) => {}
                () = &mut reactor => {}
            }
        }
        self.settle_cancelled_turn().await;
        self.retire_cancelled_build().await;
        self.stop_model_metadata_preload().await;
        self.shutdown_capabilities().await;
    }

    async fn run_reactor(
        &mut self,
        mut op_rx: mpsc::Receiver<EngineOp>,
        event_tx: mpsc::Sender<EngineEvent>,
    ) {
        // Establish the initial boundary here rather than relying on callers to
        // opt into `with_session`: every public `start` and direct run path must
        // reset stable externally-held capability instances before the first op.
        self.reset_capability_session_state().await;
        self.schedule_model_metadata_preload().await;
        // Publish the immediately-known/configured window even if optional
        // endpoint discovery yields nothing. A successful probe later queues a
        // generation-keyed second refresh through `ModelMetadataReady`.
        self.emit_context_usage(&event_tx).await;
        'engine: loop {
            // Drain any op deferred from a mid-turn / mid-compaction
            // boundary before taking a fresh one off the channel, so a
            // `/clear` typed during a turn is applied (in order) once the
            // engine is idle rather than dropped (M1). A channel close
            // (`None`) ends the loop only when nothing is deferred.
            let op = match self.deferred.pop_front() {
                Some(op) => op,
                None => match op_rx.recv().await {
                    Some(op) => op,
                    None => break,
                },
            };
            match op {
                EngineOp::Chat { text, images } => {
                    // The whole turn (expand → drive → record/persist → maybe
                    // auto-compact) lives in `run_chat_turn`, mirroring how every
                    // other arm delegates to a named helper. It signals back only
                    // whether a `Shutdown` arrived mid-flight, which ends the loop.
                    if let TurnFlow::Shutdown = self
                        .run_chat_turn(text, images, &mut op_rx, &event_tx)
                        .await
                    {
                        break 'engine;
                    }
                }

                EngineOp::NewSession => {
                    self.messages.clear();
                    self.session_id = None;
                    self.session_reservation = None;
                    self.reset_capability_session_state().await;
                    debug!("session cleared");
                    let _ = event_tx.send(EngineEvent::SessionCleared).await;
                }

                EngineOp::ReserveSessionId { cwd, reply } => {
                    let result = if let Some(id) = self.session_id.clone() {
                        Ok(id)
                    } else if let Some(reservation) = self.session_reservation.as_ref() {
                        Ok(reservation.id().to_string())
                    } else {
                        match self
                            .session_store
                            .reserve_session_id(std::path::Path::new(&cwd))
                            .await
                        {
                            Ok(reservation) => {
                                let id = reservation.id().to_string();
                                self.session_reservation = Some(reservation);
                                Ok(id)
                            }
                            Err(error) => Err(error.to_string()),
                        }
                    };
                    let _ = reply.send(result);
                }

                EngineOp::AdoptSessionId { session_id, reply } => {
                    self.messages.clear();
                    self.session_id = Some(session_id);
                    self.session_reservation = None;
                    self.reset_capability_session_state().await;
                    let _ = reply.send(());
                }

                EngineOp::LoadSession { session_id, reply } => {
                    match self.session_store.load_session(&session_id).await {
                        Ok(msgs) => {
                            self.messages = msgs;
                            self.session_id = Some(session_id);
                            self.session_reservation = None;
                            self.reset_capability_session_state().await;
                            let _ = reply.send(Ok(()));
                        }
                        Err(e) => {
                            let _ = reply.send(Err(e.to_string()));
                        }
                    }
                }

                EngineOp::Cancel => {
                    // No turn is running between turns, so there's nothing to
                    // abort — a stray Cancel (e.g. Esc after a turn already
                    // finished) is a no-op.
                }

                EngineOp::SetModel { model, cfg, reply } => {
                    // No validation step: `ModelRef` cannot name an unsupported
                    // provider, so the frontends reject bad input where they
                    // accept it rather than here.
                    // Build a fresh bundle with the new model selection.
                    // Prefer the caller's `cfg` so any api_key / base_url
                    // edits the CLI just persisted land in the rebuilt
                    // provider client — without it the bundle would inherit
                    // the engine's stale `bundle.config` and a model swap
                    // after an api_key change would still 401. The old
                    // bundle drops when self.bundle is replaced; nothing in
                    // flight references it because SetModel is only
                    // delivered between turns.
                    let mut cfg = cfg.unwrap_or_else(|| (*self.bundle.config).clone());
                    cfg.model = Some(model.clone());
                    let opts = build_main_agent_options(Some(model), cfg, Some(&self.bundle));
                    let result = self
                        .rebuild_and_adopt(opts, "failed to build agent for that model")
                        .await;
                    if result.is_ok() {
                        // The model's discovered/configured window may differ
                        // from the previous one. Publish the complete new
                        // request breakdown now so the status meter cannot keep
                        // showing the old model's usage until the next turn.
                        self.emit_context_usage(&event_tx).await;
                        self.emit_slash_commands(&event_tx).await;
                    }
                    let _ = reply.send(result);
                }

                EngineOp::ReloadConfig { cfg, reply } => {
                    // Pick up a freshly-edited config (api_key, base_url,
                    // capability slots, per-model context_window, …) without a
                    // restart.
                    let result = self.reload_from_config(cfg).await;
                    // Re-emit usage so the gauge re-renders against the new
                    // window immediately (e.g. after a /model settings
                    // context_window edit), not at the next turn.
                    self.emit_context_usage(&event_tx).await;
                    if result.is_ok() {
                        self.emit_slash_commands(&event_tx).await;
                    }
                    let _ = reply.send(result);
                }

                EngineOp::RefreshConfig { cfg } => {
                    // Fire-and-forget sibling of ReloadConfig (capability
                    // toggles). Only reached at an idle boundary — when busy
                    // it's deferred (see `handle_busy_op`), so the rebuilt
                    // tool set always lands before the next turn, never during
                    // the current one.
                    let result = self.reload_from_config(cfg).await;
                    self.emit_context_usage(&event_tx).await;
                    if result.is_ok() {
                        self.emit_slash_commands(&event_tx).await;
                    }
                }

                EngineOp::Compact { reply } => {
                    match self
                        .run_history_maintenance(
                            capabilities_core::HistoryMaintenanceTrigger::Manual,
                            &mut op_rx,
                            &event_tx,
                        )
                        .await
                    {
                        CompactOutcome::Applied { before, after } => {
                            let _ = reply.send(Ok((before, after)));
                        }
                        CompactOutcome::Unchanged => {
                            // Nothing to compact — the conversation is already
                            // compact. Report the unchanged size rather than an
                            // error (the maintainer declined; that's not a
                            // failure).
                            let n = self.messages.len();
                            let _ = reply.send(Ok((n, n)));
                        }
                        CompactOutcome::Cancelled => {
                            let _ = reply.send(Err("compaction cancelled".into()));
                        }
                        CompactOutcome::Unavailable => {
                            let _ = reply.send(Err(
                                "compaction is unavailable: no compaction capability is loaded"
                                    .into(),
                            ));
                        }
                        CompactOutcome::Failed { reason } => {
                            let _ = reply.send(Err(reason));
                        }
                        CompactOutcome::Shutdown => break 'engine,
                    }
                }

                EngineOp::ContextReport { reply } => {
                    let _ = reply.send(self.breakdown().await);
                }

                EngineOp::StatusSnapshot { reply } => {
                    let _ = reply.send(self.status_snapshot().await);
                }

                EngineOp::SlashCommands { reply } => {
                    let _ = reply.send(self.slash_command_list());
                }

                EngineOp::Slash { verb, arg, reply } => {
                    let result = self.run_slash(&verb, &arg, &mut op_rx, &event_tx).await;
                    let _ = reply.send(result);
                }

                EngineOp::ApprovalResponse { approval_id, allow } => {
                    self.route_approval(approval_id, allow);
                }

                EngineOp::ModelMetadataReady { generation } => {
                    if generation == self.metadata_generation {
                        self.emit_context_usage(&event_tx).await;
                    }
                }

                EngineOp::Shutdown => break,
            }
        }
    }
}

async fn shutdown_requested(shutdown_rx: &mut watch::Receiver<bool>) {
    if *shutdown_rx.borrow() {
        return;
    }
    while shutdown_rx.changed().await.is_ok() {
        if *shutdown_rx.borrow_and_update() {
            return;
        }
    }
    std::future::pending::<()>().await;
}

#[cfg(test)]
mod tests;
