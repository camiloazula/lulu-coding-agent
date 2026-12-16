//! How the ACP frontend fails: asking the agent, and its settings.

/// Why asking the agent for something failed: its channel is gone, it let
/// the reply go, or the op itself failed with `E` (`Infallible` for an op
/// whose reply carries no error).
#[derive(Debug, thiserror::Error)]
pub(crate) enum AskError<E = std::convert::Infallible> {
    /// The agent's op channel is closed: the agent has stopped.
    #[error("agent channel closed")]
    ChannelClosed,
    /// The agent took the op and dropped the reply.
    #[error("agent dropped the reply")]
    ReplyDropped,
    /// The op's own failure, in the agent's words.
    #[error(transparent)]
    Op(E),
}

/// Why the user's own config could not be saved after a command changed it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SettingsError {
    /// The config this frontend holds could not be read: its lock was
    /// poisoned.
    #[error("the settings are not available")]
    Unavailable,
    /// The write failed, in the config writer's words.
    #[error(transparent)]
    Save(agent::config::ConfigError),
    /// The thread that wrote it ended before it said how it went.
    #[error("the save did not finish")]
    Unfinished,
}
