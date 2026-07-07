use std::collections::{HashMap, VecDeque};
use std::sync::{atomic::AtomicU64, Arc, Mutex};

use agent::{build_agent, AgentBundle, BuildAgentOptions};
use model::{ApprovalProvider, Message};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::{
    approval::{ApprovalSenders, EngineApprovalProvider},
    events::EngineEvent,
    ops::EngineOp,
};

mod busy;
mod compaction;
mod context;
mod support;
mod turn_flow;

use support::{build_main_agent_options, CompactOutcome, TurnFlow};

pub struct Engine {
    bundle: Arc<AgentBundle>,
    messages: Vec<Message>,
    session_id: Option<String>,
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
}

impl Engine {
    pub fn new(bundle: AgentBundle) -> Self {
        Self {
            bundle: Arc::new(bundle),
            messages: Vec::new(),
            session_id: None,
            approval_pending: Arc::new(Mutex::new(HashMap::new())),
            approval_next_id: Arc::new(AtomicU64::new(1)),
            deferred: VecDeque::new(),
            session_state: capabilities_core::SessionState::new(),
        }
    }

    fn reset_capability_session_state(&mut self) {
        self.session_state = capabilities_core::SessionState::new();
        for cap in self.bundle.capabilities() {
            cap.reset_session();
        }
    }

    // `level = "debug"`: this runs once at startup with no parent span, so at
    // info it surfaces in the trace backend as its own standalone root trace
    // (null request/response) next to the real `session.turn` — noise. Demoting
    // keeps it in the local debug log but below the OTLP export's info floor.
    #[tracing::instrument(skip(self), fields(session.id = ?session_id), level = "debug")]
    pub async fn with_session(mut self, session_id: Option<String>) -> Self {
        if let Some(ref id) = session_id {
            match sessions::load_session(id).await {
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

    /// Build a fresh bundle off the reactor and adopt it. `build_agent`
    /// panics on a bad provider prefix, so it runs on a blocking task with
    /// the panic mapped to `Err(err_label)`. Adoption — swapping the compactor
    /// to the new model and replacing `self.bundle` — happens in exactly one
    /// place. Approval needs no re-wiring on rebuild: the interactive channel
    /// is injected per turn (see [`Self::approval_channel`]). Returns the
    /// resolved model name.
    async fn rebuild_and_adopt(
        &mut self,
        opts: BuildAgentOptions,
        err_label: &str,
    ) -> Result<String, String> {
        if let Some(cfg) = opts.config.as_ref() {
            let model = opts.model.as_deref().or(cfg.model.as_deref());
            let _ = agent::preload_model_metadata(model, cfg).await;
        }
        let label = err_label.to_string();
        let result = tokio::task::spawn_blocking(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_agent(opts)))
                .map_err(|_| label)
        })
        .await;
        match result {
            Ok(Ok(new_bundle)) => {
                let resolved = new_bundle.model_name.clone();
                // The compactor is taken from the bundle's capabilities on
                // demand and the model is passed per call, so a model swap
                // needs no compactor rebuild here.
                self.bundle = Arc::new(new_bundle);
                Ok(resolved)
            }
            Ok(Err(e)) => Err(e),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Rebuild the agent bundle from a freshly-edited `cfg`, preserving the
    /// current model selection (falling back to `cfg.model` when the engine
    /// started without one). Shared by `ReloadConfig` (reply-bearing) and
    /// `RefreshConfig` (fire-and-forget).
    async fn reload_from_config(&mut self, cfg: config::Config) -> Result<String, String> {
        let model_str = if self.bundle.model_name.is_empty() {
            cfg.model.clone().unwrap_or_default()
        } else {
            self.bundle.model_name.clone()
        };
        let opts = build_main_agent_options(model_str, cfg, Some(&self.bundle));
        self.rebuild_and_adopt(opts, "failed to apply config change")
            .await
    }

    /// Start the engine loop on a background task.
    /// Returns (`op_tx`, `event_rx`).
    pub fn start(self) -> (mpsc::Sender<EngineOp>, mpsc::Receiver<EngineEvent>) {
        let (op_tx, op_rx) = mpsc::channel::<EngineOp>(32);
        let (event_tx, event_rx) = mpsc::channel::<EngineEvent>(1024);

        tokio::spawn(self.run(op_rx, event_tx));
        (op_tx, event_rx)
    }

    async fn run(
        mut self,
        mut op_rx: mpsc::Receiver<EngineOp>,
        event_tx: mpsc::Sender<EngineEvent>,
    ) {
        loop {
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
                        return;
                    }
                }

                EngineOp::NewSession => {
                    self.messages.clear();
                    self.session_id = None;
                    self.reset_capability_session_state();
                    debug!("session cleared");
                    let _ = event_tx.send(EngineEvent::SessionCleared).await;
                }

                EngineOp::LoadSession { session_id, reply } => {
                    match sessions::load_session(&session_id).await {
                        Ok(msgs) => {
                            self.messages = msgs;
                            self.session_id = Some(session_id);
                            self.reset_capability_session_state();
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
                    // Build a fresh bundle with the new model selection.
                    // Prefer the caller's `cfg` so any api_key / base_url
                    // edits the CLI just persisted land in the rebuilt
                    // provider client — without it the bundle would inherit
                    // the engine's stale `bundle.config` and a model swap
                    // after an api_key change would still 401. The old
                    // bundle drops when self.bundle is replaced; nothing in
                    // flight references it because SetModel is only
                    // delivered between turns.
                    let cfg = cfg.unwrap_or_else(|| (*self.bundle.config).clone());
                    let opts = build_main_agent_options(model, cfg, Some(&self.bundle));
                    let result = self
                        .rebuild_and_adopt(opts, "failed to build agent for that model")
                        .await;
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
                    let _ = reply.send(result);
                }

                EngineOp::RefreshConfig { cfg } => {
                    // Fire-and-forget sibling of ReloadConfig (capability
                    // toggles). Only reached at an idle boundary — when busy
                    // it's deferred (see `handle_busy_op`), so the rebuilt
                    // tool set always lands before the next turn, never during
                    // the current one.
                    let _ = self.reload_from_config(cfg).await;
                    self.emit_context_usage(&event_tx).await;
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
                        CompactOutcome::Shutdown => return,
                    }
                }

                EngineOp::ContextReport { reply } => {
                    let _ = reply.send(self.breakdown().await);
                }

                EngineOp::ApprovalResponse { approval_id, allow } => {
                    self.route_approval(approval_id, allow);
                }

                EngineOp::Shutdown => break,
            }
        }
    }
}

#[cfg(test)]
mod tests;
