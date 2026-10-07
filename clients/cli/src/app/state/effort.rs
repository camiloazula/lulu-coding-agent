//! The current session's reasoning: its effort and its thinking switch.
//!
//! Effort is a live setting the agent itself declares (`agent::EFFORT_SETTING`),
//! with one value per provider. The TUI asks for a change with
//! `AgentOp::SetSessionSetting`, applied at once (the next model request
//! carries it, mid-turn included), and shows what the agent confirms
//! (`SessionSettingChanged`); a session that chose nothing runs at the
//! configured default. A change never writes the config: saving a new default
//! is the explicit `--save` (or `ctrl+s` in the sheet).

use agent::ProviderName;
use agent::{AgentOp, EFFORT_SETTING};
use tokio::sync::mpsc;

use crate::app::App;

impl App {
    /// The effort the current session runs at for the selected model's
    /// provider: its own choice, else the configured default. `not set` with
    /// no model selected, since there is no provider whose level applies.
    pub(crate) fn effort_level(&self) -> String {
        let Some(provider) = self.settings.model.as_ref().map(|model| &model.provider) else {
            return crate::format::Unset::NotSet.render();
        };
        // A loading session's effort is for the selected provider: `/model`
        // and a config reload wait while a load is pending.
        self.session_value(
            EFFORT_SETTING,
            |value| Some(value.to_string()),
            || self.settings.session_effort.get(provider).cloned(),
        )
        .unwrap_or_else(|| {
            agent::effort_setting(&self.settings.config, provider).map_or_else(
                || agent::config::DEFAULT_EFFORT.to_string(),
                |setting| setting.default.to_string(),
            )
        })
    }

    /// Ask the agent to switch the current session's effort to `level`, a
    /// level of the selected provider. The status bar follows when the agent
    /// confirms. Before the first turn the session id is reserved here, so
    /// the choice lands on the session that turn uses. Returns whether the
    /// agent accepted the request.
    pub(crate) async fn request_effort(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        level: &str,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        // The answer comes back as `SessionSettingChanged`. Callers send only
        // while no rebuild is pending (`config_change_blocker`), so the agent
        // checks against the selected provider, never rejects a level of it,
        // and the reply is not awaited.
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: EFFORT_SETTING.to_string(),
                value: level.to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `level` the configured default effort for `provider`: write it
    /// to the global config and hand the agent the new config, so later
    /// sessions start at it.
    pub(crate) async fn save_effort(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        provider: &ProviderName,
        level: &str,
    ) {
        self.persist_config("reasoning effort", |cfg| cfg.set_effort(provider, level));
        let _ = op_tx
            .send(AgentOp::RefreshConfig {
                cfg: (*self.settings.config).clone(),
                session_id: self.conversation_id(),
            })
            .await;
    }

    /// Record the effort the agent confirmed for the current session, under
    /// the selected model's provider: the agent keeps one per provider.
    pub(super) fn effort_changed(&mut self, level: &str) {
        if let Some(provider) = self
            .settings
            .model
            .as_ref()
            .map(|model| model.provider.clone())
        {
            self.settings
                .session_effort
                .insert(provider, level.to_string());
        }
    }

    /// Providers the agent has renamed, `(from, to)`: the effort this session
    /// chose for `from` is now its effort for `to`, and none is left under
    /// `from`, as the agent moved its own copy (`move_session_reasoning`).
    pub(crate) fn rename_session_efforts(&mut self, renames: &[(ProviderName, ProviderName)]) {
        for (from, to) in renames {
            if let Some(level) = self.settings.session_effort.remove(from) {
                self.settings.session_effort.insert(to.clone(), level);
            }
            if let Some(state) = self.settings.session_thinking.remove(from) {
                self.settings.session_thinking.insert(to.clone(), state);
            }
        }
    }
}

impl App {
    /// Whether the selected model's engine has an independent thinking
    /// switch (`agent::model_facts::ModelFacts::has_thinking_switch`): only
    /// then is there a `thinking` to show or set. False with no model.
    pub(crate) fn has_thinking_switch(&self) -> bool {
        self.settings.model.as_ref().is_some_and(|model| {
            agent::model_facts::ModelFacts::has_thinking_switch(model, &self.settings.config)
        })
    }

    /// Whether the current session runs with thinking `on` or `off` for the
    /// selected model's provider: its own choice, else the configured
    /// default. `None` where the engine has no independent switch, or with
    /// no model: there is no thinking to report there.
    pub(crate) fn thinking_state(&self) -> Option<String> {
        let provider = &self.settings.model.as_ref()?.provider;
        if !self.has_thinking_switch() {
            return None;
        }
        self.session_value(
            agent::THINKING_SETTING,
            |value| Some(value.to_string()),
            || self.settings.session_thinking.get(provider).cloned(),
        )
        .or_else(|| {
            agent::thinking_setting(&self.settings.config, provider)
                .map(|setting| setting.default.to_string())
        })
    }

    /// The reasoning the session runs at, in the words every frontend shows
    /// (`agent::present::reasoning`): `thinking: on · effort: low`,
    /// `thinking: off`, or `effort: low` where the engine has no switch.
    pub(crate) fn reasoning_words(&self) -> String {
        agent::present::reasoning(self.thinking_state().as_deref(), Some(&self.effort_level()))
    }

    /// Ask the agent to turn the current session's thinking `on` or `off`.
    /// Like [`Self::request_effort`]: the status bar follows when the agent
    /// confirms, and the reply is not awaited (callers send only while no
    /// rebuild is pending). Returns whether the agent was reached.
    pub(crate) async fn request_thinking(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        state: &str,
    ) -> bool {
        let session_id = self.session_for_turn(op_tx).await;
        let (reply, _answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(AgentOp::SetSessionSetting {
                session_id,
                name: agent::THINKING_SETTING.to_string(),
                value: state.to_string(),
                reply,
            })
            .await
            .is_ok()
    }

    /// Make `state` (`on` or `off`) the configured default for `provider`:
    /// write it to the global config and hand the agent the new config.
    pub(crate) async fn save_thinking(
        &mut self,
        op_tx: &mpsc::Sender<AgentOp>,
        provider: &ProviderName,
        state: &str,
    ) {
        self.persist_config("thinking", |cfg| cfg.set_thinking(provider, state));
        let _ = op_tx
            .send(AgentOp::RefreshConfig {
                cfg: (*self.settings.config).clone(),
                session_id: self.conversation_id(),
            })
            .await;
    }

    /// Record the thinking state the agent confirmed for the current
    /// session, under the selected model's provider.
    pub(super) fn thinking_changed(&mut self, state: &str) {
        if let Some(provider) = self
            .settings
            .model
            .as_ref()
            .map(|model| model.provider.clone())
        {
            self.settings
                .session_thinking
                .insert(provider, state.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app on an oMLX `openai` provider: an independent thinking switch.
    fn switch_app() -> App {
        let mut cfg = agent::Config::default();
        cfg.providers.insert(
            ProviderName::openai(),
            agent::ProviderConfig {
                engine: Some(agent::model::EngineChoice::Named(
                    agent::model::Engine::Omlx,
                )),
                ..Default::default()
            },
        );
        let mut app = App::new(
            Some("openai:test".parse().unwrap()),
            std::sync::Arc::new(cfg.clone()),
            std::sync::Arc::new(cfg),
            None,
            Vec::new(),
        );
        app.session_id = Some("s-1".to_string());
        app
    }

    /// A session boundary puts thinking back to the configured default, as it
    /// does the effort.
    #[test]
    fn a_session_boundary_puts_thinking_back_to_the_default() {
        let mut app = switch_app();
        app.session_setting_changed("s-1", "thinking", "off");
        assert_eq!(app.thinking_state().as_deref(), Some("off"));
        app.reset_session_settings();
        assert_eq!(app.thinking_state().as_deref(), Some("on"));
        assert_eq!(app.reasoning_words(), "thinking: on · effort: low");
    }

    /// A renamed provider keeps the session's thinking switch, and none is
    /// left under the old name.
    #[test]
    fn a_renamed_provider_keeps_the_sessions_thinking() {
        let mut app = switch_app();
        app.session_setting_changed("s-1", "thinking", "off");
        let home = ProviderName::new("Home").unwrap();
        app.rename_session_efforts(&[(ProviderName::openai(), home.clone())]);
        assert_eq!(
            app.settings.session_thinking.get(&home).map(String::as_str),
            Some("off")
        );
        assert!(!app
            .settings
            .session_thinking
            .contains_key(&ProviderName::openai()));
    }
}
