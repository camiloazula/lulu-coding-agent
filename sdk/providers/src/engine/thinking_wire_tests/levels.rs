//! A person's own fields beside the thinking flag, and the effort level beside the cap.

use super::*;

/// A person's own `chat_template_kwargs` keep their keys: the flag joins them.
#[tokio::test]
async fn the_template_flag_joins_a_persons_own_chat_template_kwargs() {
    let (bodies, _) = openai_run_with(
        Some(Engine::Omlx),
        ok_openai(),
        Some(Reasoning::Off),
        extra(json!({"chat_template_kwargs": {"preserve_thinking": true}})),
    )
    .await;
    assert_eq!(
        bodies[0]["chat_template_kwargs"],
        json!({"preserve_thinking": true, "enable_thinking": false})
    );
}

/// A person who sets the flag themselves, in either form, keeps their value
/// and the adapter writes nothing (no 422 conflict, no second request).
#[tokio::test]
async fn a_persons_own_thinking_flag_is_left_as_they_set_it() {
    for own in [
        json!({"enable_thinking": true}),
        json!({"chat_template_kwargs": {"enable_thinking": true}}),
    ] {
        let (bodies, _) = openai_run_with(
            Some(Engine::Omlx),
            ok_openai(),
            Some(Reasoning::Off),
            extra(own.clone()),
        )
        .await;
        assert_eq!(bodies.len(), 1, "{own}");
        for (key, value) in own.as_object().unwrap() {
            assert_eq!(bodies[0][key], *value, "{own}");
        }
        assert!(
            bodies[0]["chat_template_kwargs"]["enable_thinking"] != json!(false),
            "{own}"
        );
    }
}

/// The retry carries a person's `extra_body` too, and the log says one line,
/// naming the protocol and endpoint.
#[tokio::test]
async fn the_retry_keeps_a_persons_extra_fields_and_logs_one_line() {
    let (log, _guard) = crate::test_log::Captured::install();
    let mut responses = vec![(
        422,
        "application/json",
        json!({"detail": "enable_thinking not permitted"}).to_string(),
    )];
    responses.extend(ok_openai());
    let (bodies, _) = openai_run_with(
        Some(Engine::Omlx),
        responses,
        Some(Reasoning::Off),
        extra(json!({"top_k": 20})),
    )
    .await;
    assert_eq!(bodies.len(), 2);
    for body in &bodies {
        assert_eq!(body["top_k"], 20, "{body}");
    }
    let warnings = log.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0]["message"].contains("thinking"), "{warnings:?}");
    assert_eq!(warnings[0]["protocol"], BackendProtocol::OpenAi.to_string());
    assert!(
        warnings[0]["endpoint"].contains("/thinking-"),
        "{warnings:?}"
    );
}

/// #356: a model whose list published its effort levels is sent the nearest
/// one it takes, and none when it takes none; a model not listed (and nothing
/// declared) is sent none. On both APIs.
#[tokio::test]
async fn a_listed_model_is_sent_the_nearest_level_it_takes() {
    use crate::engine::effort_levels::remember;
    for protocol in [BackendProtocol::Anthropic, BackendProtocol::OpenAi] {
        let field = |body: &Value| match protocol {
            BackendProtocol::Anthropic => body["output_config"]["effort"].clone(),
            BackendProtocol::OpenAi => body["reasoning_effort"].clone(),
        };
        let run = |listed: Option<Vec<&'static str>>| async move {
            let (root, seen) = match protocol {
                BackendProtocol::Anthropic => crate::http::serve_scripted(ok_anthropic()).await,
                BackendProtocol::OpenAi => crate::http::serve_scripted(ok_openai()).await,
            };
            let base_url = unique(&root);
            if let Some(levels) = listed {
                remember(protocol, &base_url, "m", levels);
            }
            let events: Vec<_> = match protocol {
                BackendProtocol::Anthropic => {
                    AnthropicProvider::with_base_url(&base_url, "k")
                        .model("m")
                        .stream(request(Some(Reasoning::Effort("high".into()))))
                        .collect()
                        .await
                }
                BackendProtocol::OpenAi => {
                    OpenAIProvider::with_base_url(&base_url, "k")
                        .model("m")
                        .stream(request(Some(Reasoning::Effort("high".into()))))
                        .collect()
                        .await
                }
            };
            assert!(events.iter().all(Result::is_ok), "{events:?}");
            bodies_seen(seen)
        };
        let unlisted = run(None).await;
        assert!(
            field(&unlisted[0]).is_null(),
            "{protocol:?}: a model nobody lists levels for is sent none: {}",
            unlisted[0]
        );
        let partial = run(Some(vec!["low", "medium"])).await;
        assert_eq!(field(&partial[0]), "medium", "{protocol:?}");
        let exact = run(Some(vec!["low", "high"])).await;
        assert_eq!(field(&exact[0]), "high", "{protocol:?}");
        let none = run(Some(Vec::new())).await;
        assert!(field(&none[0]).is_null(), "{protocol:?}: {}", none[0]);
    }
}

/// The body a provider on `engine`, with `low` and `high` declared, sends for
/// `reasoning` over `protocol`, with `max_tokens` of 4,096 (room for vLLM's
/// Messages budget, which takes 1,024 up).
async fn declared_body(engine: Engine, protocol: BackendProtocol, reasoning: Reasoning) -> Value {
    let (root, seen) = match protocol {
        BackendProtocol::Anthropic => crate::http::serve_scripted(ok_anthropic()).await,
        BackendProtocol::OpenAi => crate::http::serve_scripted(ok_openai()).await,
    };
    let base_url = unique(&root);
    crate::engine::remember_engine(protocol, &base_url, engine);
    let declared = vec!["low".to_string(), "high".to_string()];
    let request = CompletionRequest {
        max_tokens: Some(4_096),
        ..request(Some(reasoning))
    };
    let events: Vec<_> = match protocol {
        BackendProtocol::Anthropic => {
            AnthropicProvider::with_base_url(&base_url, "k")
                .model("m")
                .with_declared_effort_levels(declared)
                .stream(request)
                .collect()
                .await
        }
        BackendProtocol::OpenAi => {
            OpenAIProvider::with_base_url(&base_url, "k")
                .model("m")
                .with_declared_effort_levels(declared)
                .stream(request)
                .collect()
                .await
        }
    };
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    let mut bodies = bodies_seen(seen);
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    bodies.remove(0)
}

/// vLLM and llama.cpp honour an effort level and a thinking budget as two
/// fields (measured, #223 and #221: gpt-oss over llama.cpp thinks about 74
/// tokens at `low` and 1,507 at `high`), so a cap that carries the person's
/// level sends both, on both APIs, except llama.cpp over Messages, whose
/// converter drops the level: the budget goes alone there. A cap too small
/// for the engine's budget still sends the level.
#[tokio::test]
async fn the_level_goes_beside_the_cap_where_the_engine_honours_both() {
    let capped = |tokens| Reasoning::Capped {
        tokens,
        effort: Some("high".into()),
    };
    for (engine, budget) in [
        (Engine::LlamaCpp, "thinking_budget_tokens"),
        (Engine::Vllm, "thinking_token_budget"),
    ] {
        let chat = declared_body(engine, BackendProtocol::OpenAi, capped(2_048)).await;
        assert_eq!(chat["reasoning_effort"], "high", "{engine}: {chat}");
        assert_eq!(chat[budget], 2_048, "{engine}: {chat}");
        let messages = declared_body(engine, BackendProtocol::Anthropic, capped(2_048)).await;
        let level = match engine {
            Engine::LlamaCpp => Value::Null,
            _ => json!({"effort": "high"}),
        };
        assert_eq!(messages["output_config"], level, "{engine}: {messages}");
        assert_eq!(
            messages["thinking"],
            json!({"type": "enabled", "budget_tokens": 2_048}),
            "{engine}: {messages}"
        );
    }
    // Under llama.cpp's smallest budget the cap is left out and the level is
    // not.
    let small = declared_body(Engine::LlamaCpp, BackendProtocol::OpenAi, capped(100)).await;
    assert_eq!(small["reasoning_effort"], "high", "{small}");
    assert!(small.get("thinking_budget_tokens").is_none(), "{small}");
}

/// oMLX and `mlx_lm` ignore the hint (measured): a cap that carries a level
/// sends the very body a cap without one does, on both APIs, a declared
/// level or not.
#[tokio::test]
async fn an_engine_that_ignores_the_level_gets_the_cap_alone() {
    for engine in [Engine::Omlx, Engine::MlxLm] {
        for protocol in [BackendProtocol::OpenAi, BackendProtocol::Anthropic] {
            let with_level = declared_body(
                engine,
                protocol,
                Reasoning::Capped {
                    tokens: 2_048,
                    effort: Some("high".into()),
                },
            )
            .await;
            let without = declared_body(engine, protocol, Reasoning::capped(2_048)).await;
            assert_eq!(with_level, without, "{engine} over {protocol:?}");
            assert!(with_level.get("reasoning_effort").is_none(), "{with_level}");
            assert!(with_level.get("output_config").is_none(), "{with_level}");
        }
    }
}

/// The fail-soft retry with a level beside the cap: vLLM without a reasoning
/// parser refuses the budget by name, and the request goes once more with
/// the person's level and no budget, the body an effort level alone sends.
#[tokio::test]
async fn the_retry_keeps_the_level_and_drops_the_cap() {
    let rejection = (
        400,
        "application/json",
        json!({"error": {"message": "thinking_token_budget is set but reasoning_config is not enabled.", "type": "BadRequestError", "code": 400}}).to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_openai());
    let (root, seen) = crate::http::serve_scripted(responses).await;
    let base_url = unique(&root);
    crate::engine::remember_engine(BackendProtocol::OpenAi, &base_url, Engine::Vllm);
    let events: Vec<_> = OpenAIProvider::with_base_url(&base_url, "k")
        .model("m")
        .with_declared_effort_levels(vec!["low".into(), "high".into()])
        .stream(request(Some(Reasoning::Capped {
            tokens: 512,
            effort: Some("high".into()),
        })))
        .collect()
        .await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    let bodies = bodies_seen(seen);
    assert_eq!(bodies.len(), 2, "one retry");
    assert_eq!(bodies[0]["thinking_token_budget"], 512);
    assert_eq!(bodies[0]["reasoning_effort"], "high");
    assert!(
        bodies[1].get("thinking_token_budget").is_none(),
        "{}",
        bodies[1]
    );
    assert_eq!(bodies[1]["reasoning_effort"], "high");
}
