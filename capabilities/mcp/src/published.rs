//! What the capability publishes: the servers' tools, their names and the
//! state discovery leaves, shared with the servers that refresh it.

use std::sync::{Arc, RwLock};

use crate::servers::McpState;

/// The capability's published state, behind the lock its servers share.
#[derive(Clone, Default)]
pub(crate) struct Published {
    pub(crate) state: Arc<RwLock<McpState>>,
}
