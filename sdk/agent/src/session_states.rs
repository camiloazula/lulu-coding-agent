//! Per-session capability state, keyed by session id.
//!
//! A frontend names the session on every operation; the bundle hands each
//! turn and out-of-turn hook the [`SessionState`] for that id, so no host has
//! to hold one. The registry survives bundle rebuilds (a model or config
//! switch keeps a session's state). A boundary for one session drops that
//! session's state only; `NewSession` drops every session's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::{LiveSetting, SessionState};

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

    /// Drop `session_id`'s state only; every other session keeps its own.
    pub fn remove(&self, session_id: &str) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session_id);
    }

    /// In every session's state, move the live settings kept under each `(old,
    /// new)` at once (see [`SessionState::move_live_settings`]).
    pub(crate) fn move_live_settings(&self, moves: &[(String, String)]) {
        for state in self
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            state.move_live_settings(moves);
        }
    }

    /// In every session's state, forget the live setting kept under `key` (see
    /// [`SessionState::forget_live_setting`]).
    pub(crate) fn forget_live_setting(&self, key: &str) {
        for state in self
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            state.forget_live_setting(key);
        }
    }

    /// In every session that has not chosen its own value of one of
    /// `settings`, record that setting's default as its value, so a later
    /// change of the default leaves the session where it is. Returns each
    /// session and setting it recorded.
    pub(crate) fn keep_unchosen(&self, settings: &[LiveSetting]) -> Vec<(String, LiveSetting)> {
        let mut kept = Vec::new();
        for (session_id, state) in self
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            for setting in settings {
                if state.live_setting(&setting.key).is_none() {
                    state.set_live_setting(&setting.key, setting.default);
                    kept.push((session_id.clone(), setting.clone()));
                }
            }
        }
        kept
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

    #[test]
    fn remove_drops_one_session_and_keeps_the_others() {
        let states = SessionStates::default();
        states.get("a").set("cap", "key", 1_u32);
        states.get("b").set("cap", "key", 2_u32);
        states.remove("a");
        assert!(states.get("a").get::<u32>("cap", "key").is_none());
        assert_eq!(*states.get("b").get::<u32>("cap", "key").unwrap(), 2);
    }
}
