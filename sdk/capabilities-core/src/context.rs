//! Runtime state passed to capability tools, commands, and hooks.

use crate::RecoverPoisonedLock;
use crate::{
    DeferredApproval, HistoryMaintainer, HookStatus, SessionLayout, SessionMemory, SessionState,
    ToolProgress,
};
use model::{
    ApprovalProvider, EngineProfile, Model, ModelLimits, ProviderName, ResumeDecision, StopReason,
    Usage,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Run-scoped registry for asynchronous cleanup that has to be spawned from a
/// synchronous `Drop` path. The agent retains a clone and awaits every
/// registered completion before it tears down capability resources.
#[derive(Clone, Default)]
pub struct AsyncCleanupTracker {
    state: Arc<AsyncCleanupState>,
}

struct AsyncCleanupState {
    active: Mutex<usize>,
    changed: tokio::sync::watch::Sender<usize>,
}

impl Default for AsyncCleanupState {
    fn default() -> Self {
        let (changed, _receiver) = tokio::sync::watch::channel(0);
        Self {
            active: Mutex::new(0),
            changed,
        }
    }
}

struct CleanupCompletion(Arc<AsyncCleanupState>);

impl Drop for CleanupCompletion {
    fn drop(&mut self) {
        let mut active = self.0.active.lock().recover_poisoned();
        *active = active.saturating_sub(1);
        self.0.changed.send_replace(*active);
    }
}

impl AsyncCleanupTracker {
    pub fn spawn(&self, cleanup: impl std::future::Future<Output = ()> + Send + 'static) {
        let mut active = self.state.active.lock().recover_poisoned();
        *active = active.saturating_add(1);
        self.state.changed.send_replace(*active);
        drop(active);

        let completion = CleanupCompletion(self.state.clone());
        tokio::spawn(async move {
            // The guard reports completion on normal return, panic, or task
            // cancellation without transferring wait ownership to a waiter.
            let _completion = completion;
            cleanup.await;
        });
    }

    pub async fn wait(&self) {
        let mut changed = self.state.changed.subscribe();
        loop {
            if *changed.borrow_and_update() == 0 {
                return;
            }
            if changed.changed().await.is_err() {
                return;
            }
        }
    }
}

/// Live run state threaded to every capability tool/slash handler and lifecycle
/// hook. Cheap to clone (the run loop clones it once per tool dispatch). The
/// always-present run-scoped fields are owned/`Arc`; per-call details
/// (tool name, args, `read_only`) are passed as hook *parameters* rather than
/// stored here, so the struct needs no lifetime and the
/// `Tool<CapabilityContext>` / `Runner<CapabilityContext, _>` call sites are
/// unchanged.
#[derive(Clone)]
pub struct CapabilityContext {
    /// The session a hook acts for: its id, state, folders and memory.
    pub session: SessionScope,
    /// The run a hook fires in: its id, step, usage and approval channel.
    pub run: RunScope,
    /// The model this run sends to: its name, provider, handle and limits.
    pub model: ModelScope,
    /// The tool call a hook or a handler is working on: empty outside one.
    pub call: CallScope,
}

impl CapabilityContext {
    /// A context for out-of-turn handlers (slash commands, tests) that don't run
    /// inside the agent loop: no live run state, and an approval channel that
    /// defers every request (nothing that needs approval runs).
    #[must_use]
    pub fn detached() -> Self {
        Self {
            session: SessionScope::default(),
            run: RunScope::default(),
            model: ModelScope::default(),
            call: CallScope::default(),
        }
    }

    /// The window in tokens, `0` when unknown ([`ModelLimits::window_tokens`]).
    #[must_use]
    pub fn context_window(&self) -> usize {
        self.model.limits.window_tokens()
    }

    /// Where this session's workspace-local state lives. `None` without a
    /// session id or a memory resource: callers then skip session files, the
    /// same as for a detached context.
    #[must_use]
    pub fn session_layout(&self) -> Option<SessionLayout> {
        if self.session.id.is_empty() {
            return None;
        }
        self.session.memory.as_ref()?.layout(&self.session.id)
    }

    pub fn set_cleanup_tracker(&mut self, tracker: AsyncCleanupTracker) {
        self.run.cleanup_tracker = tracker;
    }

    #[must_use]
    pub fn cleanup_tracker(&self) -> AsyncCleanupTracker {
        self.run.cleanup_tracker.clone()
    }
}

/// What the run loop says about one tool call, for the hooks that gate it and
/// see its result and for the tool handler that runs it
/// ([`CapabilityContext::call`]). Every field is empty outside a tool call.
#[derive(Clone, Default)]
pub struct CallScope {
    /// The id of the tool call currently being gated, set by the run loop for
    /// the `before_tool*` phases so an approval gate can name the exact call it
    /// is authorizing (e.g. to correlate an ACP `session/request_permission`
    /// with its `tool_call`). Empty outside a tool-gate context.
    pub id: Arc<str>,
    /// The caller's decision for the call named by [`Self::id`],
    /// set by the run loop for the `before_tool*` phases of a resumed run
    /// (see `agent::RunRequest::resume`) and for the tool handler that runs the
    /// call. `None` for every call the caller has not answered, and outside
    /// a tool call. The approval gate honours it before any mode logic; a
    /// handler that asks its own approval (a skill's trust check) takes it
    /// as the answer.
    pub decision: Option<ResumeDecision>,
    /// The arguments a guard reads in the call named by
    /// [`Self::id`], as its tool declared them
    /// (`model::ToolDef::guarded`), set by the run loop for the
    /// `before_tool*` phases. Empty for a tool that declared none, and
    /// outside a tool call: the gate then reads a call by what it knows of
    /// its name.
    pub guarded: Vec<model::GuardedArg>,
    /// What the tool of the call named by [`Self::id`] belongs to
    /// (`model::ToolDef::owner`), set by the run loop for the `before_tool*`
    /// and `after_tool` phases: the gate binds a session rule to it, and a
    /// plugin's hook tells its own tools by it. `None` for a tool that declared
    /// none, and outside a tool call.
    pub owner: Option<String>,
    /// The name the tool of the call has when nothing displaces it
    /// (`model::ToolDef::home_name`), set by the run loop for the `before_tool*`
    /// and `after_tool` phases. A plugin's hook is asked about it too, so a
    /// name that moved does not take the tool from the hooks written for it.
    pub home: Option<String>,
    /// Where the tool call named by [`Self::id`] reports the output
    /// it has produced before it ends. Set by the run loop for the tool
    /// handler; `None` outside a tool call and for a call made outside the run
    /// loop. A tool that has nothing to report ignores it.
    pub progress: Option<ToolProgress>,
}

/// The model a run sends its requests to, as a hook sees it
/// ([`CapabilityContext::model`]). Empty for a detached context.
#[derive(Clone)]
pub struct ModelScope {
    /// The active model's name. A BARE name (no `provider:` prefix) — and one
    /// that may itself contain a colon, as local-server model ids routinely do
    /// (`qwen2.5-14b-instruct-generic-gpu:4`). Never parse a provider out of
    /// this; use [`Self::provider`], which the model reports authoritatively.
    pub name: Arc<str>,
    /// The configured provider serving this run (`Groq`, `Work OpenAI`), as
    /// reported by the model itself (`Model::provider`) rather than guessed
    /// from [`Self::name`]. `None` only when it is unknown — an
    /// out-of-turn/detached context, or an out-of-tree model built outside a
    /// configured provider. A capability that keys per-provider state off this
    /// must do nothing when it is `None` rather than assume a default.
    pub provider: Option<ProviderName>,
    /// The live inference client for this run — the SAME handle the agent
    /// sends its requests through (instrumented, settings-resolved), for
    /// capabilities that need an auxiliary model call of their own (the
    /// permission gate's `auto` classifier). A raw completion client: calling
    /// it runs no tools and re-enters no agent loop. `None` for detached and
    /// dry-run contexts — a capability must degrade (for the permission gate,
    /// degrade to ASKING), never buffer work until a model appears.
    pub handle: Option<Arc<dyn Model>>,
    /// The model's limits for this run: its window (already incorporating
    /// its per-model `context_window` config), a separate input limit (an
    /// engine's, or one learned from an out-of-memory refusal) and its output
    /// cap, each with its source. A capability sizes its thresholds with
    /// `WindowPlan::compute(&ctx.model.limits, &ctx.model.engine_profile)`; a size of one thing (a
    /// result, a recall block) may stay on [`CapabilityContext::context_window`]. Every
    /// context the bundle builds carries them; a bare
    /// [`CapabilityContext::detached`] knows none.
    pub limits: ModelLimits,
    /// What lulu records about the model's engine, beside its limits: the
    /// plan (`WindowPlan::compute(&ctx.model.limits, &ctx.model.engine_profile)`) reads
    /// both. Unknown for a bare [`CapabilityContext::detached`] context.
    pub engine_profile: EngineProfile,
}

impl Default for ModelScope {
    /// No model: no name, provider or handle, and unknown limits and engine.
    fn default() -> Self {
        Self {
            name: Arc::from(""),
            provider: None,
            handle: None,
            limits: ModelLimits::UNKNOWN,
            engine_profile: EngineProfile::UNKNOWN,
        }
    }
}

/// The run a hook fires in, as the run loop says it ([`CapabilityContext::run`]).
/// Empty for a detached context, whose approval channel defers.
#[derive(Clone)]
pub struct RunScope {
    /// Unique identity for the active agent run. Empty only for detached,
    /// out-of-turn contexts. A context handed to a run with this already
    /// set names the run (the caller chose the id); empty, the run makes one.
    pub id: Arc<str>,
    /// Cumulative token usage so far this run (a snapshot, refreshed per fire).
    pub usage: Usage,
    /// The current iteration of the run loop, starting at 1; `0` out-of-turn.
    pub iteration: u32,
    /// Why the model's most recent generation stopped, when known. Only
    /// populated for [`crate::FinishHooks::before_finish`] (the one hook that fires
    /// after a generation completes); `None` everywhere else and out-of-turn.
    /// `Some(StopReason::MaxTokens)` lets a grounding/abstention validator tell a
    /// truncated, likely-incomplete answer from a natural stop before trusting
    /// (or bouncing) it.
    pub stop_reason: Option<StopReason>,
    /// The interactive "ask the user" channel a gate delegates to when it needs
    /// confirmation. Defaults to [`DeferredApproval`] (the run ends with the
    /// call deferred and nothing runs) until a real provider is injected.
    pub approval: Arc<dyn ApprovalProvider>,
    /// Where a slow hook says what it is doing: the word the live area shows
    /// while it runs ([`HookStatus`]). Set by the conversation layer for a
    /// turn; `None` for a detached context and a run with no frontend.
    pub hook_status: Option<HookStatus>,
    /// True when the runtime is previewing the next request for accounting or
    /// display. Hooks should still edit the request copy, but skip publishing
    /// durable/live state.
    pub dry_run: bool,
    cleanup_tracker: AsyncCleanupTracker,
}

impl Default for RunScope {
    /// No run: no id, step or usage, and an approval channel that defers
    /// every request ([`DeferredApproval`]).
    fn default() -> Self {
        Self {
            id: Arc::from(""),
            usage: Usage::default(),
            iteration: 0,
            stop_reason: None,
            approval: Arc::new(DeferredApproval),
            hook_status: None,
            dry_run: false,
            cleanup_tracker: AsyncCleanupTracker::default(),
        }
    }
}

/// The session a hook acts for, as the agent bundle keeps it
/// ([`CapabilityContext::session`]). Empty for a detached context, whose state
/// is a private store of its own.
#[derive(Clone)]
pub struct SessionScope {
    /// Stable identity of the active conversation/session. Empty only for
    /// detached, out-of-turn contexts.
    pub id: Arc<str>,
    /// Per-session capability state, kept by the agent bundle under
    /// [`Self::id`] and cleared on session boundaries. Detached
    /// contexts get an empty private store.
    pub state: SessionState,
    /// Immutable workspace roots owned by the active agent bundle. Relative
    /// paths resolve against the first root; additional roots accept explicit
    /// absolute paths without consulting process-global mutable state.
    pub workspace_dirs: Arc<[PathBuf]>,
    /// The session-memory resource of the active bundle, for capabilities and
    /// the run loop to find this session's files. `None` for detached contexts
    /// and bundles that load no memory capability.
    pub memory: Option<Arc<dyn SessionMemory>>,
    /// The history maintainer of the active bundle (its compaction), for the
    /// run loop to compact the saved conversation inside a turn rather than
    /// refuse it. `None` for detached contexts and bundles with no maintainer.
    pub history_maintainer: Option<Arc<dyn HistoryMaintainer>>,
    /// The `provider:model` label a transcript is saved with: the session's
    /// model selection, the same one every save of the session writes. Empty
    /// for detached contexts and bundles with no selection.
    pub transcript_label: Arc<str>,
}

impl Default for SessionScope {
    /// No session: no id, folders, memory, maintainer or label, and an empty
    /// private state.
    fn default() -> Self {
        Self {
            id: Arc::from(""),
            state: SessionState::new(),
            workspace_dirs: Arc::from([]),
            memory: None,
            history_maintainer: None,
            transcript_label: Arc::from(""),
        }
    }
}
