//! Thinking written as a model's own list says: Anthropic, `OpenRouter`, Ollama; the profile.

use super::*;

/// Whether a model's list says it can be switched off.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Off {
    Takes,
    Refuses,
}

/// Whether a model's list says it takes a budget of tokens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Budget {
    Takes,
    Refuses,
}

fn listed(off: Off, budget: Budget) -> EngineProfile {
    use model::Fact::Documented;
    let off = off == Off::Takes;
    let mut profile = EngineProfile::UNKNOWN;
    profile.thinking = model::ThinkingControl {
        off: Documented(off),
        token_limit: Documented(budget == Budget::Takes),
        effort: Documented(true),
        toggle: Documented(off),
    };
    profile
}

/// Anthropic, Messages, for a model whose list entry takes the `enabled`
/// type: `disabled` for off, a budget for a cap (at least the API's
/// minimum, under `max_tokens`); an effort level, Chat Completions, a
/// model that lists neither, and a person's own `thinking` leave the body
/// as it is.
#[test]
fn anthropic_writes_what_the_model_list_says_the_model_takes() {
    let takes = listed(Off::Takes, Budget::Takes);
    let write = |profile: &EngineProfile, protocol, reasoning: &Reasoning| {
        let mut body = json!({"model": "m", "max_tokens": 8_192});
        let written = write_for(Engine::Anthropic, profile, protocol, reasoning, &mut body);
        (written, body)
    };
    let (written, body) = write(&takes, BackendProtocol::Anthropic, &Reasoning::Off);
    assert!(!written.is_empty());
    assert_eq!(body["thinking"], json!({"type": "disabled"}));
    let (_, body) = write(
        &takes,
        BackendProtocol::Anthropic,
        &Reasoning::capped(5_000),
    );
    assert_eq!(
        body["thinking"],
        json!({"type": "enabled", "budget_tokens": 5_000})
    );
    let plain = json!({"model": "m", "max_tokens": 8_192});
    for (profile, protocol, reasoning) in [
        (&takes, BackendProtocol::Anthropic, Reasoning::capped(8_192)),
        // Under the API's minimum budget.
        (&takes, BackendProtocol::Anthropic, Reasoning::capped(1_023)),
        (
            &takes,
            BackendProtocol::Anthropic,
            Reasoning::Effort("low".into()),
        ),
        (&takes, BackendProtocol::OpenAi, Reasoning::Off),
        (
            &listed(Off::Refuses, Budget::Refuses),
            BackendProtocol::Anthropic,
            Reasoning::Off,
        ),
        (
            &listed(Off::Refuses, Budget::Refuses),
            BackendProtocol::Anthropic,
            Reasoning::capped(2_048),
        ),
        (
            &EngineProfile::UNKNOWN,
            BackendProtocol::Anthropic,
            Reasoning::Off,
        ),
    ] {
        let (written, body) = write(profile, protocol, &reasoning);
        assert!(written.is_empty(), "{protocol:?} {reasoning:?}");
        assert_eq!(body, plain, "{protocol:?} {reasoning:?}");
    }
    // Settings Anthropic rejects beside `enabled` thinking: today's
    // request, not a 400 and a retry; `disabled` has no such limits.
    for rejected in [
        json!({"tool_choice": {"type": "any"}}),
        json!({"tool_choice": {"type": "tool", "name": "x"}}),
        json!({"temperature": 0.2}),
        json!({"top_k": 20}),
        json!({"top_p": 0.5}),
    ] {
        let mut body = json!({"max_tokens": 8_192});
        body.as_object_mut()
            .unwrap()
            .extend(rejected.as_object().unwrap().clone());
        let before = body.clone();
        let written = write_for(
            Engine::Anthropic,
            &takes,
            BackendProtocol::Anthropic,
            &Reasoning::capped(5_000),
            &mut body,
        );
        assert!(written.is_empty(), "{rejected}");
        assert_eq!(body, before, "{rejected}");
        let written = write_for(
            Engine::Anthropic,
            &takes,
            BackendProtocol::Anthropic,
            &Reasoning::Off,
            &mut body,
        );
        assert!(!written.is_empty(), "{rejected}: off is not limited");
    }
    for allowed in [
        json!({"tool_choice": {"type": "auto"}}),
        json!({"temperature": 1.0, "top_p": 0.95}),
    ] {
        let mut body = json!({"max_tokens": 8_192});
        body.as_object_mut()
            .unwrap()
            .extend(allowed.as_object().unwrap().clone());
        let written = write_for(
            Engine::Anthropic,
            &takes,
            BackendProtocol::Anthropic,
            &Reasoning::capped(5_000),
            &mut body,
        );
        assert!(!written.is_empty(), "{allowed}");
    }
    // A person's own `thinking` is left as they set it.
    let mut own = json!({"max_tokens": 8_192, "thinking": {"type": "adaptive"}});
    let before = own.clone();
    let written = write_for(
        Engine::Anthropic,
        &takes,
        BackendProtocol::Anthropic,
        &Reasoning::Off,
        &mut own,
    );
    assert!(written.is_empty());
    assert_eq!(own, before);
}

/// `OpenRouter`, Chat Completions, for a model whose reasoning is not
/// mandatory: `reasoning: {enabled: false}`, and only for `Off`; a
/// person's own `reasoning` or `reasoning_effort` is left as it is.
#[test]
fn openrouter_writes_what_the_catalog_says_the_model_takes() {
    let takes = listed(Off::Takes, Budget::Refuses);
    let write = |profile: &EngineProfile, reasoning: &Reasoning, mut body: Value| {
        let written = write_for(
            Engine::OpenRouter,
            profile,
            BackendProtocol::OpenAi,
            reasoning,
            &mut body,
        );
        (written, body)
    };
    let (written, body) = write(&takes, &Reasoning::Off, chat());
    assert!(!written.is_empty());
    assert_eq!(body["reasoning"], json!({"enabled": false}));
    for (profile, reasoning, body) in [
        (&takes, Reasoning::capped(512), chat()),
        (&takes, Reasoning::Effort("high".into()), chat()),
        (
            &listed(Off::Refuses, Budget::Refuses),
            Reasoning::Off,
            chat(),
        ),
        (
            &takes,
            Reasoning::Off,
            json!({"reasoning": {"effort": "low"}}),
        ),
        (&takes, Reasoning::Off, json!({"reasoning_effort": "low"})),
    ] {
        let (written, after) = write(profile, &reasoning, body.clone());
        assert!(written.is_empty(), "{reasoning:?} {body}");
        assert_eq!(after, body, "{reasoning:?}");
    }
}

/// Ollama reads each model's control from its `/api/show`
/// (`listed_thinking::remember_ollama`): a model that lists `false` beside
/// another value has an off switch and `Off` is `reasoning_effort:
/// "none"`; one that lists only levels (gpt-oss) cannot be disabled, so
/// nothing is written; a model nothing is known about, a person's own
/// `reasoning_effort` or `reasoning`, and everything over Messages are
/// today's request.
#[test]
fn ollama_writes_what_the_models_show_says_it_takes() {
    use crate::engine::listed_thinking::remember_ollama;
    let endpoint = "http://127.0.0.1:9/ollama-thinking";
    let show = |name: &str| -> Value {
        serde_json::from_str(&crate::engine::tier1_tests::fixture(&format!(
            "ollama/{name}.json"
        )))
        .expect("a recorded /api/show body")
    };
    for (model, name) in [
        ("boolean", "api-show-thinking-boolean"),
        ("levels", "api-show-thinking-levels"),
        ("none", "api-show-thinking-unsupported"),
        ("capable", "api-show-thinking-capability-only"),
        ("bare", "api-show"),
    ] {
        remember_ollama(
            BackendProtocol::OpenAi,
            endpoint,
            model,
            &show(name),
            Some("0.40.18"),
        );
    }
    crate::engine::remember_engine(BackendProtocol::OpenAi, endpoint, Engine::Ollama);
    crate::engine::remember_engine(BackendProtocol::Anthropic, endpoint, Engine::Ollama);
    let write = |protocol, model: &str, reasoning: &Reasoning, body: Value| {
        write_reasoning(protocol, endpoint, model, Some(reasoning), &body)
    };
    let off = Reasoning::Off;
    // A boolean model has the switch, and `Off` is `"none"`.
    assert!(
        profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "boolean")
            .thinking
            .has_off_switch()
    );
    let (body, written) = write(BackendProtocol::OpenAi, "boolean", &off, chat()).expect("none");
    assert_eq!(body["reasoning_effort"], "none");
    assert!(!written.is_empty());
    // Nothing to write for a cap, or for a level (levels go out through
    // `effort_for_wire`).
    for reasoning in [Reasoning::capped(512), Reasoning::Effort("high".into())] {
        assert!(write(BackendProtocol::OpenAi, "boolean", &reasoning, chat()).is_none());
    }
    // A model that lists the `thinking` capability and no `thinking`
    // object has the switch too (Ollama's route maps `"none"` to
    // `think: false` for every model): `Off` is `"none"`, a level is not
    // written by `Off`, and over Messages nothing is claimed.
    let capable = profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "capable");
    assert!(capable.thinking.has_off_switch());
    assert_eq!(capable.thinking.token_limit, model::Fact::Unknown);
    let (body, written) = write(BackendProtocol::OpenAi, "capable", &off, chat()).expect("none");
    assert_eq!(body["reasoning_effort"], "none");
    assert!(!written.is_empty());
    for reasoning in [Reasoning::capped(512), Reasoning::Effort("high".into())] {
        assert!(write(BackendProtocol::OpenAi, "capable", &reasoning, chat()).is_none());
    }
    // A levels model cannot be turned off: no switch, nothing written.
    let levels = profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "levels");
    assert!(!levels.thinking.has_off_switch());
    assert_eq!(levels.thinking.effort, model::Fact::Documented(true));
    assert!(write(BackendProtocol::OpenAi, "levels", &off, chat()).is_none());
    // Thinking is unsupported, or the model unlisted or unread: today's request.
    for model in ["none", "bare", "unread"] {
        assert!(
            write(BackendProtocol::OpenAi, model, &off, chat()).is_none(),
            "{model}"
        );
        assert!(
            !profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, model)
                .thinking
                .has_off_switch(),
            "{model}"
        );
    }
    assert_eq!(
        profile_for(BackendProtocol::OpenAi, endpoint, Engine::Ollama, "bare"),
        profile_on(BackendProtocol::OpenAi, Engine::Ollama)
    );
    // A person's own setting is left as set.
    for own in [
        json!({"reasoning_effort": "low"}),
        json!({"reasoning": {"effort": "low"}}),
        json!({"reasoning": {"enabled": false}}),
    ] {
        let mut body = chat();
        body.as_object_mut()
            .expect("an object")
            .extend(own.as_object().expect("an object").clone());
        for model in ["boolean", "capable"] {
            assert!(
                write(BackendProtocol::OpenAi, model, &off, body.clone()).is_none(),
                "{model} {own}"
            );
        }
    }
    // Over Messages: nothing is written and no switch is claimed, even if
    // a control were kept there.
    remember_ollama(
        BackendProtocol::Anthropic,
        endpoint,
        "boolean",
        &show("api-show-thinking-boolean"),
        Some("0.40.18"),
    );
    remember_ollama(
        BackendProtocol::Anthropic,
        endpoint,
        "capable",
        &show("api-show-thinking-capability-only"),
        Some("0.40.18"),
    );
    for model in ["boolean", "capable"] {
        assert!(write(BackendProtocol::Anthropic, model, &off, chat()).is_none());
        assert!(
            !profile_for(BackendProtocol::Anthropic, endpoint, Engine::Ollama, model)
                .thinking
                .has_off_switch(),
            "{model}"
        );
    }
}

/// A model sees its own list entry and nobody else's: the profile for an
/// Anthropic model carries the control its list published, claimed as a
/// switch only because the adapter writes it, and a model with no entry
/// (or a list not read) is the engine's unknown row.
#[test]
fn a_models_profile_carries_its_own_list_entry() {
    use model::Fact::Documented;
    let endpoint = "http://profile-for.test/messages";
    let control = |off| model::ThinkingControl {
        off: Documented(off),
        token_limit: Documented(off),
        effort: Documented(true),
        toggle: Documented(off),
    };
    crate::engine::listed_thinking::remember(
        BackendProtocol::Anthropic,
        endpoint,
        "takes",
        control(true),
    );
    crate::engine::listed_thinking::remember(
        BackendProtocol::Anthropic,
        endpoint,
        "refuses",
        control(false),
    );
    let profile = |model| {
        profile_for(
            BackendProtocol::Anthropic,
            endpoint,
            Engine::Anthropic,
            model,
        )
    };
    assert!(profile("takes").thinking.has_off_switch());
    assert_eq!(profile("takes").thinking.token_limit, Documented(true));
    assert!(!profile("refuses").thinking.has_off_switch());
    assert_eq!(profile("refuses").thinking.token_limit, Documented(false));
    assert_eq!(
        profile("unlisted"),
        profile_on(BackendProtocol::Anthropic, Engine::Anthropic)
    );
    // Over the other API nothing is written, so nothing is claimed.
    assert!(!profile_for(
        BackendProtocol::OpenAi,
        endpoint,
        Engine::Anthropic,
        "takes"
    )
    .thinking
    .has_off_switch());
    // The list entry is read for the two clouds whose control is per
    // model only.
    crate::engine::listed_thinking::remember(
        BackendProtocol::OpenAi,
        endpoint,
        "takes",
        control(true),
    );
    assert_eq!(
        profile_for(BackendProtocol::OpenAi, endpoint, Engine::OpenAi, "takes"),
        profile_on(BackendProtocol::OpenAi, Engine::OpenAi)
    );
}
