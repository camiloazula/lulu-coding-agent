use config::Config;
use model::{ModelRef, Part};
use tokio::sync::oneshot;

use crate::context_report::ContextBreakdown;
use crate::status_report::StatusReport;
use crate::SlashCommandSpec;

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
    /// Clear history and reset capability session state. If work is in flight,
    /// this acts as a reset barrier: cancel the work, discard already-deferred
    /// chat turns, then apply the reset before other deferred operations.
    NewSession,
    /// The id the current conversation will be saved under, reserving one
    /// for `cwd` when nothing has been saved or reserved yet. An editor that
    /// can reopen sessions (ACP `session/load`) needs the id before the
    /// first turn, so it can hand it back after a restart.
    ReserveSessionId {
        cwd: String,
        reply: oneshot::Sender<Result<String, String>>,
    },
    LoadSession {
        session_id: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// Start an empty conversation that will be saved under `session_id`:
    /// an editor reopening a thread whose session was never saved (no turn
    /// happened) or predates persistent ids gets an empty thread under the
    /// id it knows, not a dead one.
    AdoptSessionId {
        session_id: String,
        reply: oneshot::Sender<()>,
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
        model: ModelRef,
        cfg: Option<Config>,
        reply: oneshot::Sender<Result<Option<ModelRef>, String>>,
    },
    /// Apply a fresh config to the running engine — rebuilds the agent
    /// bundle so `api_key`, `base_url`, capability slots, etc. take
    /// effect without a restart. Keeps the current model selection (or
    /// falls back to `cfg.model` if the engine has no model yet, which
    /// happens when the app launched with no config file).
    ReloadConfig {
        cfg: Config,
        reply: oneshot::Sender<Result<Option<ModelRef>, String>>,
    },
    /// Like `ReloadConfig`, but fire-and-forget and *deferred* (not refused)
    /// when a turn is in flight. Used by the capabilities panel: toggling a
    /// capability rebuilds the agent bundle at the next idle boundary, so the
    /// new tool set applies to the UPCOMING turn — never mid-turn. The
    /// in-flight run always completes with the tool set it started with.
    RefreshConfig {
        cfg: Config,
    },
    /// Run the compaction capability over the conversation in session memory;
    /// it saves the compacted result back to the store. Returns
    /// (`before_count`, `after_count`).
    Compact {
        reply: oneshot::Sender<Result<(usize, usize), String>>,
    },
    /// Compute a context-window breakdown (messages + tool schemas + system
    /// prompt vs. window) for the `/context` report. Read-only — does not
    /// mutate history. Replies with the assembled [`ContextBreakdown`].
    ContextReport {
        reply: oneshot::Sender<ContextBreakdown>,
    },
    /// Snapshot the live bundle's model, capabilities, code-intelligence
    /// backend, and workspace root for a frontend-native `/status` view.
    /// Read-only and safe to serve while a turn is running.
    StatusSnapshot {
        reply: oneshot::Sender<StatusReport>,
    },
    /// List the slash commands a non-TUI frontend (e.g. ACP) can run
    /// headlessly: the engine's built-in text/action verbs plus every loaded
    /// capability's contributed commands, including aliases and input hints. The
    /// TUI's own interactive command set is unaffected.
    SlashCommands {
        reply: oneshot::Sender<Vec<SlashCommandSpec>>,
    },
    /// Execute a slash command headlessly and preserve the capability's
    /// [`capabilities_core::SlashOutcome`]. A `Chat` outcome must start a model
    /// turn in the calling frontend; `SysMsg` is rendered locally.
    Slash {
        verb: String,
        arg: String,
        reply: oneshot::Sender<Result<capabilities_core::SlashOutcome, String>>,
    },
    /// Answer to an in-flight `EngineEvent::ApprovalRequest`. Identified by
    /// the matching `approval_id`. The CLI sends one of these for every
    /// approval prompt it surfaces.
    ApprovalResponse {
        approval_id: u64,
        allow: bool,
    },
    /// Internal completion signal for optional model-metadata discovery. A
    /// generation prevents an older endpoint/model probe from refreshing the
    /// gauge after a newer bundle has been adopted.
    #[doc(hidden)]
    ModelMetadataReady {
        generation: u64,
    },
    Shutdown,
}
