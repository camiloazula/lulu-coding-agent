//! What each engine is told about thinking, and the one retry a rejection earns.

use super::*;

async fn openai_run(
    engine: Option<Engine>,
    responses: Responses,
    reasoning: Option<Reasoning>,
) -> (Vec<Value>, Vec<Result<StreamEvent, ModelError>>) {
    openai_run_with(engine, responses, reasoning, serde_json::Map::new()).await
}

async fn anthropic_run(
    engine: Option<Engine>,
    responses: Responses,
    reasoning: Option<Reasoning>,
) -> (Vec<Value>, Vec<Result<StreamEvent, ModelError>>) {
    let (root, seen) = crate::http::serve_scripted(responses).await;
    let base_url = unique(&root);
    if let Some(engine) = engine {
        crate::engine::remember_engine(BackendProtocol::Anthropic, &base_url, engine);
    }
    let model = AnthropicProvider::with_base_url(&base_url, "k").model("m");
    let events: Vec<_> = model.stream(request(reasoning)).collect().await;
    (bodies_seen(seen), events)
}

/// oMLX, Chat Completions (measured 2026-10-05): off is the template flag
/// alone, with no effort hint and no top-level `enable_thinking`.
#[tokio::test]
async fn omlx_chat_completions_is_told_thinking_is_off_with_the_template_flag() {
    let (bodies, events) = openai_run(Some(Engine::Omlx), ok_openai(), Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(
        bodies[0]["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
    assert!(bodies[0].get("enable_thinking").is_none());
    assert!(bodies[0].get("reasoning_effort").is_none());
    assert!(events.iter().all(Result::is_ok), "{events:?}");
}

/// oMLX, Chat Completions (measured 2026-10-10, #375): a cap is
/// `thinking_budget: n` with thinking left on, a person's own
/// `thinking_budget` is kept, and a server that refuses the field gets the
/// request once more without it.
#[tokio::test]
async fn omlx_chat_completions_is_told_how_much_thinking_it_may_use() {
    let (bodies, events) = openai_run(
        Some(Engine::Omlx),
        ok_openai(),
        Some(Reasoning::capped(256)),
    )
    .await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["thinking_budget"], json!(256));
    assert!(bodies[0].get("chat_template_kwargs").is_none());
    assert!(events.iter().all(Result::is_ok), "{events:?}");

    let (bodies, _) = openai_run_with(
        Some(Engine::Omlx),
        ok_openai(),
        Some(Reasoning::capped(256)),
        extra(json!({"thinking_budget": 99})),
    )
    .await;
    assert_eq!(bodies[0]["thinking_budget"], json!(99));

    let rejection = (
        422,
        "application/json",
        json!({"detail": "Extra inputs are not permitted: thinking_budget"}).to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_openai());
    let (bodies, events) =
        openai_run(Some(Engine::Omlx), responses, Some(Reasoning::capped(256))).await;
    assert_eq!(bodies.len(), 2, "one retry");
    assert_eq!(bodies[0]["thinking_budget"], json!(256));
    assert_eq!(bodies[1], openai_run(None, ok_openai(), None).await.0[0]);
    assert!(events.iter().all(Result::is_ok), "{events:?}");
}

/// oMLX ignores the effort hint (measured), so an effort level is not sent
/// (#356), on either API, and no template flag is written; a person's own
/// `reasoning_effort` in `extra_body` is still theirs.
#[tokio::test]
async fn omlx_is_sent_no_effort_level() {
    let (bodies, _) = openai_run(
        Some(Engine::Omlx),
        ok_openai(),
        Some(Reasoning::Effort("high".into())),
    )
    .await;
    assert!(bodies[0].get("reasoning_effort").is_none(), "{}", bodies[0]);
    assert!(bodies[0].get("chat_template_kwargs").is_none());
    let (bodies, _) = anthropic_run(
        Some(Engine::Omlx),
        ok_anthropic(),
        Some(Reasoning::Effort("high".into())),
    )
    .await;
    assert!(bodies[0].get("output_config").is_none(), "{}", bodies[0]);
    assert!(bodies[0].get("thinking").is_none(), "{}", bodies[0]);
    // An engine that reads the hint but whose levels lulu does not know is
    // sent none either (#356): only a level it can back goes out.
    let (bodies, _) = openai_run(
        Some(Engine::LlamaCpp),
        ok_openai(),
        Some(Reasoning::Effort("high".into())),
    )
    .await;
    assert!(bodies[0].get("reasoning_effort").is_none(), "{}", bodies[0]);
}

/// oMLX, Messages: `thinking: {type: disabled}` and `{type: enabled,
/// budget_tokens}`.
#[tokio::test]
async fn omlx_messages_is_told_thinking_is_off_and_how_much_it_may_use() {
    let (bodies, _) = anthropic_run(Some(Engine::Omlx), ok_anthropic(), Some(Reasoning::Off)).await;
    assert_eq!(bodies[0]["thinking"], json!({"type": "disabled"}));
    assert!(bodies[0].get("output_config").is_none());
    let (bodies, _) = anthropic_run(
        Some(Engine::Omlx),
        ok_anthropic(),
        Some(Reasoning::capped(1_024)),
    )
    .await;
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 1_024})
    );
}

/// An engine with no recorded fact, or no engine known, sends today's
/// request for every instruction.
#[tokio::test]
async fn an_engine_with_no_recorded_fact_sends_todays_request() {
    // Every engine whose spec records no control a profile can hold: Ollama,
    // LM Studio and the three clouds among them.
    for engine in [
        None,
        Some(Engine::Generic),
        Some(Engine::Ollama),
        Some(Engine::LmStudio),
        Some(Engine::Anthropic),
        Some(Engine::OpenAi),
        Some(Engine::OpenRouter),
    ] {
        // The engine's own request with no instruction (OpenRouter's carries
        // its compression opt-out, say): an instruction changes nothing in it.
        let (baseline_openai, _) = openai_run(engine, ok_openai(), None).await;
        let (baseline_anthropic, _) = anthropic_run(engine, ok_anthropic(), None).await;
        for reasoning in [Reasoning::Off, Reasoning::capped(64)] {
            let (bodies, _) = openai_run(engine, ok_openai(), Some(reasoning.clone())).await;
            assert_eq!(bodies, baseline_openai, "{engine:?} {reasoning:?}");
            let (bodies, _) = anthropic_run(engine, ok_anthropic(), Some(reasoning.clone())).await;
            assert_eq!(bodies, baseline_anthropic, "{engine:?} {reasoning:?}");
        }
    }
}

/// Fail soft: an engine that answers 422 naming the field gets the request
/// once more without it, and the turn goes on.
#[tokio::test]
async fn a_rejected_thinking_field_is_retried_once_without_it() {
    let rejection = (
        422,
        "application/json",
        json!({"detail": "conflicting enable_thinking values"}).to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_openai());
    let (bodies, events) = openai_run(Some(Engine::Omlx), responses, Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 2, "one retry");
    assert!(bodies[0].get("chat_template_kwargs").is_some());
    assert!(
        bodies[1].get("chat_template_kwargs").is_none(),
        "the retry carries today's request: {}",
        bodies[1]
    );
    assert!(events.iter().all(Result::is_ok), "{events:?}");

    let rejection = (
        400,
        "application/json",
        json!({"error": {"message": "thinking: Extra inputs are not permitted"}}).to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_anthropic());
    let (bodies, events) = anthropic_run(Some(Engine::Omlx), responses, Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].get("thinking").is_some());
    assert!(bodies[1].get("thinking").is_none());
    assert!(events.iter().all(Result::is_ok), "{events:?}");
}

/// `mlx_lm` (measured, #226): thinking off is the template flag on Chat
/// Completions, joining a person's own kwargs; Messages is today's request.
#[tokio::test]
async fn mlx_lm_is_told_thinking_is_off_with_the_template_flag() {
    let (baseline_anthropic, _) = anthropic_run(None, ok_anthropic(), None).await;
    for engine in [Engine::MlxLm] {
        let (bodies, events) = openai_run(Some(engine), ok_openai(), Some(Reasoning::Off)).await;
        assert_eq!(bodies.len(), 1, "{engine}");
        assert_eq!(
            bodies[0]["chat_template_kwargs"],
            json!({"enable_thinking": false}),
            "{engine}"
        );
        assert!(events.iter().all(Result::is_ok), "{events:?}");

        let (bodies, _) = openai_run_with(
            Some(engine),
            ok_openai(),
            Some(Reasoning::Off),
            extra(json!({"chat_template_kwargs": {"preserve_thinking": true}})),
        )
        .await;
        assert_eq!(
            bodies[0]["chat_template_kwargs"],
            json!({"preserve_thinking": true, "enable_thinking": false}),
            "{engine}"
        );

        let (bodies, _) = anthropic_run(Some(engine), ok_anthropic(), Some(Reasoning::Off)).await;
        assert_eq!(bodies, baseline_anthropic, "{engine}");
    }
}

/// llama.cpp (measured, #221): Chat Completions is told thinking is off with
/// `reasoning_effort: "none"` and a reasoning budget of 0, and how much it may
/// use with that budget; Messages with `thinking: {type: enabled,
/// budget_tokens}`, 0 for off. The bodies are the ones the live probes sent
/// (`fixtures/engines/llamacpp/*-thinking-*.request.json`, a model and a prompt
/// aside). A person's own `reasoning_effort` is left as they set it.
#[tokio::test]
async fn llamacpp_is_told_thinking_is_off_and_how_much_it_may_use() {
    let engine = Engine::LlamaCpp;
    let (bodies, events) = openai_run(Some(engine), ok_openai(), Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["reasoning_effort"], json!("none"));
    assert_eq!(bodies[0]["thinking_budget_tokens"], json!(0));
    assert!(bodies[0].get("chat_template_kwargs").is_none());
    assert!(events.iter().all(Result::is_ok), "{events:?}");

    let (bodies, _) = openai_run(Some(engine), ok_openai(), Some(Reasoning::capped(256))).await;
    assert_eq!(bodies[0]["thinking_budget_tokens"], json!(256));
    assert!(bodies[0].get("reasoning_effort").is_none());

    let (bodies, _) = openai_run_with(
        Some(engine),
        ok_openai(),
        Some(Reasoning::Off),
        extra(json!({"reasoning_effort": "low"})),
    )
    .await;
    assert_eq!(bodies[0]["reasoning_effort"], json!("low"));
    assert!(bodies[0].get("thinking_budget_tokens").is_none());

    let (bodies, events) = anthropic_run(Some(engine), ok_anthropic(), Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 0})
    );
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    let (bodies, _) =
        anthropic_run(Some(engine), ok_anthropic(), Some(Reasoning::capped(256))).await;
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 256})
    );

    // The recorded request bodies carry the same fields.
    let fixture = |name: &str| -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/llamacpp")
            .join(name);
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    };
    let off = fixture("chat-thinking-off.request.json");
    assert_eq!(off["reasoning_effort"], json!("none"));
    assert_eq!(off["thinking_budget_tokens"], json!(0));
    assert_eq!(
        fixture("messages-thinking-off.request.json")["thinking"],
        json!({"type": "enabled", "budget_tokens": 0})
    );
    assert_eq!(
        fixture("chat-thinking-budget-256.request.json")["thinking_budget_tokens"],
        json!(256)
    );
    assert_eq!(
        fixture("messages-thinking-budget-256.request.json")["thinking"],
        json!({"type": "enabled", "budget_tokens": 256})
    );
}

/// `SGLang` (documented): thinking off is `reasoning_effort: "none"` on Chat
/// Completions, today's request on Messages, and a person's own
/// `reasoning_effort` is left as they set it.
#[tokio::test]
async fn sglang_is_told_thinking_is_off_with_reasoning_effort_none() {
    let (baseline_anthropic, _) = anthropic_run(None, ok_anthropic(), None).await;
    for engine in [Engine::Sglang] {
        let (bodies, events) = openai_run(Some(engine), ok_openai(), Some(Reasoning::Off)).await;
        assert_eq!(bodies.len(), 1, "{engine}");
        assert_eq!(bodies[0]["reasoning_effort"], json!("none"), "{engine}");
        assert!(bodies[0].get("chat_template_kwargs").is_none(), "{engine}");
        assert!(events.iter().all(Result::is_ok), "{events:?}");

        let (bodies, _) = openai_run_with(
            Some(engine),
            ok_openai(),
            Some(Reasoning::Off),
            extra(json!({"reasoning_effort": "low"})),
        )
        .await;
        assert_eq!(bodies[0]["reasoning_effort"], json!("low"), "{engine}");

        let (bodies, _) = anthropic_run(Some(engine), ok_anthropic(), Some(Reasoning::Off)).await;
        assert_eq!(bodies, baseline_anthropic, "{engine}");
    }
}

/// vLLM (measured 2026-10-08): thinking off is `reasoning_effort: "none"` on
/// Chat Completions and `thinking: {type: disabled}` on Messages; a cap is
/// `thinking_token_budget` on Chat Completions, left to the client-side
/// cut-off on Messages while `max_tokens` is too small for a budget (vLLM
/// takes 1,024 up, below `max_tokens`). A person's own setting is kept; an effort
/// level is sent only for levels lulu can back, and it has none for vLLM.
#[tokio::test]
async fn vllm_is_told_thinking_is_off_and_how_much_it_may_use() {
    let (bodies, events) = openai_run(Some(Engine::Vllm), ok_openai(), Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["reasoning_effort"], json!("none"));
    assert!(bodies[0].get("chat_template_kwargs").is_none());
    assert!(events.iter().all(Result::is_ok), "{events:?}");

    let (bodies, _) = openai_run(
        Some(Engine::Vllm),
        ok_openai(),
        Some(Reasoning::capped(512)),
    )
    .await;
    assert_eq!(bodies[0]["thinking_token_budget"], json!(512));
    assert!(bodies[0].get("reasoning_effort").is_none());

    let (bodies, _) = openai_run(
        Some(Engine::Vllm),
        ok_openai(),
        Some(Reasoning::Effort("low".into())),
    )
    .await;
    // vLLM reads the hint, but its levels differ by model (a template takes
    // some), and lulu has none recorded or declared: it sends none (#356).
    assert!(bodies[0].get("reasoning_effort").is_none(), "{}", bodies[0]);
    assert!(bodies[0].get("thinking_token_budget").is_none());

    for (own, instruction, key, value) in [
        (
            json!({"reasoning_effort": "low"}),
            Reasoning::Off,
            "reasoning_effort",
            json!("low"),
        ),
        (
            json!({"thinking_token_budget": 99}),
            Reasoning::capped(512),
            "thinking_token_budget",
            json!(99),
        ),
    ] {
        let (bodies, _) = openai_run_with(
            Some(Engine::Vllm),
            ok_openai(),
            Some(instruction),
            extra(own),
        )
        .await;
        assert_eq!(bodies[0][key], value);
    }

    let (bodies, _) = anthropic_run(Some(Engine::Vllm), ok_anthropic(), Some(Reasoning::Off)).await;
    assert_eq!(bodies[0]["thinking"], json!({"type": "disabled"}));
    let (bodies, _) = anthropic_run(
        Some(Engine::Vllm),
        ok_anthropic(),
        Some(Reasoning::capped(1_024)),
    )
    .await;
    assert!(
        bodies[0].get("thinking").is_none(),
        "a budget at or above max_tokens (256) is a 400: {}",
        bodies[0]
    );
}

/// vLLM's fail-soft retry: a server launched without `--reasoning-parser`
/// refuses `thinking_token_budget` by name (the wording is vLLM's source,
/// `v1/engine/input_processor.py`; that launch was not measured), and the
/// request goes once more without it.
#[tokio::test]
async fn vllm_without_a_reasoning_parser_is_retried_without_the_cap() {
    let rejection = (
        400,
        "application/json",
        json!({"error": {"message": "thinking_token_budget is set but reasoning_config is not enabled. Please set --reasoning-parser and/or --reasoning-config to use thinking_token_budget.", "type": "BadRequestError", "param": null, "code": 400}}).to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_openai());
    let (bodies, events) =
        openai_run(Some(Engine::Vllm), responses, Some(Reasoning::capped(512))).await;
    assert_eq!(bodies.len(), 2, "one retry");
    assert_eq!(bodies[0]["thinking_token_budget"], json!(512));
    assert_eq!(bodies[1], openai_run(None, ok_openai(), None).await.0[0]);
    assert!(events.iter().all(Result::is_ok), "{events:?}");
}

/// The fail-soft retry works the same for each documented row: a 400 that
/// names the field the adapter wrote sends the request once more without it.
/// The error bodies are made up to name the field (no engine's real wording is
/// recorded here), so this tests the mechanism, not any
/// engine's message. (`mlx_lm` answers a bad parameter with a 404 or a closed
/// socket, which is not retried; it reads the kwargs it is sent.)
#[tokio::test]
async fn a_rejected_documented_thinking_field_is_retried_once_without_it() {
    let cases = [
        (Engine::LlamaCpp, "invalid thinking_budget_tokens value"),
        (Engine::MlxLm, "unexpected field chat_template_kwargs"),
        (Engine::Sglang, "invalid reasoning_effort value"),
    ];
    for (engine, message) in cases {
        let rejection = (
            400,
            "application/json",
            json!({"error": {"message": message}}).to_string(),
        );
        let mut responses = vec![rejection];
        responses.extend(ok_openai());
        let (bodies, events) = openai_run(Some(engine), responses, Some(Reasoning::Off)).await;
        assert_eq!(bodies.len(), 2, "{engine}: one retry");
        assert_eq!(
            bodies[1],
            openai_run(None, ok_openai(), None).await.0[0],
            "{engine}"
        );
        assert!(events.iter().all(Result::is_ok), "{engine}: {events:?}");
    }
}

/// Ollama, Chat Completions: a model whose `/api/show` lists `false` beside
/// another value is sent `reasoning_effort: "none"` for `Off`; one that lists
/// levels is sent its nearest level for an effort and nothing for `Off`
/// (gpt-oss cannot be disabled); and an Ollama that answers 400 naming
/// `reasoning_effort` gets the request once more without it.
#[tokio::test]
async fn ollama_is_sent_what_the_models_show_says_it_takes() {
    let show = |name: &str| -> Value {
        serde_json::from_str(&crate::engine::tier1_tests::fixture(&format!(
            "ollama/{name}.json"
        )))
        .expect("a recorded /api/show body")
    };
    let run = |name: &'static str, reasoning: Reasoning, mut responses: Responses| async move {
        let (root, seen) = crate::http::serve_scripted({
            responses.extend(ok_openai());
            responses
        })
        .await;
        let base_url = unique(&root);
        crate::engine::remember_engine(BackendProtocol::OpenAi, &base_url, Engine::Ollama);
        super::super::listed_thinking::remember_ollama(
            BackendProtocol::OpenAi,
            &base_url,
            "m",
            &show(name),
            Some("0.40.18"),
        );
        super::super::effort_levels::remember_ollama(
            BackendProtocol::OpenAi,
            &base_url,
            "m",
            &show(name),
        );
        // The person declares levels: a model whose `/api/show` says it takes
        // none (boolean-only) overrides them.
        let events: Vec<_> = OpenAIProvider::with_base_url(&base_url, "k")
            .model("m")
            .with_declared_effort_levels(vec!["low".to_string(), "high".to_string()])
            .stream(request(Some(reasoning)))
            .collect()
            .await;
        assert!(events.iter().all(Result::is_ok), "{events:?}");
        bodies_seen(seen)
    };
    let (baseline, _) = openai_run(Some(Engine::Ollama), ok_openai(), None).await;

    let bodies = run("api-show-thinking-boolean", Reasoning::Off, Vec::new()).await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["reasoning_effort"], "none");

    // A level on a boolean model has nothing to say; on a levels model it is
    // the level.
    let bodies = run(
        "api-show-thinking-boolean",
        Reasoning::Effort("high".into()),
        Vec::new(),
    )
    .await;
    assert_eq!(bodies, baseline);
    let bodies = run(
        "api-show-thinking-levels",
        Reasoning::Effort("high".into()),
        Vec::new(),
    )
    .await;
    assert_eq!(bodies[0]["reasoning_effort"], "high");
    let bodies = run(
        "api-show-thinking-levels",
        Reasoning::Effort("xhigh".into()),
        Vec::new(),
    )
    .await;
    assert_eq!(
        bodies[0]["reasoning_effort"], "high",
        "the nearest it takes"
    );
    let bodies = run("api-show-thinking-levels", Reasoning::Off, Vec::new()).await;
    assert_eq!(bodies, baseline, "gpt-oss cannot be switched off");
    let bodies = run("api-show", Reasoning::Off, Vec::new()).await;
    assert_eq!(bodies, baseline, "no metadata is today's request");
    // The `thinking` capability with no `thinking` object: the off switch,
    // and no level of its own (the declared `low` and `high` still apply).
    let bodies = run(
        "api-show-thinking-capability-only",
        Reasoning::Off,
        Vec::new(),
    )
    .await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["reasoning_effort"], "none");
    let bodies = run(
        "api-show-thinking-capability-only",
        Reasoning::Effort("high".into()),
        Vec::new(),
    )
    .await;
    assert_eq!(bodies[0]["reasoning_effort"], "high");

    let rejection = (
        400,
        "application/json",
        json!({"error": {"message": "invalid reasoning_effort value"}}).to_string(),
    );
    let bodies = run("api-show-thinking-boolean", Reasoning::Off, vec![rejection]).await;
    assert_eq!(bodies.len(), 2, "one retry");
    assert_eq!(bodies[0]["reasoning_effort"], "none");
    assert_eq!(bodies[1], baseline[0], "the retry is today's request");
}

/// Splash, Messages: a request that thinks with no cap to write (here a level
/// alone, as when the plan's allowance is 0) is sent `thinking: {type:
/// adaptive}`, since an omitted `thinking` is off there; and should a server
/// refuse the field, the request is sent once more as it was before the
/// adapter touched it, so the turn still goes through.
#[tokio::test]
async fn splash_over_messages_is_sent_adaptive_thinking_and_retried_without_it() {
    let reasoning = Some(Reasoning::Effort("high".into()));
    let (bodies, events) =
        anthropic_run(Some(Engine::Splash), ok_anthropic(), reasoning.clone()).await;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["thinking"], json!({"type": "adaptive"}));
    assert_eq!(bodies[0]["max_tokens"], 256);
    assert!(events.iter().all(Result::is_ok), "{events:?}");

    let rejection = (
        400,
        "application/json",
        json!({"type": "error", "error": {"type": "invalid_request_error",
            "message": "thinking.type must be enabled or disabled"}})
        .to_string(),
    );
    let mut responses = vec![rejection];
    responses.extend(ok_anthropic());
    let (bodies, events) = anthropic_run(Some(Engine::Splash), responses, reasoning).await;
    assert_eq!(bodies.len(), 2, "one retry");
    assert!(bodies[1].get("thinking").is_none(), "{}", bodies[1]);
    assert_eq!(bodies[1]["max_tokens"], 256);
    assert!(events.iter().all(Result::is_ok), "{events:?}");
}

/// Any other 400 is the turn's error, not a reason to resend.
#[tokio::test]
async fn another_rejection_is_not_retried() {
    let other = vec![(
        400,
        "application/json",
        json!({"error": {"message": "max_tokens is too large"}}).to_string(),
    )];
    let (bodies, events) = openai_run(Some(Engine::Omlx), other, Some(Reasoning::Off)).await;
    assert_eq!(bodies.len(), 1);
    assert!(
        matches!(events.last(), Some(Err(ModelError::InvalidRequest { .. }))),
        "{events:?}"
    );
}
