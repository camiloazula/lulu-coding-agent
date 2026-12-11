//! Live settings: values a user changes during a session, such as the
//! permission mode or the reasoning effort.
//!
//! A capability ([`crate::Capability::live_settings`]) or the SDK itself
//! (the agent's `effort`, the [`crate::profile_setting`]) declares each one
//! with a name, its allowed values and a default read from config. The value
//! a session chose lives in that session's [`SessionState`], so two sessions
//! never share one, and a running turn sees a change on its next read because
//! it holds the same state. Nothing is a process static. A frontend also
//! saves a change as the configured default, so a new session starts with
//! it; a session that never chose keeps the value it ran at when that
//! default changes (the agent records it, `SessionStates::keep_unchosen`).
//! The agent routes a change (`AgentOp::SetSessionSetting`) to the declaration
//! by name without knowing what the setting means.

use std::collections::HashMap;
use std::sync::{PoisonError, RwLock};

use crate::SessionState;

/// One live setting a capability or the SDK declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveSetting {
    /// The name frontends change it by, unique across the SDK and the loaded
    /// capabilities.
    pub name: &'static str,
    /// Where a session keeps its value in its [`SessionState`]: the name,
    /// unless the setting keeps one value per scope. The agent's `effort`
    /// keeps one per provider, since each provider names its levels
    /// differently, so switching models never carries a level across.
    pub key: String,
    /// Every value it accepts, in its canonical spelling.
    pub values: Vec<&'static str>,
    /// The value a session has until it chooses another: the configured one.
    /// Always one of [`Self::values`].
    pub default: &'static str,
}

impl LiveSetting {
    /// A setting kept under its own name.
    #[must_use]
    pub fn new(name: &'static str, values: Vec<&'static str>, default: &'static str) -> Self {
        Self {
            name,
            key: name.to_string(),
            values,
            default,
        }
    }

    /// This setting, kept under `key` instead of its name.
    #[must_use]
    pub fn keyed(self, key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            ..self
        }
    }

    /// Record `value` for this setting in `state`, when the setting accepts
    /// it. Returns the canonical spelling, or `None` when it is rejected
    /// (and nothing is written).
    pub fn set(&self, state: &SessionState, value: &str) -> Option<&'static str> {
        let canonical = self.canonical(value)?;
        state.set_live_setting(&self.key, canonical);
        Some(canonical)
    }

    /// The canonical spelling of `value`, matched without regard to case, or
    /// `None` when the setting does not accept it.
    #[must_use]
    pub fn canonical(&self, value: &str) -> Option<&'static str> {
        self.values
            .iter()
            .copied()
            .find(|allowed| allowed.eq_ignore_ascii_case(value))
    }

    /// The value `state` holds for this setting, or the default when the
    /// session never chose one (or chose one this setting no longer accepts).
    #[must_use]
    pub fn current(&self, state: &SessionState) -> &'static str {
        state
            .live_setting(&self.key)
            .and_then(|value| self.canonical(&value))
            .unwrap_or(self.default)
    }
}

/// The values a session chose, by setting name.
#[derive(Default)]
struct LiveValues(RwLock<HashMap<String, String>>);

const OWNER: &str = "capabilities-core";
const KEY: &str = "live-settings";

impl SessionState {
    /// The value this session chose for the live setting `name`, or `None`
    /// when it kept the default. Cleared with the rest of the state at a
    /// session boundary.
    #[must_use]
    pub fn live_setting(&self, name: &str) -> Option<String> {
        self.get::<LiveValues>(OWNER, KEY)?
            .0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned()
    }

    /// Record this session's value for the live setting `name`. The caller
    /// validates it against the declaration first.
    pub fn set_live_setting(&self, name: &str, value: &str) {
        self.get_or_insert_with(OWNER, KEY, LiveValues::default)
            .0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_string(), value.to_string());
    }

    /// Move this session's value of the live setting kept under `old` to
    /// `new`, replacing whatever `new` held; nothing happens when it chose
    /// none under `old`. For a setting kept per scope (the agent's effort, per
    /// provider) whose scope was renamed.
    pub fn move_live_setting(&self, old: &str, new: &str) {
        self.move_live_settings(&[(old.to_string(), new.to_string())]);
    }

    /// [`Self::move_live_setting`] for several `(old, new)` at once: every value
    /// leaves its old key before any is stored under a new one, so moves that
    /// chain or swap (`a` to `b` with `b` to `a`) lose nothing.
    pub fn move_live_settings(&self, moves: &[(String, String)]) {
        let Some(values) = self.get::<LiveValues>(OWNER, KEY) else {
            return;
        };
        let mut values = values.0.write().unwrap_or_else(PoisonError::into_inner);
        let taken: Vec<_> = moves
            .iter()
            .filter_map(|(old, new)| Some((new, values.remove(old)?)))
            .collect();
        for (new, value) in taken {
            values.insert(new.clone(), value);
        }
    }

    /// Forget this session's value of the live setting kept under `key`, so it
    /// runs at the declared default again; nothing happens when it chose none.
    /// For a setting kept per scope whose scope is gone.
    pub fn forget_live_setting(&self, key: &str) {
        let Some(values) = self.get::<LiveValues>(OWNER, KEY) else {
            return;
        };
        values
            .0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn mode(default: &'static str) -> LiveSetting {
        LiveSetting::new("mode", vec!["manual", "auto", "bypass"], default)
    }

    #[test]
    fn a_keyed_setting_keeps_one_value_per_key() {
        let state = SessionState::new();
        let first = LiveSetting::new("effort", vec!["low", "max"], "low").keyed("effort.a");
        let second = LiveSetting::new("effort", vec!["low", "none"], "low").keyed("effort.b");
        assert_eq!(first.set(&state, "MAX"), Some("max"));
        assert_eq!(second.set(&state, "max"), None, "rejected, nothing written");
        assert_eq!(first.current(&state), "max");
        assert_eq!(second.current(&state), "low", "the other key is untouched");
        assert_eq!(state.live_setting("effort"), None, "never kept by name");
    }

    #[test]
    fn a_session_reads_its_own_value_or_the_default() {
        let (a, b) = (SessionState::new(), SessionState::new());
        let setting = mode("manual");
        a.set_live_setting("mode", "bypass");
        assert_eq!(setting.current(&a), "bypass");
        assert_eq!(
            setting.current(&b),
            "manual",
            "another session is untouched"
        );
        assert_eq!(
            mode("auto").current(&b),
            "auto",
            "the default is the configured one"
        );
    }

    #[test]
    fn clones_share_values_and_clear_restores_the_default() {
        let state = SessionState::new();
        let running_turn = state.clone();
        state.set_live_setting("mode", "bypass");
        assert_eq!(running_turn.live_setting("mode").as_deref(), Some("bypass"));
        state.clear();
        assert_eq!(mode("manual").current(&running_turn), "manual");
    }

    #[test]
    fn canonical_matches_without_case_and_rejects_the_rest() {
        let setting = mode("manual");
        assert_eq!(setting.canonical("BYPASS"), Some("bypass"));
        assert_eq!(setting.canonical("yolo"), None);
        let state = SessionState::new();
        state.set_live_setting("mode", "yolo");
        assert_eq!(
            setting.current(&state),
            "manual",
            "an unknown value is the default"
        );
    }

    #[test]
    fn a_value_moves_to_a_new_key_and_leaves_the_old_one() {
        let state = SessionState::new();
        state.move_live_setting("effort.a", "effort.b"); // nothing chosen: a no-op
        state.set_live_setting("effort.a", "high");
        state.set_live_setting("effort.b", "low");
        state.move_live_setting("effort.a", "effort.b");
        assert_eq!(state.live_setting("effort.b").as_deref(), Some("high"));
        assert_eq!(state.live_setting("effort.a"), None);
    }
}
