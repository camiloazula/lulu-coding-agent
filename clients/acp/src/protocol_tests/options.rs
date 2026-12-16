//! The provider, model, thinking and effort options a session offers, and their saves.

use super::*;

/// A configured provider's name as the editor lists it: a keyless local one and
/// a keyed cloud one, each model labelled `provider · id` and valued
/// `provider:id` (a name with a space included).
async fn named_providers_config() -> Config {
    let mut cfg = Config::default();
    for (name, model) in [("Local Ollama", "qwen3:latest"), ("Groq", "llama-3.3-70b")] {
        // Each provider's own loopback server lists its model: no network.
        let url = serve_model_list(model).await;
        let mut section = agent::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some(url),
            ..Default::default()
        };
        // Groq's model is in the config; the local server's can only come from
        // its live list (its loopback server).
        if name == "Groq" {
            section
                .models
                .insert(model.to_string(), agent::config::ModelSettings::default());
        }
        cfg.providers
            .insert(ProviderName::new(name).unwrap(), section);
    }
    cfg.set_resolved_key(
        &ProviderName::new("Groq").unwrap(),
        Some("sk-secret-CANARY-0123456789".to_string().into()),
    );
    cfg
}

/// A loopback server answering `GET /models` with one model, `id`; its base
/// URL.
async fn serve_model_list(id: &'static str) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind a model-list listener");
    let addr = listener.local_addr().expect("listener address");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let _ = socket.read(&mut buf).await;
                let body = format!(r#"{{"data":[{{"id":"{id}"}}]}}"#);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v1")
}

/// With a keyless local provider and a keyed cloud one, `session/new`
/// advertises a model select with both providers' models, labelled by provider;
/// choosing a model of the one with a space in its name works over the wire,
/// reaches the agent whole and is saved as the default, and the saved config
/// holds no key.
#[tokio::test]
async fn every_named_providers_models_are_offered_and_a_switch_is_saved_without_keys() {
    let ((advertised, after), harness) = run_with(
        Script::new(),
        named_providers_config().await,
        "allow",
        Some("Groq:llama-3.3-70b"),
        async |cx, harness| {
            let response = cx
                .send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            drop(response);
            let advertised = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let after = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    advertised.session_id.clone(),
                    "model",
                    "Local Ollama:qwen3:latest",
                ))
                .block_task()
                .await?;
            Ok((advertised.config_options.unwrap_or_default(), after))
        },
    )
    .await;
    assert_eq!(
        select_choices(&advertised, "model"),
        [
            (
                "Groq:llama-3.3-70b".to_string(),
                "Groq · llama-3.3-70b".to_string()
            ),
            (
                "Local Ollama:qwen3:latest".to_string(),
                "Local Ollama · qwen3:latest".to_string()
            ),
        ]
    );
    assert_eq!(
        option_value(&after.config_options, "model"),
        "Local Ollama:qwen3:latest"
    );
    let saved = std::fs::read_to_string(harness.dir.0.join("config.yaml"))
        .expect("the default model was saved");
    let saved_config = agent::config::read_config_file(&harness.dir.0.join("config.yaml"))
        .expect("the saved config reads");
    assert_eq!(
        saved_config.model.map(|model| model.to_string()).as_deref(),
        Some("Local Ollama:qwen3:latest"),
        "the chosen model is the saved default"
    );
    assert!(
        !saved.contains("sk-secret") && !saved.contains("api_key"),
        "no key reaches the saved config: {saved}"
    );
}

/// A server config whose `openai` provider names the llama.cpp engine, which has
/// an independent thinking switch recorded and reads an effort level, so both
/// are settings there.
fn llamacpp_config() -> Config {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        effort_levels: Some(openai_levels()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    provider.engine = Some(agent::model::EngineChoice::Named(
        agent::model::Engine::LlamaCpp,
    ));
    cfg.providers.insert(ProviderName::openai(), provider);
    cfg
}

/// The ids of the config options, in the order the editor lists them.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn option_ids(options: &[SessionConfigOption]) -> Vec<String> {
    options.iter().map(|o| o.id.0.to_string()).collect()
}

/// On an engine with a thinking switch the editor gets a `thinking` option
/// before the `effort` one; turning it off applies at once to that session,
/// keeps the effort option listed (and its level), and `/thinking` and
/// `/settings` say it in the words every frontend uses.
#[tokio::test]
async fn thinking_is_its_own_option_where_the_engine_has_a_switch() {
    let (options, harness) = run_with(
        Script::new(),
        llamacpp_config(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/effort high").await?;
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    "thinking",
                    "off",
                ))
                .block_task()
                .await?
                .config_options;
            prompt(&cx, &session_id, "/thinking").await?;
            prompt(&cx, &session_id, "/effort low").await?;
            prompt(&cx, &session_id, "/settings").await?;
            Ok(options)
        },
    )
    .await;
    let ids = option_ids(&options);
    let at = |id: &str| ids.iter().position(|known| known == id).unwrap();
    assert!(at("thinking") < at("effort"), "{ids:?}");
    assert_eq!(option_value(&options, "thinking"), "off");
    assert_eq!(
        option_value(&options, "effort"),
        "high",
        "the effort is kept while thinking is off"
    );
    assert!(harness
        .seen
        .lock()
        .unwrap()
        .settings
        .iter()
        .any(|setting| setting.ends_with("=thinking=off")));
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("| current | off |"), "{text}");
    assert!(
        text.contains("Saved as default: effort low for openai; it applies when thinking is on"),
        "{text}"
    );
    assert!(text.contains("| Reasoning | Thinking: off |"), "{text}");
}

/// Where the engine has no switch recorded there is no `thinking` option, a
/// request to turn it off is refused with the reason, `/thinking` says so
/// instead of picking a level, and `/settings` shows only the effort.
#[tokio::test]
async fn thinking_is_refused_where_the_engine_has_no_switch() {
    let (refusal, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let refusal = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    "thinking",
                    "off",
                ))
                .block_task()
                .await;
            prompt(&cx, &session_id, "/thinking off").await?;
            prompt(&cx, &session_id, "/thinking").await?;
            prompt(&cx, &session_id, "/settings").await?;
            Ok(refusal.is_err())
        },
    )
    .await;
    assert!(refusal, "the option is refused");
    assert!(
        harness
            .seen
            .lock()
            .unwrap()
            .settings
            .iter()
            .all(|setting| !setting.contains("thinking")),
        "nothing reaches the agent"
    );
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.matches(agent::present::THINKING_UNSUPPORTED).count() >= 2,
        "{text}"
    );
    assert!(text.contains("| Reasoning | Effort: low |"), "{text}");
}

/// A provider with no effort levels (its protocol cannot be resolved) has no
/// effort to claim: `/settings` shows no Reasoning row for it, not `effort:
/// low`, the same as the status line.
#[tokio::test]
async fn settings_shows_no_effort_for_a_provider_without_effort_levels() {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig::default();
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers
        .insert(ProviderName::new("Stray").unwrap(), provider);
    let ((), harness) = run_with(
        Script::new(),
        cfg,
        "allow",
        Some("Stray:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/settings").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("| Permission mode |"),
        "the table is shown: {text}"
    );
    assert!(!text.contains("| Reasoning |"), "{text}");
    assert!(!text.contains("Effort: low"), "{text}");
}

/// An engine that config does not name is detected in the background. When
/// the agent reports it (a gauge refresh after detection), the editor is sent
/// the refreshed option list, now with a `thinking` option, once: a refresh
/// that changes nothing sends nothing.
#[tokio::test]
async fn the_thinking_option_is_announced_when_a_detected_engine_lands() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let models = serde_json::json!({
        "object": "list",
        "data": [{"id": "alpha", "object": "model", "owned_by": "omlx", "max_model_len": 8192}]
    })
    .to_string();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0_u8; 8192];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{models}",
                models.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        base_url: Some(base_url.clone()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let detect_at = base_url.clone();
    let ((before, after_repeat), harness) = run_with(
        Script::new().on("hello", approval_turn()),
        cfg,
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let usage = || AgentEvent::ContextUsage {
                used_tokens: 0,
                window_tokens: 0,
                split: agent::ContextSplit::default(),
            };
            let thinking_updates = |harness: &Harness| {
                harness
                    .client
                    .lock()
                    .unwrap()
                    .updates
                    .iter()
                    .filter(|update| {
                        matches!(
                            update,
                            SessionUpdate::ConfigOptionUpdate(update)
                                if option_ids(&update.config_options).contains(&"thinking".to_string())
                        )
                    })
                    .count()
            };
            // Not detected yet: a gauge refresh changes nothing.
            harness.events.upgrade().unwrap().send(usage()).await.unwrap();
            prompt(&cx, &session_id, "hello").await?;
            let before = thinking_updates(harness);
            // The engine is detected (as the agent's background reading does),
            // then the agent reports it.
            let found = agent::providers::ensure_detected(
                agent::model::BackendProtocol::OpenAi,
                &detect_at,
                None,
                agent::model::EngineChoice::Auto,
                false,
            )
            .await;
            assert_eq!(found, agent::model::Engine::Omlx);
            harness.events.upgrade().unwrap().send(usage()).await.unwrap();
            // A second refresh finds nothing new to say.
            harness.events.upgrade().unwrap().send(usage()).await.unwrap();
            // A turn through the agent: its events follow the refreshes in
            // the router's one stream, so all three were handled by its end.
            prompt(&cx, &session_id, "hello").await?;
            Ok((before, thinking_updates(harness)))
        },
    )
    .await;
    drop(harness);
    assert_eq!(before, 0, "nothing to announce before the engine is found");
    assert_eq!(after_repeat, 1, "announced once, not once per refresh");
}

/// `/thinking off` saves the state for the model's provider, beside its
/// effort, as the TUI's does.
#[tokio::test]
async fn thinking_saves_the_default() {
    let (config_file, harness) = run_with(
        Script::new(),
        llamacpp_config(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/thinking off").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("Saved as default: thinking off for openai"),
        "{text}"
    );
    assert_eq!(harness.seen.lock().unwrap().refreshes, 1);
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(saved.contains("thinking-switch"), "{saved}");
    assert!(
        saved.contains("      openai: 'off'\n") || saved.contains("      openai: off\n"),
        "{saved}"
    );
}

/// A save that has to wait for another process's save of the config file does
/// not stall the server: the wait happens on a blocking thread, so other tasks
/// keep running while a `/mode` save is held up.
#[tokio::test]
async fn a_save_waiting_for_the_config_lock_does_not_stall_the_runtime() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let longest_gap_ms = Arc::new(AtomicU64::new(0));
    let ticker = {
        let longest_gap_ms = longest_gap_ms.clone();
        tokio::spawn(async move {
            let mut last = std::time::Instant::now();
            loop {
                tokio::time::sleep(Duration::from_millis(20)).await;
                let gap = u64::try_from(last.elapsed().as_millis()).unwrap_or(u64::MAX);
                longest_gap_ms.fetch_max(gap, Ordering::Relaxed);
                last = std::time::Instant::now();
            }
        })
    };
    let ((), _harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            // Another process is saving: the lock is held for a while, then freed.
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(agent::config::lock_path(&harness.dir.0.join("config.yaml")))
                .expect("the lock file opens");
            lock.lock().expect("the lock is free");
            let release = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(800));
                drop(lock);
            });
            prompt(&cx, &session_id, "/mode bypass").await?;
            release.join().expect("the lock holder ends");
            Ok(())
        },
    )
    .await;
    // Let the ticker take its turn after the save, so a stall shows in its gaps.
    tokio::time::sleep(Duration::from_millis(60)).await;
    ticker.abort();
    let gap = longest_gap_ms.load(Ordering::Relaxed);
    assert!(
        gap < 400,
        "the runtime stood still for {gap} ms while a save waited for the lock"
    );
}

/// A server config whose `openai` provider names the oMLX engine, which has a
/// thinking switch and ignores an effort hint (measured, #356).
fn omlx_config() -> Config {
    let mut cfg = llamacpp_config();
    if let Some(provider) = cfg.providers.get_mut(&ProviderName::openai()) {
        provider.engine = Some(agent::model::EngineChoice::Named(
            agent::model::Engine::Omlx,
        ));
    }
    cfg
}

/// #356: on an engine that ignores the effort hint the editor gets no `effort`
/// option (only `thinking`), `/effort` says why and changes nothing, and
/// `/settings` shows only the thinking.
#[tokio::test]
async fn effort_is_not_offered_where_the_engine_ignores_it() {
    let (options, harness) = run_with(
        Script::new(),
        omlx_config(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/effort high").await?;
            prompt(&cx, &session_id, "/settings").await?;
            // A stale editor list may still send the option: refused with the reason.
            let stale = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    "effort",
                    "high",
                ))
                .block_task()
                .await;
            assert!(stale.is_err(), "an effort is refused where it is ignored");
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    "thinking",
                    "off",
                ))
                .block_task()
                .await?
                .config_options;
            Ok(options)
        },
    )
    .await;
    let ids = option_ids(&options);
    assert!(ids.iter().any(|id| id == "thinking"), "{ids:?}");
    assert!(!ids.iter().any(|id| id == "effort"), "{ids:?}");
    assert!(!harness
        .seen
        .lock()
        .unwrap()
        .settings
        .iter()
        .any(|setting| setting.contains("=effort=")));
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains(agent::present::EFFORT_IGNORED),
        "the command says why: {text}"
    );
    assert!(!text.contains("effort:"), "{text}");
}

/// #356, line 2: the editor's `effort` select lists the model's published
/// levels; a level kept from another model shows as the nearest it takes (the
/// select never holds a value that is not an option), and `/effort` refuses
/// the others naming the ones it has.
#[tokio::test]
async fn effort_options_are_the_models_published_levels() {
    let mut cfg = llamacpp_config();
    // A default the model lacks: the select must show the nearest it takes.
    cfg.set_effort(&ProviderName::openai(), "high");
    if let Some(provider) = cfg.providers.get_mut(&ProviderName::openai()) {
        provider.base_url = Some("http://127.0.0.1:9/acp-effort-listed".to_string());
    }
    agent::providers::engine::seed_listed_effort_levels(
        agent::BackendProtocol::OpenAi,
        &agent::providers::resolver::resolved_base_url(&ProviderName::openai(), &cfg),
        "alpha",
        vec!["low", "medium", "xhigh"],
    );
    let (options, harness) = run_with(
        Script::new(),
        cfg,
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/effort max").await?;
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    "thinking",
                    "on",
                ))
                .block_task()
                .await?
                .config_options;
            Ok(options)
        },
    )
    .await;
    let effort = options
        .iter()
        .find(|option| option.id.0.as_ref() == "effort")
        .expect("an effort option");
    let choices = format!("{:?}", effort.kind);
    for level in ["low", "medium", "xhigh"] {
        assert!(choices.contains(level), "{level}: {choices}");
    }
    for level in ["none", "high", "max"] {
        assert!(
            !choices.contains(&format!("\"{level}\"")),
            "{level}: {choices}"
        );
    }
    // The configured `high` is not one of them: it shows as `medium`, the level
    // the request sends.
    assert_eq!(option_value(&options, "effort"), "medium");
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("low, medium, xhigh"), "{text}");
    assert!(
        harness
            .seen
            .lock()
            .unwrap()
            .settings
            .iter()
            .all(|setting| !setting.contains("=effort=")),
        "nothing reaches the agent"
    );
}

/// #356, line 4: an engine that reads the hint but whose levels lulu cannot
/// tell (nothing published, nothing declared) gets no `effort` option; `/effort`
/// and a stale request say how to get one; declaring levels lists them.
#[tokio::test]
async fn effort_is_not_offered_where_lulu_cannot_back_it() {
    let mut cfg = llamacpp_config();
    if let Some(provider) = cfg.providers.get_mut(&ProviderName::openai()) {
        provider.effort_levels = None;
    }
    let (options, harness) = run_with(
        Script::new(),
        cfg,
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/effort high").await?;
            let stale = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    "effort",
                    "high",
                ))
                .block_task()
                .await;
            assert!(stale.is_err(), "a level nothing backs is refused");
            let options = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    "thinking",
                    "on",
                ))
                .block_task()
                .await?
                .config_options;
            Ok(options)
        },
    )
    .await;
    let ids = option_ids(&options);
    assert!(ids.iter().any(|id| id == "thinking"), "{ids:?}");
    assert!(!ids.iter().any(|id| id == "effort"), "{ids:?}");
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains(agent::present::EFFORT_UNKNOWN), "{text}");
    assert!(
        harness
            .seen
            .lock()
            .unwrap()
            .settings
            .iter()
            .all(|setting| !setting.contains("=effort=")),
        "nothing reaches the agent"
    );
}
