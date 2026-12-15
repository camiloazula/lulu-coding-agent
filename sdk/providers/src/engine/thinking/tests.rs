//! The thinking adapter's tests: what each engine writes for off, a cap and an effort level.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

mod costs_and_retries;
mod model_lists;

fn chat() -> Value {
    json!({"model": "m", "messages": [], "stream": true})
}

fn write_one(engine: Engine, protocol: BackendProtocol, reasoning: &Reasoning) -> (Written, Value) {
    let mut body = chat();
    let written = write_for(
        engine,
        &engine_profile(engine),
        protocol,
        reasoning,
        &mut body,
    );
    (written, body)
}

/// oMLX, Chat Completions: off is `chat_template_kwargs.enable_thinking:
/// false`, alone, and nothing else (#375: it is kept on every model, a
/// Nemotron draft cannot be cut from a stream safely); an effort level
/// leaves the body as it is.
#[test]
fn omlx_chat_completions_turns_thinking_off_with_the_template_flag() {
    let (written, body) = write_one(Engine::Omlx, BackendProtocol::OpenAi, &Reasoning::Off);
    assert!(!written.is_empty());
    let mut expected = chat();
    expected["chat_template_kwargs"] = json!({"enable_thinking": false});
    assert_eq!(body, expected, "the template flag and nothing else");
    assert!(
        body.get("enable_thinking").is_none(),
        "never both forms: oMLX answers 422"
    );
    assert!(body.get("thinking_budget").is_none());
    let (written, body) = write_one(
        Engine::Omlx,
        BackendProtocol::OpenAi,
        &Reasoning::Effort("high".into()),
    );
    assert!(written.is_empty());
    assert_eq!(body, chat());
}

/// oMLX, Chat Completions, measured 2026-10-10 (#375): a cap is
/// `thinking_budget: n` and nothing else (thinking stays on, so no
/// template flag), and the fail-soft retry takes it if a server refuses
/// the field.
#[test]
fn omlx_chat_completions_caps_thinking_with_thinking_budget() {
    let (written, body) = write_one(
        Engine::Omlx,
        BackendProtocol::OpenAi,
        &Reasoning::capped(256),
    );
    assert!(!written.is_empty());
    let mut expected = chat();
    expected["thinking_budget"] = json!(256);
    assert_eq!(body, expected, "the budget and nothing else");
    assert!(body.get("chat_template_kwargs").is_none());
    assert!(written.rejected_by(&ModelError::InvalidRequest {
        status: 422,
        body: "Extra inputs are not permitted: thinking_budget".into(),
    }));
    assert!(!written.rejected_by(&ModelError::InvalidRequest {
        status: 400,
        body: "max_tokens is too large".into(),
    }));
}

/// A person's own `thinking_budget` (an `extra_body` field) is kept: the
/// adapter writes nothing over it, so the request is theirs byte for byte.
#[test]
fn omlx_keeps_a_persons_own_thinking_budget() {
    let mut body = chat();
    body["thinking_budget"] = json!(99);
    let before = body.clone();
    let written = write_for(
        Engine::Omlx,
        &engine_profile(Engine::Omlx),
        BackendProtocol::OpenAi,
        &Reasoning::capped(256),
        &mut body,
    );
    assert!(written.is_empty());
    assert_eq!(body, before);
    assert!(write_reasoning(
        BackendProtocol::OpenAi,
        "http://omlx-own-budget.test/v1",
        "m",
        Some(&Reasoning::capped(256)),
        &before,
    )
    .is_none());
}

/// No budget is written beside a person's own switch-off: on a model whose
/// output parser defines a think-end text, oMLX's budget processor starts
/// in thinking whatever the prompt says and would force the close sequence
/// into the answer. A person's `enable_thinking: true` is no such switch.
#[test]
fn omlx_writes_no_budget_beside_a_persons_own_thinking_off() {
    for own in [
        json!({"enable_thinking": false}),
        json!({"chat_template_kwargs": {"enable_thinking": false}}),
    ] {
        let mut body = chat();
        for (key, value) in own.as_object().unwrap() {
            body[key] = value.clone();
        }
        let before = body.clone();
        let written = write_for(
            Engine::Omlx,
            &engine_profile(Engine::Omlx),
            BackendProtocol::OpenAi,
            &Reasoning::capped(256),
            &mut body,
        );
        assert!(written.is_empty(), "{own}");
        assert_eq!(body, before, "{own}");
    }
    let mut body = chat();
    body["chat_template_kwargs"] = json!({"enable_thinking": true});
    let written = write_for(
        Engine::Omlx,
        &engine_profile(Engine::Omlx),
        BackendProtocol::OpenAi,
        &Reasoning::capped(256),
        &mut body,
    );
    assert!(!written.is_empty());
    assert_eq!(body["thinking_budget"], json!(256));
}

/// A cap is written exactly where the profile claims one: an engine whose
/// cap fact is true writes it on both APIs and any other keeps today's
/// request (`Capped` writes nothing without the fact).
#[test]
fn a_cap_is_written_where_the_profile_claims_it() {
    for engine in Engine::ALL {
        let claimed = engine_profile(engine).thinking.token_limit.value() == Some(true);
        for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
            let mut body = chat();
            body["max_tokens"] = json!(8_192);
            let written = write_for(
                engine,
                &engine_profile(engine),
                protocol,
                &Reasoning::capped(2_048),
                &mut body,
            );
            assert_eq!(claimed, !written.is_empty(), "{engine} over {protocol:?}");
        }
    }
}

/// oMLX, Messages: off is `thinking: {type: disabled}`, a cap is
/// `{type: enabled, budget_tokens}`, an effort level is left alone.
#[test]
fn omlx_messages_turns_thinking_off_and_caps_it() {
    let (_, body) = write_one(Engine::Omlx, BackendProtocol::Anthropic, &Reasoning::Off);
    assert_eq!(body["thinking"], json!({"type": "disabled"}));
    let (_, body) = write_one(
        Engine::Omlx,
        BackendProtocol::Anthropic,
        &Reasoning::capped(2_048),
    );
    assert_eq!(
        body["thinking"],
        json!({"type": "enabled", "budget_tokens": 2_048})
    );
    let (written, body) = write_one(
        Engine::Omlx,
        BackendProtocol::Anthropic,
        &Reasoning::Effort("high".into()),
    );
    assert!(written.is_empty());
    assert_eq!(body, chat());
}

/// `mlx_lm`, Chat Completions (measured, #226): off is the template flag
/// alone, joining a person's own kwargs; an effort level, a cap (no cap is
/// measured) and Messages leave the body as it is.
#[test]
fn mlx_lm_turns_thinking_off_with_the_template_flag() {
    for engine in [Engine::MlxLm] {
        let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::Off);
        assert!(!written.is_empty(), "{engine}");
        assert_eq!(
            body["chat_template_kwargs"],
            json!({"enable_thinking": false}),
            "{engine}"
        );
        assert!(body.get("reasoning_effort").is_none(), "{engine}");
        for (protocol, other) in [
            (BackendProtocol::OpenAi, Reasoning::Effort("high".into())),
            (BackendProtocol::OpenAi, Reasoning::capped(512)),
            (BackendProtocol::Anthropic, Reasoning::Off),
            (BackendProtocol::Anthropic, Reasoning::capped(512)),
        ] {
            let (written, body) = write_one(engine, protocol, &other);
            assert!(written.is_empty(), "{engine} {protocol:?} {other:?}");
            assert_eq!(body, chat(), "{engine} {protocol:?} {other:?}");
        }
    }
}

/// llama.cpp (measured, #221): Chat Completions `Off` is `reasoning_effort:
/// "none"` with a reasoning budget of 0, and a cap is that budget; Messages
/// turns thinking off and caps it through `thinking: {type: enabled,
/// budget_tokens}`, the only form its converter maps. An effort level is
/// left alone, and so is a person's own effort, thinking flag, budget or
/// `thinking`.
#[test]
fn llamacpp_turns_thinking_off_and_caps_it_with_its_budget() {
    let engine = Engine::LlamaCpp;
    let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::Off);
    assert_eq!(
        written.names,
        ["reasoning_effort", "thinking_budget_tokens"]
    );
    assert_eq!(body["reasoning_effort"], json!("none"));
    assert_eq!(body["thinking_budget_tokens"], json!(0));
    assert!(body.get("chat_template_kwargs").is_none());

    let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::capped(256));
    assert_eq!(written.names, ["thinking_budget_tokens"]);
    assert_eq!(body["thinking_budget_tokens"], json!(256));
    assert!(body.get("reasoning_effort").is_none());

    // Under the floor (a small allowance near the window's end), no cap.
    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let (written, body) = write_one(engine, protocol, &Reasoning::capped(255));
        assert!(written.is_empty(), "{protocol:?}");
        assert_eq!(body, chat(), "{protocol:?}");
    }

    let (_, body) = write_one(engine, BackendProtocol::Anthropic, &Reasoning::Off);
    assert_eq!(
        body["thinking"],
        json!({"type": "enabled", "budget_tokens": 0})
    );
    let (_, body) = write_one(engine, BackendProtocol::Anthropic, &Reasoning::capped(256));
    assert_eq!(
        body["thinking"],
        json!({"type": "enabled", "budget_tokens": 256})
    );

    for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
        let (written, body) = write_one(engine, protocol, &Reasoning::Effort("high".into()));
        assert!(written.is_empty(), "{protocol:?}");
        assert_eq!(body, chat(), "{protocol:?}");
    }

    let unchanged = |protocol, reasoning: &Reasoning, own: Value| {
        let mut body = chat();
        for (key, value) in own.as_object().unwrap() {
            body[key] = value.clone();
        }
        let before = body.clone();
        let written = write_for(
            engine,
            &engine_profile(engine),
            protocol,
            reasoning,
            &mut body,
        );
        assert!(written.is_empty(), "{protocol:?} {reasoning:?} {own}");
        assert_eq!(body, before, "{protocol:?} {reasoning:?} {own}");
    };
    for own in [
        json!({"reasoning_effort": "high"}),
        json!({"enable_thinking": true}),
        json!({"chat_template_kwargs": {"enable_thinking": true}}),
        json!({"thinking_budget_tokens": 1000}),
        json!({"reasoning_budget_tokens": 1000}),
    ] {
        unchanged(BackendProtocol::OpenAi, &Reasoning::Off, own);
    }
    for own in [
        json!({"thinking_budget_tokens": 1000}),
        json!({"reasoning_budget_tokens": 1000}),
        json!({"chat_template_kwargs": {"enable_thinking": false}}),
    ] {
        unchanged(BackendProtocol::OpenAi, &Reasoning::capped(256), own);
    }
    for reasoning in [Reasoning::Off, Reasoning::capped(256)] {
        unchanged(
            BackendProtocol::Anthropic,
            &reasoning,
            json!({"thinking": {"type": "enabled", "budget_tokens": 4000}}),
        );
    }
}

/// `SGLang`, Chat Completions (documented): off is
/// `reasoning_effort: "none"`, and only that; a person's own effort or
/// thinking flag is left as they set it; a cap (none documented) and
/// Messages leave the body as it is.
#[test]
fn sglang_turns_thinking_off_with_reasoning_effort_none() {
    for engine in [Engine::Sglang] {
        let (written, body) = write_one(engine, BackendProtocol::OpenAi, &Reasoning::Off);
        assert!(!written.is_empty(), "{engine}");
        assert_eq!(body["reasoning_effort"], json!("none"), "{engine}");
        assert!(body.get("chat_template_kwargs").is_none(), "{engine}");
        for (protocol, other) in [
            (BackendProtocol::OpenAi, Reasoning::Effort("high".into())),
            (BackendProtocol::OpenAi, Reasoning::capped(512)),
            (BackendProtocol::Anthropic, Reasoning::Off),
        ] {
            let (written, body) = write_one(engine, protocol, &other);
            assert!(written.is_empty(), "{engine} {protocol:?} {other:?}");
            assert_eq!(body, chat(), "{engine} {protocol:?} {other:?}");
        }
        for own in [
            json!({"reasoning_effort": "high"}),
            json!({"enable_thinking": true}),
            json!({"chat_template_kwargs": {"enable_thinking": true}}),
        ] {
            let mut body = chat();
            for (key, value) in own.as_object().unwrap() {
                body[key] = value.clone();
            }
            let before = body.clone();
            let written = write_for(
                engine,
                &engine_profile(engine),
                BackendProtocol::OpenAi,
                &Reasoning::Off,
                &mut body,
            );
            assert!(written.is_empty(), "{engine} {own}");
            assert_eq!(body, before, "{engine} {own}");
        }
    }
}

/// vLLM (measured 2026-10-08): Chat Completions turns thinking off with
/// `reasoning_effort: "none"` and caps it with `thinking_token_budget`;
/// Messages takes `thinking` with a budget from 1,024 up and below
/// `max_tokens`. An effort level and a person's own settings are left alone.
#[test]
fn vllm_turns_thinking_off_and_caps_it() {
    let (written, body) = write_one(Engine::Vllm, BackendProtocol::OpenAi, &Reasoning::Off);
    assert!(!written.is_empty());
    assert_eq!(body["reasoning_effort"], json!("none"));
    assert!(body.get("chat_template_kwargs").is_none());

    let (written, body) = write_one(
        Engine::Vllm,
        BackendProtocol::OpenAi,
        &Reasoning::capped(300),
    );
    assert!(!written.is_empty());
    assert_eq!(body["thinking_token_budget"], json!(300));
    assert!(body.get("reasoning_effort").is_none());

    let (_, body) = write_one(Engine::Vllm, BackendProtocol::Anthropic, &Reasoning::Off);
    assert_eq!(body["thinking"], json!({"type": "disabled"}));

    let messages = |reasoning: &Reasoning, max_tokens: Option<u64>| {
        let mut body = chat();
        if let Some(max) = max_tokens {
            body["max_tokens"] = json!(max);
        }
        let written = write_for(
            Engine::Vllm,
            &engine_profile(Engine::Vllm),
            BackendProtocol::Anthropic,
            reasoning,
            &mut body,
        );
        (written, body)
    };
    let (written, body) = messages(&Reasoning::capped(2_048), Some(4_096));
    assert!(!written.is_empty());
    assert_eq!(
        body["thinking"],
        json!({"type": "enabled", "budget_tokens": 2_048})
    );
    assert!(messages(&Reasoning::capped(2_048), None)
        .0
        .rejected_by(&ModelError::InvalidRequest {
            status: 400,
            body: "thinking.budget_tokens must be less than max_tokens".into(),
        }));
    // Under the minimum, or not below `max_tokens`: vLLM answers 400, so
    // nothing is written.
    for (tokens, max) in [
        (512, Some(4_096)),
        (4_096, Some(4_096)),
        (2_048, Some(1_024)),
    ] {
        let (written, body) = messages(&Reasoning::capped(tokens), max);
        assert!(written.is_empty(), "{tokens} {max:?}");
        assert!(body.get("thinking").is_none(), "{tokens} {max:?}");
    }

    let (written, body) = write_one(
        Engine::Vllm,
        BackendProtocol::OpenAi,
        &Reasoning::Effort("low".into()),
    );
    assert!(written.is_empty());
    assert_eq!(body, chat());
}

/// Splash (documented from its source): the same fields as
/// vLLM on both APIs, `Off` and a cap, with Messages' budget from 1,024 up
/// and below `max_tokens`. An effort level is left to the backend.
#[test]
fn splash_writes_the_fields_vllm_takes() {
    let (written, body) = write_one(Engine::Splash, BackendProtocol::OpenAi, &Reasoning::Off);
    assert!(!written.is_empty());
    assert_eq!(body["reasoning_effort"], json!("none"));
    let (written, body) = write_one(
        Engine::Splash,
        BackendProtocol::OpenAi,
        &Reasoning::capped(2_048),
    );
    assert!(!written.is_empty());
    assert_eq!(body["thinking_token_budget"], json!(2_048));
    assert!(body.get("reasoning_effort").is_none());

    let (written, body) = write_one(Engine::Splash, BackendProtocol::Anthropic, &Reasoning::Off);
    assert!(!written.is_empty());
    assert_eq!(body["thinking"], json!({"type": "disabled"}));

    let messages = |tokens: usize, max_tokens: u64| {
        let mut body = chat();
        body["max_tokens"] = json!(max_tokens);
        let written = write_for(
            Engine::Splash,
            &engine_profile(Engine::Splash),
            BackendProtocol::Anthropic,
            &Reasoning::capped(tokens),
            &mut body,
        );
        (written, body)
    };
    let (written, body) = messages(2_048, 4_096);
    assert!(!written.is_empty());
    assert_eq!(
        body["thinking"],
        json!({"type": "enabled", "budget_tokens": 2_048})
    );
    let (written, body) = write_one(
        Engine::Splash,
        BackendProtocol::OpenAi,
        &Reasoning::Effort("low".into()),
    );
    assert!(written.is_empty());
    assert_eq!(body, chat());
}

/// Splash over Messages treats an omitted `thinking` as disabled, so a
/// request that thinks but has no valid cap to write is `thinking:
/// {type: adaptive}` (it then reasons at `output_config.effort`, bounded
/// by `max_tokens`): an allowance of 0 (a level alone), a cap under 1,024,
/// a cap at or over `max_tokens`. A valid cap is `enabled` with its budget
/// and `Off` is `disabled`, as on vLLM.
#[test]
fn splash_over_messages_thinks_adaptively_where_no_cap_can_be_written() {
    let on = |reasoning: &Reasoning, max_tokens: Option<u64>| {
        let mut body = chat();
        if let Some(max) = max_tokens {
            body["max_tokens"] = json!(max);
        }
        body["output_config"] = json!({"effort": "high"});
        let written = write_for(
            Engine::Splash,
            &engine_profile(Engine::Splash),
            BackendProtocol::Anthropic,
            reasoning,
            &mut body,
        );
        (written, body)
    };
    let capped = |tokens: usize| Reasoning::Capped {
        tokens,
        effort: Some("high".into()),
    };

    // No cap: the level alone (the plan's allowance is 0), a cap under
    // the 1,024 minimum, a cap at or over `max_tokens`.
    for (reasoning, max) in [
        (Reasoning::Effort("high".into()), Some(4_096)),
        (Reasoning::Effort("high".into()), None),
        (capped(512), Some(4_096)),
        (capped(1_023), Some(4_096)),
        (capped(4_096), Some(4_096)),
        (capped(2_048), Some(1_024)),
        (Reasoning::capped(0), Some(4_096)),
    ] {
        let (written, body) = on(&reasoning, max);
        assert!(!written.is_empty(), "{reasoning:?} {max:?}");
        assert_eq!(
            body["thinking"],
            json!({"type": "adaptive"}),
            "{reasoning:?} {max:?}"
        );
        assert_eq!(
            body["output_config"],
            json!({"effort": "high"}),
            "the level stays beside it: {reasoning:?} {max:?}"
        );
        assert!(body.get("budget_tokens").is_none());
    }

    // A valid cap is still `enabled` with its budget, at the minimum too.
    for tokens in [1_024, 2_048] {
        let (written, body) = on(&capped(tokens), Some(4_096));
        assert!(!written.is_empty());
        assert_eq!(
            body["thinking"],
            json!({"type": "enabled", "budget_tokens": tokens})
        );
    }

    // Off is disabled, whatever the room.
    let (written, body) = on(&Reasoning::Off, Some(4_096));
    assert!(!written.is_empty());
    assert_eq!(body["thinking"], json!({"type": "disabled"}));

    // A person's own `thinking` is kept, whichever way it goes.
    for reasoning in [Reasoning::Effort("high".into()), capped(512), capped(2_048)] {
        let mut body = chat();
        body["max_tokens"] = json!(4_096);
        body["thinking"] = json!({"type": "enabled", "budget_tokens": 3_000});
        let own = body.clone();
        let written = write_for(
            Engine::Splash,
            &engine_profile(Engine::Splash),
            BackendProtocol::Anthropic,
            &reasoning,
            &mut body,
        );
        assert!(written.is_empty(), "{reasoning:?}");
        assert_eq!(body, own, "{reasoning:?}");
    }

    // The refusal of the field it wrote is told from any other 400, so the
    // fail-soft retry (which sends the body without it) takes it.
    let (written, _) = on(&Reasoning::Effort("high".into()), Some(4_096));
    assert!(written.rejected_by(&ModelError::InvalidRequest {
        status: 400,
        body: "thinking.type must be enabled or disabled".into(),
    }));
    assert!(!written.rejected_by(&ModelError::InvalidRequest {
        status: 400,
        body: "max_tokens is too large".into(),
    }));
}

/// Chat Completions needs no `adaptive`: omitting the fields does not
/// disable reasoning there, so a level alone leaves the body as it is, as
/// on vLLM, and `Off` and a cap are written as vLLM writes them.
#[test]
fn splash_over_chat_completions_is_unchanged() {
    let (written, body) = write_one(
        Engine::Splash,
        BackendProtocol::OpenAi,
        &Reasoning::Effort("high".into()),
    );
    assert!(written.is_empty());
    assert_eq!(body, chat());
    for reasoning in [Reasoning::Off, Reasoning::capped(2_048)] {
        let (splash_written, splash_body) =
            write_one(Engine::Splash, BackendProtocol::OpenAi, &reasoning);
        let (vllm_written, vllm_body) =
            write_one(Engine::Vllm, BackendProtocol::OpenAi, &reasoning);
        assert_eq!(splash_written, vllm_written, "{reasoning:?}");
        assert_eq!(splash_body, vllm_body, "{reasoning:?}");
        assert!(splash_body.get("thinking").is_none(), "{reasoning:?}");
    }
}

/// An engine with no recorded thinking fact keeps today's request, and
/// so does an adapter whose profile holds no fact for the instruction.
#[test]
fn an_engine_with_no_recorded_fact_keeps_todays_request() {
    for engine in Engine::ALL {
        if engine_profile(engine).thinking.has_off_switch() {
            continue;
        }
        for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
            for reasoning in [Reasoning::Off, Reasoning::capped(64)] {
                let (written, body) = write_one(engine, protocol, &reasoning);
                assert!(written.is_empty(), "{engine} {protocol:?} {reasoning:?}");
                assert_eq!(body, chat(), "{engine} {protocol:?} {reasoning:?}");
            }
        }
    }
    // oMLX with the facts removed writes nothing either.
    let mut body = chat();
    let written = write_for(
        Engine::Omlx,
        &EngineProfile::UNKNOWN,
        BackendProtocol::OpenAi,
        &Reasoning::Off,
        &mut body,
    );
    assert!(written.is_empty());
    assert_eq!(body, chat());
}
