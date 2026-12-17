//! The model picker: the live list, the config, custom endpoints and named providers.

use super::*;

/// Zed renders config options in place of `modes` once an agent provides
/// any, so the permission mode is an option too, and every option carries
/// the category the editor places it by. A single configured model is still
/// shown: the picker is where a user looks to see what is answering.
#[tokio::test]
async fn config_options_carry_mode_model_and_effort_with_categories() {
    use crate::SessionConfigOptionCategory as Category;
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        effort_levels: Some(declared_levels(agent::BackendProtocol::OpenAi)),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: Some("openai:alpha".parse().unwrap()),
        cfg: Arc::new(cfg),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let options = state.config_options("");
    let ids: Vec<&str> = options.iter().map(|option| option.id.0.as_ref()).collect();
    assert_eq!(ids, ["mode", "model", "effort", "profile"]);
    let category = |id: &str| {
        options
            .iter()
            .find(|option| option.id.0.as_ref() == id)
            .and_then(|option| option.category.clone())
    };
    assert_eq!(category("mode"), Some(Category::Mode));
    assert_eq!(category("model"), Some(Category::Model));
    assert_eq!(category("effort"), Some(Category::ThoughtLevel));
    assert_eq!(category("profile"), None);
    let SessionConfigKind::Select(mode) = options[0].kind.clone() else {
        panic!("mode is a select");
    };
    assert_eq!(
        mode.current_value.0.as_ref(),
        "auto",
        "a session that chose nothing is at the configured default, auto when none is set"
    );
    assert!(state
        .set_config_option("", "mode", "not-a-mode".to_string())
        .await
        .is_err());
}

/// The picker lists what the endpoint offers, not only the config's entries:
/// the live list, the configured models and the selection merge, deduped.
#[tokio::test]
async fn the_model_picker_merges_the_live_list_with_the_config() {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig::default();
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: Some("openai:alpha".parse().unwrap()),
        cfg: Arc::new(cfg),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    state.set_live_models(
        ProviderName::openai(),
        vec![
            "qwen3:latest".to_string(),
            "alpha".to_string(),
            "beta".to_string(),
        ],
    );
    let option = state
        .config_options("")
        .into_iter()
        .find(|option| option.id.0.as_ref() == "model")
        .expect("model option");
    let SessionConfigKind::Select(select) = option.kind else {
        panic!("model config must be a select option");
    };
    let SessionConfigSelectOptions::Ungrouped(choices) = select.options else {
        panic!("model choices must be ungrouped");
    };
    let values: Vec<&str> = choices
        .iter()
        .map(|choice| choice.value.0.as_ref())
        .collect();
    assert_eq!(
        values,
        ["openai:alpha", "openai:beta", "openai:qwen3:latest"]
    );
    assert_eq!(select.current_value.0.as_ref(), "openai:alpha");
}

/// A provider with a custom `base_url` and no key still lists its models in
/// the picker: local servers need no key, so the refresh must ask
/// them rather than skip the provider.
#[tokio::test]
async fn the_model_picker_lists_a_keyless_custom_endpoint() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind model-list listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let _ = socket.read(&mut buf).await;
                let body = r#"{"data":[{"id":"local-model"}]}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });

    let mut cfg = Config::default();
    cfg.providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some(format!("http://{addr}"));
    assert!(cfg.api_key(&ProviderName::openai()).is_none());
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(cfg),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    state.refresh_live_models_within(LOOPBACK_TIMEOUT).await;
    let option = state
        .config_options("")
        .into_iter()
        .find(|option| option.id.0.as_ref() == "model")
        .expect("model option");
    let SessionConfigKind::Select(select) = option.kind else {
        panic!("model config must be a select option");
    };
    let SessionConfigSelectOptions::Ungrouped(choices) = select.options else {
        panic!("model choices must be ungrouped");
    };
    let values: Vec<&str> = choices
        .iter()
        .map(|choice| choice.value.0.as_ref())
        .collect();
    assert!(values.contains(&"openai:local-model"), "{values:?}");
    // The official Anthropic cloud has no key, so it is not asked.
    assert!(values.iter().all(|value| !value.starts_with("anthropic:")));
}

/// Every configured provider is asked for its models, and the picker lists
/// each provider's under its own name; both protocols' providers coexist.
#[tokio::test]
async fn the_model_picker_lists_every_configured_providers_models() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    async fn serve_models(ids: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind model-list listener");
        let addr = listener.local_addr().expect("listener addr");
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let _ = socket.read(&mut buf).await;
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{ids}",
                        ids.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    let mut cfg = Config::default();
    for (name, protocol, url) in [
        (
            "Local Ollama",
            agent::BackendProtocol::OpenAi,
            serve_models(r#"{"data":[{"id":"qwen3:latest"}]}"#).await,
        ),
        (
            "Lab Server",
            agent::BackendProtocol::OpenAi,
            serve_models(r#"{"data":[{"id":"lab-model"}]}"#).await,
        ),
        (
            "Work Claude",
            agent::BackendProtocol::Anthropic,
            serve_models(r#"{"data":[{"id":"claude-x","type":"model"}]}"#).await,
        ),
    ] {
        cfg.providers.insert(
            ProviderName::new(name).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(protocol),
                base_url: Some(url),
                ..Default::default()
            },
        );
    }
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: Some("Lab Server:lab-model".parse().unwrap()),
        cfg: Arc::new(cfg),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    state.refresh_live_models_within(LOOPBACK_TIMEOUT).await;
    let option = state
        .config_options("")
        .into_iter()
        .find(|option| option.id.0.as_ref() == "model")
        .expect("model option");
    let SessionConfigKind::Select(select) = option.kind else {
        panic!("model config must be a select option");
    };
    let SessionConfigSelectOptions::Ungrouped(choices) = select.options else {
        panic!("model choices must be ungrouped");
    };
    let values: Vec<&str> = choices
        .iter()
        .map(|choice| choice.value.0.as_ref())
        .collect();
    for expected in [
        "Local Ollama:qwen3:latest",
        "Lab Server:lab-model",
        "Work Claude:claude-x",
    ] {
        assert!(values.contains(&expected), "{expected} missing: {values:?}");
    }
}

/// A provider's name may carry spaces. The picker lists its models under it, a
/// select value naming it reaches the agent whole, and the reasoning-effort
/// option follows its protocol.
#[tokio::test]
async fn a_provider_name_with_a_space_is_listed_selected_and_has_effort_levels() {
    let ollama = ProviderName::new("Local Ollama").unwrap();
    let mut cfg = Config::default();
    let mut section = agent::config::schema::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        base_url: Some("http://127.0.0.1:9/v1".to_string()),
        effort_levels: Some(declared_levels(agent::BackendProtocol::OpenAi)),
        ..Default::default()
    };
    section.models.insert(
        "qwen3:latest".to_string(),
        agent::model::ModelSettings::default(),
    );
    cfg.providers.insert(ollama.clone(), section);
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: Some(ModelRef::new(ollama.clone(), "qwen3:latest")),
        cfg: Arc::new(cfg),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let options = state.config_options("");
    let select_values = |id: &str| -> Vec<String> {
        let option = options
            .iter()
            .find(|option| option.id.0.as_ref() == id)
            .unwrap_or_else(|| panic!("{id} option"));
        let SessionConfigKind::Select(select) = &option.kind else {
            panic!("{id} must be a select");
        };
        let SessionConfigSelectOptions::Ungrouped(choices) = &select.options else {
            panic!("{id} choices must be ungrouped");
        };
        choices
            .iter()
            .map(|choice| choice.value.0.to_string())
            .collect()
    };
    assert!(select_values("model").contains(&"Local Ollama:qwen3:latest".to_string()));
    assert_eq!(
        select_values("effort"),
        agent::providers::effort_level_names(agent::BackendProtocol::OpenAi)
    );

    // Choosing it sends the agent the whole name.
    let choose = state.set_config_option("", "model", "Local Ollama:other".to_string());
    let agent = async {
        let Some(AgentOp::SetModel { model, reply, .. }) = op_rx.recv().await else {
            panic!("expected a model switch");
        };
        assert_eq!(model.provider, ollama);
        assert_eq!(model.id, "other");
        let _ = reply.send(Ok(Some(model)));
    };
    let (result, ()) = tokio::join!(choose, agent);
    result.expect("the switch lands");
}

/// One provider that cannot be reached does not take the others' models with
/// it, and `/model` lists them grouped under each provider's name.
#[tokio::test]
async fn an_unreachable_provider_keeps_the_others_and_model_groups_by_provider() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind model-list listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let _ = socket.read(&mut buf).await;
                let body = r#"{"data":[{"id":"qwen3:latest"}]}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    let mut cfg = Config::default();
    for (name, url) in [
        ("Local Ollama", format!("http://{addr}/v1")),
        // Nothing listens here.
        ("Dead Server", "http://127.0.0.1:9/v1".to_string()),
        // A name that begins another's: the groups still come out in name order.
        ("Dead", "http://127.0.0.1:9/v1".to_string()),
    ] {
        cfg.providers.insert(
            ProviderName::new(name).unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some(url),
                ..Default::default()
            },
        );
    }
    for name in ["Dead Server", "Dead"] {
        cfg.providers
            .get_mut(&ProviderName::new(name).unwrap())
            .unwrap()
            .models
            .insert("kept".to_string(), agent::config::ModelSettings::default());
    }
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(cfg),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    state.refresh_live_models_within(LOOPBACK_TIMEOUT).await;
    let text = model_command(&state, "").await;
    // Each provider's group, its models as `provider:id`.
    let short = text.find("### Dead\n").expect("a group each");
    let dead = text.find("### Dead Server").expect("a group each");
    let local = text.find("### Local Ollama").expect("a group each");
    assert!(short < dead && dead < local, "in name order: {text}");
    assert!(text.contains("- `Dead:kept`"), "{text}");
    assert!(text.contains("- `Dead Server:kept`"), "{text}");
    assert!(
        text.contains("- `Local Ollama:qwen3:latest`"),
        "the reachable provider's models survive: {text}"
    );
}

/// How long a loopback server gets to list its models in a test: far past what
/// it takes, so a busy machine does not turn a slow answer into a failure (the
/// picker's own budget is for a person waiting).
const LOOPBACK_TIMEOUT: Duration = Duration::from_mins(1);
