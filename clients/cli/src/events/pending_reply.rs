use agent::aside::AsideError;
use agent::op_loop::RebuildError;
use agent::sessions::SessionOpError;
use agent::{CompactError, ContextBreakdown};
use tokio::sync::mpsc;

use crate::app::PendingAgentReplyKind;

mod complete;
mod key_write;
pub(crate) mod off_loop;
mod start;

pub(crate) use complete::settle_pending_reply;
pub(crate) use key_write::start_key_write;
pub(crate) use start::{
    start_aside, start_compact, start_config_reload, start_context_report, start_mcp_reload,
    start_model_change, start_server_key, start_session_load,
};

pub(crate) type PendingReplySender = mpsc::UnboundedSender<PendingReplyEvent>;

#[derive(Debug)]
pub(crate) struct PendingReplyEvent {
    generation: u64,
    payload: PendingReplyPayload,
}

#[derive(Debug)]
pub(super) enum PendingReplyPayload {
    ModelChange {
        result: ReplyResult<Result<Option<agent::ModelRef>, RebuildError>>,
    },
    ConfigReload {
        success_message: Option<String>,
        commit: Option<Box<ConfigCommit>>,
        /// The providers the reload renamed, `(from, to)`.
        renames: Vec<(agent::ProviderName, agent::ProviderName)>,
        result: ReplyResult<Result<Option<agent::ModelRef>, RebuildError>>,
    },
    McpDiscovery {
        result: Result<usize, capability_mcp::McpError>,
    },
    McpApplied {
        server_count: usize,
        result: ReplyResult<Result<Option<agent::ModelRef>, RebuildError>>,
    },
    SessionLoad {
        session_id: String,
        prompts: Vec<String>,
        /// The session as it was saved, whose last turns are printed once it
        /// loads (`scrollback::resume`).
        saved: crate::scrollback::resume::Saved,
        /// The words of taking the session out of the archive, when it was
        /// archived.
        result: ReplyResult<Result<Option<String>, SessionOpError>>,
    },
    Compact {
        result: ReplyResult<Result<(usize, usize), CompactError>>,
    },
    ContextReport {
        result: ReplyResult<ContextBreakdown>,
    },
    /// The OS keyring answered a provider's key write (§9.12). Applied even
    /// when the wait was stopped or the session changed: the keyring has the
    /// key by then.
    ProviderKey {
        job: Box<agent::provider_ops::KeyJob>,
        result: Result<agent::provider_ops::KeyAnswer, agent::credentials::CredentialError>,
    },
    /// The thread that read the config files and fetched the keys for an external
    /// edit answered (`events::config_reload`).
    ConfigRead {
        /// `ConfigWriter::saves` when the files were read.
        saves: u64,
        result: Box<super::config_reload::ConfigRead>,
    },
    /// The answer to an aside (§9.17). It takes no pending slot, so the event
    /// carries the aside's id where the others carry a generation.
    Aside { result: Result<String, AsideError> },
    /// The credential store answered, or a key an MCP server is owed was
    /// written or forgotten (`agent::server_keys`): the sheets read the new
    /// state from the book; `said` is what to tell the person, when there is
    /// something to. It takes no pending slot.
    ServerKeys {
        said: Option<agent::server_keys::KeyNotice>,
    },
}

/// The agent dropped a reply it owed, so the wait ended: "Model change
/// aborted.".
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("aborted")]
pub(crate) struct ReplyLost;

/// An agent's reply, or [`ReplyLost`].
type ReplyResult<T> = Result<T, ReplyLost>;

#[derive(Debug)]
pub(crate) struct ConfigCommit {
    runtime: agent::Config,
    global: agent::Config,
    /// How many saves the config writer had been handed when the documents
    /// above were read from disk.
    saves_at_read: u64,
}

impl ConfigCommit {
    /// Documents read from disk when the config writer had been handed
    /// `saves_at_read` saves (`ConfigWriter::saves`).
    pub(crate) fn new(
        runtime_cfg: agent::Config,
        global_cfg: agent::Config,
        saves_at_read: u64,
    ) -> Self {
        Self {
            runtime: runtime_cfg,
            global: global_cfg,
            saves_at_read,
        }
    }

    /// Whether this process saved its config after these documents were read:
    /// they are older than the live ones then, and replacing the live ones
    /// would take that save's settings out of memory (and out of the next save).
    pub(crate) fn is_stale(&self, writer: &agent::config_writer::ConfigWriter) -> bool {
        writer.saves() != self.saves_at_read
    }
}

impl PendingReplyEvent {
    fn new(generation: u64, payload: PendingReplyPayload) -> Self {
        Self {
            generation,
            payload,
        }
    }

    /// The answer of the thread that read the config for an external edit.
    pub(super) fn config_read(
        generation: u64,
        saves: u64,
        result: super::config_reload::ConfigRead,
    ) -> Self {
        Self::new(
            generation,
            PendingReplyPayload::ConfigRead {
                saves,
                result: Box::new(result),
            },
        )
    }

    /// The credential store changed what it holds for a server's key, or a
    /// write of one ended: wake the loop so the open sheet draws it, saying
    /// what the write said.
    pub(crate) fn server_keys(said: Option<agent::server_keys::KeyNotice>) -> Self {
        Self::new(0, PendingReplyPayload::ServerKeys { said })
    }

    fn generation(&self) -> u64 {
        self.generation
    }

    /// The operation this answers, or `None` for an aside, which is not one.
    fn kind(&self) -> Option<PendingAgentReplyKind> {
        Some(match &self.payload {
            PendingReplyPayload::ModelChange { .. } => PendingAgentReplyKind::ModelChange,
            PendingReplyPayload::ConfigReload { .. } => PendingAgentReplyKind::ConfigReload,
            PendingReplyPayload::McpDiscovery { .. } | PendingReplyPayload::McpApplied { .. } => {
                PendingAgentReplyKind::McpReload
            }
            PendingReplyPayload::SessionLoad { .. } => PendingAgentReplyKind::SessionLoad,
            PendingReplyPayload::Compact { .. } => PendingAgentReplyKind::Compact,
            PendingReplyPayload::ContextReport { .. } => PendingAgentReplyKind::ContextReport,
            PendingReplyPayload::ProviderKey { .. } => PendingAgentReplyKind::ProviderKey,
            PendingReplyPayload::ConfigRead { .. } => PendingAgentReplyKind::ConfigRead,
            PendingReplyPayload::Aside { .. } | PendingReplyPayload::ServerKeys { .. } => {
                return None
            }
        })
    }
}

#[cfg(test)]
mod tests;
