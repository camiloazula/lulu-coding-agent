//! The work the servers track: the background refresh, the operations that
//! run on the servers, and what is retired when either ends.

use std::sync::Mutex;

use super::RefreshControl;

/// The tracked work of [`McpServers`](super::McpServers), behind the one
/// lock it had before it was a part.
pub(super) struct TrackedWork {
    pub(super) control: Mutex<RefreshControl>,
}
