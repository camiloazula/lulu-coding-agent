//! Per-session capability state, keyed by session id.
//!
//! A frontend names the session on every operation; the bundle hands each
//! turn and out-of-turn hook the [`SessionState`] for that id, so no host has
//! to hold one. The registry survives bundle rebuilds (a model or config
//! switch keeps a session's state) and is cleared at every session boundary.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::SessionState;

/// Shared map from session id to that session's capability state. Cheap to
/// clone; clones share the map.
#[derive(Clone, Default)]
pub struct SessionStates {
    inner: Arc<Mutex<HashMap<String, SessionState>>>,
}

impl SessionStates {
    /// The state for `session_id`, created empty on first use.
    #[must_use]
    pub fn get(&self, session_id: &str) -> SessionState {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(session_id.to_string())
            .or_default()
            .clone()
    }

    /// Drop every session's state, so absent state means default again.
    pub fn clear(&self) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Whether state is registered under `session_id`, without creating it.
    #[cfg(test)]
    pub(crate) fn contains(&self, session_id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(session_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_id_shares_state_and_another_does_not() {
        let states = SessionStates::default();
        states.get("a").set("cap", "key", 1_u32);
        assert_eq!(*states.get("a").get::<u32>("cap", "key").unwrap(), 1);
        assert!(states.get("b").get::<u32>("cap", "key").is_none());
    }

    #[test]
    fn clones_share_the_map_and_clear_empties_it() {
        let states = SessionStates::default();
        let clone = states.clone();
        states.get("a").set("cap", "key", 1_u32);
        assert!(clone.get("a").get::<u32>("cap", "key").is_some());
        clone.clear();
        assert!(states.get("a").get::<u32>("cap", "key").is_none());
    }
}
