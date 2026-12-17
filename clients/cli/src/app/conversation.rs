//! The conversation: its state (`ConversationState`), and the methods on
//! `App` that keep it and name its session.
//!
//! Which session the TUI's agent ops name.
//!
//! The agent holds no session: every op that touches the conversation names
//! it. The TUI's current conversation is `App::session_id`, set when a session
//! is reserved or loaded, and cleared by `/clear`. The TUI owns it: a
//! `SessionSaved` naming another id never moves it.

use agent::AgentOp;
use tokio::sync::{mpsc, oneshot};

use crate::app::reflow::ReflowState;
use crate::app::App;
use crate::turn::TurnBlock;

/// Durable conversation and scrollback state: the SDK's transcript of it
/// (`agent::turn`, which owns every rule of what a turn is), plus what only a
/// terminal needs to print it.
///
pub(crate) struct ConversationState {
    pub(crate) transcript: agent::turn::Transcript,
    /// What each taken block rendered to (`scrollback::reflow_now`).
    pub(crate) render_cache: crate::turn::RenderCache,
    pub(crate) last_pushed_was_blank: bool,
    pub(crate) last_pushed_kind: Option<crate::turn::BlockKind>,
    pub(crate) reflow: ReflowState,
    /// What a loaded session's turns print in place of their cells
    /// (`scrollback::resume`).
    pub(crate) folds: crate::scrollback::resume::Folds,
}

/// Cap on retained transcript cells. Each reflow walks the full vec to
/// re-render at the current width, so very long sessions would pay a
/// proportional cost on every resize. 10k cells comfortably exceeds
/// even a long working session (typical messages stream into 5–20
/// cells), and the cost stays in the tens-of-ms range at that size.
///
/// Cells are dropped FIFO when over cap — the user is more likely to
/// care about recent context than the start of the session, and any
/// scrollback that fell out of the retained set was already past most
/// terminals' native scrollback retention anyway.
pub(super) const TRANSCRIPT_CELL_CAP: usize = 10_000;

impl App {
    /// Record a printed block as taken: the source of truth a reflow rebuilds
    /// the scrollback from. The transcript drops the oldest past its cap.
    pub(crate) fn push_transcript_cell(&mut self, block: TurnBlock) {
        self.conversation.transcript.mark_taken(block);
    }

    /// Leave the conversation: empty the reducer and everything that reads
    /// it or was about it. `/copy`, `/copy N`, the detail view and the
    /// reflow's source of truth read the reducer; an aside (§9.17) and the
    /// `!cmd` runs asking or saved (§9.18) were about the conversation. Both
    /// ways out of one, `/clear` and a load of another session, do this; a
    /// load does it alone, as what it keeps (the screen's spacing, the
    /// messages queued for it, which go out under the session loaded) is
    /// not the old conversation's.
    pub(crate) fn forget_conversation(&mut self) {
        self.conversation.transcript.clear();
        self.conversation.render_cache = crate::turn::RenderCache::default();
        self.conversation.folds = crate::scrollback::resume::Folds::default();
        self.turn.redo = None;
        // The steps it showed are gone.
        self.detail = None;
        // An aside's answer still on its way is dropped by id.
        self.dismiss_aside();
        self.shell.clear();
    }

    /// Reset the TUI-side conversation source of truth for a new session.
    /// This mirrors the agent's `NewSession` history reset so terminal
    /// reflow cannot resurrect blocks that were visible before `/clear`.
    pub(crate) fn clear_conversation_view(&mut self) {
        self.forget_conversation();
        self.conversation.last_pushed_was_blank = true;
        self.conversation.last_pushed_kind = None;
        self.turn.pending_user_msgs.clear();
    }
}

/// Why no session id was reserved: the agent is gone, it dropped the reply,
/// or its session memory could not reserve one.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ReserveError {
    /// The agent's op channel is closed.
    #[error("agent channel closed")]
    ChannelClosed,
    /// The agent took the op and dropped the reply.
    #[error("agent dropped the reply")]
    ReplyDropped,
    /// The agent's own failure, in its words.
    #[error(transparent)]
    Op(agent::sessions::SessionOpError),
}

impl App {
    /// The session's own value for the setting `name`, `None` when it chose
    /// none (the configured default then holds). While a `/resume` load is
    /// pending and no turn runs, the session the agent will use is the one
    /// being loaded: the value `name` was given while it loaded, parsed, or
    /// none, since a loaded session starts at the default. Otherwise the
    /// current session's own value, `own`.
    pub(crate) fn session_value<T>(
        &self,
        name: &str,
        parse: impl Fn(&str) -> Option<T>,
        own: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        match self
            .pending_reply
            .loading
            .as_ref()
            .filter(|_| !self.turn.is_streaming)
        {
            Some(loading) => loading
                .settings
                .iter()
                .rev()
                .find(|(setting, _)| setting == name)
                .and_then(|(_, value)| parse(value)),
            None => own(),
        }
    }

    /// The session id an agent op names: the current conversation, or empty
    /// before its first turn (an op then covers no saved history).
    pub(crate) fn conversation_id(&self) -> String {
        self.session_id.clone().unwrap_or_default()
    }

    /// The session id for a model turn or a live setting. Before the first
    /// turn of a conversation one is reserved through the agent
    /// ([`AgentOp::ReserveSessionId`], as ACP does at `session/new`), and the
    /// TUI waits for the reply before it sends the op, so the turn is saved
    /// under an id the TUI already names. The agent answers a reservation
    /// only when idle, so none is asked for while a turn runs: the op then
    /// names that turn's empty id. If the agent cannot reserve one, the turn
    /// still runs under an empty id and is not saved.
    pub(crate) async fn session_for_turn(&mut self, op_tx: &mpsc::Sender<AgentOp>) -> String {
        // A setting changed while a `/resume` load is pending, with no turn
        // running, is for the session being loaded: the agent loads it at
        // once and runs ops in order, so the setting lands after the load's
        // boundary. Mid-turn the agent defers the load but applies a setting
        // at once, so the setting stays with the running session.
        if let Some(loading) = self
            .pending_reply
            .loading
            .as_ref()
            .filter(|_| !self.turn.is_streaming)
        {
            return loading.id.clone();
        }
        if let Some(id) = &self.session_id {
            return id.clone();
        }
        if self.turn.is_streaming {
            return String::new();
        }
        let cwd = self
            .settings
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        match reserve_session_id(op_tx, &cwd).await {
            Ok(id) => {
                self.session_id = Some(id.clone());
                id
            }
            Err(error) => {
                tracing::warn!(%error, "no session id reserved; this turn will not be saved");
                String::new()
            }
        }
    }
}

/// A new session id reserved under `cwd` by the agent's session memory: the
/// one way a frontend gets one (the TUI, one-shot and ACP alike).
pub(crate) async fn reserve_session_id(
    op_tx: &mpsc::Sender<AgentOp>,
    cwd: &std::path::Path,
) -> Result<String, ReserveError> {
    let (reply, answer) = oneshot::channel();
    op_tx
        .send(AgentOp::ReserveSessionId {
            cwd: cwd.to_string_lossy().into_owned(),
            reply,
        })
        .await
        .map_err(|_| ReserveError::ChannelClosed)?;
    answer
        .await
        .map_err(|_| ReserveError::ReplyDropped)?
        .map_err(ReserveError::Op)
}

/// A stand-in agent for tests: it reserves session ids (`session-1`,
/// `session-2`, …) as the agent's session memory would, and passes every
/// other op on to the returned receiver.
#[cfg(test)]
pub(crate) fn answering_agent(capacity: usize) -> (mpsc::Sender<AgentOp>, mpsc::Receiver<AgentOp>) {
    let (op_tx, mut agent_rx) = mpsc::channel(capacity);
    let (seen_tx, seen_rx) = mpsc::channel(capacity);
    tokio::spawn(async move {
        let mut reserved = 0;
        while let Some(op) = agent_rx.recv().await {
            match op {
                AgentOp::ReserveSessionId { reply, .. } => {
                    reserved += 1;
                    let _ = reply.send(Ok(format!("session-{reserved}")));
                }
                op => {
                    if seen_tx.send(op).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    (op_tx, seen_rx)
}
