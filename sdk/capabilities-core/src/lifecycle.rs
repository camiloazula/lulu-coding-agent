//! What a session boundary tells a capability: what opened it, and why a
//! capability is shut down; and [`Lifecycle`], the hooks a boundary runs.

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What opened the session boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionSource {
    /// A saved session is loaded.
    Resume,
    /// Every other boundary.
    New,
}

/// The boundary the dispatcher names when it shuts a capability down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum SessionEndReason {
    /// lulu exits.
    #[serde(rename = "agent shutdown")]
    AgentShutdown,
    /// A rebuild drops the capability.
    #[serde(rename = "bundle rebuild")]
    BundleRebuild,
}

/// What a capability does at a session boundary: when a session starts or
/// loads, and when the capability is shut down.
#[async_trait]
pub trait Lifecycle: Send + Sync {
    /// Reset per-session process state when the agent starts or loads a
    /// session. Resets run concurrently across capabilities. The bundle's
    /// dispatcher awaits every reset up to its bounded lifecycle deadline
    /// (20 s per capability) before the session boundary is published. A timeout is logged and
    /// the boundary proceeds, so implementations must synchronously disarm new
    /// work before any potentially slow await. Default no-op for stateless
    /// capabilities.
    ///
    /// `source` says what opened the boundary: [`SessionSource::Resume`] when
    /// a saved session is loaded, [`SessionSource::New`] for every other
    /// boundary (the agent starting, a new or cleared session).
    async fn reset_session(&self, _source: SessionSource) {}

    /// Release long-lived resources owned by this capability. The bundle's
    /// dispatcher calls this when a rebuild removes the capability and again
    /// during process shutdown, concurrently across capabilities, with a
    /// bounded deadline (20 s per capability). A timed-out hook is
    /// cancelled and teardown proceeds best-effort; implementations must disarm
    /// new work before slow cleanup and must be idempotent. Keeping teardown
    /// separate from synchronous [`Capability::configure`](crate::Capability::configure)
    /// lets subprocess and network resources close deterministically without
    /// blocking a bundle construction thread or spawning an untracked cleanup
    /// task.
    ///
    /// `reason` says which boundary the dispatcher is closing:
    /// [`SessionEndReason::BundleRebuild`] when a rebuild retires the
    /// capability, [`SessionEndReason::AgentShutdown`] for every other.
    async fn shutdown(&self, _reason: SessionEndReason) {}
}
