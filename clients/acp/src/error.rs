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
