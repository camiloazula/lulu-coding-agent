//! A saved default reaches new sessions only.
//!
//! A frontend saves every choice of a live setting (the permission mode, the
//! effort, the thinking switch, the profile) as the configured default, so a
//! new session starts with it. A rebuild then hands the agent that config, and
//! a session that never chose its own value would follow the new default in
//! the middle of its work: one thread switched to `bypass` would take every
//! other open thread with it. So when a rebuild changes a default, each
//! existing session that had not chosen keeps the value it ran at, and the
//! agent says so (`AgentEvent::SessionSettingKept`), so that every frontend
//! shows what the session runs at.

use capabilities_core::LiveSetting;
use tokio::sync::mpsc;

use super::{Agent, AgentEvent};
use crate::session_states::SessionStates;

impl Agent {
    /// Tell the frontend what the last rebuild kept, after the op that asked
    /// for it: a model switch or a new config.
    pub(super) async fn emit_kept_settings(&mut self, event_tx: &mpsc::Sender<AgentEvent>) {
        for event in std::mem::take(&mut self.kept_settings) {
            let _ = event_tx.send(event).await;
        }
    }
}

/// The settings of `before` whose default `after` changed, with the default
/// they had: what a session that never chose keeps. A setting matches by name
/// and key, so an effort kept for another provider (a model switch) is not
/// one of them.
pub(super) fn changed_defaults(before: &[LiveSetting], after: &[LiveSetting]) -> Vec<LiveSetting> {
    before
        .iter()
        .filter(|old| {
            after
                .iter()
                .any(|new| new.name == old.name && new.key == old.key && new.default != old.default)
        })
        .cloned()
        .collect()
}

/// Keep, in every session of `states` that chose none of them, the old
/// default of each of `changed`, and the event that says each one.
pub(super) fn keep_in(states: &SessionStates, changed: &[LiveSetting]) -> Vec<AgentEvent> {
    states
        .keep_unchosen(changed)
        .into_iter()
        .map(|(session_id, setting)| AgentEvent::SessionSettingKept {
            session_id,
            name: setting.name.to_string(),
            value: setting.default.to_string(),
            provider: provider_of(&setting),
        })
        .collect()
}

/// The provider a setting kept per provider is for (`effort.<provider>`),
/// `None` for one kept under its own name.
fn provider_of(setting: &LiveSetting) -> Option<model::ProviderName> {
    let scope = setting.key.strip_prefix(setting.name)?.strip_prefix('.')?;
    model::ProviderName::new(scope).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(default: &'static str) -> LiveSetting {
        LiveSetting::new("mode", vec!["manual", "auto", "bypass"], default)
    }

    fn effort(provider: &str, default: &'static str) -> LiveSetting {
        LiveSetting::new("effort", vec!["low", "high"], default).keyed(format!("effort.{provider}"))
    }

    #[test]
    fn only_a_default_that_changed_under_the_same_key_is_kept() {
        let before = [mode("auto"), effort("openai", "low")];
        let changed = changed_defaults(&before, &[mode("bypass"), effort("openai", "low")]);
        assert_eq!(changed, [mode("auto")]);
        // Another provider's effort is another setting: nothing to keep.
        assert!(changed_defaults(&[effort("openai", "low")], &[effort("groq", "high")]).is_empty());
    }

    #[test]
    fn a_session_that_chose_nothing_keeps_the_old_default_and_one_that_chose_keeps_its_own() {
        let states = SessionStates::default();
        states.get("chose").set_live_setting("mode", "manual");
        let _ = states.get("follows");
        let events = keep_in(&states, &[mode("auto"), effort("openai", "low")]);

        assert_eq!(
            states.get("chose").live_setting("mode").as_deref(),
            Some("manual")
        );
        assert_eq!(
            states.get("follows").live_setting("mode").as_deref(),
            Some("auto")
        );
        assert_eq!(
            states
                .get("follows")
                .live_setting("effort.openai")
                .as_deref(),
            Some("low")
        );
        let said: Vec<_> = events
            .iter()
            .map(|event| match event {
                AgentEvent::SessionSettingKept {
                    session_id,
                    name,
                    value,
                    provider,
                } => (
                    session_id.as_str(),
                    name.as_str(),
                    value.as_str(),
                    provider.as_ref().map(model::ProviderName::as_str),
                ),
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(
            said.contains(&("follows", "mode", "auto", None)),
            "{said:?}"
        );
        assert!(
            said.contains(&("follows", "effort", "low", Some("openai"))),
            "{said:?}"
        );
        assert!(
            said.contains(&("chose", "effort", "low", Some("openai"))),
            "{said:?}"
        );
        assert!(!said
            .iter()
            .any(|(id, name, ..)| *id == "chose" && *name == "mode"));
    }
}
