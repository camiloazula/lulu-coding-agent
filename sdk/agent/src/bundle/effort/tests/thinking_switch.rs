//! Tests of the thinking switch: what a request carries per the effort and
//! the switch, on each kind of engine, and the ceilings a turn lowers.

use super::*;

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
    let reasoning = |off_switch, ceiling| {
        request_reasoning(
            Some(&effort),
            Some(&thinking),
            off_switch,
            None,
            &state,
            ceiling,
        )
    };
    assert_eq!(
        reasoning(true, Ceiling::Unlowered),
        Some(Reasoning::Effort("low".into()))
    );
    effort.set(&state, "none");
    assert_eq!(
        reasoning(true, Ceiling::Unlowered),
        Some(Reasoning::Effort("none".into())),
        "OpenAI's own `none` is a level and is sent"
    );
    effort.set(&state, "high");
    thinking.set(&state, "off");
    assert_eq!(reasoning(true, Ceiling::Unlowered), Some(Reasoning::Off));
    assert_eq!(
        effort.current(&state),
        "high",
        "turning thinking off leaves the stored level"
    );
    // An engine with no off switch cannot be told: the level is sent.
    assert_eq!(
        reasoning(false, Ceiling::Unlowered),
        Some(Reasoning::Effort("high".into()))
    );
    // `/effort` while thinking is off is stored and applies when it is on.
    effort.set(&state, "medium");
    assert_eq!(reasoning(true, Ceiling::Unlowered), Some(Reasoning::Off));
    thinking.set(&state, "on");
    assert_eq!(
        reasoning(true, Ceiling::Unlowered),
        Some(Reasoning::Effort("medium".into())),
        "turning thinking on restores the level"
    );
    // The retry after a reasoning-only reply is off at any state.
    assert_eq!(reasoning(false, Ceiling::Off), Some(Reasoning::Off));
}

/// With no effort setting there is no instruction, except `Off` from the
/// thinking switch (on an engine with an off switch) and from the retry.
#[test]
fn without_an_effort_setting_only_off_gives_an_instruction() {
    let cfg = Config::default();
    let thinking = thinking(&cfg, &ProviderName::openai());
    let state = SessionState::new();
    let reasoning = |thinking, off_switch, ceiling| {
        request_reasoning(None, thinking, off_switch, None, &state, ceiling)
    };
    assert_eq!(reasoning(None, false, Ceiling::Unlowered), None);
    assert_eq!(reasoning(None, false, Ceiling::Off), Some(Reasoning::Off));
    assert_eq!(reasoning(Some(&thinking), true, Ceiling::Unlowered), None);
    thinking.set(&state, "off");
    assert_eq!(
        reasoning(Some(&thinking), true, Ceiling::Unlowered),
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
    let with_cap = |effort, off_switch: bool, ceiling: Ceiling| {
        request_reasoning(
            effort,
            Some(&thinking),
            off_switch,
            Some(capability),
            &state,
            ceiling,
        )
    };
    assert_eq!(
        with_cap(Some(&effort), true, Ceiling::Unlowered),
        Some(Reasoning::capped(512))
    );
    assert_eq!(
        with_cap(Some(&effort), true, Ceiling::Off),
        Some(Reasoning::Off)
    );
    assert_eq!(with_cap(None, true, Ceiling::Unlowered), None);
    thinking.set(&state, "off");
    assert_eq!(
        with_cap(Some(&effort), true, Ceiling::Unlowered),
        Some(Reasoning::Off)
    );
    // No off switch: the thinking setting is ignored, the cap still holds.
    assert_eq!(
        with_cap(Some(&effort), false, Ceiling::Unlowered),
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
