//! The servers' connections: each server's client, the serial of the next
//! connection, and the lock a request holds while it connects.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use super::ClientEntry;

/// The connections of [`McpServers`](super::McpServers): each lock its own,
/// taken where it was before it was a part.
pub(super) struct Connections {
    pub(super) clients: Mutex<BTreeMap<String, ClientEntry>>,
    /// The serial of the next connection made.
    pub(super) serials: AtomicU64,
    /// One lock per server, held while a request connects to it (at first,
    /// or again for a key that changed): concurrent requests start it once.
    pub(super) connecting: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>,
}
