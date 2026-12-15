//! Model tab tests of the engine picker, the limits sheet and a model list that loads or fails.

use agent::capabilities_core::RecoverPoisonedLock;

use super::*;

/// The picker names only the eleven engines with an adapter, and `generic`:
/// none of the engines that were removed is offered, and each protocol is
/// offered only the engines that speak it.
#[test]
fn the_engine_picker_offers_only_the_supported_engines() {
    let labels = |protocol: BackendProtocol| -> Vec<String> {
        form::engine_rows(Some(protocol), EngineChoice::Auto)
            .into_iter()
            .map(|row| row.label)
            .collect()
    };
    assert_eq!(
        labels(BackendProtocol::OpenAi),
        [
            "auto",
            "generic",
            "oMLX",
            "Ollama",
            "LM Studio",
            "llama.cpp",
            "mlx_lm",
            "vLLM",
            "SGLang",
            "Splash",
            "OpenAI",
            "OpenRouter",
        ]
    );
    assert_eq!(
        labels(BackendProtocol::Anthropic),
        [
            "auto",
            "generic",
            "oMLX",
            "Ollama",
            "LM Studio",
            "llama.cpp",
            "vLLM",
            "SGLang",
            "Splash",
            "Anthropic",
            "OpenRouter",
        ]
    );
}

/// The provider's `Engine` row opens the picker: `auto`, then every engine
/// with its usual address. Choosing one names it in the provider section of
/// the global config, fills an empty base URL with that address, and goes
/// back to the provider; `auto` clears the name and keeps the base URL.
#[tokio::test]
async fn the_engine_picker_names_the_engine_and_fills_an_empty_base_url() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::new(Config::default());
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    press_with(
        &mut sheet,
        KeyCode::Char('e'),
        KeyModifiers::CONTROL,
        &mut cfg,
        &mut global,
        &writer,
    );
    sheet.sheet_mut().set_focus(ENGINE);
    assert_eq!(
        sheet.sheet().focused().map(|row| row.kind.clone()),
        Some(RowKind::Link {
            value: "auto".to_string()
        })
    );
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "Engine");
    assert_eq!(focused(&sheet), "engine:auto", "opens on the choice in use");
    let serving = Engine::ALL
        .into_iter()
        .filter(|engine| agent::providers::engine::serves(*engine, BackendProtocol::OpenAi))
        .count();
    assert_eq!(ids(&sheet).len(), 1 + serving);
    assert!(
        !ids(&sheet).contains(&"engine:anthropic".to_string()),
        "only the engines that speak this protocol"
    );
    let ollama = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == "engine:ollama")
        .expect("Ollama is offered");
    assert_eq!(ollama.label, "Ollama");
    assert_eq!(ollama.aside, "http://localhost:11434/v1");

    sheet.sheet_mut().set_focus("engine:ollama");
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfig));
    for config in [&cfg, &global] {
        assert_eq!(
            config.provider_engine(&ProviderName::openai()),
            EngineChoice::Named(Engine::Ollama)
        );
        assert_eq!(
            config.provider_base_url(&ProviderName::openai()).as_deref(),
            Some("http://localhost:11434/v1")
        );
    }
    assert_eq!(sheet.sheet().title(), "openai", "back to the provider");
    assert_eq!(focused(&sheet), ENGINE);
    assert_eq!(
        sheet.sheet().focused().map(|row| row.kind.clone()),
        Some(RowKind::Link {
            value: "Ollama".to_string()
        })
    );

    // `auto` clears the name; the base URL stays what it now is.
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    sheet.sheet_mut().set_focus("engine:auto");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(
        global.provider_engine(&ProviderName::openai()),
        EngineChoice::Auto
    );
    assert_eq!(
        global.provider_base_url(&ProviderName::openai()).as_deref(),
        Some("http://localhost:11434/v1")
    );
    // Esc in the picker goes back to the provider, not the list.
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    press(&mut sheet, KeyCode::Esc, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "openai");
}

/// An engine picked under a project's base URL keeps it: the global file
/// gains the engine, never a preset that would apply in every other project.
#[tokio::test]
async fn the_engine_picker_leaves_a_project_base_url_alone() {
    let mut merged = in_use("openai:gpt-test");
    merged
        .providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some("http://127.0.0.1:9/v1".to_string());
    let mut cfg = Arc::new(merged);
    let mut global = Arc::new(Config::default());
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::openai(), &cfg);
    sheet.sheet_mut().set_focus(ENGINE);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    sheet.sheet_mut().set_focus("engine:ollama");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(
        global.provider_engine(&ProviderName::openai()),
        EngineChoice::Named(Engine::Ollama)
    );
    assert_eq!(global.provider_base_url(&ProviderName::openai()), None);
    assert_eq!(
        cfg.provider_base_url(&ProviderName::openai()).as_deref(),
        Some("http://127.0.0.1:9/v1")
    );
}

/// A named engine with no base URL is flagged on the provider's `Engine`
/// row: the provider still talks to its protocol's own cloud, not to the
/// engine. `auto`, a set base URL and the cloud's own engine are not.
#[test]
fn a_named_engine_with_no_base_url_is_flagged() {
    let engine_row = |provider: ProviderName, engine: EngineChoice, base_url: Option<&str>| {
        let mut cfg = in_use("openai:gpt-test");
        let section = cfg.providers.entry(provider.clone()).or_default();
        section.engine = Some(engine);
        section.base_url = base_url.map(str::to_string);
        form::rows_for(&provider, &cfg)
            .into_iter()
            .find(|row| row.id == ENGINE)
            .expect("the form has an Engine row")
    };
    let openai = ProviderName::openai;
    let anthropic = ProviderName::anthropic;
    let flagged = engine_row(openai(), EngineChoice::Named(Engine::Vllm), None);
    assert!(flagged.failed);
    assert_eq!(
        flagged.detail,
        "No base URL, so requests go to OpenAI's own cloud, not to vLLM. Set the Base URL."
    );
    // The Anthropic protocol's cloud is Anthropic's.
    let flagged = engine_row(anthropic(), EngineChoice::Named(Engine::Ollama), None);
    assert!(flagged.failed);
    assert_eq!(
        flagged.detail,
        "No base URL, so requests go to Anthropic's own cloud, not to Ollama. Set the Base URL."
    );
    // The generic engine is no server to name.
    let flagged = engine_row(openai(), EngineChoice::Named(Engine::Generic), None);
    assert!(flagged.failed);
    assert_eq!(
        flagged.detail,
        "No base URL, so requests go to OpenAI's own cloud, not to a server of your own. Set the Base URL."
    );
    for (provider, engine, base_url) in [
        (openai(), EngineChoice::Auto, None),
        (
            openai(),
            EngineChoice::Named(Engine::Vllm),
            Some("http://127.0.0.1:9/v1"),
        ),
        (openai(), EngineChoice::Named(Engine::OpenAi), None),
        (anthropic(), EngineChoice::Named(Engine::Anthropic), None),
    ] {
        let row = engine_row(provider, engine, base_url);
        assert!(!row.failed, "{engine:?} {base_url:?}");
        assert!(row.detail.starts_with("The server behind the base URL"));
    }
}

/// An open `Engine and limits` sheet names the model in use: a config reload
/// that changes the model changes the title with the facts.
#[test]
fn the_limits_sheet_takes_the_title_of_the_model_in_use_after_a_reload() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    sheet.sheet_mut().set_focus(LIMITS);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "gpt-test engine and limits");

    let reloaded = in_use("anthropic:claude-test");
    sheet.refresh(&reloaded, &reloaded);
    assert_eq!(sheet.sheet().title(), "claude-test engine and limits");
}

/// The `Engine and limits` link opens a read-only sheet of what is known
/// of the model in use, in the words `/status` and ACP's `/settings` use.
#[test]
fn the_limits_link_shows_the_shared_facts() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let mut sheet = sheet(&cfg);
    let link = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == LIMITS)
        .map(|row| row.kind.clone());
    assert_eq!(
        link,
        Some(RowKind::Link {
            value: "OpenAI · 128,000 tokens".to_string()
        })
    );
    sheet.sheet_mut().set_focus(LIMITS);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert_eq!(sheet.sheet().title(), "gpt-test engine and limits");
    let model: ModelRef = "openai:gpt-test".parse().unwrap();
    let facts = agent::model_facts::ModelFacts::for_model(&model, &cfg);
    let expected: Vec<(String, Option<String>)> = agent::present::model_fact_rows(&facts)
        .into_iter()
        .map(|row| (row.field, Some(row.value)))
        .collect();
    let shown: Vec<(String, Option<String>)> = sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| match &row.kind {
            RowKind::Value { value, .. } => (row.label.clone(), value.clone()),
            other => panic!("a fact, not {other:?}"),
        })
        .collect();
    assert_eq!(shown, expected);
}

/// While a provider's list loads or after it failed, its group says so on
/// one `Provider` row (a failure in `err`) that opens its details; the
/// other provider's models stay. A key that is missing never starts a
/// fetch.
#[test]
fn a_list_that_is_loading_or_failed_says_so() {
    let mut cfg = Arc::new(in_use("openai:gpt-test"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    // With a key to ask with (the cloud with none says so, whatever its list
    // holds), the list's own words show.
    let mut keyed = in_use("openai:gpt-test");
    keyed.set_resolved_key(&ProviderName::openai(), Some("k".into()));
    let keyed = Arc::new(keyed);
    let mut sheet = sheet(&cfg);
    *sheet.providers[1].state.lock().unwrap() = ModelListState::Loading;
    sheet.refresh(&keyed, &keyed);
    assert_eq!(
        ids(&sheet),
        ["model:anthropic:claude-test", "provider:openai"],
        "no settings link while nothing is listed"
    );
    let row = &sheet.sheet().rows()[1];
    assert_eq!(
        row.kind,
        RowKind::Link {
            value: "loading models…".to_string()
        }
    );
    assert_eq!(row.group.as_deref(), Some("openai"));
    assert!(!row.failed);

    *sheet.providers[1].state.lock().unwrap() = ModelListState::Error("down".into());
    sheet.refresh(&keyed, &keyed);
    let row = &sheet.sheet().rows()[1];
    assert_eq!(
        row.kind,
        RowKind::Link {
            value: "down".to_string()
        }
    );
    assert!(row.failed);

    // `enter` on it opens that provider's details.
    sheet.sheet_mut().set_focus("provider:openai");
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(
        &sheet.sub,
        Some(ModelSubScreen::Provider(form)) if form.provider() == Some(&ProviderName::openai())
    ));
    assert_eq!(sheet.sheet().title(), "openai");

    let state = Arc::new(Mutex::new(ModelListState::Loading));
    assert!(spawn_models_fetch(
        Arc::clone(&state),
        &ProviderName::openai(),
        &cfg,
        ActionWords::Tui
    )
    .is_none());
    assert!(matches!(
        &*state.lock().unwrap(),
        ModelListState::Error(problem) if problem.summary == "No API key: ctrl+e to add one."
    ));
}

/// The sheet is interactive, so a stalled endpoint must become a visible
/// error rather than an indefinite "loading models…". Before the deadline
/// existed there was none at all — and for a localhost `base_url`
/// `list_models` also probes several native metadata paths in series through
/// the retry wrapper, so the row could sit loading for minutes.
#[tokio::test]
async fn a_stalled_endpoint_becomes_a_timeout_error_not_a_permanent_loading_row() {
    // A listener that accepts and never replies. Inlined rather than shared:
    // the providers crate's equivalent helper is `#[cfg(test)]`, so it does
    // not cross the crate boundary.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind stalling listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });

    let mut cfg = Config::default();
    cfg.providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some(format!("http://{addr}"));
    cfg.set_resolved_key(&ProviderName::openai(), Some("k".into()));

    let state = Arc::new(Mutex::new(ModelListState::Loading));
    let handle = spawn_models_fetch_within(
        Arc::clone(&state),
        &ProviderName::openai(),
        &cfg,
        ActionWords::Tui,
        std::time::Duration::from_millis(120),
    )
    .expect("an api key is configured, so the fetch starts");
    handle.await.expect("fetch task completes");

    let guard = state.lock().recover_poisoned();
    match &*guard {
        ModelListState::Error(problem) => {
            assert!(
                problem.summary.starts_with("No answer from "),
                "{problem:?}"
            );
            assert!(
                problem.summary.contains(&addr.to_string()),
                "the summary must name the unreachable endpoint: {problem:?}"
            );
        }
        other => panic!("expected a timeout error, got {other:?}"),
    }
}

/// A limit learned from a refusal for memory shows as the input limit with
/// its source, in the words `/status` and ACP's `/settings` use.
#[test]
fn the_limits_sheet_shows_a_learned_memory_limit() {
    let mut cfg = Arc::new(in_use("openai:gpt-memory"));
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let model: ModelRef = "openai:gpt-memory".parse().unwrap();
    agent::providers::resolve_model(&model, &cfg).memory_limit(Some(13_000));
    let mut sheet = sheet(&cfg);
    sheet.sheet_mut().set_focus(LIMITS);
    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let input = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.label == "Input limit")
        .and_then(|row| match &row.kind {
            RowKind::Value { value, .. } => value.clone(),
            _ => None,
        });
    assert_eq!(
        input.as_deref(),
        Some("13,000 tokens, learned from an out-of-memory refusal")
    );
}

/// Answer every request on a loopback port with a model list, and report the
/// headers of each one, so a test sees what the sheet's fetch actually sent.
async fn serve_model_list() -> (String, Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind model-list listener");
    let addr = listener.local_addr().expect("listener addr");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let seen = Arc::clone(&seen);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let read = socket.read(&mut buf).await.unwrap_or(0);
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..read]).to_ascii_lowercase());
                let body = r#"{"data":[{"id":"local-model"}]}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), requests)
}

/// A provider with a custom `base_url` and no key is asked for its models:
/// local servers need no key, so the sheet must not refuse them with "No API
/// key" before sending anything (#194), and the request carries no credential.
#[tokio::test]
async fn a_keyless_custom_endpoint_is_asked_for_its_models() {
    for provider in [ProviderName::anthropic(), ProviderName::openai()] {
        let (base_url, requests) = serve_model_list().await;
        let mut cfg = Config::default();
        cfg.providers.entry(provider.clone()).or_default().base_url = Some(base_url);
        assert!(cfg.api_key(&provider).is_none());

        let state = Arc::new(Mutex::new(ModelListState::Loading));
        let handle = spawn_models_fetch(Arc::clone(&state), &provider, &cfg, ActionWords::Tui)
            .expect("a keyless custom endpoint starts the fetch");
        handle.await.expect("fetch task completes");

        assert!(
            matches!(&*state.lock().unwrap(), ModelListState::Loaded(ids) if ids == &["local-model"]),
            "{provider}: {:?}",
            state.lock().unwrap()
        );
        let requests = requests.lock().unwrap();
        assert!(!requests.is_empty(), "{provider}: nothing was sent");
        for request in requests.iter() {
            assert!(!request.contains("authorization:"), "{provider}: {request}");
            assert!(!request.contains("x-api-key:"), "{provider}: {request}");
        }
    }
}
