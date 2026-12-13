//! A gateway's window, servers read generically, their errors, and a model's counts.

use super::*;

/// A gateway's listed windows are only advertised: the generic reading's
/// claim that they are enforced is relabelled once the engine is known (a
/// gateway named in config too), but a window an overflow measured is kept.
#[tokio::test]
async fn a_gateways_listed_window_is_relabelled_but_a_measured_one_is_kept() {
    let key = SecretString::from("k");
    let routes = || vec![("/api/v1/models", fixture("openrouter/models.json"))];
    let cached = |base: &str| {
        crate::context_window::cached_limits(BackendProtocol::OpenAi, base, "openai/gpt-4")
            .and_then(|limits| limits.window)
    };
    // The generic reading gets there first, as in a session, and calls the
    // listed number the engine's.
    let (root, _) = serve(routes(), "").await;
    let base = format!("{root}/api/v1");
    crate::OpenAIProvider::with_base_url(&base, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    assert_eq!(cached(&base), Some(engine_window(8_192)));
    // An overflow then measures the routed endpoint at 4k.
    crate::engine::generic::learn_from_error(
        BackendProtocol::OpenAi,
        &base,
        "openai/gpt-4",
        &ModelError::ContextOverflow {
            window: Some(4_096),
        },
    );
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
    assert_eq!(
        cached(&base),
        Some(engine_window(4_096)),
        "a measured window is not relabelled as advertised"
    );
    // A gateway named in config, with no detection, is relabelled too.
    let (named, _) = serve(routes(), "").await;
    let named = format!("{named}/api/v1");
    crate::OpenAIProvider::with_base_url(&named, "k")
        .list_model_infos()
        .await
        .expect("the catalog");
    assert_eq!(cached(&named), Some(engine_window(8_192)));
    assert_eq!(
        ensure_detected(
            BackendProtocol::OpenAi,
            &named,
            &key,
            EngineChoice::Named(Engine::OpenRouter),
            false
        )
        .await,
        Engine::OpenRouter
    );
    assert_eq!(
        cached(&named),
        Some(limit(8_192, LimitSource::Advertised)),
        "relabelled once the engine is known"
    );
}

/// Servers shaped like engines lulu has no adapter for (TGI, `KoboldCpp`,
/// `LocalAI`, Jan, `LiteLLM`) are `Generic`: none is named, no adapter reads
/// them, nothing is counted for them, and the generic path still reads the
/// window where the server names one (a single-model `/info`, llama.cpp's
/// `/props` behind a window-less `/api/tags`, a list's `max_input_tokens`).
#[tokio::test]
async fn servers_without_an_adapter_are_generic_and_read_generically() {
    let key = SecretString::from("k");
    let models = |path: &str| ("/v1/models", fixture(path));
    for (name, routes, headers, model, window) in [
        (
            "tgi",
            vec![
                models("generic/tgi-models.json"),
                ("/info", fixture("generic/tgi-info.json")),
            ],
            "",
            "Qwen/Qwen2.5-Coder-7B-Instruct",
            Some(engine_window(32_768)),
        ),
        (
            "koboldcpp",
            vec![
                models("generic/koboldcpp-models.json"),
                ("/api/tags", fixture("generic/koboldcpp-api-tags.json")),
                ("/props", fixture("generic/koboldcpp-props.json")),
            ],
            "",
            "koboldcpp/Nemotron-3.5-Lightning-30B-A3B-Q4_K_M",
            Some(engine_window(32_768)),
        ),
        (
            "jan",
            vec![models("generic/jan-models.json")],
            "",
            "janhq/Jan-code-4b-gguf",
            None,
        ),
        (
            "localai",
            vec![
                models("generic/localai-models.json"),
                (
                    "/.well-known/localai.json",
                    fixture("generic/localai-well-known.json"),
                ),
                ("/", fixture("ollama/root.txt")),
            ],
            "",
            "qwen3-coder-30b",
            None,
        ),
        (
            "litellm",
            vec![models("generic/litellm-models.json")],
            "x-litellm-version: 1.103.2\r\n",
            "qwen3-coder",
            Some(engine_window(32_768)),
        ),
    ] {
        let (root, _) = serve(routes, headers).await;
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
            Engine::Generic,
            "{name}"
        );
        assert_eq!(
            read_engine_limits(BackendProtocol::OpenAi, &base, &key, model).await,
            None,
            "{name} has no adapter"
        );
        assert_eq!(
            count_request_tokens(BackendProtocol::OpenAi, &base, &key, &chat_request()).await,
            None,
            "{name}: nothing is counted for a generic server"
        );
        let infos = crate::OpenAIProvider::with_base_url(&base, "k")
            .list_model_infos()
            .await
            .expect("the list");
        assert_eq!(
            infos
                .iter()
                .find(|info| info.id == model)
                .and_then(|info| info.context_window),
            window,
            "{name}"
        );
    }
}

/// `LiteLLM`'s Anthropic-shaped model list is read generically too: its
/// `max_input_tokens` is the window, and the server stays generic.
#[tokio::test]
async fn an_anthropic_shaped_list_from_a_generic_server_is_read_generically() {
    let key = SecretString::from("k");
    let (root, _) = serve(
        vec![(
            "/v1/models",
            // The output cap differs from the input limit, so the window can
            // only have come from `max_input_tokens`.
            fixture("generic/litellm-models-anthropic.json")
                .replace("\"max_tokens\": 32768", "\"max_tokens\": 4096"),
        )],
        "x-litellm-version: 1.103.2\r\n",
    )
    .await;
    assert_eq!(
        ensure_detected(
            BackendProtocol::Anthropic,
            &root,
            &key,
            EngineChoice::Auto,
            false
        )
        .await,
        Engine::Generic
    );
    let infos = crate::AnthropicProvider::with_base_url(&root, "k")
        .list_model_infos()
        .await
        .expect("the list");
    assert_eq!(
        infos
            .iter()
            .find(|info| info.id == "qwen3-coder")
            .and_then(|info| info.context_window),
        Some(engine_window(32_768))
    );
}

/// What a generic server's errors say is read whoever words them: a
/// gateway's own overflow class (`LiteLLM`'s) whatever the upstream's words,
/// the window a relayed error names (`LocalAI`'s), and a refusal for memory.
/// A window named by an overflow is learned for the endpoint.
#[tokio::test]
async fn a_generic_servers_errors_are_classified_and_its_window_learned() {
    for path in [
        "generic/litellm-error-overflow.json",
        "generic/litellm-error-overflow-precall.json",
        "generic/litellm-error-overflow-messages.json",
    ] {
        assert!(
            matches!(http_error(400, path), ModelError::ContextOverflow { .. }),
            "{path}"
        );
    }
    let marker_only = r#"{"error":{"message":"litellm.ContextWindowExceededError: litellm.BadRequestError: CerebrasException - Current length is 9000 while limit is 8192","type":"invalid_request_error","param":null,"code":"400"}}"#;
    assert!(matches!(
        crate::http::classify_http_error(400, &reqwest::header::HeaderMap::new(), marker_only),
        ModelError::ContextOverflow { .. }
    ));
    assert!(matches!(
        http_error(507, "generic/litellm-error-oom.json"),
        ModelError::ServerOutOfMemory { .. }
    ));
    // An overflow that names the window teaches it, where nothing listed one.
    let relayed = http_error(400, "generic/localai-error-overflow.json");
    assert!(matches!(
        relayed,
        ModelError::ContextOverflow {
            window: Some(8_192)
        }
    ));
    let endpoint = "http://127.0.0.1:9/learned-from-an-overflow/v1";
    crate::engine::generic::learn_from_error(
        BackendProtocol::OpenAi,
        endpoint,
        "relayed",
        &relayed,
    );
    assert_eq!(
        crate::context_window::cached_limits(BackendProtocol::OpenAi, endpoint, "relayed")
            .and_then(|limits| limits.window),
        Some(engine_window(8_192))
    );
}

/// A model counts a request through its engine (`Model::count_tokens`): the
/// `OpenAI` protocol through vLLM's `/tokenize`, the Anthropic one through
/// oMLX's count endpoint with the system prompt as a block, and through the
/// instrumentation every production model is wrapped in. A server with no
/// count endpoint counts nothing.
#[tokio::test]
async fn a_model_counts_through_its_engine() {
    let key = SecretString::from("k");
    let request = model::CompletionRequest {
        messages: vec![model::Message::system("sys"), model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: Some(64),
        tool_choice: model::ToolChoice::Auto,
    };
    let (root, requests) = serve(
        vec![
            ("/v1/models", fixture("vllm/models.json")),
            ("/tokenize", fixture("vllm/tokenize.json")),
        ],
        "",
    )
    .await;
    let base = format!("{root}/v1");
    ensure_detected(
        BackendProtocol::OpenAi,
        &base,
        &key,
        EngineChoice::Auto,
        false,
    )
    .await;
    let vllm = crate::InstrumentedModel::new(
        crate::OpenAIProvider::with_base_url(&base, "k").model("RedHatAI/Qwen3.8-27B-INT4"),
    );
    assert_eq!(vllm.count_tokens(&request).await, Some(55));
    let sent = body_sent_to(&requests, "/tokenize");
    assert_eq!(sent["model"], "RedHatAI/Qwen3.8-27B-INT4");
    assert_eq!(sent["messages"][1]["content"], "hi");

    let (omlx, requests) = serve(
        vec![
            ("/v1/models", fixture("omlx/models.json")),
            ("/v1/messages/count_tokens", fixture("omlx/count.json")),
        ],
        "",
    )
    .await;
    ensure_detected(
        BackendProtocol::Anthropic,
        &omlx,
        &key,
        EngineChoice::Auto,
        false,
    )
    .await;
    let model = crate::AnthropicProvider::with_base_url(&omlx, "k")
        .model("NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit");
    assert_eq!(model.count_tokens(&request).await, Some(288));
    let sent = body_sent_to(&requests, "/v1/messages/count_tokens");
    assert_eq!(sent["system"][0]["text"], "sys");
    assert!(sent.get("max_tokens").is_none());

    let (generic, _) = serve(
        vec![("/v1/models", r#"{"data":[{"id":"m"}]}"#.to_string())],
        "",
    )
    .await;
    let generic = format!("{generic}/v1");
    ensure_detected(
        BackendProtocol::OpenAi,
        &generic,
        &key,
        EngineChoice::Auto,
        false,
    )
    .await;
    let model = crate::OpenAIProvider::with_base_url(&generic, "k").model("m");
    assert_eq!(model.count_tokens(&request).await, None);
}
