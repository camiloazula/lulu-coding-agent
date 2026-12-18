//! Tests of the effort and thinking settings: levels per provider and engine, and what is sent.

use super::*;
use model::BackendProtocol;

mod published_list;
mod thinking_switch;

fn setting(cfg: &Config, provider: &ProviderName) -> LiveSetting {
    effort_setting(cfg, provider).expect("the protocol resolves")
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
    let (first, second) = (setting(&cfg, &groq), setting(&cfg, &work));
    assert_eq!(first.values, second.values, "levels come from the protocol");
    assert_eq!(first.default, "high");
    assert_eq!(second.default, config::DEFAULT_EFFORT);
    assert_ne!(first.key, second.key);

    let state = SessionState::new();
    first.set(&state, "xhigh");
    assert_eq!(first.current(&state), "xhigh");
    assert_eq!(second.current(&state), config::DEFAULT_EFFORT);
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

/// An engine whose profile says it ignores the effort hint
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
/// provider (the config override), and then exactly those the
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

fn thinking(cfg: &Config, provider: &ProviderName) -> LiveSetting {
    thinking_setting(cfg, provider).expect("the protocol resolves")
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
    let (one, two) = (ProviderName::openai(), ProviderName::anthropic());
    let state = states.get("s");
    setting(&cfg, &one).set(&state, "high");
    setting(&cfg, &two).set(&state, "max");
    thinking(&cfg, &one).set(&state, "off");

    move_session_reasoning(
        &states,
        &[(one.clone(), two.clone()), (two.clone(), one.clone())],
    );

    assert_eq!(
        state.live_setting(&effort_key(&two)).as_deref(),
        Some("high")
    );
    assert_eq!(
        state.live_setting(&effort_key(&one)).as_deref(),
        Some("max")
    );
    assert_eq!(
        state.live_setting(&thinking_key(&two)).as_deref(),
        Some("off")
    );
    assert_eq!(state.live_setting(&thinking_key(&one)), None);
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
