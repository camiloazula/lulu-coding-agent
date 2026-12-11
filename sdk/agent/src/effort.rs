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
//! so a session keeps one value per provider: switching models never carries
//! a level to a provider that would reject it.
//!
//! Thinking is a second setting ([`THINKING_SETTING`], `on` or `off`), apart
//! from the effort: `off` is not an effort level, so turning it off never
//! touches the stored level and turning it on again restores it. A request
//! carries the effort only while thinking is on; with it off, on an engine
//! whose profile records an off switch, the request says `Off` and the
//! engine's adapter writes it (`providers::engine::thinking`).

use capabilities_core::{LiveSetting, SessionState};
use config::Config;
use model::{ProviderName, Reasoning};

/// The name frontends change the reasoning effort by.
pub const EFFORT_SETTING: &str = "effort";

/// The name frontends turn thinking on and off by.
pub const THINKING_SETTING: &str = "thinking";

/// The value of [`THINKING_SETTING`] that turns thinking off.
const THINKING_OFF: &str = "off";

/// The value of [`THINKING_SETTING`] that leaves thinking on.
const THINKING_ON: &str = "on";

/// Where a session keeps its effort for `provider`: one value per provider
/// NAME, so two providers on one protocol can differ. The two legacy names keep
/// their old keys (`effort.anthropic`, `effort.openai`).
#[must_use]
pub fn effort_key(provider: &ProviderName) -> String {
    format!("effort.{provider}")
}

/// Where a session keeps its thinking switch for `provider`: one value per
/// provider NAME, like the effort.
#[must_use]
pub fn thinking_key(provider: &ProviderName) -> String {
    format!("thinking.{provider}")
}

/// What the agent can say about `model`'s effort levels
/// (`providers::engine::effort_levels_of`, which the backends send by too): the
/// engine's row, the model's published list, then the levels the person
/// declared under the provider. `None` when the provider's protocol cannot be
/// resolved (there is no model to speak of).
fn effort_availability(
    cfg: &Config,
    model: &model::ModelRef,
) -> Option<providers::engine::EffortLevels> {
    let protocol = cfg.protocol_of(&model.provider)?;
    Some(providers::engine::effort_levels_of(
        protocol,
        &providers::resolver::resolved_base_url(&model.provider, cfg),
        &model.id,
        crate::model_facts::ModelFacts::engine_of(model, cfg).engine(),
        &cfg.provider_effort_levels(&model.provider),
    ))
}

/// The effort levels `model` takes, in display order: the first source with an
/// answer, an engine that ignores effort (none), the levels its endpoint's model
/// list published for it, the levels the person declared under the provider
/// (`effort_levels`); else none, since lulu offers no effort it cannot back
/// (#356). The list is read in the background, so ask again. A frontend offers
/// exactly these.
#[must_use]
pub fn effort_levels_for(cfg: &Config, model: &model::ModelRef) -> Vec<&'static str> {
    match effort_availability(cfg, model) {
        Some(providers::engine::EffortLevels::Levels(levels)) => levels,
        _ => Vec::new(),
    }
}

/// Why `model` has no effort to offer, which a frontend says in its words (and
/// not as "no model").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffortUnavailable {
    /// Its engine ignores the hint, or its list says it has no effort control:
    /// no level would change anything.
    Unsupported,
    /// lulu cannot tell which levels it takes (no list read for it, no engine
    /// row, none declared), so it offers and sends none.
    Unknown,
}

impl EffortUnavailable {
    /// What `/effort` says.
    #[must_use]
    pub const fn notice(self) -> &'static str {
        match self {
            Self::Unsupported => crate::present::EFFORT_IGNORED,
            Self::Unknown => crate::present::EFFORT_UNKNOWN,
        }
    }

    /// The locked row the Effort tab shows in place of the levels.
    #[must_use]
    pub const fn row(self) -> &'static str {
        match self {
            Self::Unsupported => "this engine or model takes no effort hint, so lulu sends none",
            Self::Unknown => "unknown for this model: set effort_levels under the provider",
        }
    }
}

/// Why `model` has no effort to offer, `None` when it has some or when its
/// provider has no protocol (there is no model to speak of).
#[must_use]
pub fn effort_unavailable(cfg: &Config, model: &model::ModelRef) -> Option<EffortUnavailable> {
    match effort_availability(cfg, model)? {
        providers::engine::EffortLevels::Levels(_) => None,
        providers::engine::EffortLevels::Unsupported => Some(EffortUnavailable::Unsupported),
        providers::engine::EffortLevels::Unknown => Some(EffortUnavailable::Unknown),
    }
}

/// The level a frontend shows for `model` when the session holds `level`: the
/// level the backend will send, which is `level` itself where the model takes
/// it and the nearest one it does take otherwise (a level kept from another
/// model of the provider, or chosen before the model's list was read). `level`
/// as it is where the model has no levels to move it to, or the level is not
/// one of its protocol's.
#[must_use]
pub fn effort_shown(cfg: &Config, model: &model::ModelRef, level: &str) -> String {
    let Some(protocol) = cfg.protocol_of(&model.provider) else {
        return level.to_string();
    };
    let levels = effort_levels_for(cfg, model);
    providers::engine::clamp(protocol, level, &levels)
        .map_or_else(|| level.to_string(), str::to_string)
}

/// The effort setting for a model of `provider`: its protocol's levels, and the
/// configured default for that name. A configured level the protocol does not
/// accept falls back to [`config::DEFAULT_EFFORT`]. `None` when the provider's
/// protocol cannot be resolved: with no protocol there is no level to send. It
/// does not look at what the engine takes ([`effort_levels_for`]): the runner keeps the setting there (a
/// cap, which an engine that ignores effort may still take, needs it) and
/// leaves the level itself out of the request.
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

/// The thinking switch for a model of `provider`: `on` or `off`, with the
/// configured default for that name (anything else falls back to `on`). `None`
/// when the provider's protocol cannot be resolved, as for the effort.
#[must_use]
pub fn thinking_setting(cfg: &Config, provider: &ProviderName) -> Option<LiveSetting> {
    cfg.protocol_of(provider)?;
    let setting = LiveSetting::new(
        THINKING_SETTING,
        vec![THINKING_ON, THINKING_OFF],
        THINKING_ON,
    )
    .keyed(thinking_key(provider));
    let default = setting
        .canonical(&cfg.thinking(provider))
        .unwrap_or(THINKING_ON);
    Some(LiveSetting { default, ..setting })
}

/// How far a turn has lowered the reasoning its requests ask for: the run
/// does it when it stops a stream for its thinking and the engine can go on
/// with less ([`crate::runtime::ThinkingRecovery`]). A request is built under
/// the ceiling, whatever the session holds, so a stop's cure is not undone by
/// the next request asking for the same effort again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Ceiling {
    /// Nothing lowered: the session's effort stands.
    #[default]
    Unlowered,
    /// No level stronger than this one (a level of the effort setting).
    Level(&'static str),
    /// No reasoning at all.
    Off,
}

impl Ceiling {
    /// The lower of two ceilings, levels ranked by their position in `scale`
    /// (the effort setting's values, weakest first). A level `scale` has no
    /// place for loses to one it has.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn lower_of(self, other: Self, scale: &[&str]) -> Self {
        let rank = |level: &str| scale.iter().position(|known| *known == level);
        match (self, other) {
            (Self::Off, _) | (_, Self::Off) => Self::Off,
            (Self::Unlowered, ceiling) | (ceiling, Self::Unlowered) => ceiling,
            (Self::Level(a), Self::Level(b)) => match (rank(a), rank(b)) {
                (Some(a_at), Some(b_at)) if b_at < a_at => Self::Level(b),
                (None, Some(_)) => Self::Level(b),
                _ => Self::Level(a),
            },
        }
    }
}

/// What a request means to do about reasoning for a session in `state`:
/// `Off` when the turn has lowered reasoning to none (`ceiling`: a stop for
/// thinking too long, or the retry after a reply that was only reasoning),
/// whether or not there is an effort setting; `Off` while the
/// session holds thinking `off` and the engine has an off switch
/// (`off_switch`); else, with an effort setting, `Capped` where the engine
/// takes a cap on its thinking (`cap`: the plan's allowance, with the effort
/// level beside it where the engine honours one too) and the effort level,
/// verbatim, where it does not; no instruction without an effort setting. The
/// level is the session's, or the turn's ceiling where that is weaker, so a
/// stronger `/effort` mid-turn does not lift a ceiling and a weaker one is
/// used. The stored effort is never read to decide `Off`, so the toggle never
/// touches it.
pub(crate) fn request_reasoning(
    effort: Option<&LiveSetting>,
    thinking: Option<&LiveSetting>,
    off_switch: bool,
    cap: Option<Cap>,
    state: &SessionState,
    ceiling: Ceiling,
) -> Option<Reasoning> {
    let thinking_off =
        off_switch && thinking.is_some_and(|setting| setting.current(state) == THINKING_OFF);
    if ceiling == Ceiling::Off || thinking_off {
        return Some(Reasoning::Off);
    }
    let setting = effort?;
    let mut level = setting.current(state).to_string();
    if let Ceiling::Level(top) = ceiling {
        // The weaker of the two by the setting's own order.
        let at = |name: &str| setting.values.iter().position(|known| *known == name);
        if let (Some(top_at), Some(level_at)) = (at(top), at(&level)) {
            if top_at < level_at {
                level = top.to_string();
            }
        }
    }
    Some(match cap {
        Some(cap) => Reasoning::Capped {
            tokens: cap.tokens,
            effort: cap.with_level.then_some(level),
        },
        None => Reasoning::Effort(level),
    })
}

/// The cap a request puts on the engine's thinking: the plan's allowance in
/// `tokens`, and whether the person's effort level goes beside it
/// (`with_level`): yes on an engine whose profile records the hint as
/// honoured (vLLM, Splash and llama.cpp take a level and a budget as two fields), no
/// where the cap stands in for it (oMLX ignores the level).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cap {
    pub(crate) tokens: usize,
    pub(crate) with_level: bool,
}

/// Move every session's effort and thinking switch for each renamed provider
/// `(old, new)` to its new name, the way `Config::move_effort` and
/// `Config::move_thinking` move the saved defaults: the value leaves the old
/// key, so a provider later named `old` starts at the default. The renames are
/// applied all at once, so a swap or a cycle of names loses no level.
pub(crate) fn move_session_reasoning(
    states: &crate::SessionStates,
    renames: &[(ProviderName, ProviderName)],
) {
    let moves: Vec<_> = renames
        .iter()
        .flat_map(|(old, new)| {
            [
                (effort_key(old), effort_key(new)),
                (thinking_key(old), thinking_key(new)),
            ]
        })
        .collect();
    states.move_live_settings(&moves);
}

/// The renames `(old, new)` that stand in `config`: those whose new name is
/// configured there. One whose new name is gone again (renamed, then deleted
/// before the agent heard of either) moved nothing: the old name is a deletion.
pub(crate) fn renames_in(
    config: &Config,
    renames: &[(ProviderName, ProviderName)],
) -> Vec<(ProviderName, ProviderName)> {
    renames
        .iter()
        .filter(|(_, to)| config.providers.contains_key(to))
        .cloned()
        .collect()
}

/// The providers `old` configures that `new` does not and no rename `(old, new)`
/// moved (see [`renames_in`]): deleted (or renamed by hand in the YAML), so their
/// session levels go.
pub(crate) fn removed_providers(
    old: &Config,
    new: &Config,
    renames: &[(ProviderName, ProviderName)],
) -> Vec<ProviderName> {
    let moved = renames_in(new, renames);
    old.providers
        .keys()
        .filter(|name| {
            !new.providers.contains_key(*name) && !moved.iter().any(|(from, _)| from == *name)
        })
        .cloned()
        .collect()
}

/// Forget every session's effort and thinking switch for each provider in
/// `gone`, so a provider added or renamed later under that name starts at the
/// saved default instead of inheriting what the session chose for the old one.
pub(crate) fn forget_session_reasoning(states: &crate::SessionStates, gone: &[ProviderName]) {
    for provider in gone {
        states.forget_live_setting(&effort_key(provider));
        states.forget_live_setting(&thinking_key(provider));
    }
}

/// The reasoning a session runs at for `model`, in the words every
/// frontend shows (`present::reasoning`): `Thinking: on · Effort: low`,
/// `Thinking: off`, or `Effort: low` where the engine has no independent
/// switch; empty for a provider with neither. `chosen_effort` and
/// `chosen_thinking` are what the session itself chose for the model's
/// provider, if anything; otherwise the configured defaults apply. The effort
/// shown is the level the model takes (`effort_shown`); a provider with no
/// effort levels shows only an effort the session chose, an engine that
/// ignores effort shows none, and no model shows `not set`. One copy for the
/// TUI's status line and the app's tray.
#[must_use]
pub fn reasoning_shown(
    cfg: &Config,
    model: Option<&model::ModelRef>,
    chosen_effort: Option<&str>,
    chosen_thinking: Option<&str>,
) -> String {
    let (thinking, effort) = reasoning_state(cfg, model, chosen_effort, chosen_thinking);
    crate::present::reasoning(thinking.as_deref(), effort.as_deref())
}

/// [`reasoning_shown`] in one or two words (`present::reasoning_brief`):
/// `Low`, `Off`, `On`, `Not set` with no model, and empty for a provider with
/// neither an effort nor a thinking switch. The app's tray shows it behind
/// its brain icon, with [`reasoning_shown`] as its tooltip.
#[must_use]
pub fn reasoning_brief_shown(
    cfg: &Config,
    model: Option<&model::ModelRef>,
    chosen_effort: Option<&str>,
    chosen_thinking: Option<&str>,
) -> String {
    let (thinking, effort) = reasoning_state(cfg, model, chosen_effort, chosen_thinking);
    crate::present::reasoning_brief(thinking.as_deref(), effort.as_deref())
}

/// The thinking state (only where the engine has the switch) and the effort a
/// session runs at for `model`, as [`reasoning_shown`] describes them.
fn reasoning_state(
    cfg: &Config,
    model: Option<&model::ModelRef>,
    chosen_effort: Option<&str>,
    chosen_thinking: Option<&str>,
) -> (Option<String>, Option<String>) {
    let Some(model) = model else {
        return (None, Some(crate::present::Unset::NotSet.render()));
    };
    let thinking = crate::model_facts::ModelFacts::has_thinking_switch(model, cfg)
        .then(|| {
            chosen_thinking.map(str::to_string).or_else(|| {
                thinking_setting(cfg, &model.provider).map(|setting| setting.default.to_string())
            })
        })
        .flatten();
    let effort = match effort_setting(cfg, &model.provider) {
        Some(_) if effort_unavailable(cfg, model).is_some() => None,
        Some(setting) => Some(effort_shown(
            cfg,
            model,
            chosen_effort.unwrap_or(setting.default),
        )),
        None => chosen_effort.map(str::to_string),
    };
    (thinking, effort)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use model::BackendProtocol;

    fn setting(cfg: &Config, name: &ProviderName) -> LiveSetting {
        effort_setting(cfg, name).expect("the protocol resolves")
    }

    /// The words the TUI's status line and the app's tray share. With no
    /// model there is no provider whose level applies, and it says so; the
    /// configured cases are pinned by the TUI's tests of `reasoning_words`,
    /// which reads this function.
    #[test]
    fn reasoning_shown_says_not_set_with_no_model() {
        let cfg = Config::default();
        assert_eq!(
            reasoning_shown(&cfg, None, Some("high"), Some("on")),
            "Effort: not set"
        );
        assert_eq!(
            reasoning_brief_shown(&cfg, None, Some("high"), Some("on")),
            "Not set"
        );
    }

    /// The brief words name the effort, or the switch where it decides.
    #[test]
    fn the_brief_reasoning_names_the_effort_or_the_switch() {
        use crate::present::{effort_title, reasoning_brief};
        assert_eq!(reasoning_brief(Some("on"), Some("low")), "Low");
        assert_eq!(reasoning_brief(None, Some("xhigh")), "Extra");
        assert_eq!(reasoning_brief(Some("off"), Some("high")), "Off");
        assert_eq!(reasoning_brief(Some("on"), None), "On");
        assert_eq!(reasoning_brief(None, None), "");
        let titles: Vec<String> = ["none", "minimal", "low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .map(effort_title)
            .collect();
        assert_eq!(
            titles,
            ["None", "Minimal", "Low", "Medium", "High", "Extra", "Max"]
        );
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
    }

    /// A provider whose protocol cannot be resolved has no level to send.
    #[test]
    fn an_unresolved_protocol_has_no_effort_setting() {
        let cfg = Config::default();
        let stray = ProviderName::new("Stray").unwrap();
        assert!(effort_setting(&cfg, &stray).is_none());
    }

    /// A provider on `engine` over the `OpenAI` protocol (`None`: no engine
    /// named, so none known until detection runs).
    fn on_engine(engine: Option<model::Engine>) -> (Config, ProviderName) {
        let mut cfg = Config::default();
        let name = ProviderName::new("Local").unwrap();
        cfg.providers.insert(
            name.clone(),
            config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::OpenAi),
                base_url: Some("http://127.0.0.1:9/effort-ignored".into()),
                engine: engine.map(model::EngineChoice::Named),
                ..Default::default()
            },
        );
        (cfg, name)
    }

    /// #356, line 1: an engine whose profile says it ignores the effort hint
    /// (oMLX and `mlx_lm`, measured) has no effort to offer: ignored, no levels; the
    /// setting itself stays for the runner.
    #[test]
    fn an_engine_that_ignores_effort_offers_none() {
        for engine in [model::Engine::Omlx, model::Engine::MlxLm] {
            let (cfg, name) = on_engine(Some(engine));
            let reference = model::ModelRef {
                provider: name.clone(),
                id: "m".to_string(),
            };
            assert!(effort_levels_for(&cfg, &reference).is_empty(), "{engine}");
            assert_eq!(
                effort_unavailable(&cfg, &reference),
                Some(EffortUnavailable::Unsupported),
                "{engine}"
            );
            assert!(effort_setting(&cfg, &name).is_some(), "{engine}");
        }
    }

    /// An engine that reads the hint, one whose row is unknown (`OpenAI`'s own
    /// endpoint, a model server not detected yet) and one with no engine named
    /// are not "ignoring" anything, but lulu cannot back an effort for them: it
    /// offers none (`Unknown`) until the person declares levels under the
    /// provider (#356, the config override), and then exactly those the
    /// protocol names.
    #[test]
    fn an_engine_that_reads_or_may_read_effort_offers_what_the_person_declares() {
        for engine in [
            Some(model::Engine::LlamaCpp),
            Some(model::Engine::Vllm),
            Some(model::Engine::OpenAi),
            None,
        ] {
            let (mut cfg, name) = on_engine(engine);
            let reference = model::ModelRef {
                provider: name.clone(),
                id: "m".to_string(),
            };
            assert!(effort_levels_for(&cfg, &reference).is_empty(), "{engine:?}");
            assert_eq!(
                effort_unavailable(&cfg, &reference),
                Some(EffortUnavailable::Unknown),
                "{engine:?}"
            );
            cfg.providers.get_mut(&name).unwrap().effort_levels =
                Some(vec!["High".into(), "low".into(), "bogus".into()]);
            assert_eq!(
                effort_levels_for(&cfg, &reference),
                ["low", "high"],
                "{engine:?}: those the protocol names, in its order"
            );
            assert_eq!(effort_unavailable(&cfg, &reference), None, "{engine:?}");
        }
        // The official clouds are no different: nothing backs an effort until
        // a list is read for the model or the person declares levels.
        let official = Config::default();
        for provider in [ProviderName::openai(), ProviderName::anthropic()] {
            let reference = model::ModelRef {
                provider: provider.clone(),
                id: "m".to_string(),
            };
            assert!(
                effort_levels_for(&official, &reference).is_empty(),
                "{provider}"
            );
            assert_eq!(
                effort_unavailable(&official, &reference),
                Some(EffortUnavailable::Unknown)
            );
        }
    }

    /// Declared levels never reopen an engine that ignores effort.
    #[test]
    fn a_declaration_does_not_reopen_an_engine_that_ignores_effort() {
        let (mut cfg, name) = on_engine(Some(model::Engine::Omlx));
        cfg.providers.get_mut(&name).unwrap().effort_levels = Some(vec!["low".into()]);
        let reference = model::ModelRef {
            provider: name,
            id: "m".to_string(),
        };
        assert!(effort_levels_for(&cfg, &reference).is_empty());
        assert_eq!(
            effort_unavailable(&cfg, &reference),
            Some(EffortUnavailable::Unsupported)
        );
    }

    /// #356, line 2: the levels a frontend offers for a model are the ones its
    /// endpoint's model list published for it, per model: a model that lists
    /// some takes those, one that lists effort unsupported takes none (so
    /// effort is unavailable, not "no model"), and one the list does not name
    /// keeps the protocol's levels. Read through a loopback list, the way the
    /// agent reads a cloud's.
    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    async fn the_levels_for_a_model_follow_its_published_list() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let level = |supported: bool| serde_json::json!({ "supported": supported });
        let list = serde_json::json!({
            "data": [
                {
                    "id": "partial",
                    "max_input_tokens": 200_000,
                    "max_tokens": 64_000,
                    "capabilities": {
                        "effort": {
                            "supported": true,
                            "low": level(true),
                            "medium": level(true),
                            "high": level(false),
                            "xhigh": level(true),
                            "max": level(false),
                        },
                        "thinking": { "supported": true, "types": {
                            "adaptive": level(true), "enabled": level(false) } }
                    }
                },
                {
                    "id": "plain",
                    "max_input_tokens": 200_000,
                    "max_tokens": 64_000,
                    "capabilities": {
                        "effort": { "supported": false },
                        "thinking": { "supported": true, "types": {
                            "adaptive": level(false), "enabled": level(true) } }
                    }
                }
            ],
            "has_more": false
        })
        .to_string();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = vec![0_u8; 8192];
                let _ = socket.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{list}",
                    list.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        let mut cfg = Config::default();
        let name = ProviderName::new("cloud").unwrap();
        cfg.providers.insert(
            name.clone(),
            config::schema::ProviderConfig {
                protocol: Some(BackendProtocol::Anthropic),
                base_url: Some(endpoint.clone()),
                engine: Some(model::EngineChoice::Named(model::Engine::Anthropic)),
                ..Default::default()
            },
        );
        providers::engine::ensure_detected(
            BackendProtocol::Anthropic,
            &endpoint,
            None,
            model::EngineChoice::Named(model::Engine::Anthropic),
            false,
        )
        .await;
        let reference = |id: &str| model::ModelRef {
            provider: name.clone(),
            id: id.to_string(),
        };

        // Before the list is read, lulu cannot tell for any model.
        for id in ["partial", "plain", "unlisted"] {
            assert!(effort_levels_for(&cfg, &reference(id)).is_empty(), "{id}");
            assert_eq!(
                effort_unavailable(&cfg, &reference(id)),
                Some(EffortUnavailable::Unknown),
                "{id}"
            );
        }
        for id in ["partial", "plain"] {
            providers::engine::read_engine_limits(BackendProtocol::Anthropic, &endpoint, None, id)
                .await
                .expect("listed");
        }
        assert_eq!(
            effort_levels_for(&cfg, &reference("partial")),
            ["low", "medium", "xhigh"]
        );
        assert!(effort_levels_for(&cfg, &reference("plain")).is_empty());
        assert_eq!(
            effort_unavailable(&cfg, &reference("plain")),
            Some(EffortUnavailable::Unsupported),
            "its list says it takes none"
        );
        assert_eq!(effort_unavailable(&cfg, &reference("partial")), None);
        assert_eq!(
            effort_unavailable(&cfg, &reference("unlisted")),
            Some(EffortUnavailable::Unknown),
            "a model the list does not name is unknown"
        );
        // The person's declaration fills in only what no list answers: the
        // unlisted model takes it, the published list still wins, and a model
        // whose list says it takes none stays so.
        cfg.providers.get_mut(&name).unwrap().effort_levels =
            Some(vec!["low".into(), "high".into()]);
        assert_eq!(
            effort_levels_for(&cfg, &reference("unlisted")),
            ["low", "high"]
        );
        assert_eq!(
            effort_levels_for(&cfg, &reference("partial")),
            ["low", "medium", "xhigh"]
        );
        assert!(effort_levels_for(&cfg, &reference("plain")).is_empty());
        // The level shown is the one the request sends: the nearest the model
        // takes, and as it is where the model has no list or takes none.
        assert_eq!(effort_shown(&cfg, &reference("partial"), "high"), "medium");
        assert_eq!(effort_shown(&cfg, &reference("partial"), "max"), "xhigh");
        assert_eq!(effort_shown(&cfg, &reference("partial"), "low"), "low");
        assert_eq!(effort_shown(&cfg, &reference("plain"), "high"), "high");
        // The unlisted model shows the nearest of what the person declared.
        assert_eq!(effort_shown(&cfg, &reference("unlisted"), "medium"), "low");
        assert_eq!(effort_shown(&cfg, &reference("unlisted"), "xhigh"), "high");
        // No protocol: not "unavailable", there is no model to speak of.
        let stray = model::ModelRef {
            provider: ProviderName::new("Stray").unwrap(),
            id: "m".to_string(),
        };
        assert_eq!(effort_unavailable(&cfg, &stray), None);
    }

    fn thinking(cfg: &Config, name: &ProviderName) -> LiveSetting {
        thinking_setting(cfg, name).expect("the protocol resolves")
    }

    /// `off` is not an effort level: the pseudo-level is gone from every
    /// provider's list, and a provider's own `none` stays one.
    #[test]
    fn off_is_not_an_effort_level() {
        let cfg = Config::default();
        for provider in [ProviderName::anthropic(), ProviderName::openai()] {
            let protocol = cfg.protocol_of(&provider).expect("a legacy provider");
            let levels = providers::effort_level_names(protocol);
            assert!(!levels.contains(&"off"), "{provider}: {levels:?}");
        }
        assert!(providers::effort_level_names(BackendProtocol::OpenAi).contains(&"none"));
        assert!(setting(&cfg, &ProviderName::openai())
            .canonical("off")
            .is_none());
    }

    /// A leftover `effort = "off"` in a saved config is an invalid level now:
    /// it falls back to the default, with no migration.
    #[test]
    fn a_leftover_off_effort_falls_back_to_the_default() {
        let mut cfg = Config::default();
        cfg.set_effort(&ProviderName::anthropic(), "off");
        cfg.set_effort(&ProviderName::openai(), "OFF");
        for provider in [ProviderName::anthropic(), ProviderName::openai()] {
            let setting = setting(&cfg, &provider);
            assert_eq!(setting.default, config::DEFAULT_EFFORT, "{provider}");
            assert_eq!(setting.current(&SessionState::new()), "low");
        }
    }

    /// The saved default of each setting round-trips through the setting.
    #[test]
    fn saved_defaults_round_trip_for_both_settings() {
        let mut cfg = Config::default();
        let provider = ProviderName::openai();
        assert_eq!(thinking(&cfg, &provider).default, "on");
        cfg.set_effort(&provider, "xhigh");
        cfg.set_thinking(&provider, "off");
        assert_eq!(setting(&cfg, &provider).default, "xhigh");
        assert_eq!(thinking(&cfg, &provider).default, "off");
        // Neither saved value is the other's.
        assert_eq!(
            thinking(&cfg, &ProviderName::anthropic()).default,
            "on",
            "per provider name"
        );
        // An invalid saved state falls back to `on`.
        cfg.set_thinking(&provider, "maybe");
        assert_eq!(thinking(&cfg, &provider).default, "on");
    }

    /// The instruction a request carries, per the two settings: the effort
    /// verbatim while thinking is on; `Off` while it is off on an engine with
    /// an off switch; the effort again when it is turned back on.
    #[test]
    fn the_effort_is_sent_only_while_thinking_is_on_and_the_toggle_keeps_it() {
        let cfg = Config::default();
        let provider = ProviderName::openai();
        let (effort, thinking) = (setting(&cfg, &provider), thinking(&cfg, &provider));
        let state = SessionState::new();
        let reasoning = |off_switch, retry: bool| {
            request_reasoning(
                Some(&effort),
                Some(&thinking),
                off_switch,
                None,
                &state,
                if retry {
                    Ceiling::Off
                } else {
                    Ceiling::Unlowered
                },
            )
        };
        assert_eq!(
            reasoning(true, false),
            Some(Reasoning::Effort("low".into()))
        );
        effort.set(&state, "none");
        assert_eq!(
            reasoning(true, false),
            Some(Reasoning::Effort("none".into())),
            "OpenAI's own `none` is a level and is sent"
        );
        effort.set(&state, "high");
        thinking.set(&state, "off");
        assert_eq!(reasoning(true, false), Some(Reasoning::Off));
        assert_eq!(
            effort.current(&state),
            "high",
            "turning thinking off leaves the stored level"
        );
        // An engine with no off switch cannot be told: the level is sent.
        assert_eq!(
            reasoning(false, false),
            Some(Reasoning::Effort("high".into()))
        );
        // `/effort` while thinking is off is stored and applies when it is on.
        effort.set(&state, "medium");
        assert_eq!(reasoning(true, false), Some(Reasoning::Off));
        thinking.set(&state, "on");
        assert_eq!(
            reasoning(true, false),
            Some(Reasoning::Effort("medium".into())),
            "turning thinking on restores the level"
        );
        // The retry after a reasoning-only reply is off at any state.
        assert_eq!(reasoning(false, true), Some(Reasoning::Off));
    }

    /// With no effort setting there is no instruction, except `Off` from the
    /// thinking switch (on an engine with an off switch) and from the retry.
    #[test]
    fn without_an_effort_setting_only_off_gives_an_instruction() {
        let cfg = Config::default();
        let thinking = thinking(&cfg, &ProviderName::openai());
        let state = SessionState::new();
        let reasoning = |thinking, off_switch, retry: bool| {
            let ceiling = if retry {
                Ceiling::Off
            } else {
                Ceiling::Unlowered
            };
            request_reasoning(None, thinking, off_switch, None, &state, ceiling)
        };
        assert_eq!(reasoning(None, false, false), None);
        assert_eq!(reasoning(None, false, true), Some(Reasoning::Off));
        assert_eq!(reasoning(Some(&thinking), true, false), None);
        thinking.set(&state, "off");
        assert_eq!(
            reasoning(Some(&thinking), true, false),
            Some(Reasoning::Off)
        );
    }

    /// Where the engine takes a cap on its thinking, thinking on is the plan's
    /// allowance, `Capped`; `Off` and the retry are still `Off`, and with no
    /// effort setting there is no instruction.
    #[test]
    fn thinking_on_is_capped_where_the_engine_takes_a_cap() {
        let cfg = Config::default();
        let provider = ProviderName::openai();
        let (effort, thinking) = (setting(&cfg, &provider), thinking(&cfg, &provider));
        let state = SessionState::new();
        let cap = Cap {
            tokens: 512,
            with_level: false,
        };
        let with_cap = |effort, off_switch, retry: bool| {
            request_reasoning(
                effort,
                Some(&thinking),
                off_switch,
                Some(cap),
                &state,
                if retry {
                    Ceiling::Off
                } else {
                    Ceiling::Unlowered
                },
            )
        };
        assert_eq!(
            with_cap(Some(&effort), true, false),
            Some(Reasoning::capped(512))
        );
        assert_eq!(with_cap(Some(&effort), true, true), Some(Reasoning::Off));
        assert_eq!(with_cap(None, true, false), None);
        thinking.set(&state, "off");
        assert_eq!(with_cap(Some(&effort), true, false), Some(Reasoning::Off));
        // No off switch: the thinking setting is ignored, the cap still holds.
        assert_eq!(
            with_cap(Some(&effort), false, false),
            Some(Reasoning::capped(512))
        );
    }

    /// On an engine that honours the effort hint and takes a cap (vLLM,
    /// Splash, llama.cpp), the person's level goes beside the cap, and
    /// follows the session's choice; `Off` still carries neither.
    #[test]
    fn the_level_goes_beside_the_cap_where_the_engine_honours_both() {
        let cfg = Config::default();
        let provider = ProviderName::openai();
        let (effort, thinking) = (setting(&cfg, &provider), thinking(&cfg, &provider));
        let state = SessionState::new();
        let cap = Cap {
            tokens: 2_048,
            with_level: true,
        };
        let reasoning = || {
            request_reasoning(
                Some(&effort),
                Some(&thinking),
                true,
                Some(cap),
                &state,
                Ceiling::Unlowered,
            )
        };
        assert_eq!(
            reasoning(),
            Some(Reasoning::Capped {
                tokens: 2_048,
                effort: Some("low".into()),
            })
        );
        effort.set(&state, "high");
        assert_eq!(
            reasoning().as_ref().and_then(Reasoning::effort),
            Some("high")
        );
        thinking.set(&state, "off");
        assert_eq!(reasoning(), Some(Reasoning::Off));
    }

    /// A ceiling the turn lowered holds whatever the session asks for: `Off`
    /// is no reasoning, a level is the strongest the request may carry, the
    /// session's own level stands where it is weaker, and a stronger `/effort`
    /// mid-turn does not lift it. A capped request is lowered the same way,
    /// its level beside the cap.
    #[test]
    fn a_ceiling_holds_the_request_at_or_under_it() {
        let cfg = Config::default();
        let provider = ProviderName::openai();
        let (effort, thinking) = (setting(&cfg, &provider), thinking(&cfg, &provider));
        let state = SessionState::new();
        let under = |ceiling, cap| {
            request_reasoning(Some(&effort), Some(&thinking), true, cap, &state, ceiling)
        };
        effort.set(&state, "xhigh");
        assert_eq!(
            under(Ceiling::Unlowered, None),
            Some(Reasoning::Effort("xhigh".into()))
        );
        assert_eq!(
            under(Ceiling::Level("high"), None),
            Some(Reasoning::Effort("high".into()))
        );
        assert_eq!(under(Ceiling::Off, None), Some(Reasoning::Off));
        // A weaker `/effort` is used; a stronger one is held at the ceiling.
        effort.set(&state, "low");
        assert_eq!(
            under(Ceiling::Level("high"), None),
            Some(Reasoning::Effort("low".into()))
        );
        effort.set(&state, "xhigh");
        assert_eq!(
            under(Ceiling::Level("medium"), None),
            Some(Reasoning::Effort("medium".into()))
        );
        // `/thinking off` still gives `Off`, ceiling or none.
        thinking.set(&state, "off");
        assert_eq!(under(Ceiling::Level("medium"), None), Some(Reasoning::Off));
        thinking.set(&state, "on");
        // Beside a cap the level is lowered and the cap stays.
        let cap = Cap {
            tokens: 1_000,
            with_level: true,
        };
        assert_eq!(
            under(Ceiling::Level("high"), Some(cap)),
            Some(Reasoning::Capped {
                tokens: 1_000,
                effort: Some("high".into()),
            })
        );
        assert_eq!(under(Ceiling::Off, Some(cap)), Some(Reasoning::Off));
    }

    #[test]
    fn the_lower_of_two_ceilings_is_the_one_that_reasons_less() {
        let scale = ["none", "low", "medium", "high", "xhigh"];
        let lower = |a: Ceiling, b: Ceiling| a.lower_of(b, &scale);
        assert_eq!(
            lower(Ceiling::Unlowered, Ceiling::Level("low")),
            Ceiling::Level("low")
        );
        assert_eq!(
            lower(Ceiling::Level("low"), Ceiling::Unlowered),
            Ceiling::Level("low")
        );
        assert_eq!(
            lower(Ceiling::Level("high"), Ceiling::Level("medium")),
            Ceiling::Level("medium")
        );
        assert_eq!(
            lower(Ceiling::Level("medium"), Ceiling::Level("high")),
            Ceiling::Level("medium")
        );
        assert_eq!(lower(Ceiling::Level("low"), Ceiling::Off), Ceiling::Off);
        assert_eq!(lower(Ceiling::Off, Ceiling::Unlowered), Ceiling::Off);
        assert_eq!(
            lower(Ceiling::Unlowered, Ceiling::Unlowered),
            Ceiling::Unlowered
        );
        // A level the scale does not know loses to one it does.
        assert_eq!(
            lower(Ceiling::Level("bogus"), Ceiling::Level("high")),
            Ceiling::Level("high")
        );
    }

    /// A provider whose protocol cannot be resolved has no switch either.
    #[test]
    fn an_unresolved_protocol_has_no_thinking_setting() {
        let stray = ProviderName::new("Stray").unwrap();
        assert!(thinking_setting(&Config::default(), &stray).is_none());
    }

    /// A deleted provider takes every session's effort and thinking switch with
    /// it; the sessions' levels for other providers stay.
    #[test]
    fn forgetting_a_provider_clears_both_levels_in_every_session() {
        let states = crate::SessionStates::default();
        let cfg = Config::default();
        let (gone, kept) = (ProviderName::openai(), ProviderName::anthropic());
        for session in ["a", "b"] {
            let state = states.get(session);
            setting(&cfg, &gone).set(&state, "high");
            thinking(&cfg, &gone).set(&state, "off");
            setting(&cfg, &kept).set(&state, "max");
        }
        forget_session_reasoning(&states, std::slice::from_ref(&gone));
        for session in ["a", "b"] {
            let state = states.get(session);
            assert_eq!(state.live_setting(&effort_key(&gone)), None);
            assert_eq!(state.live_setting(&thinking_key(&gone)), None);
            assert_eq!(
                state.live_setting(&effort_key(&kept)).as_deref(),
                Some("max")
            );
        }
    }

    /// Gone are the providers the old config had and the new one has not,
    /// except those a rename moved.
    #[test]
    fn a_removed_provider_is_one_the_new_config_lacks_and_no_rename_moved() {
        let section = || config::schema::ProviderConfig::default();
        let named = |names: &[&str]| {
            let mut cfg = Config::default();
            for name in names {
                cfg.providers
                    .insert(ProviderName::new(name).unwrap(), section());
            }
            cfg
        };
        let name = |name: &str| ProviderName::new(name).unwrap();
        let old = named(&["Work", "Gone", "Kept"]);
        let new = named(&["Home", "Kept", "Added"]);
        let renames = [(name("Work"), name("Home"))];
        assert_eq!(removed_providers(&old, &new, &renames), vec![name("Gone")]);
        // A rename whose new name is gone again moved nothing: both names go.
        let mut chained = removed_providers(&old, &named(&["Kept"]), &renames);
        chained.sort();
        assert_eq!(chained, vec![name("Gone"), name("Work")]);
        let mut by_hand = removed_providers(&old, &new, &[]);
        by_hand.sort();
        assert_eq!(by_hand, vec![name("Gone"), name("Work")]);
    }

    /// Renames apply all at once: two names swapped swap their levels, in every
    /// session, and a chain `a` to `b` to `c` (as `a` to `c`) loses nothing.
    #[test]
    fn swapped_names_swap_their_levels() {
        let states = crate::SessionStates::default();
        let cfg = Config::default();
        let (a, b) = (ProviderName::openai(), ProviderName::anthropic());
        let state = states.get("s");
        setting(&cfg, &a).set(&state, "high");
        setting(&cfg, &b).set(&state, "max");
        thinking(&cfg, &a).set(&state, "off");

        move_session_reasoning(&states, &[(a.clone(), b.clone()), (b.clone(), a.clone())]);

        assert_eq!(state.live_setting(&effort_key(&b)).as_deref(), Some("high"));
        assert_eq!(state.live_setting(&effort_key(&a)).as_deref(), Some("max"));
        assert_eq!(
            state.live_setting(&thinking_key(&b)).as_deref(),
            Some("off")
        );
        assert_eq!(state.live_setting(&thinking_key(&a)), None);
    }

    /// Each session keeps one thinking switch per provider NAME.
    #[test]
    fn a_thinking_switch_is_kept_per_provider_name() {
        assert_eq!(thinking_key(&ProviderName::openai()), "thinking.openai");
        assert_ne!(
            thinking_key(&ProviderName::openai()),
            thinking_key(&ProviderName::anthropic())
        );
        let states = crate::SessionStates::default();
        let state = states.get("s");
        let cfg = Config::default();
        thinking(&cfg, &ProviderName::openai()).set(&state, "off");
        let new = ProviderName::new("Local").unwrap();
        move_session_reasoning(&states, &[(ProviderName::openai(), new.clone())]);
        assert_eq!(
            state.live_setting(&thinking_key(&new)).as_deref(),
            Some("off")
        );
        assert_eq!(
            state.live_setting(&thinking_key(&ProviderName::openai())),
            None
        );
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
