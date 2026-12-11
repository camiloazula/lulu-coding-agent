//! The session layer: [`Agent`], the type frontends talk to.
//!
//! A frontend sends [`AgentOp`]s in and reads [`AgentEvent`]s out. The agent
//! is an operation queue in front of one [`AgentBundle`]: it runs each turn
//! through the bundle's conversation layer on a cancellable task, encodes the
//! [`Runner`](crate::Runner)'s events for the frontend, answers approvals
//! inline, switches model and config by rebuilding the bundle, and orders
//! shutdown. It serves sessions by id and holds none: every op that touches a
//! conversation names it, and session memory is the only store.

use std::collections::{HashMap, VecDeque};
use std::sync::{atomic::AtomicU64, Arc, Mutex};

use capabilities_core::plugin_wire::SessionSource;
use model::{ApprovalProvider, ModelRef};
use tokio::sync::{mpsc, watch};
use tracing::{debug, warn};

use crate::{
    build_agent, AgentBundle, BuildAgentOptions, RevertError, ShellError, ShutdownBoundary,
};
use approval::{ApprovalSenders, InlineApprovalProvider};
use record::{EventOut, EventSink};

mod approval;
mod busy;
mod change_watch;
mod compaction;
mod events;
mod kept;
mod ops;
mod record;
mod revert;
mod shell;
mod slash;
pub(crate) mod support;
mod turn;
#[cfg(test)]
pub(crate) use turn::forward_agent_events;
mod turn_flow;

pub use events::{AgentErrorSource, AgentEvent};
pub use ops::{AgentOp, ApprovalAnswer};

use support::{build_main_agent_options, BusyResult, CompactOutcome, TurnFlow};

/// Awaitable agent task with an out-of-band shutdown lane.
///
/// Ordinary [`AgentOp`] traffic is intentionally bounded, but process
/// teardown must never wait for space in that FIFO. `request_shutdown` wakes
/// the agent supervisor directly, cancelling whichever operation currently
/// owns the reactor before capability cleanup begins.
pub struct AgentTask {
    shutdown_tx: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl AgentTask {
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

impl std::future::Future for AgentTask {
    type Output = Result<(), tokio::task::JoinError>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::pin::Pin::new(&mut self.task).poll(cx)
    }
}

impl Drop for AgentTask {
    fn drop(&mut self) {
        // Dropping a Tokio JoinHandle normally detaches its task. Requesting
        // shutdown here keeps accidental handle loss from silently orphaning
        // the agent and its capability resources.
        self.request_shutdown();
    }
}

enum AgentBuildThreadResult {
    Finished(Result<AgentBundle, crate::BuildAgentError>),
    Panicked(String),
}

type AgentBuildReceiver = tokio::sync::oneshot::Receiver<AgentBuildThreadResult>;

fn spawn_agent_build(opts: BuildAgentOptions) -> std::io::Result<AgentBuildReceiver> {
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-agent-build".to_string())
        .spawn(move || {
            let result = crate::panics::catch(|| build_agent(opts));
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

/// The agent holds no session: no id, no per-session state, no conversation
/// history between turns. Every op that touches a conversation names it by
/// session id; the bundle derives that session's capability context from the
/// id, and the bundle's session memory is the one store (each turn loads the
/// transcript saved under the op's id and saves the settled pair back to it).
pub struct Agent {
    bundle: Arc<AgentBundle>,
    /// Pending interactive-approval slots. The agent's approval gateway
    /// inserts a `oneshot::Sender<ApprovalAnswer>` under a fresh id, then awaits
    /// the receiver. When the CLI responds with an `ApprovalResponse`
    /// op, the agent looks up the sender here and fires it.
    approval_pending: ApprovalSenders,
    /// Agent-lifetime approval id source shared by every per-turn approval
    /// provider, so stale prompt responses cannot collide with a later turn.
    approval_next_id: Arc<AtomicU64>,
    /// The op that is aborting the active turn is the stop that follows a
    /// person's deny ([`AgentOp::CancelDenied`]), not a stop of the person's
    /// own, so the turn's background job is kept for the next message. Set
    /// as that op is handled and taken by the abort it causes; a plain
    /// `Cancel` never sets it.
    denied_stop: bool,
    /// Ops that arrived mid-turn (or mid-compaction) and can't run while
    /// the agent is busy, but must NOT be dropped — e.g. a `/clear`
    /// (`NewSession`) typed during a streaming turn. The outer loop
    /// drains this before reading the channel, so a deferred op is
    /// applied through its normal handler at the next safe boundary
    /// (M1).
    deferred: VecDeque<AgentOp>,
    /// Generation and tracked task for optional model metadata discovery.
    /// Discovery never blocks construction; completion comes back through the
    /// normal op queue so only the live bundle may refresh context accounting.
    metadata_generation: u64,
    metadata_task: Option<tokio::task::JoinHandle<()>>,
    /// A load's reading was scheduled and no turn has started since: the next
    /// turn waits for it, a little (`await_first_reading`). Set only by
    /// [`Agent::schedule_model_metadata_preload`], never by the re-read after
    /// a turn.
    first_reading_pending: bool,
    /// How long that wait may last ([`FIRST_READING_WAIT`]; tests shorten it).
    first_reading_wait: std::time::Duration,
    /// Re-reads in a row made only because the window is still unknown or
    /// a training maximum: after
    /// [`UNSETTLED_REREADS`] of them the window is left alone until the
    /// model or its settings change.
    unsettled_rereads: u32,
    internal_op_tx: Option<mpsc::WeakSender<AgentOp>>,
    /// A bundle build remains agent-owned while its blocking task runs. Tokio
    /// cannot abort a `spawn_blocking` closure once it starts; retaining the
    /// handle here lets out-of-band shutdown join and explicitly retire a
    /// candidate whose adoption future was cancelled.
    pending_build: Option<AgentBuildReceiver>,
    /// Completed, configured candidate held across every awaited retirement
    /// step until it is either adopted or explicitly shut down.
    pending_candidate: Option<AgentBundle>,
    /// Completion and cancellation cleanup for the active turn task. These
    /// live on Agent rather than the reactor stack so out-of-band supervisor
    /// cancellation can still join the entire turn boundary.
    active_turn_completion: Option<tokio::sync::oneshot::Receiver<()>>,
    active_turn_cleanup: Option<capabilities_core::AsyncCleanupTracker>,
    /// What the last rebuild changed (its model, its tools) and kept in the
    /// sessions that had not chosen a setting whose default it changed
    /// ([`kept`]), for the op that asked for the rebuild to tell the
    /// frontend.
    after_rebuild: Vec<AgentEvent>,
    /// The tasks forwarding a session's record changes to the frontend
    /// (`AgentOp::WatchChanges`), by session id.
    change_watchers: HashMap<String, tokio::task::JoinHandle<()>>,
}

impl Agent {
    /// Describe an agent in code: its model, capabilities, own tools and
    /// storage (see [`crate::AgentBuilder`]). `build` gives the bundle; put
    /// it behind the op queue with [`Agent::new`].
    pub fn builder() -> crate::AgentBuilder {
        crate::AgentBuilder::new()
    }

    pub fn new(bundle: AgentBundle) -> Self {
        Self {
            bundle: Arc::new(bundle),
            approval_pending: Arc::new(Mutex::new(HashMap::new())),
            approval_next_id: Arc::new(AtomicU64::new(1)),
            denied_stop: false,
            deferred: VecDeque::new(),
            metadata_generation: 0,
            metadata_task: None,
            first_reading_pending: false,
            first_reading_wait: FIRST_READING_WAIT,
            unsettled_rereads: 0,
            internal_op_tx: None,
            pending_build: None,
            pending_candidate: None,
            active_turn_completion: None,
            active_turn_cleanup: None,
            after_rebuild: Vec::new(),
            change_watchers: HashMap::new(),
        }
    }

    /// Shorten how long the first turn waits for the load's reading.
    #[cfg(test)]
    pub(crate) fn with_first_reading_wait(mut self, wait: std::time::Duration) -> Self {
        self.first_reading_wait = wait;
        self
    }

    /// `session_id` is the conversation whose gauge a successful probe
    /// republishes.
    async fn schedule_model_metadata_preload(&mut self, session_id: &str) {
        if let Some(task) = self.metadata_task.take() {
            task.abort();
            let _ = task.await;
        }
        self.metadata_generation = self.metadata_generation.wrapping_add(1).max(1);
        self.first_reading_pending = false;
        let Some(reading) = self.limits_reading(session_id) else {
            return;
        };
        self.first_reading_pending = true;
        self.metadata_task = Some(tokio::spawn(async move {
            if crate::preload_model_metadata(Some(&reading.model), &reading.cfg)
                .await
                .is_some()
            {
                reading.report().await;
            }
            // The window first (it sizes the next turn); then the engine,
            // in the same tracked task, so a model switch cancels both.
            reading.read_engine().await;
        }));
    }

    /// After a turn in `session_id`, read the engine's limits again when they
    /// are still unsettled ([`AgentBundle::limits_worth_reading_again`]), in
    /// the background as at load: an engine that loads a model on its first
    /// request knows its window only then. Skipped while the load's own
    /// reading still runs. A window learned this way refreshes the gauge.
    /// Only a turn the server `answered` counts toward the reads an unknown
    /// window gets: one that failed before it (a server not up yet) proves
    /// nothing about the window.
    pub(super) fn reread_limits_after_turn(&mut self, session_id: &str, answered: bool) {
        if self
            .metadata_task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        let counted = match self.bundle.limits_worth_reading_again(session_id) {
            None => return,
            // A window that stays unknown would cost a request every turn.
            Some(crate::RereadWhy::Unsettled) => {
                if self.unsettled_rereads >= UNSETTLED_REREADS {
                    return;
                }
                answered
            }
            Some(crate::RereadWhy::BeyondWindow) => false,
        };
        let Some(reading) = self.limits_reading(session_id) else {
            return;
        };
        if counted {
            self.unsettled_rereads += 1;
        }
        self.metadata_task = Some(tokio::spawn(reading.read_engine()));
    }

    /// What a background reading of the limits needs, under the current
    /// generation (a model switch bumps it and aborts the task). `None`
    /// without a model selection or once the agent's op queue is gone.
    fn limits_reading(&self, session_id: &str) -> Option<LimitsReading> {
        // The bundle's own selection wins; fall back to config when the agent
        // started without one.
        let model = self
            .bundle
            .model
            .clone()
            .or_else(|| self.bundle.config.model.clone())?;
        Some(LimitsReading {
            model,
            cfg: (*self.bundle.config).clone(),
            op_tx: self.internal_op_tx.clone()?,
            generation: self.metadata_generation,
            session_id: session_id.to_string(),
        })
    }

    async fn stop_model_metadata_preload(&mut self) {
        self.metadata_generation = self.metadata_generation.wrapping_add(1).max(1);
        if let Some(task) = self.metadata_task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    /// Build the interactive approval channel for a turn: an
    /// [`InlineApprovalProvider`] that turns a gate's Ask into
    /// `AgentEvent::ApprovalRequest` and waits for the matching op response.
    /// Injected onto each turn's [`CapabilityContext`] (the permission
    /// capability calls it), so a bundle rebuild needs no re-install — the
    /// channel is rebuilt fresh per turn from the agent's stable `event_tx`
    /// and pending map.
    fn approval_channel(&self, event_tx: &impl EventOut) -> Arc<dyn ApprovalProvider> {
        Arc::new(self.inline_approval(event_tx))
    }

    /// [`Self::approval_channel`] for a frontend's own gated action (its
    /// shell run, a revert), where a denial is shown to the person who
    /// started it and not read by the model.
    fn frontend_approval_channel(&self, event_tx: &impl EventOut) -> Arc<dyn ApprovalProvider> {
        Arc::new(self.inline_approval(event_tx).for_frontend())
    }

    fn inline_approval(&self, event_tx: &impl EventOut) -> InlineApprovalProvider {
        let runner = Arc::clone(&self.bundle.runner);
        InlineApprovalProvider::new(
            event_tx.sink(),
            self.approval_pending.clone(),
            self.approval_next_id.clone(),
            Arc::new(move |name, args| runner.tool_label(name, args)),
        )
    }

    /// Build a fresh bundle off the reactor and adopt it. Expected model/config
    /// failures are returned by `build_agent` and retain their details; a
    /// programming panic remains a distinct blocking-task failure. Adoption —
    /// replacing `self.bundle` — happens in exactly one place. Approval needs no
    /// re-wiring on rebuild: the interactive channel is injected per turn (see
    /// [`Self::approval_channel`]). Per-session capability state carries over
    /// through [`BuildAgentOptions::existing_capabilities`]. `session_id` is
    /// the conversation whose gauge the metadata probe refreshes. Returns the
    /// resolved model name.
    async fn rebuild_and_adopt(
        &mut self,
        opts: BuildAgentOptions,
        err_label: &str,
        session_id: &str,
    ) -> Result<Option<ModelRef>, String> {
        let label = err_label.to_string();
        debug_assert!(self.pending_build.is_none());
        // The defaults before: a session that never chose keeps them.
        let before = self.bundle.live_settings();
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
                self.bundle
                    .shutdown_retired(candidate, ShutdownBoundary::BundleRebuild)
                    .await;
                // The compactor is taken from the bundle's capabilities on
                // demand and the model is passed per call, so a model swap
                // needs no compactor rebuild here.
                let candidate = self
                    .pending_candidate
                    .take()
                    .ok_or_else(|| format!("{label}: candidate disappeared before adoption"))?;
                // Another model, or the same one with other settings: what the
                // server can hold may have changed, so a limit learned from its
                // refusal goes, the replaced model's and the new one's. A
                // rebuild for anything else (a mode, an effort, a profile)
                // keeps it.
                let replaced = Arc::clone(self.bundle.runner.model());
                // What the trace says of the rebuild: the model and the
                // tools before, against the new bundle's.
                let (model_was, tools_were) =
                    (self.bundle.model.clone(), self.bundle.runner.tool_defs());
                self.bundle = Arc::new(candidate);
                if model_was != self.bundle.model {
                    self.after_rebuild.push(AgentEvent::ModelChanged {
                        was: model_was,
                        is: self.bundle.model.clone(),
                    });
                }
                if let Some(tools) =
                    kept::tools_changed(&tools_were, &self.bundle.runner.tool_defs())
                {
                    self.after_rebuild.push(tools);
                }
                let changed = kept::changed_defaults(&before, &self.bundle.live_settings());
                self.after_rebuild
                    .extend(kept::keep_in(&self.bundle.session_states(), &changed));
                let adopted = self.bundle.runner.model();
                if model_identity(replaced.as_ref()) != model_identity(adopted.as_ref()) {
                    replaced.memory_limit(None);
                    adopted.memory_limit(None);
                    // Its window may be read again, too.
                    self.unsettled_rereads = 0;
                }
                self.schedule_model_metadata_preload(session_id).await;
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
            candidate.shutdown(ShutdownBoundary::CancelledBuild).await;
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
    /// current model selection (falling back to `cfg.model` when the agent
    /// started without one). Shared by `ReloadConfig` (reply-bearing) and
    /// `RefreshConfig` (fire-and-forget). `renames` are the providers the new
    /// config renames, `(old, new)`: after a successful rebuild each session's
    /// effort and thinking switch move with the name, as the saved defaults do
    /// (`Config::move_effort`, `Config::move_thinking`). A provider the old config
    /// had, the new one has not and no rename moved was deleted (or renamed by
    /// hand): its levels are forgotten, so a provider added later under that name
    /// starts at the saved default. A rebuild that fails moves and forgets nothing.
    async fn reload_from_config(
        &mut self,
        cfg: config::Config,
        renames: &[(model::ProviderName, model::ProviderName)],
        session_id: &str,
    ) -> Result<Option<ModelRef>, String> {
        // The selection survives a reload, unless its provider was configured
        // and no longer is (the user deleted it): then it goes, and the rebuild
        // lands on the same "no model configured" a fresh install starts in,
        // not on a handle that fails every turn naming a provider that is gone.
        // A rename whose new name is not configured in `cfg` moved nothing.
        let renames = &crate::effort::renames_in(&cfg, renames);
        let removed = |model: &ModelRef| {
            self.bundle.config.providers.contains_key(&model.provider)
                && !cfg.providers.contains_key(&model.provider)
        };
        // A selection that is not the config's (`-m provider:model`, or one made
        // in the session) follows its provider through a rename: the config's own
        // model moved with the name already (`Config::rename_provider`).
        let model = self
            .bundle
            .model
            .clone()
            .map(|model| support::follow_renames(model, renames))
            .filter(|model| !removed(model))
            .or_else(|| cfg.model.clone());
        let gone = crate::effort::removed_providers(&self.bundle.config, &cfg, renames);
        let opts = build_main_agent_options(model, cfg, Some(&self.bundle));
        let result = self
            .rebuild_and_adopt(opts, "failed to apply config change", session_id)
            .await;
        if result.is_ok() {
            crate::effort::forget_session_reasoning(&self.bundle.session_states(), &gone);
            crate::effort::move_session_reasoning(&self.bundle.session_states(), renames);
        }
        result
    }

    /// Start the agent loop on a background task. The returned task resolves
    /// only after every bounded capability-teardown attempt has settled;
    /// frontends should await it during shutdown so owned async resources do
    /// not silently outlive the process boundary.
    pub fn start(mut self) -> (mpsc::Sender<AgentOp>, mpsc::Receiver<AgentEvent>, AgentTask) {
        let (op_tx, op_rx) = mpsc::channel::<AgentOp>(32);
        let (event_tx, event_rx) = mpsc::channel::<AgentEvent>(1024);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        self.internal_op_tx = Some(op_tx.downgrade());

        let task = tokio::spawn(self.run(op_rx, event_tx, shutdown_rx));
        (op_tx, event_rx, AgentTask { shutdown_tx, task })
    }

    async fn run(
        mut self,
        op_rx: mpsc::Receiver<AgentOp>,
        event_tx: mpsc::Sender<AgentEvent>,
        mut shutdown_rx: watch::Receiver<bool>,
    ) {
        // Supervise the whole reactor rather than only its idle receive. This
        // lane can cancel initial lifecycle hooks, a rebuild, a slash command,
        // or any other in-progress operation that is not multiplexing the
        // ordinary op channel. The borrowed reactor future is dropped before
        // `self` is used for bounded teardown below.
        {
            // Every event passes the sink that keeps what each turn did.
            let reactor = self.run_reactor(op_rx, EventSink::recording(event_tx));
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
        // The harness is going away: a background job its model never ended
        // goes with it, with everything it started.
        self.bundle.session_states().end_jobs();
        self.bundle.shutdown(ShutdownBoundary::AgentShutdown).await;
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    async fn run_reactor(&mut self, mut op_rx: mpsc::Receiver<AgentOp>, event_tx: EventSink) {
        // Establish the initial boundary here: every public `start` and direct
        // run path must reset stable externally-held capability instances
        // before the first op.
        self.bundle.reset_session().await;
        self.schedule_model_metadata_preload("").await;
        // Publish the immediately-known/configured window even if optional
        // endpoint discovery yields nothing. No op has named a conversation
        // yet, so the gauge covers no history; a frontend resuming a session
        // sends `LoadSession`, which republishes it. A successful probe later
        // queues a generation-keyed second refresh through
        // `ModelMetadataReady`.
        self.emit_context_usage("", &event_tx).await;
        'agent: loop {
            // Drain any op deferred from a mid-turn / mid-compaction
            // boundary before taking a fresh one off the channel, so a
            // `/clear` typed during a turn is applied (in order) once the
            // agent is idle rather than dropped (M1). A channel close
            // (`None`) ends the loop only when nothing is deferred.
            let op = match self.deferred.pop_front() {
                Some(op) => op,
                None => match op_rx.recv().await {
                    Some(op) => op,
                    None => break,
                },
            };
            match op {
                AgentOp::Chat {
                    session_id,
                    text,
                    images,
                } => {
                    // The whole turn (expand → drive → record/persist → maybe
                    // auto-compact) lives in `run_chat_turn`, mirroring how every
                    // other arm delegates to a named helper. It signals back only
                    // whether a `Shutdown` arrived mid-flight, which ends the loop.
                    if let TurnFlow::Shutdown = self
                        .run_chat_turn(&session_id, text, images, &mut op_rx, &event_tx)
                        .await
                    {
                        break 'agent;
                    }
                }

                AgentOp::Retry { session_id } => {
                    if let TurnFlow::Shutdown = self
                        .run_retry_turn(&session_id, &mut op_rx, &event_tx)
                        .await
                    {
                        break 'agent;
                    }
                }

                AgentOp::NewSession => {
                    self.bundle.reset_session().await;
                    // No session now: every writer lock is let go.
                    self.bundle.let_go_sessions(None);
                    debug!("session cleared");
                    let _ = event_tx.send(AgentEvent::SessionCleared).await;
                }

                AgentOp::ReserveSessionId { cwd, reply } => {
                    // Minting and the writer lock belong to session memory; the
                    // caller names the id on every later op.
                    let result = self
                        .bundle
                        .reserve_session_id(std::path::Path::new(&cwd))
                        .await;
                    let _ = reply.send(result);
                }

                AgentOp::LoadSession { session_id, reply } => {
                    // Loading validates that the session exists and reads,
                    // then runs the session boundary; turns reload the
                    // transcript by the id they carry.
                    match self.bundle.open_session(&session_id).await {
                        Ok(restored) => {
                            self.bundle
                                .reset_session_of(&session_id, SessionSource::Resume)
                                .await;
                            // What happens from here on is this session's.
                            event_tx.follow(&session_id, &self.bundle);
                            let _ = event_tx
                                .send(AgentEvent::SessionReset {
                                    session_id: session_id.clone(),
                                })
                                .await;
                            self.emit_context_usage(&session_id, &event_tx).await;
                            let _ = reply.send(Ok(restored));
                        }
                        Err(error) => {
                            let _ = reply.send(Err(error));
                        }
                    }
                }

                AgentOp::ResetSession { session_id, reply } => {
                    // A boundary takes no writer lock and lets go of none:
                    // the TUI sends one for the session it left.
                    self.bundle
                        .reset_session_of(&session_id, SessionSource::New)
                        .await;
                    event_tx.follow(&session_id, &self.bundle);
                    let _ = event_tx
                        .send(AgentEvent::SessionReset {
                            session_id: session_id.clone(),
                        })
                        .await;
                    let _ = reply.send(());
                }

                AgentOp::Cancel | AgentOp::CancelDenied => {
                    // No turn is running between turns, so there's nothing to
                    // abort — a stray Cancel (e.g. Esc after a turn already
                    // finished) is a no-op.
                }

                AgentOp::SetModel {
                    model,
                    cfg,
                    session_id,
                    reply,
                } => {
                    // `ModelRef` is only the SHAPE of a selection: any valid name
                    // parses. A name that no configured provider answers to is
                    // refused here, naming the ones that are, before anything is
                    // rebuilt or saved.
                    // Build a fresh bundle with the new model selection.
                    // Prefer the caller's `cfg` so any api_key / base_url
                    // edits the CLI just persisted land in the rebuilt
                    // provider client — without it the bundle would inherit
                    // the agent's stale `bundle.config` and a model swap
                    // after an api_key change would still 401. The old
                    // bundle drops when self.bundle is replaced; nothing in
                    // flight references it because SetModel is only
                    // delivered between turns.
                    let mut cfg = cfg.unwrap_or_else(|| (*self.bundle.config).clone());
                    if let Err(error) = providers::resolver::protocol_for(&model.provider, &cfg) {
                        let _ = reply.send(Err(error));
                        continue;
                    }
                    cfg.model = Some(model.clone());
                    // The caller's config is the newest one: a provider it no
                    // longer has is gone here as in a reload.
                    let gone = crate::effort::removed_providers(&self.bundle.config, &cfg, &[]);
                    let opts = build_main_agent_options(Some(model), cfg, Some(&self.bundle));
                    let result = self
                        .rebuild_and_adopt(
                            opts,
                            "failed to build agent for that model",
                            &session_id,
                        )
                        .await;
                    self.emit_after_rebuild(&event_tx).await;
                    if result.is_ok() {
                        crate::effort::forget_session_reasoning(
                            &self.bundle.session_states(),
                            &gone,
                        );
                        // The model's discovered/configured window may differ
                        // from the previous one. Publish the complete new
                        // request breakdown now so the status meter cannot keep
                        // showing the old model's usage until the next turn.
                        self.emit_context_usage(&session_id, &event_tx).await;
                        self.emit_slash_commands(&session_id, &event_tx).await;
                    }
                    let _ = reply.send(result);
                }

                AgentOp::ReloadConfig {
                    cfg,
                    renames,
                    session_id,
                    reply,
                } => {
                    // Pick up a freshly-edited config (api_key, base_url,
                    // capability slots, per-model context_window, …) without a
                    // restart.
                    let result = self.reload_from_config(cfg, &renames, &session_id).await;
                    self.emit_after_rebuild(&event_tx).await;
                    // Re-emit usage so the gauge re-renders against the new
                    // window immediately (e.g. after a /model settings
                    // context_window edit), not at the next turn.
                    self.emit_context_usage(&session_id, &event_tx).await;
                    if result.is_ok() {
                        self.emit_slash_commands(&session_id, &event_tx).await;
                    }
                    let _ = reply.send(result);
                }

                AgentOp::RefreshConfig { cfg, session_id } => {
                    // Fire-and-forget sibling of ReloadConfig (capability
                    // toggles). Only reached at an idle boundary — when busy
                    // it's deferred (see `handle_busy_op`), so the rebuilt
                    // tool set always lands before the next turn, never during
                    // the current one.
                    let result = self.reload_from_config(cfg, &[], &session_id).await;
                    self.emit_after_rebuild(&event_tx).await;
                    self.emit_context_usage(&session_id, &event_tx).await;
                    if result.is_ok() {
                        self.emit_slash_commands(&session_id, &event_tx).await;
                    }
                }

                AgentOp::Compact { session_id, reply } => {
                    match self
                        .run_history_maintenance(
                            &session_id,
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
                            let n = self.bundle.saved_message_count(&session_id).await;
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
                        CompactOutcome::Shutdown => break 'agent,
                    }
                }

                AgentOp::ContextReport { session_id, reply } => {
                    let _ = reply.send(self.bundle.context_breakdown(&session_id).await);
                }

                AgentOp::StatusSnapshot { session_id, reply } => {
                    let _ = reply.send(self.bundle.status_report(&session_id).await);
                }

                AgentOp::WorkingSet { session_id, reply } => {
                    let _ = reply.send(self.bundle.working_set_changes(&session_id).await);
                }

                AgentOp::FileSides {
                    session_id,
                    path,
                    reply,
                } => {
                    let _ = reply.send(self.bundle.file_sides(&session_id, &path).await);
                }

                AgentOp::WatchChanges { session_id } => {
                    self.watch_changes(&session_id, &event_tx).await;
                }

                AgentOp::OneShot { session_id } => {
                    self.bundle.mark_one_shot(&session_id);
                }

                AgentOp::RevertChange {
                    session_id,
                    path,
                    call_id,
                    reply,
                } => match self
                    .run_revert(&session_id, &path, &call_id, &mut op_rx, &event_tx)
                    .await
                {
                    BusyResult::Completed(result) => {
                        let _ = reply.send(result);
                    }
                    BusyResult::Cancelled => {
                        let _ = reply.send(Err(RevertError::Denied("cancelled".into())));
                    }
                    BusyResult::Shutdown => break 'agent,
                },

                AgentOp::RunShell {
                    session_id,
                    command,
                    timeout_secs,
                    call_id,
                    reply,
                } => match self
                    .run_shell(
                        &session_id,
                        &command,
                        timeout_secs,
                        &call_id,
                        &mut op_rx,
                        &event_tx,
                    )
                    .await
                {
                    BusyResult::Completed(result) => {
                        let _ = reply.send(result);
                    }
                    BusyResult::Cancelled => {
                        let _ = reply.send(Err(ShellError::Denied("cancelled".into())));
                    }
                    BusyResult::Shutdown => break 'agent,
                },

                AgentOp::SlashCommands { session_id, reply } => {
                    let _ = reply.send(self.slash_command_list(&session_id));
                }

                AgentOp::Slash {
                    session_id,
                    verb,
                    arg,
                    reply,
                } => {
                    let result = self
                        .run_slash(&session_id, &verb, &arg, &mut op_rx, &event_tx)
                        .await;
                    let _ = reply.send(result);
                }

                AgentOp::ApprovalResponse {
                    approval_id,
                    answer,
                } => {
                    self.route_approval(approval_id, answer);
                }

                AgentOp::SetSessionSetting {
                    session_id,
                    name,
                    value,
                    reply,
                } => {
                    self.set_session_setting(&session_id, &name, &value, reply, &event_tx)
                        .await;
                }

                AgentOp::ModelMetadataReady {
                    generation,
                    session_id,
                } => {
                    if generation == self.metadata_generation {
                        self.emit_context_usage(&session_id, &event_tx).await;
                    }
                }

                AgentOp::Shutdown => break,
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

/// How many turns in a row the limits are read again while the window stays
/// unknown or a training maximum, before they are left alone until the model
/// or its settings change: an engine that loads a model on its first request
/// names the window by then, and one that never does would cost a request
/// every turn.
const UNSETTLED_REREADS: u32 = 3;

/// How long the first turn after a load waits for the load's reading of the
/// engine (what it is, its window, its effort levels) before it goes out as
/// it is: the bound of one adapter request (`ADAPTER_TIMEOUT`). The reading is
/// a few such requests in a row (the model list, detection's probes, the
/// limits), so a server slow to answer may outlast it; one that does not
/// answer costs a turn this much at most, once per load.
const FIRST_READING_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What a learned memory limit belongs to: the server and model a request
/// goes to, and the settings it goes with.
fn model_identity(
    model: &dyn model::Model,
) -> (
    Option<model::BackendProtocol>,
    String,
    String,
    model::ModelSettings,
) {
    (
        model.protocol(),
        model.endpoint().to_string(),
        model.name().to_string(),
        model.settings(),
    )
}

/// One background reading of the session's limits: the selection, its
/// config, and where to report a window learned.
struct LimitsReading {
    model: ModelRef,
    cfg: config::Config,
    op_tx: mpsc::WeakSender<AgentOp>,
    generation: u64,
    session_id: String,
}

impl LimitsReading {
    /// Detect the endpoint's engine (remembered once known, so a server that
    /// was not up at load is found here), read the window it enforces, and
    /// report one it names. An engine detected here is reported too, even
    /// when it names no window (`mlx_lm` reports none): what a frontend
    /// offers follows the engine (a `thinking` switch), so it is told the
    /// moment detection finishes.
    async fn read_engine(self) {
        let _ = crate::detect_model_engine(Some(&self.model), &self.cfg).await;
        let learned = crate::read_model_engine_limits(Some(&self.model), &self.cfg)
            .await
            .is_some();
        // An engine detected for this endpoint (not named in config, not the
        // official cloud: those are known without a reading) changes what a
        // frontend offers. It is reported on every reading while it holds, a
        // gauge refresh a frontend that already knows the engine ignores.
        let detected = matches!(
            crate::model_facts::ModelFacts::engine_of(&self.model, &self.cfg),
            crate::model_facts::EngineFound::Detected(engine) if engine != model::Engine::Generic
        );
        if learned || detected {
            self.report().await;
        }
    }

    /// Tell the agent what was learned (a window, an engine): the gauge and
    /// the budget follow, and a frontend that watches the gauge refreshes.
    async fn report(&self) {
        if let Some(op_tx) = self.op_tx.upgrade() {
            let _ = op_tx
                .send(AgentOp::ModelMetadataReady {
                    generation: self.generation,
                    session_id: self.session_id.clone(),
                })
                .await;
        }
    }
}

#[cfg(test)]
mod tests;
