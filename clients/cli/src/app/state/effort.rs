//! The current session's reasoning: its effort and its thinking switch.
//!
//! Effort is a live setting the agent itself declares (`agent::EFFORT_SETTING`),
//! with one value per provider. The TUI asks for a change with
//! `AgentOp::SetSessionSetting`, applied at once (the next model request
//! carries it, mid-turn included), and shows what the agent confirms
//! (`SessionSettingChanged`); a session that chose nothing runs at the
//! configured default. A change is also saved as the default for that
//! provider, so a new session starts at it.

use std::collections::BTreeSet;

use agent::ProviderName;
use agent::{AgentOp, EFFORT_SETTING};
use tokio::sync::mpsc;

use crate::app::App;

impl App {
    /// The effort the current session runs at for the selected model's
    /// provider: its own choice, else the configured default. `not set` with
    /// no model selected, since there is no provider whose level applies. It is
    /// the level the model takes (`agent::effort_shown`): one kept from another
    /// model of the provider shows as the nearest level this model's list has,
    /// which is what the request sends.
    pub(crate) fn effort_level(&self) -> String {
        let Some(model) = self.settings.model.as_ref() else {
            return crate::format::Unset::NotSet.render();
        };
        let level = self.chosen_effort(&model.provider).unwrap_or_else(|| {
            agent::effort_setting(&self.settings.config, &model.provider).map_or_else(
                || agent::config::DEFAULT_EFFORT.to_string(),
                |setting| setting.default.to_string(),
            )
        });
        agent::effort_shown(&self.settings.config, model, &level)
    }

    /// The effort this session chose for `provider`, if it did. A loading
    /// session's effort is for the selected provider: `/model` and a config
    /// reload wait while a load is pending.
    fn chosen_effort(&self, provider: &ProviderName) -> Option<String> {
        self.session_value(
            EFFORT_SETTING,
            |value| Some(value.to_string()),
            || self.settings.session_effort.get(provider).cloned(),
        )
    }

    /// Ask the agent to switch the current session's effort to `level`, a
    /// level of the selected provider. The status row follows when the agent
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
        self.refresh_agent_config(op_tx).await;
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

    /// The agent has taken a config whose providers are `sent` (and the
    /// `renames` it named): the session's effort and thinking switch follow the
    /// renames and are forgotten for every provider its previous config had and
    /// this one has not, as the agent does with its own
    /// (`effort::removed_providers`), so a provider added or renamed later under
    /// such a name starts at the default. A rename whose new name is not in
    /// `sent` moved nothing.
    pub(crate) fn agent_adopted(
        &mut self,
        sent: BTreeSet<ProviderName>,
        renames: &[(ProviderName, ProviderName)],
    ) {
        let moved: Vec<_> = renames
            .iter()
            .filter(|(_, to)| sent.contains(to))
            .cloned()
            .collect();
        for gone in
            self.settings.agent_providers.iter().filter(|name| {
                !sent.contains(*name) && !moved.iter().any(|(from, _)| from == *name)
            })
        {
            self.settings.session_effort.remove(gone);
            self.settings.session_thinking.remove(gone);
        }
        self.rename_session_efforts(&moved);
        self.settings.agent_providers = sent;
    }

    /// Hand the agent the config as it is now, for a setting just saved (a new
    /// default effort, thinking, mode or profile): it rebuilds at the next idle
    /// boundary, and forgets what it does for a provider that config lacks.
    pub(crate) async fn refresh_agent_config(&mut self, op_tx: &mpsc::Sender<AgentOp>) {
        let sent = self.settings.config.providers.keys().cloned().collect();
        let _ = op_tx
            .send(AgentOp::RefreshConfig {
                cfg: (*self.settings.config).clone(),
                session_id: self.conversation_id(),
            })
            .await;
        self.agent_adopted(sent, &[]);
    }

    /// Providers the agent has renamed, `(from, to)`: the effort this session
    /// chose for `from` is now its effort for `to`, and none is left under
    /// `from`, as the agent moved its own copy (`move_session_reasoning`).
    pub(crate) fn rename_session_efforts(&mut self, renames: &[(ProviderName, ProviderName)]) {
        // All at once: a swap or a cycle of names loses no level.
        let efforts: Vec<_> = renames
            .iter()
            .filter_map(|(from, to)| Some((to, self.settings.session_effort.remove(from)?)))
            .collect();
        let thinking: Vec<_> = renames
            .iter()
            .filter_map(|(from, to)| Some((to, self.settings.session_thinking.remove(from)?)))
            .collect();
        for (to, level) in efforts {
            self.settings.session_effort.insert(to.clone(), level);
        }
        for (to, state) in thinking {
            self.settings.session_thinking.insert(to.clone(), state);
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

    /// The reasoning the session runs at, in the long words
    /// (`agent::reasoning_shown`): `Thinking: on · Effort: low`,
    /// `Thinking: off`, or `Effort: low` where the engine has no switch;
    /// empty for a provider with no effort levels. Only tests read it: the
    /// TUI shows the brief form, and `/status` takes the long words from the
    /// SDK.
    #[cfg(test)]
    pub(crate) fn reasoning_words(&self) -> String {
        let (chosen_effort, chosen_thinking) = self.chosen_reasoning();
        agent::reasoning_shown(
            &self.settings.config,
            self.settings.model.as_ref(),
            chosen_effort.as_deref(),
            chosen_thinking.as_deref(),
        )
    }

    /// `agent::reasoning_shown`'s words in one or two words
    /// (`agent::reasoning_brief_shown`, the app's tray reads the same):
    /// `On`, `Off`, `Low`, `Not set`; empty for a provider with neither an
    /// effort nor a thinking switch. The status row shows it behind `✻`.
    pub(crate) fn reasoning_brief(&self) -> String {
        let (chosen_effort, chosen_thinking) = self.chosen_reasoning();
        agent::reasoning_brief_shown(
            &self.settings.config,
            self.settings.model.as_ref(),
            chosen_effort.as_deref(),
            chosen_thinking.as_deref(),
        )
    }

    /// The effort and the thinking state this session chose for the selected
    /// model's provider, if it did.
    fn chosen_reasoning(&self) -> (Option<String>, Option<String>) {
        let model = self.settings.model.as_ref();
        let effort = model.and_then(|model| self.chosen_effort(&model.provider));
        let thinking = model.and_then(|model| {
            self.session_value(
                agent::THINKING_SETTING,
                |value| Some(value.to_string()),
                || self.settings.session_thinking.get(&model.provider).cloned(),
            )
        });
        (effort, thinking)
    }

    /// Why the selected model's provider does not work, if the config says
    /// so (`agent::model_ops::provider_problem`: no protocol, no key to
    /// send). The status row marks that provider `!`. The model lists live
    /// in the `/model` sheet, so what a list says is not read here.
    pub(crate) fn provider_problem(&self) -> Option<agent::provider_ops::ProviderProblem> {
        let model = self.settings.model.as_ref()?;
        agent::model_ops::provider_problem(
            &model.provider,
            &self.settings.config,
            agent::present::ActionWords::Tui,
        )
    }

    /// Ask the agent to turn the current session's thinking `on` or `off`.
    /// Like [`Self::request_effort`]: the status row follows when the agent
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
mod tests;
