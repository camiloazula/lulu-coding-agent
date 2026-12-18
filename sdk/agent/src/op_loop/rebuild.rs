//! A rebuild of the agent's bundle: the build in flight, the candidate it
//! made, and what the last rebuild changed for the op that asked for it to
//! tell.

use super::build_thread::AgentBuildReceiver;
use super::events::AgentEvent;
use crate::AgentBundle;

/// A bundle being built, the candidate it made until it is adopted or shut
/// down, and what the last build changed.
pub(super) struct Rebuild {
    /// A bundle build remains agent-owned while its blocking task runs. Tokio
    /// cannot abort a `spawn_blocking` closure once it starts; retaining the
    /// handle here lets out-of-band shutdown join and explicitly retire a
    /// candidate whose adoption future was cancelled.
    pub(super) build: Option<AgentBuildReceiver>,
    /// Completed, configured candidate held across every awaited retirement
    /// step until it is either adopted or explicitly shut down.
    pub(super) candidate: Option<AgentBundle>,
    /// What the last rebuild changed (its model, its tools) and kept in the
    /// sessions that had not chosen a setting whose default it changed
    /// ([`kept`](super::kept)), for the op that asked for the rebuild to tell
    /// the frontend.
    pub(super) changed: Vec<AgentEvent>,
}
