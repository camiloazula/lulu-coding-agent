//! Tests of the effort and thinking settings: levels per provider and engine, and what is sent.

use super::*;
use model::BackendProtocol;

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
    cfg.providers.get_mut(&name).unwrap().effort_levels = Some(vec!["low".into(), "high".into()]);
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

fn thinking(cfg: &Config, provider: &ProviderName) -> LiveSetting {
    thinking_setting(cfg, provider).expect("the protocol resolves")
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
    let capability = Cap {
        tokens: 512,
        with_level: false,
    };
    let with_cap = |effort, off_switch, retry: bool| {
        request_reasoning(
            effort,
            Some(&thinking),
            off_switch,
            Some(capability),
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
    let capability = Cap {
        tokens: 2_048,
        with_level: true,
    };
    let reasoning = || {
        request_reasoning(
            Some(&effort),
            Some(&thinking),
            true,
            Some(capability),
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
    let under = |ceiling, capability| {
        request_reasoning(
            Some(&effort),
            Some(&thinking),
            true,
            capability,
            &state,
            ceiling,
        )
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
    let capability = Cap {
        tokens: 1_000,
        with_level: true,
    };
    assert_eq!(
        under(Ceiling::Level("high"), Some(capability)),
        Some(Reasoning::Capped {
            tokens: 1_000,
            effort: Some("high".into()),
        })
    );
    assert_eq!(under(Ceiling::Off, Some(capability)), Some(Reasoning::Off));
}

#[test]
fn the_lower_of_two_ceilings_is_the_one_that_reasons_less() {
    let scale = ["none", "low", "medium", "high", "xhigh"];
    let lower = |first: Ceiling, second: Ceiling| first.lower_of(second, &scale);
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
