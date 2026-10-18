//! The tray's facts (`app.md` §7): the TUI's status line, exactly. The
//! permission mode, the model without its provider, the reasoning words, the
//! profile, and the context meter, each live: a session that chose nothing
//! runs at the configured default, and every change the agent confirms
//! (`SessionSettingChanged`, `ContextUsage`) moves the fact.
//!
//! The rules are the SDK's, the ones the TUI's status line reads:
//! `agent::reasoning_shown` for the reasoning words and
//! `ModelFacts::gauge_plan` for where the meter turns `warn`.

use std::collections::HashMap;

use agent::config::Config;
use agent::{ModelRef, ProviderName};
use capability_permission::{Mode, PermissionConfigExt as _};

/// What the tray shows for one session.
#[derive(Debug, Clone)]
pub struct Facts {
    config: Config,
    model: Option<ModelRef>,
    /// Live settings this session chose, by name, as the agent confirmed
    /// them. A name missing here runs at the configured default.
    chosen: HashMap<String, String>,
    /// The effort and the thinking switch this session chose, per provider
    /// (the agent keeps one of each per provider name).
    effort: HashMap<ProviderName, String>,
    thinking: HashMap<ProviderName, String>,
    used_tokens: usize,
    window_tokens: usize,
}

impl Facts {
    /// The facts of a session that chose nothing yet, under `config`.
    pub fn new(config: Config, model: Option<ModelRef>) -> Self {
        Self {
            config,
            model,
            chosen: HashMap::new(),
            effort: HashMap::new(),
            thinking: HashMap::new(),
            used_tokens: 0,
            window_tokens: 0,
        }
    }

    /// The agent confirmed `name` is `value` for this session.
    pub fn setting_changed(&mut self, name: &str, value: &str) {
        let provider = self.model.as_ref().map(|model| model.provider.clone());
        match (name, provider) {
            (agent::EFFORT_SETTING, Some(provider)) => {
                self.effort.insert(provider, value.to_string());
            }
            (agent::THINKING_SETTING, Some(provider)) => {
                self.thinking.insert(provider, value.to_string());
            }
            _ => {
                self.chosen.insert(name.to_string(), value.to_string());
            }
        }
    }

    /// A session boundary: every setting back to its configured default.
    pub fn reset_settings(&mut self) {
        self.chosen.clear();
        self.effort.clear();
        self.thinking.clear();
    }

    /// The estimated size of the next request against the model's window.
    pub fn context_usage(&mut self, used_tokens: usize, window_tokens: usize) {
        self.used_tokens = used_tokens;
        self.window_tokens = window_tokens;
    }

    /// The permission mode the session runs in.
    pub fn mode(&self) -> Mode {
        self.chosen
            .get(capability_permission::MODE_SETTING)
            .map_or_else(
                || self.config.default_permission_mode(),
                |mode| Mode::from_config_str(mode),
            )
    }

    /// The model's id without its provider, or `not set` with none (a fresh
    /// install, or the config's `model:` removed), as the TUI says.
    pub fn model(&self) -> String {
        self.model
            .as_ref()
            .map_or_else(|| "not set".to_string(), |model| model.id.clone())
    }

    /// The reasoning in the words every frontend shows
    /// (`agent::reasoning_shown`); empty for a provider with neither an
    /// effort nor a thinking switch.
    pub fn reasoning(&self) -> String {
        agent::reasoning_shown(
            &self.config,
            self.model.as_ref(),
            self.chosen_effort(),
            self.chosen_thinking(),
        )
    }

    /// The profile the session reads conventions by.
    pub fn profile(&self) -> &'static str {
        self.chosen
            .get(agent::PROFILE_SETTING)
            .and_then(|value| agent::config::Profile::parse(value))
            .unwrap_or_else(|| self.config.profile())
            .as_str()
    }

    /// The used share of the window in whole percent, rounded down so the
    /// figure never reads as the threshold before the meter turns `warn`;
    /// `None` when the window is unknown.
    pub fn percent(&self) -> Option<u32> {
        (self.window_tokens > 0).then(|| (self.fraction() * 100.0).floor() as u32)
    }

    /// The used share of the window, 0 to 1 (0 when it is unknown).
    pub fn fraction(&self) -> f32 {
        if self.window_tokens == 0 {
            return 0.0;
        }
        (self.used_tokens as f32 / self.window_tokens as f32).clamp(0.0, 1.0)
    }

    /// Whether the context has reached the window plan's proactive
    /// threshold, where the meter turns `warn`. An unknown window never
    /// warns.
    pub fn near_full(&self) -> bool {
        self.window_tokens > 0 && self.used_tokens >= self.proactive_threshold()
    }

    fn proactive_threshold(&self) -> usize {
        agent::model_facts::ModelFacts::gauge_plan(
            self.model.as_ref(),
            &self.config,
            self.window_tokens,
        )
        .proactive
    }

    fn chosen_effort(&self) -> Option<&str> {
        let provider = &self.model.as_ref()?.provider;
        self.effort.get(provider).map(String::as_str)
    }

    fn chosen_thinking(&self) -> Option<&str> {
        let provider = &self.model.as_ref()?.provider;
        self.thinking.get(provider).map(String::as_str)
    }

    /// The model in use, in full.
    pub fn model_ref(&self) -> Option<&ModelRef> {
        self.model.as_ref()
    }

    /// The agent swapped to `model`: the facts follow it, and what the
    /// session chose for another provider stays with that provider.
    pub fn set_model(&mut self, model: ModelRef) {
        self.model = Some(model);
    }

    /// The config the facts are read against changed (a default saved).
    pub fn set_config(&mut self, config: Config) {
        self.config = config;
    }

    /// The Settings window saved a config change: the facts are read against it
    /// from now on, and a model whose provider was deleted is no model any more
    /// (the agent is left with none, the state of a fresh install). The two
    /// providers with a cloud of their own resolve with no section, so they
    /// stay.
    pub fn config_changed(&mut self, config: Config) {
        self.config = config;
        let gone = self.model.as_ref().is_some_and(|model| {
            !self.config.providers.contains_key(&model.provider)
                && model.provider.legacy_protocol().is_none()
        });
        if gone {
            self.model = None;
        }
    }

    /// The effort levels the model takes, in display order; none without a
    /// model, or when its engine takes none.
    pub fn effort_levels(&self) -> Vec<&'static str> {
        self.model
            .as_ref()
            .map(|model| agent::effort_levels_for(&self.config, model))
            .unwrap_or_default()
    }

    /// Why the model has no effort to offer, when it has none.
    pub fn effort_unavailable(&self) -> Option<agent::EffortUnavailable> {
        self.model
            .as_ref()
            .and_then(|model| agent::effort_unavailable(&self.config, model))
    }

    /// The effort the session runs at for the model's provider: its own
    /// choice, else the configured default, as the level the model takes
    /// (`agent::effort_shown`); `not set` with no model.
    pub fn effort(&self) -> String {
        let Some(model) = self.model.as_ref() else {
            return agent::present::Unset::NotSet.render();
        };
        let level = self.chosen_effort().map_or_else(
            || {
                agent::effort_setting(&self.config, &model.provider).map_or_else(
                    || agent::config::DEFAULT_EFFORT.to_string(),
                    |setting| setting.default.to_string(),
                )
            },
            str::to_string,
        );
        agent::effort_shown(&self.config, model, &level)
    }

    /// Whether the session runs with thinking `on` or `off`; `None` where the
    /// engine has no independent switch, or with no model.
    pub fn thinking(&self) -> Option<String> {
        let model = self.model.as_ref()?;
        if !agent::model_facts::ModelFacts::has_thinking_switch(model, &self.config) {
            return None;
        }
        self.chosen_thinking().map(str::to_string).or_else(|| {
            agent::thinking_setting(&self.config, &model.provider)
                .map(|setting| setting.default.to_string())
        })
    }

    /// What this session chose for the setting `name` (the mode, the effort or
    /// thinking of the model's provider, the profile), to put back when the
    /// agent refuses a change shown at once.
    pub fn chosen_value(&self, name: &str) -> Option<String> {
        match name {
            agent::EFFORT_SETTING => self.chosen_effort().map(str::to_string),
            agent::THINKING_SETTING => self.chosen_thinking().map(str::to_string),
            _ => self.chosen.get(name).cloned(),
        }
    }

    /// Put the setting `name` back to what [`Self::chosen_value`] read: a
    /// choice, or none at all (the configured default).
    pub fn restore_value(&mut self, name: &str, value: Option<String>) {
        let provider = self.model.as_ref().map(|model| model.provider.clone());
        match (name, provider, value) {
            (agent::EFFORT_SETTING, Some(provider), value) => match value {
                Some(value) => {
                    self.effort.insert(provider, value);
                }
                None => {
                    self.effort.remove(&provider);
                }
            },
            (agent::THINKING_SETTING, Some(provider), value) => match value {
                Some(value) => {
                    self.thinking.insert(provider, value);
                }
                None => {
                    self.thinking.remove(&provider);
                }
            },
            (_, _, Some(value)) => {
                self.chosen.insert(name.to_string(), value);
            }
            (_, _, None) => {
                self.chosen.remove(name);
            }
        }
    }

    /// Change the config the facts are read against, as a saved default does.
    pub fn change_config(&mut self, change: impl FnOnce(&mut Config)) {
        change(&mut self.config);
    }

    /// The config this session's facts are read against.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Whether a model is selected at all.
    pub fn has_model(&self) -> bool {
        self.model.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_that_chose_nothing_shows_the_configured_defaults() {
        let facts = Facts::new(Config::default(), None);
        assert_eq!(facts.mode(), Mode::Default);
        assert_eq!(facts.model(), "not set");
        assert_eq!(facts.reasoning(), "effort: not set");
        assert_eq!(facts.profile(), Config::default().profile().as_str());
        assert_eq!(facts.percent(), None, "an unknown window has no figure");
        assert!(!facts.near_full(), "an unknown window never warns");
    }

    #[test]
    fn what_the_agent_confirms_moves_the_fact_until_a_boundary() {
        let mut facts = Facts::new(Config::default(), None);
        facts.setting_changed(capability_permission::MODE_SETTING, "bypass");
        facts.setting_changed(agent::PROFILE_SETTING, "claude");
        assert_eq!(facts.mode(), Mode::Bypass);
        assert_eq!(facts.profile(), "claude");
        facts.reset_settings();
        assert_eq!(facts.mode(), Mode::Default);
    }

    #[test]
    fn the_meter_rounds_down_and_warns_at_the_plan_threshold() {
        let mut facts = Facts::new(Config::default(), None);
        facts.context_usage(4_299, 10_000);
        assert_eq!(facts.percent(), Some(42));
        assert!(!facts.near_full());
        facts.context_usage(9_990, 10_000);
        assert_eq!(facts.percent(), Some(99));
        assert!(facts.near_full());
        assert!((facts.fraction() - 0.999).abs() < 1e-6);
    }

    #[test]
    fn the_model_shows_without_its_provider() {
        let model: ModelRef = "openai:qwen3-coder".parse().unwrap();
        let facts = Facts::new(Config::default(), Some(model));
        assert_eq!(facts.model(), "qwen3-coder");
        assert!(facts.has_model());
    }
}
