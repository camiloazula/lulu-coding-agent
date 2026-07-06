use std::collections::{HashMap, VecDeque};
use std::sync::{atomic::AtomicU64, Arc, Mutex, PoisonError};

use agent::{build_agent, AgentBundle, AgentError, BuildAgentOptions};
use capabilities_core::{CapabilityContext as CoreCapabilityContext, Compactor, RequestEdit};
use model::{ApprovalProvider, Message, Part, Role, ToolDef};
use tokio::sync::mpsc;
use tracing::{debug, warn, Instrument};

use crate::{
    approval::{ApprovalSenders, EngineApprovalProvider},
    at_expand::expand_at_refs,
    events::{EngineErrorSource, EngineEvent},
    ops::EngineOp,
    turn::{AgentTurn, TurnOutcome},
};

/// `BuildAgentOptions` for rebuilding the engine's *main* bundle across
/// `SetModel` / `ReloadConfig` / `RefreshConfig`. The agent is
/// always the same single brain — composed prompt, full tool set, lifecycle-hook
/// capabilities (approval is injected per turn onto the `CapabilityContext`, not
/// baked into the bundle) — so only the model and config vary.
///
/// `existing` carries the bundle being replaced (if any) so `build_agent` can
/// skip re-instantiating every capability factory when nothing
/// discovery-relevant changed — see
/// [`capabilities_core::discover_external_cached`].
fn build_main_agent_options(
    model: String,
    cfg: config::Config,
    existing: Option<&AgentBundle>,
) -> BuildAgentOptions {
    BuildAgentOptions {
        model: Some(model),
        config: Some(cfg),
        registry: existing.and_then(|b| b.registry.clone()),
        existing_capabilities: existing.map(|b| (Arc::clone(&b.config), b.capability_set())),
    }
}

/// Mint a fresh session id in the same `<timestamp>-<slug>` shape (and same
/// `[A-Za-z0-9_-]` charset) `sessions::store` uses, so the value the engine
/// generates up front for the run tree is one `save_session` accepts
/// verbatim. The slug is the cwd's directory name, sanitized.
fn new_session_id(cwd: &std::path::Path) -> String {
    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let name = cwd.file_name().map_or_else(
        || "session".to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let mut slug = String::new();
    let mut previous_dash = false;
    for c in sanitized.trim_matches('-').chars() {
        if c == '-' {
            if !previous_dash {
                slug.push(c);
            }
            previous_dash = true;
        } else {
            slug.push(c);
            previous_dash = false;
        }
        if slug.len() == 24 {
            break;
        }
    }
    let slug = if slug.is_empty() { "session" } else { &slug };
    format!("{ts}-{slug}")
}

/// Append capability-contributed per-request guidance to the leading system
/// message in a request working copy, matching the agent runtime's behavior.
fn fold_system_suffix(messages: &mut [Message], suffix: &str) {
    let Some(first) = messages.first_mut() else {
        return;
    };
    if first.role != Role::System {
        return;
    }
    for part in &mut first.parts {
        if let Part::Text { content } = part {
            *content = format!("{content}\n\n{suffix}").into();
            return;
        }
    }
    first.parts.push(Part::Text {
        content: suffix.into(),
    });
}

/// Run a lifecycle hook for the context preview without allowing a capability
/// panic to tear down the engine task.
async fn catch_hook<T>(
    fut: impl std::future::Future<Output = T>,
    cap_name: &str,
    hook: &str,
) -> Option<T> {
    use futures::FutureExt;
    match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
        Ok(v) => Some(v),
        Err(p) => {
            tracing::warn!(
                capability = cap_name,
                hook,
                panic = %panic_message(&*p),
                "capability lifecycle hook panicked during context preview; treating as no-op"
            );
            None
        }
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// What the caller of [`Engine::handle_busy_op`] must do for the ops that
/// can't be fully handled while background work (a turn, a compaction) is
/// in flight. Everything else is handled inside and reports `Handled`.
enum BusyDisposition {
    /// Fully handled — keep waiting on the in-flight work.
    Handled,
    /// `Cancel` arrived: stop the in-flight work, keep the engine alive.
    CancelWork,
    /// `Shutdown` arrived: stop the in-flight work and exit the run loop.
    Shutdown,
}

/// Outcome of [`Engine::multiplex_busy`]: either the in-flight future ran to
/// completion (carrying its output), or a control op interrupted it. The two
/// interrupting variants mirror [`BusyDisposition`]'s `CancelWork` / `Shutdown`
/// — each caller maps them onto its own outcome type.
enum BusyResult<T> {
    /// The in-flight future finished; here is its output.
    Completed(T),
    /// A `Cancel` arrived mid-flight; the future was dropped, engine stays alive.
    Cancelled,
    /// A `Shutdown` arrived mid-flight; the caller must end the run loop.
    Shutdown,
}

/// How [`Engine::drive_turn`] resolved the in-flight turn task. Mirrors the four
/// ways a turn can end: it produced a [`TurnOutcome`], the agent itself errored,
/// the user cancelled (Esc), the task panicked, or a `Shutdown` arrived. The
/// caller records/persists only on `Completed`; every other variant leaves the
/// pre-turn history untouched.
enum TurnDisposition {
    /// The turn finished and produced its outcome.
    Completed(TurnOutcome),
    /// The agent loop returned an error (surfaced to the CLI, history preserved).
    AgentError(AgentError),
    /// The user pressed Esc (or a `Cancel` op arrived); the task was aborted.
    Cancelled,
    /// The turn task panicked mid-flight.
    Panicked(tokio::task::JoinError),
    /// A `Shutdown` op arrived mid-turn; the run loop must end.
    ShutdownRequested,
}

/// Whether [`Engine::run_chat_turn`] wants the run loop to keep going or exit.
enum TurnFlow {
    /// Turn handled (completed, errored, or cancelled) — continue the run loop.
    Continue,
    /// A `Shutdown` arrived during the turn or the trailing auto-compaction —
    /// the run loop must return.
    Shutdown,
}

/// Result of a compaction run (shared by the manual `/compact` op and the
/// proactive auto-compaction trigger).
enum CompactOutcome {
    /// Compaction landed; history shrank from `before` to `after` messages.
    Applied { before: usize, after: usize },
    /// A `Cancel` arrived mid-compaction; history is untouched.
    Cancelled,
    /// A `Shutdown` arrived mid-compaction; the caller must end the run loop.
    Shutdown,
    /// No compaction capability is loaded.
    Unavailable,
    /// The compactor returned but didn't actually shrink the history (empty
    /// output or `len() >= before`); history is left untouched rather than
    /// risking a wipe or an immediate re-compaction loop on the next
    /// over-threshold check.
    Failed { reason: String },
}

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

    /// The compaction strategy contributed by a loaded capability (the first
    /// one to return `Some`), or `None` if no compaction capability is active.
    /// The model is supplied per call, so this needs no rebuild on a model
    /// swap. Returns a fresh handle each call (cheap — the strategy is
    /// stateless); only the rare `/compact` op reads it.
    fn compactor(&self) -> Option<Arc<dyn Compactor>> {
        self.bundle
            .capabilities()
            .iter()
            .find_map(|c| c.compactor())
    }

    /// Whether the recorded conversation has grown past the auto-compaction
    /// trigger fraction of the context window. Sized off the same next-turn
    /// request shape as the `/context` gauge, so the gauge's "Autocompact
    /// buffer" reserve line is exactly the boundary this crosses.
    async fn should_auto_compact(&self) -> bool {
        let ladder = capabilities_core::budget::BudgetLadder::new(self.context_window());
        if !ladder.is_bounded() {
            return false;
        }
        let used = self.breakdown().await.used_tokens;
        used > ladder.compact_trigger
    }

    /// Run one compaction: snapshot the history, drive the capability's
    /// [`Compactor`] (multiplexed against `op_rx` so `Cancel` / `Shutdown` /
    /// `ContextReport` stay live during the multi-second summary), and on success
    /// replace `self.messages` + emit [`EngineEvent::Compacted`]. Shared by the
    /// manual `/compact` op and the proactive auto-compaction trigger. The
    /// history is only mutated if the summary actually lands, so a cancel /
    /// shutdown leaves it exactly as it was.
    async fn run_compaction(
        &mut self,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> CompactOutcome {
        let before = self.messages.len();
        let before_tokens = model::estimate::history_tokens(&self.messages);

        // The compaction strategy is contributed by a capability; if none is
        // loaded, compaction is unavailable (per-turn overflow protection is
        // independent — it lives in the agent loop).
        let Some(compactor) = self.compactor() else {
            return CompactOutcome::Unavailable;
        };

        // Clone (not `mem::take`) so `self.messages` stays intact for a
        // read-only ContextReport and for a clean cancel/shutdown — nothing is
        // mutated until the summary lands. `compactor`/`model`/`snapshot` are
        // owned locals; `compact_fut` borrows them, not `self`, so `self` is
        // free for the busy-op arm. The model is passed per call, so the engine
        // never rebuilds the strategy on a model swap.
        let model = self.bundle.agent.model().clone();
        let snapshot = self.messages.clone();
        let compact_fut = compactor.compact(snapshot, model);

        const BUSY: &str = "engine busy: finish or cancel the current compaction first";
        let new_messages = match self.multiplex_busy(op_rx, compact_fut, BUSY).await {
            BusyResult::Completed(msgs) => msgs,
            BusyResult::Cancelled => return CompactOutcome::Cancelled,
            BusyResult::Shutdown => return CompactOutcome::Shutdown,
        };

        let after_tokens = model::estimate::history_tokens(&new_messages);
        if new_messages.is_empty() || after_tokens >= before_tokens {
            return CompactOutcome::Failed {
                reason: format!(
                    "compactor did not shrink estimated history tokens \
                     ({before_tokens} in, {after_tokens} out; {before} messages in, \
                     {} out); history left unchanged",
                    new_messages.len(),
                ),
            };
        }

        self.messages = new_messages;
        let after = self.messages.len();
        let _ = event_tx
            .send(EngineEvent::Compacted { before, after })
            .await;
        self.emit_context_usage(event_tx).await;
        // Compaction changes the durable session just as much as a settled
        // chat turn. Persist it immediately so a restart cannot resurrect the
        // pre-compaction transcript. This also covers manual `/compact`.
        if let Some(session_id) = self.session_id.as_deref() {
            let cwd = capabilities_core::workspace_dirs()
                .into_iter()
                .next()
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            if let Err(error) = sessions::save_session(
                &self.messages,
                &self.bundle.model_name,
                &cwd.to_string_lossy(),
                Some(session_id),
            )
            .await
            {
                warn!(session.id = %session_id, %error, "failed to persist compacted session");
            }
        }
        CompactOutcome::Applied { before, after }
    }

    /// The context-window size the engine sizes everything against: the active
    /// model's window, which already incorporates the per-model `context_window`
    /// config (set from `/model` settings). Drives the compact threshold, the
    /// `/context` report, and the gauge.
    fn context_window(&self) -> usize {
        self.bundle.agent.model().context_window_tokens()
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

    /// Build the request working copy used by `/context`: system prompt,
    /// durable history, static tool definitions, then every loaded
    /// capability's `before_request` hook on cloned data. This is a dry-run of
    /// the same request-edit pipeline the agent uses before calling the model,
    /// excluding only the not-yet-known next user message and per-turn work
    /// ledger.
    async fn preview_next_request(&self) -> (Vec<Message>, Vec<ToolDef>) {
        let system_prompt = self.bundle.agent.system_prompt();
        let include_system = !system_prompt.is_empty();
        let mut messages = Vec::with_capacity(self.messages.len() + usize::from(include_system));
        if include_system {
            messages.push(Message::system(system_prompt.to_string()));
        }
        messages.extend_from_slice(&self.messages);

        let mut tools = self.bundle.agent.tool_defs();
        let mut thinking = None;
        let mut system_suffix = String::new();
        let mut ctx = CoreCapabilityContext::detached();
        ctx.session_id = Arc::from(self.session_id.as_deref().unwrap_or(""));
        ctx.run_id = Arc::from("context-preview");
        ctx.model_name = Arc::from(self.bundle.agent.model().name().to_string());
        ctx.context_window = self.context_window();
        ctx.usage = model::Usage::default();
        ctx.step = 1;
        ctx.session_state = self.session_state.clone();
        ctx.dry_run = true;

        {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut system_suffix,
                tool_defs: &mut tools,
                thinking: &mut thinking,
            };
            for cap in self.bundle.capabilities() {
                catch_hook(
                    cap.before_request(&ctx, &mut edit),
                    cap.name(),
                    "before_request (context preview)",
                )
                .await;
            }
        }

        if !system_suffix.is_empty() {
            fold_system_suffix(&mut messages, &system_suffix);
        }

        (messages, tools)
    }

    /// `/context`-style breakdown of the next request after dry-running the
    /// capability request-edit pipeline.
    async fn breakdown(&self) -> crate::context_report::ContextBreakdown {
        let (messages, tools) = self.preview_next_request().await;
        crate::context_report::build_breakdown_from_request(
            &messages,
            &tools,
            self.context_window(),
        )
    }

    /// Route an `ApprovalResponse` to whichever in-flight approval is
    /// waiting on this id. If the slot is gone, the response is stale and is
    /// ignored.
    fn route_approval(&self, approval_id: u64, allow: bool) {
        if let Some(sender) = self
            .approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&approval_id)
        {
            let _ = sender.send(allow);
        }
    }

    /// Drop every unanswered approval at a turn boundary. The waiting provider
    /// sees the closed oneshot as a denial, and any late `ApprovalResponse` for
    /// the old id has no route.
    fn drain_pending_approvals(&self) {
        self.approval_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Emit a fresh `ContextUsage` event. Sized against the same
    /// next-turn request shape as the `/context` report so the gauge and
    /// the report always agree.
    async fn emit_context_usage(&self, event_tx: &mpsc::Sender<EngineEvent>) {
        let breakdown = self.breakdown().await;
        let _ = event_tx
            .send(EngineEvent::ContextUsage {
                used_tokens: breakdown.used_tokens,
                window_tokens: breakdown.window_tokens,
            })
            .await;
    }

    /// Handle an op that arrived while background work (a turn or a
    /// compaction) is in flight. One shared implementation so the two busy
    /// loops can't drift apart: ops with a reply channel that can't run now
    /// are answered with `busy` rather than dropped (H2), `NewSession` is
    /// deferred to the next idle boundary (M1), read-only / cheap ops are
    /// served inline. `Cancel` and `Shutdown` are returned to the caller,
    /// which owns the in-flight work.
    async fn handle_busy_op(&mut self, op: EngineOp, busy: &str) -> BusyDisposition {
        match op {
            EngineOp::Cancel => return BusyDisposition::CancelWork,
            EngineOp::Shutdown => return BusyDisposition::Shutdown,
            EngineOp::ApprovalResponse { approval_id, allow } => {
                // The in-flight work may be blocked awaiting exactly this
                // answer — route it through.
                self.route_approval(approval_id, allow);
            }
            EngineOp::ContextReport { reply } => {
                // Read-only against the live history: a turn works on a
                // clone and a compaction snapshots, so `self.messages` is
                // unchanged until the work lands. Answering inline keeps
                // `/context` responsive instead of dropping the reply (M1).
                let _ = reply.send(self.breakdown().await);
            }
            EngineOp::SetModel { reply, .. } | EngineOp::ReloadConfig { reply, .. } => {
                let _ = reply.send(Err(busy.into()));
            }
            EngineOp::LoadSession { reply, .. } => {
                let _ = reply.send(Err(busy.into()));
            }
            EngineOp::Compact { reply } => {
                let _ = reply.send(Err(busy.into()));
            }
            EngineOp::NewSession => {
                // `/clear` while busy: defer instead of dropping. The outer
                // loop applies it through the normal handler at the next
                // safe boundary (M1).
                self.deferred.push_back(EngineOp::NewSession);
            }
            op @ EngineOp::RefreshConfig { .. } => {
                // A capability toggle during a turn: defer the rebuild to the
                // next idle boundary so the in-flight run keeps its full tool
                // set and the change applies to the upcoming turn. (Unlike
                // ReloadConfig, which is reply-bearing and refused while busy,
                // this is fire-and-forget so deferral can't hang an awaiter.)
                self.deferred.push_back(op);
            }
            // Chat / Orchestrate are queued CLI-side (`pending_user_msgs`);
            // a stray one here is safe to ignore.
            EngineOp::Chat { .. } => {}
        }
        BusyDisposition::Handled
    }

    /// Drive an in-flight `fut` while keeping the engine's control ops live,
    /// returning when the future completes OR a `Cancel` / `Shutdown` arrives.
    ///
    /// This owns the one biased-`select!` ordering both busy loops share: ops
    /// are polled FIRST (`biased`, op arm ahead of the completion arm) so an
    /// `ApprovalResponse` the in-flight work is blocked awaiting is always
    /// routed through before the future is re-polled — the work can't finish
    /// until we answer, so prioritising the op side keeps the approval
    /// handshake from wedging under event backpressure (H1). Ops that carry a
    /// reply channel but can't run now are answered with `busy_msg` rather than
    /// dropped, which would hang the CLI's awaiter (H2). Keeping this in exactly
    /// one place is what stops the turn and compaction loops drifting apart.
    ///
    /// The future is passed by value (e.g. `&mut handle` for a `JoinHandle`, so
    /// the caller retains ownership to `.abort()` it on `Cancelled` / `Shutdown`).
    async fn multiplex_busy<F: std::future::Future + Unpin>(
        &mut self,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        mut fut: F,
        busy_msg: &str,
    ) -> BusyResult<F::Output> {
        loop {
            tokio::select! {
                biased;
                Some(mid_op) = op_rx.recv() => {
                    match self.handle_busy_op(mid_op, busy_msg).await {
                        BusyDisposition::Handled => {}
                        BusyDisposition::CancelWork => return BusyResult::Cancelled,
                        BusyDisposition::Shutdown => return BusyResult::Shutdown,
                    }
                }
                out = &mut fut => return BusyResult::Completed(out),
            }
        }
    }

    /// Expand a user message's `@file` mentions against `cwd`. The expansion
    /// does synchronous disk I/O (and may read a few hundred KiB per mention),
    /// so it runs off the reactor on a blocking task — a slow/large file can't
    /// stall the engine's op loop. On a join failure the raw text is returned
    /// unexpanded.
    /// Returns the expanded text plus any images inlined as [`Part::Image`]
    /// (base64), out-of-band so a vision-capable model receives the pixels.
    async fn expand_input(text: &str, cwd: &std::path::Path) -> (String, Vec<Part>) {
        let text = text.to_string();
        let cwd = cwd.to_path_buf();
        let fallback = text.clone();
        tokio::task::spawn_blocking(move || expand_at_refs(&text, &cwd))
            .await
            .unwrap_or((fallback, Vec::new()))
    }

    /// Build the one root span for a turn. Both the agent run (via the spawned
    /// task) and the trailing `save_session` are instrumented with it, so the
    /// whole turn lands in `MLflow` as a single trace rather than fragments. The
    /// raw (pre-expansion) `text` is recorded as the span input; `expanded` only
    /// feeds the `input_expanded` flag.
    fn build_turn_span(&self, text: &str, expanded: &str) -> tracing::Span {
        let turn_span = tracing::info_span!(
            "session.turn",
            session.id = tracing::field::Empty,
            session.model = %self.bundle.model_name,
            turn.text_len = text.len(),
            turn.input_expanded = expanded != text,
            mlflow.spanInputs = tracing::field::Empty,
            mlflow.spanOutputs = tracing::field::Empty,
            mlflow.spanType = "AGENT",
        );
        turn_span.record(
            "mlflow.spanInputs",
            serde_json::json!({ "message": text }).to_string().as_str(),
        );
        if let Some(id) = self.session_id.as_deref() {
            turn_span.record("session.id", id);
        }
        turn_span
    }

    /// Run one turn task to completion while multiplexing the engine's control
    /// ops. The turn runs on a separate task so the run loop can keep draining
    /// Cancel / Shutdown / `ApprovalResponse` while it streams; without this the
    /// loop would wedge on the `await` and `Cancel` would queue forever. The
    /// agent's tool approvals route through the approval channel injected onto
    /// this turn's `CapabilityContext` (the permission capability's `before_tool`
    /// gate delegates to it), so the turn honours the same interactive mode
    /// throughout.
    ///
    /// On `Cancel` / `Shutdown` the task is aborted — dropping its future tree,
    /// which propagates through the agent's `AbortOnDrop` down to the live model
    /// stream, so the current call is dropped AND no further steps run. The
    /// pre-turn history stays untouched in `self.messages` (it's only appended on
    /// `Completed`), so every non-`Completed` disposition preserves it.
    async fn drive_turn(
        &mut self,
        turn: AgentTurn,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
        turn_span: &tracing::Span,
    ) -> TurnDisposition {
        let tx_clone = event_tx.clone();
        let mut chat_handle = tokio::spawn(turn.run(tx_clone).instrument(turn_span.clone()));

        const BUSY: &str = "engine busy: finish or cancel the current turn first";
        match self.multiplex_busy(op_rx, &mut chat_handle, BUSY).await {
            // The task resolved on its own: either the agent produced an
            // outcome or its loop errored. A JoinError here (panic) is
            // distinct from the deliberate abort below.
            BusyResult::Completed(Ok(Ok(outcome))) => TurnDisposition::Completed(outcome),
            BusyResult::Completed(Ok(Err(e))) => TurnDisposition::AgentError(e),
            BusyResult::Completed(Err(join_err)) if join_err.is_cancelled() => {
                TurnDisposition::Cancelled
            }
            BusyResult::Completed(Err(join_err)) => TurnDisposition::Panicked(join_err),
            // User pressed Esc (or a `Cancel` op arrived). Abort the task so the
            // model stream is dropped; the engine stays alive for the next turn.
            // Await the aborted handle so the task is fully cancelled and its
            // events are drained before the caller emits the terminator — that's
            // what keeps the cancellation note race-free.
            BusyResult::Cancelled => {
                chat_handle.abort();
                let _ = chat_handle.await;
                TurnDisposition::Cancelled
            }
            // Hard kill: abort so a wedged model doesn't keep the engine alive,
            // then let the caller end the run loop.
            BusyResult::Shutdown => {
                chat_handle.abort();
                TurnDisposition::ShutdownRequested
            }
        }
    }

    async fn durable_assistant_response(&self, response: &str) -> String {
        let window =
            capabilities_core::budget::effective_window(self.bundle.agent.model().as_ref());
        let threshold = agent::tool_offload::offload_budget(window).saturating_mul(2);
        let Some(session_id) = self.session_id.as_deref() else {
            return response.to_string();
        };
        agent::tool_offload::spill_deliverable(
            response,
            threshold,
            session_id,
            &agent::tool_offload::new_run_id(),
        )
        .await
        .unwrap_or_else(|| response.to_string())
    }

    /// Record a settled turn into the engine's durable state: append the
    /// expanded user message plus final assistant answer to `self.messages`,
    /// refresh the context gauge, emit `Done`, persist the session, and run the
    /// proactive auto-compaction trigger. Durable cross-turn history is the
    /// reconstructed pair stream owned by this method; it intentionally excludes
    /// the agent's internal `ToolCall`/`ToolResult` transcript. Only ever called
    /// with a `Completed` outcome — the pre-turn history is mutated here and
    /// nowhere on the cancel/error paths. Returns [`TurnFlow::Shutdown`] iff a
    /// `Shutdown` arrived during auto-compaction.
    #[allow(
        clippy::too_many_arguments,
        reason = "settled-turn recording threads the turn outcome, the user text + \
                  images, cwd, span, and both channels — splitting would just scatter \
                  one cohesive step"
    )]
    async fn record_and_persist(
        &mut self,
        outcome: TurnOutcome,
        text: &str,
        images: Vec<Part>,
        cwd: &std::path::Path,
        turn_span: &tracing::Span,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> TurnFlow {
        // Record the turn so the next one has cross-turn memory. The agent
        // already streamed its reply live, so the recorded response is the
        // assembled final text.
        let response = outcome.output;
        let input_tokens = outcome.usage.input_tokens;
        let output_tokens = outcome.usage.output_tokens;

        let durable_response = self.durable_assistant_response(&response).await;

        // Persist the same multimodal user message the model saw, including
        // `@` expansion, so images and expanded text stay in cross-turn memory
        // (with no images this is `Message::user`).
        self.messages
            .push(Message::user_with_images(text.to_string(), images));
        self.messages
            .push(Message::assistant_text(durable_response));
        // Refresh the context-utilisation gauge now that this turn's messages
        // are recorded. The turn doesn't emit usage as it streams, so without
        // this the CLI gauge would sit at its initial `0%` forever — it only
        // otherwise updates on compaction / window change.
        self.emit_context_usage(event_tx).await;
        turn_span.record(
            "mlflow.spanOutputs",
            serde_json::json!({ "response": response })
                .to_string()
                .as_str(),
        );

        let _ = event_tx
            .send(EngineEvent::Done {
                input_tokens,
                output_tokens,
            })
            .await;

        let model = self.bundle.model_name.clone();
        let cwd_str = cwd.to_string_lossy().to_string();
        // Instrument with `turn_span` so the save is a child of the turn, not a
        // separate orphan trace.
        match sessions::save_session(&self.messages, &model, &cwd_str, self.session_id.as_deref())
            .instrument(turn_span.clone())
            .await
        {
            Ok(id) => {
                turn_span.record("session.id", id.as_str());
                self.session_id = Some(id.clone());
                let _ = event_tx
                    .send(EngineEvent::SessionSaved { session_id: id })
                    .await;
            }
            Err(e) => {
                warn!(error = %e, "save_session failed");
            }
        }

        // Proactive auto-compaction: once the recorded conversation crosses the
        // trigger fraction of the window, summarize it now so a long session
        // degrades gracefully instead of hitting a hard context wall on some
        // later turn. Same machinery + Compacted event as `/compact`, and
        // cancellable (Esc during the summary). Runs at this idle boundary (turn
        // done), so it never wedges a turn. No-op when no compaction capability
        // is loaded.
        if self.should_auto_compact().await {
            debug!("auto-compaction triggered (context over threshold)");
            match self.run_compaction(op_rx, event_tx).await {
                CompactOutcome::Shutdown => return TurnFlow::Shutdown,
                CompactOutcome::Failed { reason } => {
                    tracing::warn!(reason = %reason, "auto-compaction failed to shrink history");
                }
                CompactOutcome::Applied { .. }
                | CompactOutcome::Cancelled
                | CompactOutcome::Unavailable => {}
            }
        }

        TurnFlow::Continue
    }

    /// Run one `Chat` turn end-to-end, the delegating sibling of every other
    /// op arm: expand the input, build the turn span, drive the turn task
    /// (multiplexing control ops), and on a clean completion record + persist
    /// it. Non-completion dispositions surface a CLI event and leave the
    /// pre-turn history untouched. Returns [`TurnFlow::Shutdown`] iff a
    /// `Shutdown` arrived mid-turn or during the trailing auto-compaction.
    async fn run_chat_turn(
        &mut self,
        text: String,
        attachments: Vec<Part>,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> TurnFlow {
        // Primary workspace root drives @file resolution — same rule the
        // sandbox itself uses for relative paths.
        let cwd = capabilities_core::workspace_dirs()
            .into_iter()
            .next()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let (expanded, text_images) = Self::expand_input(&text, &cwd).await;
        // Composer attachments (drag-drop chips) lead, then any images inlined
        // from `@path` mentions in the text.
        let mut images = attachments;
        images.extend(text_images);

        let turn_span = self.build_turn_span(&text, &expanded);

        // Ensure a stable session id up front: the run tree and the trailing
        // `save_session` key off the same id. (The engine used to mint it lazily
        // inside `save_session`; minting it here keeps the turn and the save in
        // agreement.)
        let session_id = self
            .session_id
            .clone()
            .unwrap_or_else(|| new_session_id(&cwd));
        self.session_id = Some(session_id);

        // The prior exchange is the turn's history; the current user message is
        // appended to `self.messages` only after the turn succeeds (the agent
        // receives it separately as the request), so it isn't seen twice. lulu is
        // one brain: a single agent with the full tool set runs the whole turn —
        // no orchestrator, no roles.
        let turn = AgentTurn {
            agent: self.bundle.agent.clone(),
            history: self.messages.clone(),
            user_text: expanded.clone(),
            // Images inlined from the input (drop / @path), carried out-of-band
            // so the agent builds a multimodal request the provider sends as
            // real pixels. Cloned because `record_and_persist` needs them too.
            user_images: images.clone(),
            // The interactive approval channel the permission capability's gate
            // delegates to. Rebuilt per turn from the engine's stable event
            // channel + pending map.
            approval: self.approval_channel(event_tx),
            session_id: self.session_id.clone().unwrap_or_default(),
            session_state: self.session_state.clone(),
        };

        // A non-`Completed` disposition leaves the pre-turn history untouched
        // (we only append on success) and surfaces the failure rather than
        // recording a half-finished turn.
        let disposition = self.drive_turn(turn, op_rx, event_tx, &turn_span).await;
        self.drain_pending_approvals();
        let outcome = match disposition {
            TurnDisposition::Completed(outcome) => outcome,
            TurnDisposition::AgentError(e) => {
                let _ = event_tx
                    .send(EngineEvent::Error {
                        message: e.to_string(),
                        source: EngineErrorSource::Agent,
                    })
                    .await;
                return TurnFlow::Continue;
            }
            // User pressed Esc: the turn task was aborted on purpose. By the time
            // we get here the task is fully cancelled and its events are drained,
            // so emitting the terminator now is race-free. `Cancel` tells the CLI
            // to render a clean note, not an error.
            TurnDisposition::Cancelled => {
                let _ = event_tx
                    .send(EngineEvent::Error {
                        message: "⊘ Cancelled.".into(),
                        source: EngineErrorSource::Cancel,
                    })
                    .await;
                return TurnFlow::Continue;
            }
            TurnDisposition::Panicked(join_err) => {
                warn!(error = %join_err, "turn task panicked mid-turn; preserving prior history");
                let _ = event_tx
                    .send(EngineEvent::Error {
                        message: "The turn was aborted by an internal error. Your conversation history is intact.".into(),
                        source: EngineErrorSource::Engine,
                    })
                    .await;
                return TurnFlow::Continue;
            }
            TurnDisposition::ShutdownRequested => return TurnFlow::Shutdown,
        };

        self.record_and_persist(
            outcome, &expanded, images, &cwd, &turn_span, op_rx, event_tx,
        )
        .await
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
                    match self.run_compaction(&mut op_rx, &event_tx).await {
                        CompactOutcome::Applied { before, after } => {
                            let _ = reply.send(Ok((before, after)));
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
mod tests {
    use super::*;

    #[test]
    fn new_session_id_caps_and_sanitizes_project_slug() {
        let path = std::path::Path::new(
            "/tmp/a very-long-project-name-that-would-overflow-a-path-component",
        );
        let id = new_session_id(path);
        let slug = id.splitn(3, '-').nth(2).unwrap();
        assert!(slug.len() <= 24);
        assert!(id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)));

        let prefixed = new_session_id(std::path::Path::new(
            "/tmp/........................still-a-project",
        ));
        assert!(prefixed.ends_with("-still-a-project"));
    }

    // A real bundle built offline: `build_agent` only constructs a provider
    // client (no network) and discovers the built-in capabilities, so this is
    // a fast, deterministic way to get an `Engine` for the busy-op tests.
    fn test_engine() -> Engine {
        let bundle = build_agent(build_main_agent_options(
            "openai:test-model".into(),
            config::Config::default(),
            None,
        ));
        Engine::new(bundle)
    }

    /// An engine whose model reports the given context window — set via the
    /// per-model `context_window` config (there's no runtime override anymore).
    fn test_engine_with_window(window: usize) -> Engine {
        test_engine_with_window_and_registry(window, None)
    }

    fn test_engine_with_window_and_registry(
        window: usize,
        registry: Option<Arc<capabilities_core::Registry>>,
    ) -> Engine {
        let mut cfg = config::Config::default();
        cfg.set_model_settings(
            "openai:test-model",
            model::ModelSettings {
                context_window: Some(window),
                ..model::ModelSettings::default()
            },
        );
        let mut opts = build_main_agent_options("openai:test-model".into(), cfg, None);
        opts.registry = registry;
        let bundle = build_agent(opts);
        Engine::new(bundle)
    }

    struct TextModel {
        text: String,
        context_window: usize,
    }

    #[async_trait::async_trait]
    impl model::Model for TextModel {
        #[allow(clippy::unnecessary_literal_bound)]
        fn name(&self) -> &str {
            "text-test-model"
        }

        fn context_window_tokens(&self) -> usize {
            self.context_window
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

    impl capabilities_core::Capability for ResetCountingCap {
        fn name(&self) -> &'static str {
            "reset-counting"
        }
        fn reset_session(&self) {
            self.resets
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn test_engine_with_text_model(text: impl Into<String>, context_window: usize) -> Engine {
        let model = Arc::new(TextModel {
            text: text.into(),
            context_window,
        });
        let agent = Arc::new(
            agent::Agent::<agent::CapabilityContext, String>::builder()
                .model_arc(model)
                .system_prompt("sys")
                .build(),
        );
        Engine::new(AgentBundle {
            agent,
            config: Arc::new(config::Config::default()),
            model_name: "text-test-model".into(),
            registry: None,
        })
    }

    struct WorkspaceGuard {
        _lock: tokio::sync::OwnedMutexGuard<()>,
        old: Vec<std::path::PathBuf>,
        root: std::path::PathBuf,
    }

    impl WorkspaceGuard {
        async fn new(label: &str) -> Self {
            static WORKSPACE_LOCK: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> =
                std::sync::OnceLock::new();
            let lock = WORKSPACE_LOCK
                .get_or_init(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
                .lock_owned()
                .await;
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let root = std::env::temp_dir().join(format!(
                "lulu-engine-{label}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&root).expect("create temp workspace");
            let old = capabilities_core::workspace_dirs();
            capabilities_core::set_workspace_dirs(vec![root.clone()]);
            Self {
                _lock: lock,
                old,
                root,
            }
        }

        fn path(&self) -> &std::path::Path {
            &self.root
        }
    }

    impl Drop for WorkspaceGuard {
        fn drop(&mut self) {
            capabilities_core::set_workspace_dirs(self.old.clone());
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[tokio::test]
    async fn record_and_persist_spills_oversized_assistant_answer() {
        let workspace = WorkspaceGuard::new("spill").await;
        let session_id = "20260702-f4-spill";
        let mut engine = test_engine_with_text_model("", 4_096);
        engine.session_id = Some(session_id.into());
        let huge = format!("# Big answer\n{}", "detail ".repeat(3_000));

        let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
        let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(16);
        let span = tracing::info_span!("test.turn");
        let flow = engine
            .record_and_persist(
                TurnOutcome {
                    output: huge.clone(),
                    usage: model::Usage::default(),
                },
                "expanded user",
                Vec::new(),
                workspace.path(),
                &span,
                &mut op_rx,
                &event_tx,
            )
            .await;

        assert!(matches!(flow, TurnFlow::Continue));
        let durable = engine.messages[1].text_content();
        assert!(durable.starts_with("# Big answer"));
        assert!(durable.contains(".lulu/sessions/20260702-f4-spill/artifacts/answer-"));
        assert!(
            durable.chars().count() < huge.chars().count(),
            "durable response should be the spill view, not the full answer"
        );

        let saved = sessions::load_session(session_id)
            .await
            .expect("saved session should load");
        assert_eq!(saved[1].text_content(), durable);
        let _ = sessions::delete_session(session_id).await;
    }

    #[tokio::test]
    async fn new_session_resets_capability_session_state() {
        let resets = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cap = Arc::new(ResetCountingCap {
            resets: resets.clone(),
        });
        let agent = Arc::new(
            agent::Agent::<agent::CapabilityContext, String>::builder()
                .model_arc(Arc::new(TextModel {
                    text: "ok".into(),
                    context_window: 128_000,
                }))
                .system_prompt("sys")
                .capabilities(vec![cap.clone()])
                .build(),
        );
        let engine = Engine::new(AgentBundle {
            agent,
            config: Arc::new(config::Config::default()),
            model_name: "text-test-model".into(),
            registry: None,
        });
        let (op_tx, op_rx) = mpsc::channel::<EngineOp>(4);
        let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(4);
        let handle = tokio::spawn(engine.run(op_rx, event_tx));

        op_tx.send(EngineOp::NewSession).await.unwrap();
        assert!(matches!(
            event_rx.recv().await,
            Some(EngineEvent::SessionCleared)
        ));
        op_tx.send(EngineOp::Shutdown).await.unwrap();
        handle.await.unwrap();

        assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn reset_capability_session_state_clears_store() {
        let mut engine = test_engine();
        engine
            .session_state
            .set("test-cap", "value", "session value".to_string());
        assert!(engine
            .session_state
            .get::<String>("test-cap", "value")
            .is_some());

        engine.reset_capability_session_state();

        assert!(engine
            .session_state
            .get::<String>("test-cap", "value")
            .is_none());
    }

    #[tokio::test]
    async fn load_session_resets_capability_session_state() {
        let session_id = "20260702-f14-load-reset";
        sessions::save_session(&[], "text-test-model", ".", Some(session_id))
            .await
            .expect("save session");

        let resets = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let cap = Arc::new(ResetCountingCap {
            resets: resets.clone(),
        });
        let agent = Arc::new(
            agent::Agent::<agent::CapabilityContext, String>::builder()
                .model_arc(Arc::new(TextModel {
                    text: "ok".into(),
                    context_window: 128_000,
                }))
                .system_prompt("sys")
                .capabilities(vec![cap])
                .build(),
        );
        let engine = Engine::new(AgentBundle {
            agent,
            config: Arc::new(config::Config::default()),
            model_name: "text-test-model".into(),
            registry: None,
        });
        let (op_tx, op_rx) = mpsc::channel::<EngineOp>(4);
        let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(4);
        let handle = tokio::spawn(engine.run(op_rx, event_tx));

        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
        op_tx
            .send(EngineOp::LoadSession {
                session_id: session_id.into(),
                reply: reply_tx,
            })
            .await
            .unwrap();
        assert_eq!(reply_rx.await.unwrap(), Ok(()));
        op_tx.send(EngineOp::Shutdown).await.unwrap();
        handle.await.unwrap();

        assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 1);
        let _ = sessions::delete_session(session_id).await;
    }

    #[tokio::test]
    async fn chat_turn_persists_expanded_at_file_text() {
        let workspace = WorkspaceGuard::new("at-file").await;
        std::fs::write(workspace.path().join("note.txt"), "EXPANDED_NOTE_CONTENT")
            .expect("write @ file");
        let mut engine = test_engine_with_text_model("ok", 128_000);

        let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
        let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(32);
        let flow = engine
            .run_chat_turn(
                "please inspect @note.txt".into(),
                Vec::new(),
                &mut op_rx,
                &event_tx,
            )
            .await;

        assert!(matches!(flow, TurnFlow::Continue));
        let persisted_user = engine.messages[0].text_content();
        assert!(persisted_user.contains("[file: note.txt]"));
        assert!(persisted_user.contains("EXPANDED_NOTE_CONTENT"));
        assert_ne!(persisted_user, "please inspect @note.txt");
        if let Some(id) = engine.session_id.clone() {
            let _ = sessions::delete_session(&id).await;
        }
    }

    #[tokio::test]
    async fn approval_ids_do_not_repeat_and_stale_responses_do_not_route() {
        use model::ApprovalDecision;

        let engine = test_engine();
        let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(16);

        let first_provider = engine.approval_channel(&event_tx);
        let first_task = tokio::spawn(async move {
            let args = serde_json::json!({"path": "old.txt"});
            first_provider.approve("write", &args).await
        });
        let first_id = match event_rx.recv().await.expect("first approval event") {
            EngineEvent::ApprovalRequest { approval_id, .. } => approval_id,
            other => panic!("unexpected event: {other:?}"),
        };
        assert_eq!(
            engine
                .approval_pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            1
        );

        engine.drain_pending_approvals();
        assert!(
            engine
                .approval_pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty(),
            "turn boundary must drop unanswered approvals"
        );
        engine.route_approval(first_id, true);
        assert!(
            matches!(
                first_task.await.expect("first approval task"),
                ApprovalDecision::Deny(_)
            ),
            "dropped approval oneshot must deny, not allow"
        );

        let second_provider = engine.approval_channel(&event_tx);
        let second_task = tokio::spawn(async move {
            let args = serde_json::json!({"path": "new.txt"});
            second_provider.approve("write", &args).await
        });
        let second_id = match event_rx.recv().await.expect("second approval event") {
            EngineEvent::ApprovalRequest { approval_id, .. } => approval_id,
            other => panic!("unexpected event: {other:?}"),
        };
        assert!(
            second_id > first_id,
            "approval ids must be engine-lifetime monotonic"
        );

        engine.route_approval(first_id, true);
        assert!(
            engine
                .approval_pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&second_id),
            "late response for old id must not resolve the new approval"
        );
        engine.route_approval(second_id, false);
        assert!(
            matches!(
                second_task.await.expect("second approval task"),
                ApprovalDecision::Deny(_)
            ),
            "new approval should resolve only from its own id"
        );
    }

    // The golden rule: a capability toggle during a turn must NOT swap the
    // tool set mid-run. RefreshConfig is therefore DEFERRED while busy (it
    // lands at the next idle boundary → the upcoming turn), never applied now.
    #[tokio::test]
    async fn refresh_config_is_deferred_while_busy() {
        let mut engine = test_engine();
        assert_eq!(engine.deferred.len(), 0);
        let disp = engine
            .handle_busy_op(
                EngineOp::RefreshConfig {
                    cfg: config::Config::default(),
                },
                "busy",
            )
            .await;
        assert!(matches!(disp, BusyDisposition::Handled));
        assert_eq!(engine.deferred.len(), 1, "RefreshConfig must be deferred");
        assert!(matches!(
            engine.deferred.front(),
            Some(EngineOp::RefreshConfig { .. })
        ));
    }

    // Contrast: the reply-bearing ReloadConfig is REFUSED while busy (so its
    // awaiter can't hang on a deferred reply) — it is not added to `deferred`,
    // and the caller receives a busy error.
    #[tokio::test]
    async fn reload_config_is_refused_while_busy() {
        let mut engine = test_engine();
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let disp = engine
            .handle_busy_op(
                EngineOp::ReloadConfig {
                    cfg: config::Config::default(),
                    reply: tx,
                },
                "busy",
            )
            .await;
        assert!(matches!(disp, BusyDisposition::Handled));
        assert_eq!(
            engine.deferred.len(),
            0,
            "ReloadConfig must not be deferred"
        );
        assert!(
            matches!(rx.try_recv(), Ok(Err(_))),
            "caller should get a busy error, not a hung channel"
        );
    }

    /// A compactor that deterministically shrinks any history to its first two
    /// messages — lets us assert auto-compaction ran without a real model call.
    struct ShrinkCompactor;
    #[async_trait::async_trait]
    impl Compactor for ShrinkCompactor {
        async fn compact(
            &self,
            messages: Vec<Message>,
            _model: Arc<dyn model::Model>,
        ) -> Vec<Message> {
            messages.into_iter().take(2).collect()
        }
    }
    struct TestCompactionCap;
    #[async_trait::async_trait]
    impl capabilities_core::Capability for TestCompactionCap {
        #[allow(clippy::unnecessary_literal_bound)]
        fn name(&self) -> &str {
            "test-compaction"
        }
        fn compactor(&self) -> Option<Arc<dyn Compactor>> {
            Some(Arc::new(ShrinkCompactor))
        }
    }

    struct BloatedCompactor;
    #[async_trait::async_trait]
    impl Compactor for BloatedCompactor {
        async fn compact(
            &self,
            _messages: Vec<Message>,
            _model: Arc<dyn model::Model>,
        ) -> Vec<Message> {
            vec![Message::assistant_text("x".repeat(20_000))]
        }
    }
    struct TestBloatedCompactionCap;
    #[async_trait::async_trait]
    impl capabilities_core::Capability for TestBloatedCompactionCap {
        fn name(&self) -> &'static str {
            "test-bloated-compaction"
        }
        fn compactor(&self) -> Option<Arc<dyn Compactor>> {
            Some(Arc::new(BloatedCompactor))
        }
    }

    /// Over the trigger threshold, a settled turn auto-compacts: `run_compaction`
    /// applies the contributed compactor, shrinks `self.messages`, and emits a
    /// `Compacted` event — the same path the manual `/compact` op drives.
    #[tokio::test]
    async fn auto_compaction_runs_when_over_threshold() {
        let registry = Arc::new(capabilities_core::Registry::new());
        capabilities_core::register_capability_in(&registry, |_cfg| {
            Arc::new(TestCompactionCap) as Arc<dyn capabilities_core::Capability>
        });
        // A tiny window forces the conversation over the trigger fraction.
        let mut engine = test_engine_with_window_and_registry(1, Some(registry));
        engine.messages = (0..8).map(|i| Message::user(format!("m{i}"))).collect();
        assert!(
            engine.should_auto_compact().await,
            "8 messages over a 1-token window must be over threshold"
        );

        let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
        let (event_tx, mut event_rx) = mpsc::channel::<EngineEvent>(16);
        let outcome = engine.run_compaction(&mut op_rx, &event_tx).await;

        assert!(matches!(outcome, CompactOutcome::Applied { .. }));
        assert_eq!(engine.messages.len(), 2, "ShrinkCompactor reduces to 2");
        let mut saw_compacted = false;
        while let Ok(ev) = event_rx.try_recv() {
            if matches!(ev, EngineEvent::Compacted { .. }) {
                saw_compacted = true;
            }
        }
        assert!(saw_compacted, "a Compacted event must be emitted");

        // Below threshold (huge window) it must NOT trigger.
        let mut huge = test_engine_with_window(10_000_000);
        huge.messages = (0..8).map(|i| Message::user(format!("m{i}"))).collect();
        assert!(
            !huge.should_auto_compact().await,
            "8 small messages under a 10M window must be under threshold"
        );
    }

    #[tokio::test]
    async fn compaction_rejects_smaller_message_count_when_tokens_grow() {
        let mut cfg = config::Config::default();
        cfg.set_model_settings(
            "openai:test-model",
            model::ModelSettings {
                context_window: Some(100_000),
                ..model::ModelSettings::default()
            },
        );
        let registry = Arc::new(capabilities_core::Registry::new());
        capabilities_core::register_capability_in(&registry, |_cfg| {
            Arc::new(TestBloatedCompactionCap) as Arc<dyn capabilities_core::Capability>
        });
        let mut opts = build_main_agent_options("openai:test-model".into(), cfg, None);
        opts.registry = Some(registry);
        let bundle = build_agent(opts);
        let mut engine = Engine::new(bundle);
        engine.messages = vec![
            Message::user("short"),
            Message::assistant_text("ok"),
            Message::user("short again"),
            Message::assistant_text("ok"),
        ];
        let original = engine.messages.clone();

        let (_op_tx, mut op_rx) = mpsc::channel::<EngineOp>(4);
        let (event_tx, _event_rx) = mpsc::channel::<EngineEvent>(16);
        let outcome = engine.run_compaction(&mut op_rx, &event_tx).await;

        assert!(
            matches!(outcome, CompactOutcome::Failed { .. }),
            "token growth must reject compaction even when message count shrinks"
        );
        assert_eq!(engine.messages.len(), original.len());
        assert_eq!(
            model::estimate::history_tokens(&engine.messages),
            model::estimate::history_tokens(&original)
        );
    }
}
