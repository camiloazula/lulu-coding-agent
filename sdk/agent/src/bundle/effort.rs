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
        crate::bundle::model_facts::ModelFacts::engine_of(model, cfg).engine(),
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
/// with less ([`crate::run::ThinkingRecovery`]). A request is built under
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
/// takes a cap on its thinking (`limit`: the plan's allowance, with the effort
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
    limit: Option<Cap>,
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
    Some(match limit {
        Some(limit) => Reasoning::Capped {
            tokens: limit.tokens,
            effort: limit.with_level.then_some(level),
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

/// The renames `(old, new)` that stand in `cfg`: those whose new name is
/// configured there. One whose new name is gone again (renamed, then deleted
/// before the agent heard of either) moved nothing: the old name is a deletion.
pub(crate) fn renames_in(
    cfg: &Config,
    renames: &[(ProviderName, ProviderName)],
) -> Vec<(ProviderName, ProviderName)> {
    renames
        .iter()
        .filter(|(_, to)| cfg.providers.contains_key(to))
        .cloned()
        .collect()
}

/// The providers `old_cfg` configures that `new_cfg` does not and no rename `(old, new)`
/// moved (see [`renames_in`]): deleted (or renamed by hand in the YAML), so their
/// session levels go.
pub(crate) fn removed_providers(
    old_cfg: &Config,
    new_cfg: &Config,
    renames: &[(ProviderName, ProviderName)],
) -> Vec<ProviderName> {
    let moved = renames_in(new_cfg, renames);
    old_cfg
        .providers
        .keys()
        .filter(|name| {
            !new_cfg.providers.contains_key(*name) && !moved.iter().any(|(from, _)| from == *name)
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
    let thinking = crate::bundle::model_facts::ModelFacts::has_thinking_switch(model, cfg)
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
mod tests;
