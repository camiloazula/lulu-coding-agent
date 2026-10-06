//! Reasoning effort: a live setting the SDK itself declares.
//!
//! Effort is not a feature, so no capability owns it: the agent declares it
//! for its model's provider ([`effort_setting`]), keeps each session's choice
//! in that session's state, and sets it on every model request it builds.
//! A change (`AgentOp::SetSessionSetting` named [`EFFORT_SETTING`]) reaches
//! the very next request, mid-turn included.
//!
//! Each provider names its levels differently (Anthropic `low`..`max`,
//! `OpenAI` `none`..`xhigh`, both from `providers::effort_level_names`, which
//! adds the universal `off`), so a session keeps one value per provider:
//! switching models never carries a level to a provider that would reject
//! it.

use capabilities_core::{LiveSetting, SessionState};
use config::Config;
use model::BackendProtocol;

/// The name frontends change the reasoning effort by.
pub const EFFORT_SETTING: &str = "effort";

/// The level that sends no effort parameter at all.
const OFF: &str = "off";

/// Where a session keeps its effort for `provider`: one value per provider.
#[must_use]
pub const fn effort_key(provider: BackendProtocol) -> &'static str {
    match provider {
        BackendProtocol::Anthropic => "effort.anthropic",
        BackendProtocol::OpenAi => "effort.openai",
    }
}

/// The effort setting for a model of `provider`: that provider's levels, and
/// the configured default for it. A configured level the provider does not
/// accept falls back to [`config::DEFAULT_EFFORT`].
#[must_use]
pub fn effort_setting(cfg: &Config, provider: BackendProtocol) -> LiveSetting {
    let setting = LiveSetting::new(
        EFFORT_SETTING,
        providers::effort_level_names(provider),
        config::DEFAULT_EFFORT,
    )
    .keyed(effort_key(provider));
    let default = setting
        .canonical(&cfg.effort(provider))
        .unwrap_or(config::DEFAULT_EFFORT);
    LiveSetting { default, ..setting }
}

/// The effort value a request carries for a session in `state`: its level,
/// verbatim, or `None` for `off`.
pub(crate) fn request_effort(setting: &LiveSetting, state: &SessionState) -> Option<String> {
    let level = setting.current(state);
    (level != OFF).then(|| level.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_provider_has_its_own_levels_default_and_key() {
        let mut cfg = Config::default();
        cfg.set_effort(BackendProtocol::Anthropic, "MAX");
        cfg.set_effort(BackendProtocol::OpenAi, "max"); // not an OpenAI level
        let anthropic = effort_setting(&cfg, BackendProtocol::Anthropic);
        let openai = effort_setting(&cfg, BackendProtocol::OpenAi);
        assert_eq!(anthropic.default, "max");
        assert_eq!(openai.default, config::DEFAULT_EFFORT, "an invalid default");
        assert_eq!(
            openai.values,
            providers::effort_level_names(BackendProtocol::OpenAi)
        );
        assert_ne!(anthropic.key, openai.key);
        assert_eq!(anthropic.name, openai.name);
    }

    #[test]
    fn off_sends_nothing_and_every_other_level_is_sent_verbatim() {
        let setting = effort_setting(&Config::default(), BackendProtocol::OpenAi);
        let state = SessionState::new();
        assert_eq!(request_effort(&setting, &state), Some("low".to_string()));
        setting.set(&state, "none");
        assert_eq!(
            request_effort(&setting, &state),
            Some("none".to_string()),
            "OpenAI's own `none` is sent"
        );
        setting.set(&state, "off");
        assert_eq!(request_effort(&setting, &state), None);
    }

    /// A session keeps one level per provider: a model switch reads the new
    /// provider's own value and a switch back finds the old one.
    #[test]
    fn a_session_keeps_one_level_per_provider() {
        let cfg = Config::default();
        let state = SessionState::new();
        effort_setting(&cfg, BackendProtocol::Anthropic).set(&state, "max");
        let openai = effort_setting(&cfg, BackendProtocol::OpenAi);
        assert_eq!(openai.current(&state), config::DEFAULT_EFFORT);
        openai.set(&state, "xhigh");
        assert_eq!(
            effort_setting(&cfg, BackendProtocol::Anthropic).current(&state),
            "max"
        );
    }
}
