use config::Config;
use model::Part;
use tokio::sync::oneshot;

use crate::context_report::ContextBreakdown;

#[derive(Debug)]
pub enum EngineOp {
    /// A user turn. The engine runs it as one plain agent loop (the main
    /// bundle's agent, full tools, model→tools→model until done) and records
    /// the reply.
    Chat {
        text: String,
        /// Images attached in the composer (drag-drop / `[Image #N]` chips),
        /// already encoded as [`Part::Image`]. Merged with any images the
        /// engine inlines from `@path` mentions in `text`. Empty for a plain
        /// text turn.
        images: Vec<Part>,
    },
    NewSession,
    LoadSession {
        session_id: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// Request cancellation of the active chat turn. The engine aborts the
    /// spawned turn task (`chat_handle.abort()`); the resulting cancelled
    /// `JoinError` is handled by emitting an `Error` with `EngineErrorSource::Cancel`
    /// and preserving the pre-turn conversation history unchanged — the
    /// partial turn is discarded, not recorded.
    Cancel,
    /// Hot-swap the model. Rebuilds the agent bundle with the new model
    /// string on the next event-loop iteration. Replies with the resolved
    /// model name (after canonicalisation) or an error string.
    ///
    /// When `cfg` is `Some`, the bundle is rebuilt against that config —
    /// the CLI passes its freshest `Arc<Config>` here so `api_key` /
    /// `base_url` edits land in the new bundle along with the model
    /// swap. `None` keeps the engine's current bundle config (legacy
    /// callers).
    SetModel {
        model: String,
        cfg: Option<Config>,
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// Apply a fresh config to the running engine — rebuilds the agent
    /// bundle so `api_key`, `base_url`, capability slots, etc. take
    /// effect without a restart. Keeps the current model selection (or
    /// falls back to `cfg.model` if the engine has no model yet, which
    /// happens when the app launched with no config file).
    ReloadConfig {
        cfg: Config,
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// Like `ReloadConfig`, but fire-and-forget and *deferred* (not refused)
    /// when a turn is in flight. Used by the capabilities panel: toggling a
    /// capability rebuilds the agent bundle at the next idle boundary, so the
    /// new tool set applies to the UPCOMING turn — never mid-turn. The
    /// in-flight run always completes with the tool set it started with.
    RefreshConfig {
        cfg: Config,
    },
    /// Run the compact service over current history and replace it with the
    /// compacted result. Returns (`before_count`, `after_count`).
    Compact {
        reply: oneshot::Sender<Result<(usize, usize), String>>,
    },
    /// Compute a context-window breakdown (messages + tool schemas + system
    /// prompt vs. window) for the `/context` report. Read-only — does not
    /// mutate history. Replies with the assembled [`ContextBreakdown`].
    ContextReport {
        reply: oneshot::Sender<ContextBreakdown>,
    },
    /// Answer to an in-flight `EngineEvent::ApprovalRequest`. Identified by
    /// the matching `approval_id`. The CLI sends one of these for every
    /// approval prompt it surfaces.
    ApprovalResponse {
        approval_id: u64,
        allow: bool,
    },
    Shutdown,
}
