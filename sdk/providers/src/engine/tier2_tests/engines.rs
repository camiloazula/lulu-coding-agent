//! Each engine and cloud read end to end against a fake server: models and windows.

use super::*;

#[tokio::test]
async fn vllm() {
    let key = SecretString::from("k");
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("vllm/models.json")),
            ("/tokenize", fixture("vllm/tokenize.json")),
            (
                "/v1/messages/count_tokens",
                fixture("vllm/count-anthropic.json"),
            ),
        ],
        "server: uvicorn\r\n",
    )
    .await;
    let base = format!("{root}/v1");
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Vllm
    );
    let limits = read_engine_limits(
        BackendProtocol::OpenAi,
        &base,
        &key,
        "RedHatAI/Qwen3.8-27B-INT4",
    )
    .await
    .expect("vLLM lists its window");
    assert_eq!(limits.window, Some(engine_window(32_768)));
    // The chat form of `/tokenize`, with the reply's fields left out.
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, &base, &key, &chat_request()).await,
        Some(55)
    );
    let sent = body_sent_to(&requests, "/tokenize");
    assert!(sent.get("messages").is_some(), "{sent}");
    for field in ["stream", "max_tokens", "temperature"] {
        assert!(sent.get(field).is_none(), "{field} sent to a count: {sent}");
    }
    // The Anthropic route counts too.
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &root,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Vllm
    );
    assert!(
        count_request_tokens(BackendProtocol::Anthropic, &root, &key, &chat_request())
            .await
            .is_some()
    );
    assert!(matches!(
        http_error(400, "vllm/error-overflow.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    assert!(matches!(
        http_error(400, "vllm/error-overflow-anthropic.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    // A reply asked for beyond the window is the request's fault, not the
    // conversation's: compacting would not help.
    assert!(matches!(
        http_error(400, "vllm/error-overflow-max-tokens.json"),
        ModelError::InvalidRequest { status: 400, .. }
    ));
    // A prompt that fills the window exactly, with no `max_tokens`, is
    // refused for having no room to reply, not for its size.
    assert!(matches!(
        http_error(400, "vllm/error-no-room.json"),
        ModelError::InvalidRequest { status: 400, .. }
    ));
    // A model's chat template names the effort levels it takes: a level it
    // does not list is the request's fault, not the conversation's.
    for fixture in [
        "vllm/error-effort-unlisted.json",
        "vllm/error-effort-invalid.json",
    ] {
        assert!(matches!(
            http_error(400, fixture),
            ModelError::InvalidRequest { status: 400, .. }
        ));
    }
    // A dead engine and a full queue are plain failures, not memory ones.
    assert!(matches!(
        http_error(500, "vllm/error-oom.json"),
        ModelError::Http { status: 500, .. }
    ));
    assert!(matches!(
        http_error(503, "vllm/error-busy.json"),
        ModelError::Http { status: 503, .. }
    ));
}

/// Splash (documented from its source, `docs/design/engines/splash.md`): its
/// model list names it on both protocols whatever `Server` header it sends,
/// the window is the served id's or the alias's `max_model_len`, each protocol
/// has a count endpoint, and a prompt over the window or the server's memory
/// is a context overflow with no window to learn.
#[tokio::test]
async fn splash() {
    let key = SecretString::from("k");
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("splash/models.json")),
            (
                "/v1/chat/completions/count_tokens",
                fixture("splash/count.json"),
            ),
            (
                "/v1/messages/count_tokens",
                fixture("splash/count-anthropic.json"),
            ),
        ],
        "server: Splash\r\n",
    )
    .await;
    let base = format!("{root}/v1");
    for (protocol, endpoint) in [
        (BackendProtocol::OpenAi, base.as_str()),
        (BackendProtocol::Anthropic, root.as_str()),
    ] {
        assert_eq!(
            ensure_detected(protocol, endpoint, &key, EngineChoice::Auto, false).await,
            Engine::Splash,
            "{protocol:?}"
        );
        for id in ["unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_M", "qwen"] {
            let limits = read_engine_limits(protocol, endpoint, &key, id)
                .await
                .expect("Splash lists its window");
            assert_eq!(limits.window, Some(engine_window(1_048_576)), "{id}");
            // The same reading keeps the model's `reasoning.efforts`, under
            // the protocol the provider speaks.
            assert_eq!(
                crate::engine::listed_effort_levels(protocol, endpoint, id),
                Some(vec!["low", "high", "xhigh"]),
                "{protocol:?} {id}"
            );
            // Splash reads the level over both APIs (beside the thinking cap
            // over Messages), so the list is what the model is offered.
            assert_eq!(
                crate::engine::effort_levels_of(protocol, endpoint, id, Some(Engine::Splash), &[]),
                crate::engine::EffortLevels::Levels(vec!["low", "high", "xhigh"]),
                "{protocol:?} {id}"
            );
        }
    }
    // Chat Completions counts at its own path, Messages at `/v1/messages/count_tokens`,
    // each with the reply's fields left out.
    // The two counts differ by one on the live check ("hello there": 24 over
    // Chat Completions, 25 over Messages).
    for (protocol, endpoint, path, counted) in [
        (
            BackendProtocol::OpenAi,
            base.as_str(),
            "/v1/chat/completions/count_tokens",
            24,
        ),
        (
            BackendProtocol::Anthropic,
            root.as_str(),
            "/v1/messages/count_tokens",
            25,
        ),
    ] {
        assert_eq!(
            count_request_tokens(protocol, endpoint, &key, &chat_request()).await,
            Some(counted),
            "{protocol:?}"
        );
        let sent = body_sent_to(&requests, path);
        assert!(sent.get("messages").is_some(), "{sent}");
        for field in ["stream", "max_tokens", "temperature"] {
            assert!(sent.get(field).is_none(), "{field} sent to a count: {sent}");
        }
    }
    // Over the window and over what memory holds are the same refusal, on both
    // protocols: compact and retry. Neither names a window worth learning:
    // the overflow's second number is one below the window, the capacity's
    // is what memory holds now.
    for fixture in [
        "splash/error-overflow.json",
        "splash/error-overflow-anthropic.json",
        "splash/error-capacity.json",
        "splash/error-capacity-anthropic.json",
    ] {
        assert!(
            matches!(
                http_error(400, fixture),
                ModelError::ContextOverflow { window: None }
            ),
            "{fixture}"
        );
    }
    // A full queue is a plain, retried failure on both protocols (`server_error`
    // over Chat Completions, `overloaded_error` over Messages).
    for fixture in ["splash/error-busy.json", "splash/error-busy-anthropic.json"] {
        assert!(
            matches!(
                http_error(503, fixture),
                ModelError::Http { status: 503, .. }
            ),
            "{fixture}"
        );
    }
}

#[tokio::test]
async fn sglang() {
    let key = SecretString::from("k");
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("sglang/models.json")),
            ("/server_info", fixture("sglang/server-info.json")),
            ("/tokenize", fixture("sglang/tokenize.json")),
        ],
        "server: uvicorn\r\n",
    )
    .await;
    let base = format!("{root}/v1");
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Sglang
    );
    // Live fixtures (#224): the model is served under its launch path.
    let limits = read_engine_limits(
        BackendProtocol::OpenAi,
        &base,
        &key,
        "/Users/camilo/Development/sglang/overlays/ornith35-text",
    )
    .await
    .expect("SGLang lists its window");
    assert_eq!(limits.window, Some(engine_window(32_768)));
    assert_eq!(
        limits.input,
        Some(limit(32_762, LimitSource::Engine)),
        "the scheduler's bound, below the window"
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, &base, &key, &chat_request()).await,
        Some(13),
        "the template's count, not the tokenizer's max_model_len"
    );
    assert!(body_sent_to(&requests, "/tokenize").get("stream").is_none());
    assert!(matches!(
        http_error(400, "sglang/error-overflow.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    assert!(matches!(
        http_error(400, "sglang/error-overflow-prompt.json"),
        ModelError::ContextOverflow {
            window: Some(32_768)
        }
    ));
    assert!(matches!(
        http_error(400, "sglang/error-overflow-anthropic.json"),
        ModelError::ContextOverflow { .. }
    ));
    // The scheduler's bound arrives inside a 200 stream.
    let event = fixture("sglang/error-overflow-scheduler.sse");
    let data = event
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("an SSE data line");
    assert!(matches!(
        crate::http::classify_sse_error_event(&serde_json::from_str(data).expect("JSON")),
        ModelError::ContextOverflow { .. }
    ));
    assert!(matches!(
        http_error(500, "sglang/error-oom.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
    assert!(matches!(
        http_error(503, "sglang/error-busy.json"),
        ModelError::Http { status: 503, .. }
    ));
}

/// The official Anthropic cloud: its model list names each model's window
/// and output cap, which replace the published table; a model on a later
/// page is found by the list's cursor; the count endpoint gets the
/// Anthropic headers and no reply fields.
#[tokio::test]
async fn anthropic_cloud() {
    let key = SecretString::from("k");
    let second_page = serde_json::json!({
        "data": [{ "id": "claude-sonnet-4-5", "type": "model", "max_input_tokens": 200_000, "max_tokens": 64_000 }],
        "has_more": false
    })
    .to_string();
    let (base, requests) = serve(
        vec![
            (
                "/v1/models?limit=1000&after_id=claude-haiku-4-5-20251001",
                second_page,
            ),
            ("/v1/models", fixture("anthropic/models.json")),
            ("/v1/messages/count_tokens", fixture("anthropic/count.json")),
        ],
        "",
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &base,
            &key,
            EngineChoice::Auto,
            true
        )
        .await,
        Engine::Anthropic
    );
    read_engine_limits(BackendProtocol::Anthropic, &base, &key, "claude-opus-5-5")
        .await
        .expect("listed on the first page");
    let model = crate::AnthropicProvider::with_base_url_and_official_cloud(&base, "k", true)
        .model("claude-opus-5-5");
    let limits = model.limits();
    assert_eq!(
        limits.window,
        Some(limit(1_000_000, LimitSource::Engine)),
        "the API's window, not the table's 200k"
    );
    assert_eq!(limits.output_cap, Some(limit(128_000, LimitSource::Engine)));
    let sonnet = read_engine_limits(BackendProtocol::Anthropic, &base, &key, "claude-sonnet-4-5")
        .await
        .expect("listed on the second page");
    assert_eq!(sonnet.output_cap, Some(limit(64_000, LimitSource::Engine)));
    // An unlisted model is looked for to the list's end, then keeps the
    // table.
    assert_eq!(
        read_engine_limits(BackendProtocol::Anthropic, &base, &key, "claude-unlisted").await,
        None
    );
    let unlisted = crate::AnthropicProvider::with_base_url_and_official_cloud(&base, "k", true)
        .model("claude-unlisted");
    assert_eq!(
        unlisted.limits().window,
        Some(limit(200_000, LimitSource::CloudFacts))
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::Anthropic, &base, &key, &chat_request()).await,
        Some(2_095)
    );
    let sent = body_sent_to(&requests, "/v1/messages/count_tokens");
    assert!(sent.get("max_tokens").is_none() && sent.get("stream").is_none());
    let head = requests.lock().expect("requests").join("\n").to_lowercase();
    assert!(head.contains("x-api-key: k"), "{head}");
    assert!(head.contains("anthropic-version: 2023-06-01"), "{head}");
    assert!(!head.contains("authorization:"), "{head}");
    assert!(matches!(
        http_error(400, "anthropic/error-overflow.json"),
        ModelError::ContextOverflow { .. }
    ));
}

/// The official `OpenAI` cloud names no limits in its API: the facts table,
/// moved into `engine::cloud`, still gives them, and nothing is read.
#[tokio::test]
async fn openai_cloud() {
    let key = SecretString::from("k");
    // Nothing listens here: a read would fail.
    let base = "http://127.0.0.1:9/openai-cloud/v1";
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            base,
            &key,
            EngineChoice::Auto,
            true
        )
        .await,
        Engine::OpenAi
    );
    assert_eq!(
        read_engine_limits(BackendProtocol::OpenAi, base, &key, "gpt-4o").await,
        None
    );
    assert_eq!(
        count_request_tokens(BackendProtocol::OpenAi, base, &key, &chat_request()).await,
        None,
        "its count endpoint takes the Responses shape only"
    );
    let model =
        crate::OpenAIProvider::with_base_url_and_official_cloud(base, "k", true).model("gpt-4o");
    assert_eq!(
        model.limits().window,
        Some(limit(128_000, LimitSource::CloudFacts))
    );
    assert!(matches!(
        http_error(400, "openai/error-overflow.json"),
        ModelError::ContextOverflow { .. }
    ));
}

/// `OpenRouter`: its catalog's window is only advertised; the routed
/// endpoints' smallest window is the one that applies; its typed overflow
/// is read from `metadata.error_type`; and every request turns its silent
/// compression off.
#[tokio::test]
async fn openrouter() {
    let key = SecretString::from("k");
    let (root, _) = serve(
        vec![
            ("/api/v1/models", fixture("openrouter/models.json")),
            (
                "/api/v1/models/openai/gpt-4/endpoints",
                fixture("openrouter/endpoints.json"),
            ),
        ],
        "",
    )
    .await;
    let base = format!("{root}/api/v1");
    // A session reads the model list before it knows the engine, as the
    // generic reading: every catalog window is taken as enforced.
    let infos = crate::OpenAIProvider::with_base_url(&base, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    let cached = |id: &str| {
        crate::context_window::cached_limits(BackendProtocol::OpenAi, &base, id)
            .and_then(|limits| limits.window)
    };
    assert!(infos
        .iter()
        .filter_map(|info| info.context_window.map(|window| (info, window)))
        .all(|(info, window)| cached(&info.id) == Some(window)));
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &base,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::OpenRouter
    );
    // Once the engine is known, every catalog window is only advertised,
    // read or not by the adapter.
    let listed: Vec<_> = infos
        .iter()
        .filter_map(|info| info.context_window.map(|window| (info.id.clone(), window)))
        .collect();
    assert!(!listed.is_empty(), "the catalog names windows");
    for (id, window) in &listed {
        assert_eq!(
            cached(id),
            Some(Limit::new(window.tokens, LimitSource::Advertised)),
            "{id}"
        );
    }
    // Later lists keep the label.
    crate::OpenAIProvider::with_base_url(&base, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    let (id, window) = &listed[0];
    assert_eq!(
        cached(id),
        Some(Limit::new(window.tokens, LimitSource::Advertised))
    );
    let limits = read_engine_limits(BackendProtocol::OpenAi, &base, &key, "openai/gpt-4")
        .await
        .expect("the endpoints list");
    assert_eq!(limits.window, Some(engine_window(8_192)));
    assert_eq!(limits.output_cap, Some(limit(4_096, LimitSource::Engine)));
    assert!(matches!(
        http_error(400, "openrouter/error-overflow.json"),
        ModelError::ContextOverflow { .. }
    ));
    let typed_only = r#"{"error":{"code":400,"message":"Provider returned error","metadata":{"error_type":"context_length_exceeded"}}}"#;
    assert!(matches!(
        crate::http::classify_http_error(400, &reqwest::header::HeaderMap::new(), typed_only),
        ModelError::ContextOverflow { .. }
    ));
    assert!(!matches!(
        http_error(529, "openrouter/error-messages-skin.json"),
        ModelError::ContextOverflow { .. }
    ));

    // The compression opt-out on a chat request to an OpenRouter endpoint.
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    let (chat_base, body) = crate::http::serve_sse_once_capturing_request(sse).await;
    remember_engine(BackendProtocol::OpenAi, &chat_base, Engine::OpenRouter);
    let request = model::CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(64),
        tool_choice: model::ToolChoice::Auto,
    };
    let _: Vec<_> = crate::OpenAIProvider::with_base_url(&chat_base, "k")
        .model("openai/gpt-4")
        .stream(request)
        .collect()
        .await;
    let sent: serde_json::Value =
        serde_json::from_str(&body.await.expect("the chat request")).expect("JSON");
    assert_eq!(
        sent["plugins"],
        serde_json::json!([{ "id": "context-compression", "enabled": false }])
    );
}
