use config::Config;
use model::{ModelRef, Part, ProviderName};
use tokio::sync::oneshot;

use capabilities_core::{ChangedFile, FileSides, WorkingSetError};

use super::RebuildError;
use crate::sessions::SessionOpError;
use crate::{
    CompactError, ContextBreakdown, RevertError, SessionSettingError, ShellError, SlashCommandSpec,
    SlashError, StatusReport,
};

/// An operation for the agent.
///
/// The agent holds no session. Every op that reads or changes a conversation
/// names it by `session_id`, the id session memory saves it under; an empty
/// id is a conversation that is neither loaded nor saved. The frontend owns
/// which session it is talking to (it reserves ids with
/// [`AgentOp::ReserveSessionId`]) and the bundle derives each turn's
/// capability context from the id on the op.
#[derive(Debug)]
pub enum AgentOp {
    /// A user turn in `session_id`. The agent loads that conversation from
    /// session memory, runs it as one plain agent loop (the main bundle's
    /// agent, full tools, model→tools→model until done), and saves the
    /// settled pair back under the same id. Two agents that are sent the
    /// same id continue the same conversation.
    Chat {
        session_id: String,
        text: String,
        /// Images attached in the composer (drag-drop / `[Image #N]` chips),
        /// already encoded as [`Part::Image`]. Merged with any images the
        /// agent inlines from `@path` mentions in `text`. Empty for a plain
        /// text turn.
        images: Vec<Part>,
    },
    /// `/retry` in `session_id`: run its last question again from scratch,
    /// as a turn that emits what a `Chat` turn does. The model does not see
    /// that question's earlier attempts, and nothing is resumed. With no
    /// question saved the turn ends at once with an `Error`.
    Retry {
        session_id: String,
    },
    /// Session boundary: reset every session's capability state. If work is
    /// in flight, this acts as a reset barrier: cancel the work, discard
    /// already-deferred conversation work (a held `Compact` or `Slash` is
    /// answered that it did not run), then apply the reset before other
    /// deferred operations. Emits `SessionCleared`. Saved transcripts are not
    /// touched; the frontend picks the id its next turn names.
    NewSession,
    /// Mint a fresh session id for a conversation in `cwd` and hold an
    /// exclusive claim on it until its first save or the next session
    /// boundary. A frontend reserves before its first turn so it can name the
    /// conversation on every op (and an editor can hand the id back to
    /// `session/load` after a restart).
    ReserveSessionId {
        cwd: String,
        reply: oneshot::Sender<Result<String, SessionOpError>>,
    },
    /// Switch to a saved session: check its transcript can be read, run the
    /// session boundary for `session_id` alone (its capability state is
    /// dropped, so it starts at the configured defaults; other sessions keep
    /// theirs), and publish its context gauge. The agent stores nothing;
    /// later ops name the id themselves. A session in the archive is taken
    /// out of it, and the reply carries the words of that, `Restored <title>`,
    /// for the frontend to say.
    LoadSession {
        session_id: String,
        reply: oneshot::Sender<Result<Option<String>, SessionOpError>>,
    },
    /// Session boundary for `session_id` alone, with nothing to load: its
    /// capability state is dropped and every other session keeps its own.
    /// For a frontend with several open sessions, such as an editor thread
    /// reopened under an id the store never saved. Deferred while work is
    /// in flight, like `LoadSession`; replies once applied.
    ResetSession {
        session_id: String,
        reply: oneshot::Sender<()>,
    },
    /// Request cancellation of the active chat turn. The agent aborts the
    /// spawned turn task (`chat_handle.abort()`); the resulting cancelled
    /// `JoinError` is handled by emitting an `Error` with `AgentErrorSource::Cancel`
    /// and preserving the pre-turn conversation history unchanged — the
    /// partial turn is discarded, not recorded.
    Cancel,
    /// The stop that [`AgentOp::answer_approval`] sends right after a person's
    /// `Deny`: it ends the turn like [`AgentOp::Cancel`], but it is the call
    /// that was refused, not the work, so the turn's background jobs are
    /// kept for the message that resumes it. Only that stop is one; a
    /// `Cancel` is always a person's stop of the turn and ends its jobs,
    /// whatever was denied before it.
    CancelDenied,
    /// Hot-swap the model. Rebuilds the agent bundle with the new model
    /// string on the next event-loop iteration. Replies with the resolved
    /// model name (after canonicalisation) or an error string.
    ///
    /// When `cfg` is `Some`, the bundle is rebuilt against that config —
    /// the CLI passes its freshest `Arc<Config>` here so `api_key` /
    /// `base_url` edits land in the new bundle along with the model
    /// swap. `None` keeps the agent's current bundle config (legacy
    /// callers).
    ///
    /// `session_id` names the conversation whose context gauge is republished
    /// against the new model's window (empty: the gauge covers no history).
    SetModel {
        model: ModelRef,
        cfg: Option<Config>,
        session_id: String,
        reply: oneshot::Sender<Result<Option<ModelRef>, RebuildError>>,
    },
    /// Apply a fresh config to the running agent — rebuilds the agent
    /// bundle so `api_key`, `base_url`, capability slots, etc. take
    /// effect without a restart. Keeps the current model selection (or
    /// falls back to `cfg.model` if the agent has no model yet, which
    /// happens when the app launched with no config file).
    /// `session_id` is the conversation whose gauge is republished.
    ///
    /// `renames` lists each provider this config renames, as `(old, new)`:
    /// `cfg` carries the section under its new name and nothing else says it
    /// was the same one. Once the rebuild succeeds every session's effort
    /// follows the name, as the saved default does (`Config::move_effort`); a
    /// failed rebuild moves nothing. A rename not listed (a provider edited by
    /// hand in the YAML) resets to the default. A provider the agent had and
    /// `cfg` has not, that no rename names (to a name `cfg` has), is gone: every session's effort and
    /// thinking switch for it are forgotten, so a provider added later under
    /// that name starts at the default.
    ReloadConfig {
        cfg: Config,
        renames: Vec<(ProviderName, ProviderName)>,
        session_id: String,
        reply: oneshot::Sender<Result<Option<ModelRef>, RebuildError>>,
    },
    /// Like `ReloadConfig`, but fire-and-forget and *deferred* (not refused)
    /// when a turn is in flight. Used by the capabilities panel: toggling a
    /// capability rebuilds the agent bundle at the next idle boundary, so the
    /// new tool set applies to the UPCOMING turn — never mid-turn. The
    /// in-flight run always completes with the tool set it started with.
    /// `session_id` is the conversation whose gauge is republished.
    RefreshConfig {
        cfg: Config,
        session_id: String,
    },
    /// Run the compaction capability over the conversation saved under
    /// `session_id`; it saves the compacted result back to the store. Returns
    /// (`before_count`, `after_count`).
    Compact {
        session_id: String,
        reply: oneshot::Sender<Result<(usize, usize), CompactError>>,
    },
    /// Compute a context-window breakdown (messages + tool schemas + system
    /// prompt vs. window) of the next request in `session_id` for the
    /// `/context` report. Read-only — does not mutate history. Replies with
    /// the assembled [`ContextBreakdown`].
    ContextReport {
        session_id: String,
        reply: oneshot::Sender<ContextBreakdown>,
    },
    /// Snapshot the live bundle's model, capabilities, code-intelligence
    /// backend, and workspace root for a frontend-native `/status` view.
    /// Read-only and safe to serve while a turn is running. The rows are
    /// `session_id`'s (its reasoning effort among them); empty names none.
    StatusSnapshot {
        session_id: String,
        reply: oneshot::Sender<StatusReport>,
    },
    /// The files `session_id`'s tools wrote that now differ from the content
    /// the session first saw (a review pane's Changes tab). Read-only, so it
    /// is answered at once, even mid-turn; the list is empty when no
    /// capability keeps the record. `bash` writes and changes made outside
    /// the session's tools are not in it.
    WorkingSet {
        session_id: String,
        reply: oneshot::Sender<Vec<ChangedFile>>,
    },
    /// Send `AgentEvent::WorkingSetChanged` for each change to `session_id`'s
    /// record from now on (a write, a revert, a path dropped), in place of
    /// asking `WorkingSet` again. Ask for the list once after this, to start
    /// from: no change is missed between the two, since ops are taken in
    /// order. Asking again replaces the watch; a session that is cleared
    /// ends it (ask again for the new one). Answered at once, even mid-turn.
    WatchChanges {
        session_id: String,
    },
    /// Say that `session_id` runs one prompt and the process ends with it
    /// (`lulu -1`): a background job still running when the turn ends is
    /// stopped with a notice, where an interactive session keeps it. No
    /// reply; applied at once, even mid-turn.
    OneShot {
        session_id: String,
    },
    /// One of those files as the session first saw it and as it is now
    /// (what a diff is drawn from). Read-only, answered at once.
    FileSides {
        session_id: String,
        path: String,
        reply: oneshot::Sender<Result<FileSides, WorkingSetError>>,
    },
    /// Put one of those files back to what the session first saw (a file the
    /// session created is removed). A revert is a write of the session's:
    /// it asks the permission gate like a `write` call, through the same
    /// approval route (`AgentEvent::ApprovalRequest`, answered by
    /// `ApprovalResponse`), and is recorded like any other write. It is
    /// ordered against turns: while one runs, the revert waits for it to
    /// settle, so it can never be undone by a tool still writing the file.
    ///
    /// `call_id` is the id the frontend shows the revert's step under; the
    /// approval it raises carries it, so a frontend's question names the step
    /// and a denial settles that step.
    RevertChange {
        session_id: String,
        path: String,
        call_id: String,
        reply: oneshot::Sender<Result<(), RevertError>>,
    },
    /// Run one shell command in `session_id`'s shell (the review pane's
    /// `git commit`) and answer with the result string the `bash` tool would give
    /// the model, so a frontend can show it as a step. The command is gated as a
    /// `bash` call: it asks the permission gate like one, through the same
    /// approval route (`AgentEvent::ApprovalRequest`, answered by
    /// `ApprovalResponse`), and nothing runs unless the gate allows it. It runs in
    /// the session's working directory under the tool's timeout and kill rules. It
    /// is ordered against turns: while one runs, the command waits for it to
    /// settle, so it never races a tool of the turn. A `Cancel` while it waits
    /// answers `Err(ShellError::Denied("cancelled"))`.
    ///
    /// `call_id` is the id the frontend shows the run's step under; the
    /// approval it raises carries it, so a frontend's question names the step
    /// and a denial settles that step.
    RunShell {
        session_id: String,
        command: String,
        timeout_secs: u32,
        call_id: String,
        reply: oneshot::Sender<Result<String, ShellError>>,
    },
    /// List the slash commands a non-TUI frontend (e.g. ACP) can run
    /// headlessly: the agent's built-in text/action verbs plus every loaded
    /// capability's contributed commands, including aliases and input hints. The
    /// TUI's own interactive command set is unaffected. The list is
    /// `session_id`'s: its skill commands follow its profile. Empty names no
    /// session (the configured defaults).
    SlashCommands {
        session_id: String,
        reply: oneshot::Sender<Vec<SlashCommandSpec>>,
    },
    /// Execute a slash command headlessly in `session_id` and preserve the
    /// capability's [`capabilities_core::SlashOutcome`]. A `Chat` outcome must
    /// start a model turn in the calling frontend; `SysMsg` is rendered
    /// locally.
    Slash {
        session_id: String,
        verb: String,
        arg: String,
        reply: oneshot::Sender<Result<capabilities_core::SlashOutcome, SlashError>>,
    },
    /// Answer to an in-flight `AgentEvent::ApprovalRequest`. Identified by
    /// the matching `approval_id`. The CLI sends one of these for every
    /// approval prompt it surfaces.
    ApprovalResponse {
        approval_id: u64,
        answer: ApprovalAnswer,
    },
    /// Change `session_id`'s live setting `name` (a
    /// [`capabilities_core::LiveSetting`]: a capability's, such as the
    /// permission `mode`, or the SDK's reasoning [`crate::EFFORT_SETTING`] or
    /// [`crate::PROFILE_SETTING`]) to `value`. Handled at once, even
    /// mid-turn, like `ApprovalResponse`: the running turn shares the
    /// session's state, so its next tool call or model request uses the new
    /// value. A prompt already waiting stays until
    /// answered. The config is never written. Emits
    /// [`super::AgentEvent::SessionSettingChanged`] and replies with the
    /// canonical value, or with why the name or value was rejected.
    SetSessionSetting {
        session_id: String,
        name: String,
        value: String,
        reply: oneshot::Sender<Result<String, SessionSettingError>>,
    },
    /// Internal completion signal for optional model-metadata discovery. A
    /// generation prevents an older endpoint/model probe from refreshing the
    /// gauge after a newer bundle has been adopted. `session_id` is the
    /// conversation named by the op that scheduled the probe.
    #[doc(hidden)]
    ModelMetadataReady {
        generation: u64,
        session_id: String,
    },
    Shutdown,
}

/// A frontend's answer to an [`super::AgentEvent::ApprovalRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalAnswer {
    /// Run this call.
    AllowOnce,
    /// Run this call, and from now on every call of this session that the
    /// request's `session_rule` covers, without asking. The rule lives in the
    /// session's state and is never saved. Offer it only when the request
    /// names a rule; without one it allows this call once.
    AllowForSession,
    /// Do not run this call: a person said no.
    Deny,
    /// Do not run this call: this frontend has nobody to ask (a one-shot run).
    /// It is not a person's `Deny`. The call is denied all the same, and never
    /// runs; the difference is the words the model reads, which say that
    /// nobody could be asked and why the call needed asking, where a `Deny`
    /// says the user said no. It does not stop the turn
    /// ([`AgentOp::answer_approval`] adds a stop to a `Deny` only): the model
    /// is meant to read the words and go another way.
    Unattended,
}

impl AgentOp {
    /// What an interactive frontend sends for the answer to approval
    /// `approval_id`: the answer, and after a deny a stop (design spec
    /// §9.11, `Deny, and tell Lulu why`): the user says why in their next
    /// message, which resumes the turn. That stop is
    /// [`AgentOp::CancelDenied`], not `Cancel`: a deny keeps the turn's jobs,
    /// a stop of the person's own ends them. A frontend with no one there to
    /// type a reason (one-shot) sends the answer alone.
    #[must_use]
    pub fn answer_approval(approval_id: u64, answer: ApprovalAnswer) -> Vec<Self> {
        let mut ops = vec![Self::ApprovalResponse {
            approval_id,
            answer,
        }];
        if answer == ApprovalAnswer::Deny {
            ops.push(Self::CancelDenied);
        }
        ops
    }
}
