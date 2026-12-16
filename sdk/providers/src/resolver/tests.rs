//! The resolver's tests: providers, keys, named providers, limits and cleartext addresses.
use super::*;
use config::Config;
use secrecy::SecretString;

#[test]
fn a_host_is_what_a_person_reads_of_an_address() {
    for (address, host) in [
        ("http://localhost:9090/v1", "localhost:9090"),
        ("https://api.openai.com/v1", "api.openai.com"),
        ("http://user:secret@10.0.0.2:8080/v1/", "10.0.0.2:8080"),
        ("http://[::1]:11434", "[::1]:11434"),
        ("  not an address  ", "not an address"),
        ("user:s3cret@10.0.0.2:8080", "10.0.0.2:8080"),
        ("user:s3cret@host:8080/v1", "host:8080"),
        ("localhost:1234", "localhost:1234"),
        ("localhost:1234/v1", "localhost:1234"),
        ("pa@ss:word@host", "host"),
    ] {
        assert_eq!(host_of(address), host, "{address}");
    }
    assert_eq!(
        endpoint_host(BackendProtocol::Anthropic, None),
        "api.anthropic.com"
    );
    assert_eq!(
        endpoint_host(BackendProtocol::OpenAi, Some("http://127.0.0.1:1234")),
        "127.0.0.1:1234"
    );
}

/// The former `unsupported_provider_returns_useful_error` test is gone.
/// `resolve_model` takes a `ModelRef`, so a malformed selection cannot be
/// constructed to hand it; a provider nothing configures resolves to a
/// handle that names the problem (see the tests below).
/// Both supported providers resolve without panicking. (There is no
/// "bare model name" case any more — that spelling used to silently mean
/// Anthropic and is now rejected at the parse.)
#[test]
fn supported_providers_resolve() {
    let cfg = Config::default();
    for id in ["anthropic:claude-x", "openai:gpt-x"] {
        let _ = resolve_model(&id.parse().unwrap(), &cfg);
    }
}

/// Only the official cloud needs a key: a custom `base_url` may be a
/// keyless local server, whichever frontend asks.
#[test]
fn only_the_official_cloud_needs_a_key() {
    let mut cfg = Config::default();
    for provider in [ProviderName::anthropic(), ProviderName::openai()] {
        assert!(api_key_missing(&provider, &cfg), "{provider}");
        cfg.providers.entry(provider.clone()).or_default().base_url =
            Some("http://localhost:8000".to_string());
        assert!(!api_key_missing(&provider, &cfg), "{provider}");
        cfg.providers.entry(provider.clone()).or_default().base_url = None;
        cfg.set_resolved_key(&provider, Some("k".into()));
        assert!(!api_key_missing(&provider, &cfg), "{provider}");
    }
}

/// With the OS keyring unavailable, a missing key says so wherever it is
/// reported: a turn, and the model listing.
#[tokio::test]
async fn a_missing_key_names_the_unavailable_keyring() {
    use futures::StreamExt as _;
    let mut cfg = Config::default();
    cfg.set_keyring_unavailable(true);
    for id in ["openai:gpt-x", "anthropic:claude-x"] {
        let reference: ModelRef = id.parse().unwrap();
        let request = model::CompletionRequest {
            messages: vec![model::Message::user("hi")],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: None,
            tool_choice: model::ToolChoice::Auto,
        };
        let error = resolve_model(&reference, &cfg)
            .stream(request)
            .next()
            .await
            .expect("a missing-key error event")
            .expect_err("official cloud requires a key")
            .to_string();
        let expected = format!(
            "no API key configured for {} (OS keyring unavailable)",
            reference.provider
        );
        assert!(error.contains(&expected), "{error}");
        let error = list_models(&reference.provider, &cfg, Duration::from_secs(1))
            .await
            .expect_err("official cloud requires a key");
        assert!(
            error.to_string().ends_with("(OS keyring unavailable)"),
            "{error}"
        );
    }
    // With a keyring the words are unchanged.
    let plain = Config::default();
    let error = list_models(&ProviderName::openai(), &plain, Duration::from_secs(1))
        .await
        .expect_err("official cloud requires a key");
    assert_eq!(error.to_string(), "no API key configured for openai");
}

#[tokio::test]
async fn keyless_custom_openai_endpoint_lists_models() {
    let (base_url, _) = crate::http::serve_status_counting(
        200,
        r#"{"data":[{"id":"local-model","context_length":32768}]}"#,
    )
    .await;
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some(base_url),
            ..Default::default()
        },
    );

    assert_eq!(
        list_models(&ProviderName::openai(), &cfg, Duration::from_secs(10))
            .await
            .expect("keyless local server responds"),
        ["local-model"]
    );
}

#[tokio::test]
async fn official_cloud_without_key_fails_before_sending() {
    use futures::StreamExt as _;
    use model::Model as _;

    let (openai_url, openai_hits) = crate::http::serve_status_counting(200, r#"{"data":[]}"#).await;
    let (anthropic_url, anthropic_hits) =
        crate::http::serve_status_counting(200, r#"{"data":[]}"#).await;
    let openai = OpenAIProvider::with_optional_api_key(&openai_url, None, true);
    let anthropic = AnthropicProvider::with_optional_api_key(&anthropic_url, None, true);
    assert!(openai
        .list_model_infos()
        .await
        .expect_err("official cloud requires a key")
        .to_string()
        .contains("no API key configured for openai"));
    assert!(anthropic
        .list_model_infos()
        .await
        .expect_err("official cloud requires a key")
        .to_string()
        .contains("no API key configured for anthropic"));

    let openai_request = model::CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: model::ToolChoice::Auto,
    };
    assert_eq!(openai.model("m").count_tokens(&openai_request).await, None);
    let anthropic_request = model::CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: model::ToolChoice::Auto,
    };
    assert_eq!(
        anthropic.model("m").count_tokens(&anthropic_request).await,
        None
    );
    let error = openai
        .model("m")
        .stream(openai_request)
        .next()
        .await
        .expect("missing-key error event")
        .expect_err("official cloud requires a key")
        .to_string();
    assert!(error.contains("no API key configured for openai"));
    let error = anthropic
        .model("m")
        .stream(anthropic_request)
        .next()
        .await
        .expect("missing-key error event")
        .expect_err("official cloud requires a key")
        .to_string();
    assert!(error.contains("no API key configured for anthropic"));
    assert_eq!(
        openai_hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "OpenAI sends no list, count, or inference request without its cloud key"
    );
    assert_eq!(
        anthropic_hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "Anthropic sends no list, count, or inference request without its cloud key"
    );
}

/// The per `provider:model` settings from config reach the resolved model
/// (through the `InstrumentedModel` wrapper, which forwards `settings()`).
#[test]
fn resolve_model_applies_configured_settings() {
    let mut cfg = Config::default();
    cfg.set_model_settings(
        &"openai:m".parse().unwrap(),
        ModelSettings {
            temperature: Some(0.42),
            ..ModelSettings::default()
        },
    );
    // A user-set temperature is preserved (the agent default only fills an
    // unset one).
    assert_eq!(
        resolve_model(&"openai:m".parse().unwrap(), &cfg)
            .settings()
            .temperature,
        Some(0.42)
    );
    // An unconfigured model id gets ONLY lulu's agent default temperature
    // (0.2); every other field stays unset.
    let settings = resolve_model(&"openai:other".parse().unwrap(), &cfg).settings();
    assert_eq!(
        settings,
        ModelSettings {
            temperature: Some(config::AGENT_DEFAULT_TEMPERATURE),
            ..ModelSettings::default()
        }
    );
}

/// The provider's `stream_watchdog` reaches the model under the model's
/// own, field by field: the model's set fields win, its unset ones take
/// the provider's, and a bare `0` stays a value.
#[test]
fn the_providers_stream_watchdog_sits_under_the_models_own() {
    use model::StreamWatchdog;
    let dog = |silence_secs, hard_limit_secs| {
        Some(StreamWatchdog {
            silence_secs,
            hard_limit_secs,
        })
    };
    let section = |stream_watchdog, models: Vec<(&str, Option<StreamWatchdog>)>| {
        config::schema::ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9/v1".into()),
            stream_watchdog,
            models: models
                .into_iter()
                .map(|(name, stream_watchdog)| {
                    (
                        name.to_string(),
                        ModelSettings {
                            stream_watchdog,
                            ..ModelSettings::default()
                        },
                    )
                })
                .collect(),
            ..Default::default()
        }
    };
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::new("wire").unwrap(),
        section(
            dog(Some(90), Some(300)),
            vec![
                ("quiet", dog(Some(0), None)),
                ("capped", dog(None, Some(120))),
            ],
        ),
    );
    cfg.providers.insert(
        ProviderName::new("bare").unwrap(),
        section(None, vec![("m", dog(Some(30), None))]),
    );
    let watchdog = |reference: &str| {
        resolve_model(&reference.parse().unwrap(), &cfg)
            .settings()
            .stream_watchdog
    };
    assert_eq!(
        watchdog("wire:plain"),
        dog(Some(90), Some(300)),
        "a model with none takes the provider's"
    );
    assert_eq!(
        watchdog("wire:quiet"),
        Some(StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: Some(300)
        }),
        "a model's 0 turns the silence limit off and keeps the provider's ceiling"
    );
    assert_eq!(
        watchdog("wire:capped"),
        Some(StreamWatchdog {
            silence_secs: Some(90),
            hard_limit_secs: Some(120)
        })
    );
    assert_eq!(
        watchdog("bare:m"),
        Some(StreamWatchdog {
            silence_secs: Some(30),
            hard_limit_secs: None
        }),
        "no provider setting leaves the model's as written"
    );
    assert_eq!(watchdog("bare:other"), None, "nothing set stays unset");
}

/// A provider section that names its engine skips detection: the name
/// is taken as is, with no request (nothing listens on port 9).
#[tokio::test]
async fn a_named_engine_in_config_skips_detection() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some("http://127.0.0.1:9/v1".into()),
            engine: Some(model::EngineChoice::Named(Engine::Sglang)),
            ..Default::default()
        },
    );
    assert_eq!(
        detect_model_engine(&"openai:m".parse().unwrap(), &cfg).await,
        Some(Engine::Sglang)
    );
}

/// What a frontend shows from config alone is what the live model
/// reports: the official cloud's facts, a custom endpoint's learned
/// window, and a configured window over both.
#[test]
fn model_limits_match_the_live_models() {
    use model::Model;
    let cloud = Config::default();
    let opus: ModelRef = "anthropic:claude-opus-5-5".parse().unwrap();
    assert_eq!(
        model_limits(&opus, &cloud),
        AnthropicProvider::anthropic("k")
            .model("claude-opus-5-5")
            .limits()
    );
    let gpt: ModelRef = "openai:gpt-4o".parse().unwrap();
    assert_eq!(
        model_limits(&gpt, &cloud),
        OpenAIProvider::openai("k").model("gpt-4o").limits()
    );

    let endpoint = "http://model-limits.test/v1";
    let mut local = Config::default();
    local.providers.insert(
        ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some(endpoint.into()),
            ..Default::default()
        },
    );
    let qwen: ModelRef = "openai:qwen".parse().unwrap();
    assert_eq!(model_limits(&qwen, &local), model::ModelLimits::UNKNOWN);
    crate::context_window::remember_context_window(
        BackendProtocol::OpenAi,
        endpoint,
        "qwen",
        32_768,
    );
    let live = OpenAIProvider::with_base_url(endpoint, "k").model("qwen");
    assert_eq!(model_limits(&qwen, &local), live.limits());
    assert_eq!(
        model_limits(&qwen, &local).window,
        Some(model::Limit::new(32_768, model::LimitSource::Engine))
    );
    local.set_model_settings(
        &qwen,
        ModelSettings {
            context_window: Some(16_384),
            ..ModelSettings::default()
        },
    );
    assert_eq!(
        model_limits(&qwen, &local).window,
        Some(model::Limit::new(16_384, model::LimitSource::Configured))
    );
}

/// No configured `max_tokens` stays unconfigured, local or cloud: the
/// agent sizes each request (`WindowPlan`), and the provider falls back
/// to `UNSET_MAX_TOKENS` only for a request that names none. A floor
/// written here would read as configured and pin every reply.
#[test]
fn an_unconfigured_max_tokens_stays_unconfigured() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some("http://localhost:8000".into()),
            ..Default::default()
        },
    );
    assert_eq!(
        resolve_model(&"openai:m".parse().unwrap(), &cfg)
            .settings()
            .max_tokens,
        None
    );
    // cloud OpenAI (no base_url) leaves max_tokens unset
    assert_eq!(
        resolve_model(&"openai:m".parse().unwrap(), &Config::default())
            .settings()
            .max_tokens,
        None
    );
}

/// Plain `http` is fine for loopback and private-network endpoints (the
/// documented local-server use) and for any `https` URL; a public host
/// over cleartext is refused with the fix named, unless opted in.
#[test]
fn cleartext_base_url_is_allowed_locally_and_refused_publicly() {
    let ok = |url: &str| check_base_url_transport(&ProviderName::openai(), url, false).is_ok();
    for url in [
        "http://localhost:11434/v1",
        "http://LOCALHOST:11434",
        "http://ollama.localhost/v1",
        "http://127.0.0.1:8000",
        "http://127.9.9.9",
        "http://10.0.0.7:8080/v1",
        "http://172.16.4.4",
        "http://192.168.1.20:11434/v1",
        "http://[::1]:8000",
        "http://[fd12::1]:8000",
        "http://[::ffff:192.168.1.20]:8000",
        "https://proxy.example.com/v1",
        "https://8.8.8.8",
    ] {
        assert!(ok(url), "{url} should be accepted");
    }
    for url in [
        "http://proxy.example.com/v1",
        "http://8.8.8.8/v1",
        "http://172.32.0.1",
        "http://[2001:db8::1]",
        "http://ollama.lan",
    ] {
        let error = check_base_url_transport(&ProviderName::anthropic(), url, false)
            .expect_err(&format!("{url} must be refused"))
            .to_string();
        assert!(error.contains("https://"), "{error}");
        assert!(
            error.contains("providers.anthropic.allow_insecure_http"),
            "{error}"
        );
        // It names the config file that is really in force.
        let file = config::StorageDirs::lulu_home().config_file();
        assert!(error.contains(&file.display().to_string()), "{error}");
        // The documented opt-in lifts the refusal.
        assert!(check_base_url_transport(&ProviderName::anthropic(), url, true).is_ok());
    }
    assert!(check_base_url_transport(&ProviderName::openai(), "not a url", true).is_err());
}

/// A refused endpoint resolves to a handle whose every request carries the
/// configuration error — the key never goes out over cleartext.
#[tokio::test]
async fn resolve_model_refuses_a_public_cleartext_endpoint() {
    use futures::StreamExt as _;
    let request = || model::CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: model::ToolChoice::Auto,
    };
    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some("http://proxy.example.com/v1".into()),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&ProviderName::openai(), Some(SecretString::from("k")));
    let model = resolve_model(&"openai:m".parse().unwrap(), &cfg);
    let error = model.complete(request()).await.unwrap_err().to_string();
    assert!(error.contains("allow_insecure_http"), "{error}");
    let error = model
        .stream(request())
        .next()
        .await
        .expect("one event")
        .unwrap_err()
        .to_string();
    assert!(error.contains("allow_insecure_http"), "{error}");
    assert!(
        list_models(&ProviderName::openai(), &cfg, Duration::from_secs(1))
            .await
            .unwrap_err()
            .to_string()
            .contains("allow_insecure_http"),
        "the model list goes through the same gate"
    );

    // The opt-in resolves a real provider handle (named after the model).
    cfg.providers
        .get_mut(&ProviderName::openai())
        .expect("provider entry")
        .allow_insecure_http = Some(true);
    assert_eq!(
        resolve_model(&"openai:m".parse().unwrap(), &cfg).name(),
        "m"
    );
}

fn named_provider(
    cfg: &mut Config,
    name: &str,
    protocol: BackendProtocol,
    base_url: &str,
) -> ProviderName {
    let name = ProviderName::new(name).unwrap();
    cfg.providers.insert(
        name.clone(),
        config::schema::ProviderConfig {
            protocol: Some(protocol),
            base_url: Some(base_url.to_string()),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&name, Some(SecretString::from("k")));
    name
}

/// A provider is whatever the user named it: the live model reports the
/// protocol its entry resolved to AND the name it was built for.
#[test]
fn a_named_provider_resolves_with_its_protocol_and_its_name() {
    let mut cfg = Config::default();
    let groq = named_provider(
        &mut cfg,
        "Groq",
        BackendProtocol::OpenAi,
        "https://api.groq.com/openai",
    );
    let claude = named_provider(
        &mut cfg,
        "Claude Proxy",
        BackendProtocol::Anthropic,
        "https://claude.example",
    );
    let model = resolve_model(&"Groq:llama-3.3-70b".parse().unwrap(), &cfg);
    assert_eq!(model.name(), "llama-3.3-70b");
    assert_eq!(model.protocol(), Some(BackendProtocol::OpenAi));
    assert_eq!(model.provider(), Some(&groq));
    assert_eq!(model.endpoint(), "https://api.groq.com/openai/v1");
    let model = resolve_model(&"Claude Proxy:claude-x".parse().unwrap(), &cfg);
    assert_eq!(model.protocol(), Some(BackendProtocol::Anthropic));
    assert_eq!(model.provider(), Some(&claude));
    assert_eq!(model.endpoint(), "https://claude.example");
}

/// Five OpenAI-compatible providers, each at its own server: listing and
/// reading metadata through each name answers with that server's models and
/// window, and no provider overwrites another's state.
#[tokio::test]
async fn five_openai_compatible_providers_coexist() {
    let mut cfg = Config::default();
    let mut servers = Vec::new();
    for index in 0..5_usize {
        let window = 32_768 + index * 1_024;
        let body = format!(r#"{{"data":[{{"id":"model-{index}","context_length":{window}}}]}}"#);
        let (url, hits) = crate::http::serve_status_counting(200, body).await;
        let name = named_provider(
            &mut cfg,
            &format!("Provider {index}"),
            BackendProtocol::OpenAi,
            &url,
        );
        servers.push((name, window, hits));
    }
    // Ask them in a different order than they were declared, twice.
    for round in 0..2 {
        for index in [3, 0, 4, 1, 2] {
            let (name, window, _) = &servers[index];
            let model = format!("model-{index}");
            let listed = list_models(name, &cfg, Duration::from_secs(10))
                .await
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                listed,
                std::slice::from_ref(&model),
                "round {round}: {name}"
            );
            let reference = ModelRef::new(name.clone(), model);
            assert_eq!(
                preload_model_metadata(&reference, &cfg).await,
                Some(*window),
                "round {round}: {name} reads its own server's window"
            );
            assert_eq!(
                model_limits(&reference, &cfg)
                    .window
                    .map(|limit| limit.tokens),
                Some(*window),
                "round {round}: {name} keeps its own window"
            );
        }
    }
    // Each server answered only its own provider's questions.
    for (name, _, hits) in &servers {
        assert!(
            hits.load(std::sync::atomic::Ordering::SeqCst) >= 2,
            "{name}"
        );
    }
}

/// What lulu learns about a server belongs to the endpoint and model, not
/// to the name a provider was given: two names at one endpoint share the
/// engine detected there and the input limit learned from an out-of-memory
/// refusal; a name at another endpoint shares neither.
#[tokio::test]
async fn names_at_one_endpoint_share_what_is_learned_about_it() {
    let body = r#"{"data":[{"id":"shared-model"}]}"#;
    let (shared, shared_hits) = crate::http::serve_status_counting(200, body).await;
    let (elsewhere, elsewhere_hits) = crate::http::serve_status_counting(200, body).await;
    let mut cfg = Config::default();
    let provider_a = named_provider(&mut cfg, "Name A", BackendProtocol::OpenAi, &shared);
    let provider_b = named_provider(&mut cfg, "Name B", BackendProtocol::OpenAi, &shared);
    let provider_c = named_provider(&mut cfg, "Name C", BackendProtocol::OpenAi, &elsewhere);
    let hits = |counter: &std::sync::atomic::AtomicUsize| {
        counter.load(std::sync::atomic::Ordering::SeqCst)
    };

    // Detection through A probes the shared server; through B it does not.
    let model = |provider: &ProviderName| ModelRef::new(provider.clone(), "shared-model");
    assert!(detect_model_engine(&model(&provider_a), &cfg)
        .await
        .is_some());
    let probed = hits(&shared_hits);
    assert!(probed > 0, "the first name probes the server");
    assert!(detect_model_engine(&model(&provider_b), &cfg)
        .await
        .is_some());
    assert_eq!(
        hits(&shared_hits),
        probed,
        "the second name reuses the detection"
    );
    // A name at another endpoint detects for itself.
    assert_eq!(hits(&elsewhere_hits), 0);
    assert!(detect_model_engine(&model(&provider_c), &cfg)
        .await
        .is_some());
    assert!(hits(&elsewhere_hits) > 0, "another endpoint is probed");

    crate::context_window::remember_memory_limit(
        BackendProtocol::OpenAi,
        &resolved_base_url(&provider_a, &cfg),
        "shared-model",
        Some(13_000),
    );
    let input = |provider: &ProviderName| model_limits(&model(provider), &cfg).input;
    let learned = Some(model::Limit::new(13_000, model::LimitSource::Memory));
    assert_eq!(input(&provider_a), learned);
    assert_eq!(
        input(&provider_b),
        learned,
        "the other name at the endpoint shares it"
    );
    assert_eq!(input(&provider_c), None, "another endpoint does not");
    assert_eq!(
        model_limits(&ModelRef::new(provider_a, "another-model"), &cfg).input,
        None,
        "nor does another model"
    );
}

/// A name nothing configures never guesses a protocol: the handle's every
/// request names the providers that do exist.
#[tokio::test]
async fn an_unknown_provider_name_fails_naming_the_configured_ones() {
    let mut cfg = Config::default();
    named_provider(
        &mut cfg,
        "Groq",
        BackendProtocol::OpenAi,
        "https://g.example",
    );
    let error = protocol_for(&ProviderName::new("Grok").unwrap(), &cfg)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no provider named \"Grok\""), "{error}");
    assert!(error.contains("Groq"), "{error}");
    assert!(
        !error.contains("anthropic") && !error.contains("openai"),
        "only the configured ones are named: {error}"
    );

    let model = resolve_model(&"Grok:m".parse().unwrap(), &cfg);
    assert_eq!(model.protocol(), None);
    let request = model::CompletionRequest {
        messages: vec![model::Message::user("hi")],
        tools: Vec::new(),
        reasoning: None,
        max_tokens: None,
        tool_choice: model::ToolChoice::Auto,
    };
    assert!(model
        .complete(request)
        .await
        .unwrap_err()
        .to_string()
        .contains("no provider named"));
    assert!(list_models(
        &ProviderName::new("Grok").unwrap(),
        &cfg,
        Duration::from_secs(1)
    )
    .await
    .unwrap_err()
    .to_string()
    .contains("Groq"));
    assert_eq!(
        preload_model_metadata(&"Grok:m".parse().unwrap(), &cfg).await,
        None
    );
}

/// The legacy names resolve with no entry and no `protocol`, exactly as
/// before providers had a protocol setting.
#[test]
fn the_legacy_names_resolve_without_a_protocol_setting() {
    let cfg = Config::default();
    assert_eq!(
        protocol_for(&ProviderName::anthropic(), &cfg).ok(),
        Some(BackendProtocol::Anthropic)
    );
    assert_eq!(
        protocol_for(&ProviderName::openai(), &cfg).ok(),
        Some(BackendProtocol::OpenAi)
    );
    assert_eq!(
        resolve_model(&"openai:gpt-x".parse().unwrap(), &cfg).protocol(),
        Some(BackendProtocol::OpenAi)
    );
}

#[tokio::test]
async fn metadata_preload_reuses_configured_and_cached_windows() {
    let configured_model: ModelRef = "openai:configured-window".parse().unwrap();
    let mut configured = Config::default();
    configured.set_model_settings(
        &configured_model,
        ModelSettings {
            context_window: Some(65_536),
            ..ModelSettings::default()
        },
    );
    assert_eq!(
        preload_model_metadata(&configured_model, &configured).await,
        Some(65_536)
    );

    let cached_model = "cached-window";
    let endpoint = "http://cached-context-window.test/v1";
    let mut cached = Config::default();
    cached.providers.insert(
        ProviderName::openai(),
        config::schema::ProviderConfig {
            base_url: Some(endpoint.to_string()),
            ..config::schema::ProviderConfig::default()
        },
    );
    crate::context_window::remember_context_window(
        BackendProtocol::OpenAi,
        endpoint,
        cached_model,
        32_768,
    );
    assert_eq!(
        preload_model_metadata(
            &ModelRef::new(ProviderName::openai(), cached_model),
            &cached
        )
        .await,
        Some(32_768)
    );
}
