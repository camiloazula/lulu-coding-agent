//! The tray's facts (`app.md` §7): the TUI's status line, exactly. The
//! permission mode, the model without its provider, the reasoning words, the
//! profile, and the context meter, each live: a session that chose nothing
//! runs at the configured default, and every change the agent confirms
//! (`SessionSettingChanged`, `ContextUsage`) moves the fact.
//!
//! The rules are the TUI's (`clients/cli/src/app/state/effort.rs`,
//! `tui/status.rs`), restated here until #453 moves them into the SDK so
//! both read one copy.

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
            used_tokens: 0,
            window_tokens: 0,
        }
    }

    /// The agent confirmed `name` is `value` for this session.
    pub fn setting_changed(&mut self, name: &str, value: &str) {
        self.chosen.insert(name.to_string(), value.to_string());
    }

    /// A session boundary: every setting back to its configured default.
    pub fn reset_settings(&mut self) {
        self.chosen.clear();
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
    /// (`agent::present::reasoning`); empty for a provider with neither an
    /// effort nor a thinking switch.
    pub fn reasoning(&self) -> String {
        agent::present::reasoning(self.thinking().as_deref(), self.shown_effort().as_deref())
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
        let model = self.model.as_ref();
        let mut limits = model.map_or(agent::model::ModelLimits::UNKNOWN, |model| {
            agent::providers::model_limits(model, &self.config)
        });
        let window = self.window_tokens;
        limits.window = Some({
            let source = limits
                .window
                .map_or(agent::model::LimitSource::Engine, |limit| limit.source);
            agent::model::Limit::new(window, source)
        });
        let profile = model.map_or(agent::model::EngineProfile::UNKNOWN, |model| {
            agent::model_facts::ModelFacts::profile_of(model, &self.config)
        });
        agent::capabilities_core::budget::WindowPlan::compute(&limits, &profile).proactive
    }

    fn provider(&self) -> Option<&ProviderName> {
        self.model.as_ref().map(|model| &model.provider)
    }

    /// `on` or `off` where the engine has an independent thinking switch:
    /// the session's choice, else the configured default.
    fn thinking(&self) -> Option<String> {
        let model = self.model.as_ref()?;
        if !agent::model_facts::ModelFacts::has_thinking_switch(model, &self.config) {
            return None;
        }
        self.chosen
            .get(agent::THINKING_SETTING)
            .cloned()
            .or_else(|| {
                agent::thinking_setting(&self.config, &model.provider)
                    .map(|setting| setting.default.to_string())
            })
    }

    /// The effort to show: none for an engine that ignores it, only the
    /// session's own choice for a provider with no effort levels, else the
    /// level the model takes (`agent::effort_shown`).
    fn shown_effort(&self) -> Option<String> {
        let Some(model) = self.model.as_ref() else {
            return Some("not set".to_string());
        };
        let chosen = self.chosen.get(agent::EFFORT_SETTING).cloned();
        match agent::effort_setting(&self.config, &model.provider) {
            Some(_) if agent::effort_unavailable(&self.config, model).is_some() => None,
            Some(setting) => {
                let level = chosen.unwrap_or_else(|| setting.default.to_string());
                Some(agent::effort_shown(&self.config, model, &level))
            }
            None => chosen,
        }
    }

    /// The config this session's facts are read against.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Whether a model is selected at all.
    pub fn has_model(&self) -> bool {
        self.provider().is_some()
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
