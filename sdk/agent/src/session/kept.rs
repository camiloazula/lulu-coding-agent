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

use super::record::EventOut;
use capabilities_core::LiveSetting;

use super::{Agent, AgentEvent};
use crate::session_states::SessionStates;

impl Agent {
    /// Tell the frontend what the last rebuild changed (the model, the tools)
    /// and kept, after the op that asked for it: a model switch or a new
    /// config.
    pub(super) async fn emit_after_rebuild(&mut self, event_tx: &impl EventOut) {
        for event in std::mem::take(&mut self.after_rebuild) {
            let _ = event_tx.send(event).await;
        }
    }
}

/// What a rebuild changed of the tools the agent has, `before` against
/// `after`, by name: those added, those removed, and those whose definition
/// changed (by its version, [`crate::sent::Version::of_tool`], the one a
/// request's trace compares tools by). `None` when nothing changed.
pub(super) fn tools_changed(
    before: &[model::ToolDef],
    after: &[model::ToolDef],
) -> Option<AgentEvent> {
    use crate::sent::Version;
    let version =
        |tool: &model::ToolDef| Version::of_tool(&tool.name, &tool.description, &tool.parameters);
    let find = |tools: &[model::ToolDef], name: &str| {
        tools.iter().find(|tool| tool.name == name).map(version)
    };
    let added: Vec<String> = after
        .iter()
        .filter(|tool| find(before, &tool.name).is_none())
        .map(|tool| tool.name.clone())
        .collect();
    let removed: Vec<String> = before
        .iter()
        .filter(|tool| find(after, &tool.name).is_none())
        .map(|tool| tool.name.clone())
        .collect();
    let changed: Vec<String> = after
        .iter()
        .filter(|tool| find(before, &tool.name).is_some_and(|was| was != version(tool)))
        .map(|tool| tool.name.clone())
        .collect();
    (!added.is_empty() || !removed.is_empty() || !changed.is_empty()).then_some(
        AgentEvent::ToolsChanged {
            added,
            removed,
            changed,
        },
    )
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

    fn tool(name: &str, description: &str) -> model::ToolDef {
        model::ToolDef {
            name: name.to_string(),
            description: description.to_string(),
            parameters: serde_json::json!({"type": "object"}),
            deferred: false,
            unlisted: false,
            group: None,
            display: None,
            guarded: Vec::new(),
            display_only: Vec::new(),
            owner: None,
            home_name: None,
        }
    }

    #[test]
    fn a_rebuild_says_the_tools_it_added_removed_and_changed() {
        let before = [tool("read", "Read a file"), tool("web_search", "Search")];
        let after = [tool("read", "Read a text file"), tool("bash", "Run")];
        let Some(AgentEvent::ToolsChanged {
            added,
            removed,
            changed,
        }) = tools_changed(&before, &after)
        else {
            panic!("the tools changed");
        };
        assert_eq!(added, ["bash"]);
        assert_eq!(removed, ["web_search"]);
        assert_eq!(changed, ["read"]);
        assert!(tools_changed(&before, &before).is_none(), "nothing changed");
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
