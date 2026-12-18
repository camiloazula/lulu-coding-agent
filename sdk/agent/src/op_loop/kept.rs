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

use super::recorder::EventOut;
use capabilities_core::LiveSetting;

use super::{Agent, AgentEvent};
use crate::bundle::session_states::SessionStates;

impl Agent {
    /// Tell the frontend what the last rebuild changed (the model, the tools)
    /// and kept, after the op that asked for it: a model switch or a new
    /// config.
    pub(super) async fn emit_after_rebuild(&mut self, event_tx: &impl EventOut) {
        for event in std::mem::take(&mut self.rebuild.changed) {
            let _ = event_tx.send(event).await;
        }
    }
}

/// What a rebuild changed of the tools the agent has, `before` against
/// `after`, by name: those added, those removed, and those whose definition
/// changed (by its version, [`crate::conversation::sent::Version::of_tool`], the one a
/// request's trace compares tools by). `None` when nothing changed.
pub(super) fn tools_changed(
    before: &[model::ToolDef],
    after: &[model::ToolDef],
) -> Option<AgentEvent> {
    use crate::conversation::sent::Version;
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
mod tests;
