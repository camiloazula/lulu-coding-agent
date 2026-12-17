//! A reply the TUI waits for from the agent (`PendingReplyState`): which
//! operation it is, its generation, and the methods on `App` that begin,
//! abandon and finish the wait.

use std::collections::BTreeSet;

use crate::app::App;

/// Generation-guarded reply operation currently awaiting agent acknowledgement.
pub(crate) struct PendingReplyState {
    pub(crate) pending: Option<PendingAgentReply>,
    pub(crate) generation: u64,
    /// The session a `/resume` load is switching to, while it is pending:
    /// a setting changed meanwhile names it (the agent applies it after the
    /// load, in op order), and what the agent confirms for it is kept here
    /// until the load lands. `None` when no load is pending.
    pub(crate) loading: Option<LoadingSession>,
    /// A config reload asked for while another operation held the slot (the
    /// TUI's config is ahead of the agent's until it is sent): sent when the slot
    /// frees, from the config as it is then.
    pub(crate) queued_reload: Option<QueuedReload>,
    /// The providers the config handed to the agent with the operation now
    /// pending names (a reload, a model change): what the agent's config has once
    /// it answers ([`App::agent_adopted`]).
    pub(crate) sent_providers: Option<BTreeSet<agent::ProviderName>>,
    /// The part of the pending reload's message that a skipped reload owed (the
    /// rename notice folded into it), apart from the reload's own: a disk read
    /// whose result is not adopted drops its own words and keeps these.
    pub(crate) owed_message: Option<String>,
}

/// What a skipped config reload still owes the agent: the message to say when it
/// lands and the provider renames it names (`AgentOp::ReloadConfig { renames }`).
/// Several skipped reloads are one: their messages join and their renames
/// follow in order, a rename of a name an earlier one made composing with it.
#[derive(Debug, Default)]
pub(crate) struct QueuedReload {
    pub(crate) message: Option<String>,
    pub(crate) renames: Vec<(agent::ProviderName, agent::ProviderName)>,
}

impl QueuedReload {
    /// This reload and the `later` one, as one.
    pub(crate) fn then(mut self, later: Self) -> Self {
        self.message = match (self.message, later.message) {
            (Some(first), Some(second)) => Some(format!("{first} {second}")),
            (first, second) => first.or(second),
        };
        for (from, to) in later.renames {
            match self.renames.iter().position(|(_, made)| *made == from) {
                Some(at) if self.renames[at].0 == to => {
                    self.renames.remove(at);
                }
                Some(at) => self.renames[at].1 = to,
                None => self.renames.push((from, to)),
            }
        }
        self
    }
}

/// A session being loaded, and the live settings the agent confirmed for it
/// before the load landed (`name`, `value`).
pub(crate) struct LoadingSession {
    pub(crate) id: String,
    pub(crate) settings: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingAgentReplyKind {
    ModelChange,
    ConfigReload,
    McpReload,
    SessionLoad,
    Compact,
    ContextReport,
    /// A provider's API key being written to the OS keyring, off the event loop.
    ProviderKey,
    /// The config files read, and the keys fetched, for an external edit, off the
    /// event loop.
    ConfigRead,
}

impl PendingAgentReplyKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ModelChange => "model change",
            Self::ConfigReload => "config reload",
            Self::McpReload => "MCP reload",
            Self::SessionLoad => "session load",
            Self::Compact => "compaction",
            Self::ContextReport => "context report",
            Self::ProviderKey => "API key save",
            Self::ConfigRead => "config reload",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PendingAgentReply {
    pub(crate) generation: u64,
    pub(crate) kind: PendingAgentReplyKind,
    pub(crate) abandoned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingReplyResolution {
    Active,
    Abandoned,
    Stale,
}

impl App {
    pub(crate) fn begin_agent_reply(&mut self, kind: PendingAgentReplyKind) -> Option<u64> {
        if self.pending_reply.pending.is_some() {
            return None;
        }
        self.pending_reply.generation = self.pending_reply.generation.saturating_add(1);
        let generation = self.pending_reply.generation;
        self.pending_reply.pending = Some(PendingAgentReply {
            generation,
            kind,
            abandoned: false,
        });
        Some(generation)
    }

    pub(crate) fn pending_agent_reply_label(&self) -> Option<&'static str> {
        self.pending_reply
            .pending
            .map(|pending| pending.kind.label())
    }

    /// Name the in-flight operation that must retain an immutable config
    /// snapshot until the agent acknowledges its rebuild. Callers use this
    /// as a short-lived mutation barrier: otherwise a deferred model/config
    /// rebuild can re-apply an older permission, thinking, profile, or
    /// capability value after the user has already selected a newer one.
    pub(crate) fn config_change_blocker(&self) -> Option<&'static str> {
        self.pending_reply
            .pending
            .and_then(|pending| match pending.kind {
                PendingAgentReplyKind::ModelChange
                | PendingAgentReplyKind::ConfigReload
                | PendingAgentReplyKind::McpReload
                | PendingAgentReplyKind::ConfigRead
                | PendingAgentReplyKind::ProviderKey => Some(pending.kind.label()),
                PendingAgentReplyKind::SessionLoad
                | PendingAgentReplyKind::Compact
                | PendingAgentReplyKind::ContextReport => None,
            })
    }

    /// Whether the agent may still load or save the active session: a turn
    /// is streaming, or a session-scoped reply (load, compaction, context
    /// report) is outstanding. Deleting the session now would be undone.
    pub(crate) fn session_in_use(&self) -> bool {
        self.turn.is_streaming
            || self.pending_reply.pending.is_some_and(|pending| {
                matches!(
                    pending.kind,
                    PendingAgentReplyKind::SessionLoad
                        | PendingAgentReplyKind::Compact
                        | PendingAgentReplyKind::ContextReport
                )
            })
    }

    /// Whether a `/resume` is switching to `session_id` and has not landed:
    /// the session is about to be the active one, so it is in use like it.
    pub(crate) fn session_being_loaded(&self, session_id: &str) -> bool {
        self.pending_reply
            .loading
            .as_ref()
            .is_some_and(|loading| loading.id == session_id)
    }

    pub(crate) fn abandon_agent_reply_wait(&mut self) -> Option<PendingAgentReplyKind> {
        let pending = self.pending_reply.pending.as_mut()?;
        pending.abandoned = true;
        Some(pending.kind)
    }

    pub(crate) fn invalidate_pending_agent_reply(&mut self) {
        // A load whose reply no longer lands switches to nothing.
        self.pending_reply.loading = None;
        self.pending_reply.generation = self.pending_reply.generation.saturating_add(1);
        if let Some(pending) = self.pending_reply.pending.as_mut() {
            pending.abandoned = true;
        }
    }

    pub(crate) fn finish_agent_reply(
        &mut self,
        generation: u64,
        kind: PendingAgentReplyKind,
    ) -> PendingReplyResolution {
        if generation != self.pending_reply.generation {
            if self
                .pending_reply
                .pending
                .is_some_and(|pending| pending.generation == generation && pending.kind == kind)
            {
                self.pending_reply.pending = None;
            }
            return PendingReplyResolution::Stale;
        }

        match self.pending_reply.pending {
            Some(pending) if pending.generation == generation && pending.kind == kind => {
                self.pending_reply.pending = None;
                if pending.abandoned {
                    PendingReplyResolution::Abandoned
                } else {
                    PendingReplyResolution::Active
                }
            }
            _ => PendingReplyResolution::Stale,
        }
    }
}
