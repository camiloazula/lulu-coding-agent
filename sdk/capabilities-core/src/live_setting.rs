//! Live settings: values a user changes during a session, such as the
//! permission mode.
//!
//! A capability declares each one ([`crate::Capability::live_settings`]) with
//! a name, its allowed values and a default read from config. The value a
//! session chose lives in that session's [`SessionState`], so two sessions
//! never share one, and a running turn sees a change on its next read because
//! it holds the same state. Nothing is a process static, and a change never
//! writes the config: saving a new default is a separate, explicit action.
//! The agent routes a change (`AgentOp::SetSessionSetting`) to the declaration
//! by name without knowing what the setting means.

use std::collections::HashMap;
use std::sync::{PoisonError, RwLock};

use crate::SessionState;

/// One live setting a capability declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveSetting {
    /// The name frontends change it by, unique across loaded capabilities.
    pub name: &'static str,
    /// Every value it accepts, in its canonical spelling.
    pub values: Vec<&'static str>,
    /// The value a session has until it chooses another: the configured one.
    /// Always one of [`Self::values`].
    pub default: &'static str,
}

impl LiveSetting {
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
            .live_setting(self.name)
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(default: &'static str) -> LiveSetting {
        LiveSetting {
            name: "mode",
            values: vec!["default", "auto", "bypass"],
            default,
        }
    }

    #[test]
    fn a_session_reads_its_own_value_or_the_default() {
        let (a, b) = (SessionState::new(), SessionState::new());
        let setting = mode("default");
        a.set_live_setting("mode", "bypass");
        assert_eq!(setting.current(&a), "bypass");
        assert_eq!(
            setting.current(&b),
            "default",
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
        assert_eq!(mode("default").current(&running_turn), "default");
    }

    #[test]
    fn canonical_matches_without_case_and_rejects_the_rest() {
        let setting = mode("default");
        assert_eq!(setting.canonical("BYPASS"), Some("bypass"));
        assert_eq!(setting.canonical("yolo"), None);
        let state = SessionState::new();
        state.set_live_setting("mode", "yolo");
        assert_eq!(
            setting.current(&state),
            "default",
            "an unknown value is the default"
        );
    }
}
