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
use model::{ProviderName, Reasoning};

/// The name frontends change the reasoning effort by.
pub const EFFORT_SETTING: &str = "effort";

/// The level that sends no effort parameter at all.
const OFF: &str = "off";

/// Where a session keeps its effort for `provider`: one value per provider
/// NAME, so two providers on one protocol can differ. The two legacy names keep
/// their old keys (`effort.anthropic`, `effort.openai`).
#[must_use]
pub fn effort_key(provider: &ProviderName) -> String {
    format!("effort.{provider}")
}

/// The effort levels `provider`'s model accepts, `off` first: they come from
/// its wire protocol. Empty when the protocol cannot be resolved.
#[must_use]
pub fn effort_level_names(cfg: &Config, provider: &ProviderName) -> Vec<&'static str> {
    cfg.protocol_of(provider)
        .map(providers::effort_level_names)
        .unwrap_or_default()
}

/// The effort setting for a model of `provider`: its protocol's levels, and the
/// configured default for that name. A configured level the protocol does not
/// accept falls back to [`config::DEFAULT_EFFORT`]. `None` when the provider's
/// protocol cannot be resolved: with no protocol there is no level to send.
#[must_use]
pub fn effort_setting(cfg: &Config, provider: &ProviderName) -> Option<LiveSetting> {
    let protocol = cfg.protocol_of(provider)?;
    let setting = LiveSetting::new(
        EFFORT_SETTING,
        providers::effort_level_names(protocol),
        config::DEFAULT_EFFORT,
    )
    .keyed(effort_key(provider));
    let default = setting
        .canonical(&cfg.effort(provider))
        .unwrap_or(config::DEFAULT_EFFORT);
    Some(LiveSetting { default, ..setting })
}

/// What a request means to do about reasoning for a session in `state`:
/// `Off` when the run asks for an answer without reasoning
/// (`answer_without_reasoning`, the retry after a reply that was only
/// reasoning), whether or not there is an effort setting; else, with a
/// setting, `Off` for its `off` level or the level, verbatim; with none, no
/// instruction.
pub(crate) fn request_reasoning(
    setting: Option<&LiveSetting>,
    state: &SessionState,
    answer_without_reasoning: bool,
) -> Option<Reasoning> {
    if answer_without_reasoning {
        return Some(Reasoning::Off);
    }
    let level = setting?.current(state);
    Some(if level == OFF {
        Reasoning::Off
    } else {
        Reasoning::Effort(level.to_string())
    })
}

/// Move every session's effort for each renamed provider `(old, new)` to its
/// new name, the way `Config::move_effort` moves the saved default: the level
/// leaves the old key, so a provider later named `old` starts at the default.
pub(crate) fn move_session_efforts(
    states: &crate::SessionStates,
    renames: &[(ProviderName, ProviderName)],
) {
    for (old, new) in renames {
        states.move_live_setting(&effort_key(old), &effort_key(new));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::BackendProtocol;

    fn setting(cfg: &Config, name: &ProviderName) -> LiveSetting {
        effort_setting(cfg, name).expect("the protocol resolves")
    }

    #[test]
    fn each_provider_has_its_own_levels_default_and_key() {
        let mut cfg = Config::default();
        cfg.set_effort(&ProviderName::anthropic(), "MAX");
        cfg.set_effort(&ProviderName::openai(), "max"); // not an OpenAI level
        let anthropic = setting(&cfg, &ProviderName::anthropic());
        let openai = setting(&cfg, &ProviderName::openai());
        assert_eq!(anthropic.default, "max");
        assert_eq!(openai.default, config::DEFAULT_EFFORT, "an invalid default");
        assert_eq!(
            openai.values,
            providers::effort_level_names(BackendProtocol::OpenAi)
        );
        assert_ne!(anthropic.key, openai.key);
        assert_eq!(anthropic.name, openai.name);
    }

    /// The legacy providers keep the keys saved sessions and configs know.
    #[test]
    fn the_legacy_names_keep_their_keys() {
        assert_eq!(effort_key(&ProviderName::anthropic()), "effort.anthropic");
        assert_eq!(effort_key(&ProviderName::openai()), "effort.openai");
    }

    /// Two providers on ONE protocol differ by name: each has the protocol's
    /// levels, its own key and its own configured default.
    #[test]
    fn two_providers_on_one_protocol_keep_separate_levels() {
        let mut cfg = Config::default();
        let groq = ProviderName::new("Groq").unwrap();
        let work = ProviderName::new("Work OpenAI").unwrap();
        for name in [&groq, &work] {
            cfg.providers.insert(
                name.clone(),
                config::schema::ProviderConfig {
                    protocol: Some(BackendProtocol::OpenAi),
                    ..Default::default()
                },
            );
        }
        cfg.set_effort(&groq, "high");
        let (a, b) = (setting(&cfg, &groq), setting(&cfg, &work));
        assert_eq!(a.values, b.values, "levels come from the protocol");
        assert_eq!(a.default, "high");
        assert_eq!(b.default, config::DEFAULT_EFFORT);
        assert_ne!(a.key, b.key);

        let state = SessionState::new();
        a.set(&state, "xhigh");
        assert_eq!(a.current(&state), "xhigh");
        assert_eq!(b.current(&state), config::DEFAULT_EFFORT);
        assert_eq!(
            effort_level_names(&cfg, &groq),
            providers::effort_level_names(BackendProtocol::OpenAi)
        );
    }

    /// A provider whose protocol cannot be resolved has no level to send.
    #[test]
    fn an_unresolved_protocol_has_no_effort_setting() {
        let cfg = Config::default();
        let stray = ProviderName::new("Stray").unwrap();
        assert!(effort_setting(&cfg, &stray).is_none());
        assert!(effort_level_names(&cfg, &stray).is_empty());
    }

    #[test]
    fn the_off_level_and_the_reasoning_only_retry_are_off_and_every_other_level_is_verbatim() {
        let setting = setting(&Config::default(), &ProviderName::openai());
        let state = SessionState::new();
        let reasoning = |answer_without_reasoning| {
            request_reasoning(Some(&setting), &state, answer_without_reasoning)
        };
        assert_eq!(reasoning(false), Some(Reasoning::Effort("low".into())));
        setting.set(&state, "none");
        assert_eq!(
            reasoning(false),
            Some(Reasoning::Effort("none".into())),
            "OpenAI's own `none` is sent"
        );
        setting.set(&state, "off");
        assert_eq!(reasoning(false), Some(Reasoning::Off));
        setting.set(&state, "high");
        assert_eq!(
            reasoning(true),
            Some(Reasoning::Off),
            "a retry that answers without reasoning is off at any level"
        );
    }

    /// With no effort setting there is no instruction, except that the retry
    /// after a reasoning-only reply is still `Off`.
    #[test]
    fn without_an_effort_setting_only_the_retry_gives_an_instruction() {
        let state = SessionState::new();
        assert_eq!(request_reasoning(None, &state, false), None);
        assert_eq!(request_reasoning(None, &state, true), Some(Reasoning::Off));
    }

    /// A session keeps one level per provider: a model switch reads the new
    /// provider's own value and a switch back finds the old one.
    #[test]
    fn a_session_keeps_one_level_per_provider() {
        let cfg = Config::default();
        let state = SessionState::new();
        setting(&cfg, &ProviderName::anthropic()).set(&state, "max");
        let openai = setting(&cfg, &ProviderName::openai());
        assert_eq!(openai.current(&state), config::DEFAULT_EFFORT);
        openai.set(&state, "xhigh");
        assert_eq!(
            setting(&cfg, &ProviderName::anthropic()).current(&state),
            "max"
        );
    }
}
