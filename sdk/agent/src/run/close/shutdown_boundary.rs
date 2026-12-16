//! [`ShutdownBoundary`]: which boundary a capability shutdown closes.

use capabilities_core::plugin_wire::SessionEndReason;

/// Which boundary a [`CapabilitySet::shutdown`](crate::run::CapabilitySet::shutdown) closes: the words in the log,
/// and the [`SessionEndReason`] every capability is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownBoundary {
    /// The agent's task ends (`agent shutdown`).
    AgentShutdown,
    /// A rebuild retires the capabilities its successor does not reuse
    /// (`bundle rebuild`).
    BundleRebuild,
    /// The agent ends while a rebuild's bundle was never adopted (`cancelled
    /// bundle build`). That bundle shares capabilities with the live one, so
    /// they are told the agent is shutting down, which it is.
    CancelledBuild,
    /// A frontend tears down a bundle it built and never ran (`startup
    /// cleanup`).
    StartupCleanup,
    /// A frontend tears down its bundle as it exits (`frontend cleanup`).
    FrontendCleanup,
    /// An aside's own bundle is done (`aside`).
    Aside,
}

impl ShutdownBoundary {
    /// The words the log names the boundary by.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentShutdown => "agent shutdown",
            Self::BundleRebuild => "bundle rebuild",
            Self::CancelledBuild => "cancelled bundle build",
            Self::StartupCleanup => "startup cleanup",
            Self::FrontendCleanup => "frontend cleanup",
            Self::Aside => "aside",
        }
    }

    /// What every capability's [`Lifecycle::shutdown`](capabilities_core::Lifecycle::shutdown) is told: only a
    /// rebuild that retires it is [`SessionEndReason::BundleRebuild`].
    #[must_use]
    pub const fn reason(self) -> SessionEndReason {
        match self {
            Self::BundleRebuild => SessionEndReason::BundleRebuild,
            Self::AgentShutdown
            | Self::CancelledBuild
            | Self::StartupCleanup
            | Self::FrontendCleanup
            | Self::Aside => SessionEndReason::AgentShutdown,
        }
    }
}
