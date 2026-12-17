//! Startup notices, a save to the global document, and the web search plugins.

use super::*;

/// The boot's one-time notices (an ignored `api_key:` line, say) reach the first reply and no other.
#[tokio::test]
async fn startup_notices_are_taken_once() {
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(Config::default()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    assert!(state.take_startup_notices().is_empty());
    state.set_startup_notices(vec![
        "`api_key` in /home/me/.lulu/config.yaml (Groq) is ignored: lulu does not read it, and \
         drops the line the next time it saves this file. Enter the key in /provider."
            .to_string(),
    ]);
    assert_eq!(state.take_startup_notices().len(), 1);
    assert!(
        state.take_startup_notices().is_empty(),
        "shown once, then gone"
    );
}

/// A `--save` settles the global document with what the write put on disk: the
/// mark another process saved is the document's now, and the claims the write
/// acted on are over.
#[tokio::test]
async fn a_save_settles_the_global_document() {
    use agent::credentials::SecretString;
    let dir = std::env::temp_dir().join(format!(
        "lulu-acp-settle-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since_epoch| since_epoch.as_nanos())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.yaml");
    let y = ProviderName::new("Y").unwrap();
    let section = agent::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        base_url: Some("http://localhost:2/v1".to_string()),
        ..Default::default()
    };
    let mut seed = Config::default();
    seed.providers.insert(y.clone(), section);
    agent::config::save_config_to_path(&file, &seed).unwrap();

    // This server loaded the file (Y without a key) and holds a claim.
    let mut loaded = agent::config::read_config_file(&file).unwrap();
    loaded.claim_key_mark(&ProviderName::openai());
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(Config::default()),
        global_config: GlobalConfig::new(Arc::new(loaded), file.clone()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    // Another process enters Y's key, then this one saves a default.
    let mut other = agent::config::read_config_file(&file).unwrap();
    other.apply_key_change(&y, Some(SecretString::from("k".to_string())));
    agent::config::save_config_to_path(&file, &other).unwrap();
    state
        .save_default("conversation", |config| {
            config.profile = Some("claude".to_string());
        })
        .await;

    let document = state.config_files.global_config.lock().unwrap();
    assert!(
        document.providers[&y].has_keyring_secret,
        "the mark as written"
    );
    assert_eq!(
        document.save_base.changed_this_session,
        agent::config::schema::SessionChanges::default()
    );
    drop(document);
    std::fs::remove_dir_all(dir).ok();
}

/// A global plugin `name` in the Lulu home `home` whose server `local`
/// serves `web_search` (the folder is read; nothing is started).
fn search_plugin(home: &std::path::Path, name: &str) -> std::path::PathBuf {
    let dir = home.join("plugins").join(name);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    let schema = "https://agent-plugins.org/schemas/1.0.0";
    std::fs::write(
        dir.join("plugin.json"),
        serde_json::json!({"$schema": format!("{schema}/plugin.schema.json"), "name": name})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("mcp.json"),
        serde_json::json!({"$schema": format!("{schema}/mcp.schema.json"),
            "mcpServers": {"local": {"type": "stdio", "command": "server"}}})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        serde_json::json!({"protocol": 1, "tools": {"web_search": {
            "server": "local", "tool": "search", "args": {"query": "q"}}}})
        .to_string(),
    )
    .unwrap();
    dir
}

/// `/websearch` lists the plugins that claim `web_search` with where each
/// stands, and `/websearch <name>` chooses one through the agent's flow (the
/// TUI's `enter`): the chosen plugin is on and the other claimant off.
#[tokio::test]
async fn websearch_lists_the_search_plugins_and_chooses_one_by_name() {
    use capability_plugins::PluginsConfigExt as _;
    let home = std::env::temp_dir().join(format!("lulu-acp-websearch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let alpha = search_plugin(&home, "alpha-search");
    search_plugin(&home, "beta-search");
    let registry = agent::Registry::new();
    let plugins: Arc<dyn Capability> = Arc::new(
        capability_plugins::PluginsCapability::with_storage(agent::StorageDirs::at(&home))
            .without_sandbox(),
    );
    registry.register(move |_| Arc::clone(&plugins));
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let cfg = Config::default();
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(cfg.clone()),
        global_config: GlobalConfig::new(Arc::new(cfg), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(registry),
    });
    let session_id = SessionId::new("websearch");

    let shown = websearch_command(&state, &session_id, "websearch", "").await;
    assert!(shown.contains("| plugin | alpha-search |"), "{shown}");
    assert!(shown.contains("| alpha-search | plugin |"), "{shown}");
    assert!(
        shown.contains("| beta-search | plugin · shadowed by alpha-search |"),
        "{shown}"
    );
    assert!(
        !shown.contains("Lulu has no web search of its own"),
        "{shown}"
    );

    let said = websearch_command(&state, &session_id, "websearch", "beta-search").await;
    assert_eq!(said, present::web_search_chosen("beta-search"));
    assert!(state
        .current_config()
        .plugins_off()
        .contains(&alpha.display().to_string()));
    let again = websearch_command(&state, &session_id, "websearch", "beta-search").await;
    assert_eq!(again, present::web_search_already("beta-search"));
    let unknown = websearch_command(&state, &session_id, "websearch", "brave").await;
    assert!(
        unknown.contains("No web search choice is named brave"),
        "{unknown}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

/// The editor's answer to a permission request ends the turn's wait on its
/// user, so the wait is never the call's time; a deny also settles the call.
#[test]
fn the_editors_answer_ends_the_turns_wait() {
    use agent::turn::trace::{NodeKind, NodeStatus};
    for (answer, wait, call) in [
        (
            ApprovalAnswer::AllowOnce,
            NodeStatus::Done,
            NodeStatus::Running,
        ),
        (ApprovalAnswer::Deny, NodeStatus::Denied, NodeStatus::Denied),
    ] {
        let args = serde_json::json!({ "command": "echo hi" });
        let label = agent::capabilities_core::tool_label("bash", &args);
        let mut turn = agent::turn::Transcript::new();
        turn.begin(None);
        for event in [
            AgentEvent::ToolStart {
                name: "bash".into(),
                label: label.clone(),
                args: args.clone(),
                call_id: "c1".into(),
            },
            AgentEvent::ApprovalRequest {
                approval_id: 1,
                tool_name: "bash".into(),
                args: args.clone(),
                label: label.clone(),
                call_id: "c1".into(),
                session_rule: None,
                findings: Vec::new(),
            },
        ] {
            turn.apply(&event);
        }
        settle_answer(&mut turn, "c1", answer);
        let trace = turn.trace();
        let status = |pick: fn(&NodeKind) -> bool| {
            trace.turns[0]
                .nodes
                .iter()
                .find(|node| pick(&node.kind))
                .map(|node| node.status)
        };
        assert_eq!(
            status(|kind| matches!(kind, NodeKind::Waiting { .. })),
            Some(wait),
            "{answer:?}"
        );
        assert_eq!(
            status(|kind| matches!(kind, NodeKind::Tool(_))),
            Some(call),
            "{answer:?}"
        );
    }
}
