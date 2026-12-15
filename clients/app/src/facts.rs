//! The tray's facts (`app.md` §7): the TUI's status line, exactly. The
//! permission mode, the model without its provider, the reasoning words, the
//! profile, and the context meter, each live: a session that chose nothing
//! runs at the configured default, and every change the agent confirms
//! (`SessionSettingChanged`, `ContextUsage`) moves the fact.
//!
//! The rules are the SDK's, the ones the TUI's status line reads:
//! `agent::reasoning_shown` for the reasoning words and
//! `ModelFacts::gauge_plan` for where the meter turns `warn`.

use std::collections::{BTreeSet, HashMap};

use agent::config::Config;
use agent::present::ActionWords;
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
    /// The providers of the last config the agent took, for what it forgets and
    /// moves when it rebuilds ([`Self::reloaded`]).
    agent_providers: BTreeSet<ProviderName>,
    /// What each provider's model list last said, where one was read: why it
    /// failed, or `None` for a provider that answered.
    heard: HashMap<ProviderName, Option<agent::provider_ops::ProviderProblem>>,
    used_tokens: usize,
    window_tokens: usize,
    split: agent::ContextSplit,
}

impl Facts {
    /// The facts of a session that chose nothing yet, under `cfg`.
    pub fn new(cfg: Config, model: Option<ModelRef>) -> Self {
        Self {
            agent_providers: cfg.providers.keys().cloned().collect(),
            config: cfg,
            model,
            chosen: HashMap::new(),
            effort: HashMap::new(),
            thinking: HashMap::new(),
            heard: HashMap::new(),
            used_tokens: 0,
            window_tokens: 0,
            split: agent::ContextSplit::default(),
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

    /// The estimated size of the next request against the model's window,
    /// and the same count in its three parts.
    pub fn context_usage(
        &mut self,
        used_tokens: usize,
        window_tokens: usize,
        split: agent::ContextSplit,
    ) {
        self.used_tokens = used_tokens;
        self.window_tokens = window_tokens;
        self.split = split;
    }

    /// The estimated size of the next request.
    pub fn used_tokens(&self) -> usize {
        self.used_tokens
    }

    /// The model's window, `0` when unknown.
    pub fn window_tokens(&self) -> usize {
        self.window_tokens
    }

    /// The next request in its three parts (`ContextSplit::parts`).
    pub fn split(&self) -> agent::ContextSplit {
        self.split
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
    pub fn profile(&self) -> agent::config::Profile {
        self.chosen
            .get(agent::PROFILE_SETTING)
            .and_then(|value| agent::config::Profile::parse(value))
            .unwrap_or_else(|| self.config.profile())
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
    pub fn set_config(&mut self, cfg: Config) {
        self.config = cfg;
    }

    /// The agent rebuilt from `cfg` (the Settings sheet saved a change) and
    /// answered that it now runs on `resolved_model`: the facts follow, as the TUI's
    /// status line does when a reload succeeds (a reload that fails never gets
    /// here, so it moves nothing).
    ///
    /// The agent moved every session's effort and thinking with the renamed
    /// providers (`renames`) and forgot those of the providers its config lost;
    /// this copy does the same, so a provider added or renamed later under a
    /// forgotten name starts at the saved default. The model is the one the
    /// agent says (a renamed provider's model keeps showing), and none when the
    /// config has none and neither has the agent: its provider was deleted.
    pub fn reloaded(
        &mut self,
        cfg: Config,
        renames: &[(ProviderName, ProviderName)],
        resolved_model: Option<ModelRef>,
    ) {
        let sent: BTreeSet<ProviderName> = cfg.providers.keys().cloned().collect();
        self.config = cfg;
        let moved: Vec<&(ProviderName, ProviderName)> =
            renames.iter().filter(|(_, to)| sent.contains(to)).collect();
        for gone in self
            .agent_providers
            .iter()
            .filter(|name| !sent.contains(*name) && !moved.iter().any(|(from, _)| from == *name))
        {
            self.effort.remove(gone);
            self.thinking.remove(gone);
        }
        // All at once: a swap or a cycle of names loses no level.
        for table in [&mut self.effort, &mut self.thinking] {
            let carried: Vec<(ProviderName, String)> = moved
                .iter()
                .filter_map(|(from, to)| Some((to.clone(), table.remove(from)?)))
                .collect();
            table.extend(carried);
        }
        self.agent_providers = sent;
        // A provider's address or key may have changed: what its server said
        // before is no longer known.
        self.heard.clear();
        if resolved_model.is_some() && resolved_model != self.model {
            self.model = resolved_model;
        } else if resolved_model.is_none() && self.config.model.is_none() {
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

    /// The provider of the model in use.
    pub fn provider(&self) -> Option<&ProviderName> {
        self.model.as_ref().map(|model| &model.provider)
    }

    /// The reasoning in one or two words (`agent::reasoning_brief_shown`):
    /// what the tray shows behind its brain icon; [`Self::reasoning`] is its
    /// tooltip.
    pub fn reasoning_brief(&self) -> String {
        agent::reasoning_brief_shown(
            &self.config,
            self.model.as_ref(),
            self.chosen_effort(),
            self.chosen_thinking(),
        )
    }

    /// Why `provider` does not work, if anything says so: the config alone
    /// (`agent::model_ops::provider_problem`: no protocol, no key to send),
    /// else its model list, the last time one was read.
    pub fn provider_problem(
        &self,
        provider: &ProviderName,
    ) -> Option<agent::provider_ops::ProviderProblem> {
        agent::model_ops::provider_problem(provider, &self.config, ActionWords::App)
            .or_else(|| self.heard.get(provider).cloned().flatten())
    }

    /// `provider`'s model list answered: `problem` is why it failed, `None`
    /// when its server listed its models.
    pub fn heard_from(
        &mut self,
        provider: ProviderName,
        problem: Option<agent::provider_ops::ProviderProblem>,
    ) {
        self.heard.insert(provider, problem);
    }
}

#[cfg(test)]
mod tests;
