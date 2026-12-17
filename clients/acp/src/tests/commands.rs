//! Commands and config options: their lists, aliases, help, and what a selection refuses.

use super::*;

#[test]
fn bang_shell_command_trims_and_strips_marker() {
    assert_eq!(bang_shell_command("!pwd", false), Some("pwd"));
    assert_eq!(bang_shell_command("  !printf hi", false), Some("printf hi"));
    assert_eq!(bang_shell_command("hello", false), None);
}

/// `/provider` lists the configured providers read-only, in the TUI list's
/// words, and says where to change them; keys are never shown.
#[tokio::test]
async fn provider_lists_the_configured_providers_read_only() {
    let state = |cfg: Config| {
        let (op_tx, _op_rx) = mpsc::channel(1);
        let (_event_tx, event_rx) = mpsc::channel(1);
        AcpState::new(StateSeed {
            op_tx,
            event_rx,
            model: None,
            cfg: Arc::new(cfg.clone()),
            global_config: GlobalConfig::new(Arc::new(cfg), scratch_config()),
            memory: test_memory(),
            registry: Arc::new(agent::Registry::new()),
        })
    };
    let none = format_providers(&state(Config::default()).current_config());
    assert!(none.contains("No providers yet"), "{none}");

    let mut cfg = Config::default();
    cfg.providers.insert(
        ProviderName::new("Groq").unwrap(),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".to_string()),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(
        &ProviderName::new("Groq").unwrap(),
        Some("sk-secret".to_string().into()),
    );
    cfg.providers.insert(
        ProviderName::new("Local").unwrap(),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://localhost:11434/v1".to_string()),
            engine: Some(agent::model::EngineChoice::Named(
                agent::model::Engine::Ollama,
            )),
            ..Default::default()
        },
    );
    // A key a project config took away is named, as the TUI's Providers tab does.
    cfg.set_resolved_key(
        &ProviderName::new("Local").unwrap(),
        Some("sk-secret-2".to_string().into()),
    );
    cfg.providers
        .get_mut(&ProviderName::new("Local").unwrap())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: "/work/repo/.lulu/config.yaml".into(),
        changed: vec!["base_url"],
        had_key: true,
    });
    let shown = format_providers(&state(cfg).current_config());
    assert!(
        shown.contains(
            "| Local | openai-compatible | http://localhost:11434/v1 | Ollama | key not used (project config) |"
        ),
        "{shown}"
    );
    assert!(
        shown.contains(
            "| Groq | openai-compatible | https://api.groq.com/openai/v1 | auto | API key set |"
        ),
        "{shown}"
    );
    assert!(!shown.contains("sk-secret"), "{shown}");
    assert!(!shown.contains("sk-secret-2"), "{shown}");
    assert!(shown.contains("TUI Providers tab"), "{shown}");
}

/// `/websearch` with no search plugin installed: off, no plugin in use, and
/// the sentence that names the command that adds one. Lulu ships no search
/// of its own, so the registry holds nothing to list.
#[tokio::test]
async fn websearch_says_when_no_plugin_is_installed() {
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let cfg = Config::default();
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(cfg.clone()),
        global_config: GlobalConfig::new(Arc::new(cfg), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });
    let shown = format_web_search(&state.current_config(), &state.registry, &[]);
    assert!(shown.contains("| web search | off |"), "{shown}");
    assert!(shown.contains("| plugin | none |"), "{shown}");
    assert!(
        shown.contains(
            "Lulu has no web search of its own. Add a plugin with `lulu plugin add lulu-tavily`"
        ),
        "{shown}"
    );
    assert!(shown.contains("/websearch"), "{shown}");
}

#[test]
fn bang_shell_with_images_stays_in_the_model_path() {
    assert_eq!(
        bang_shell_command("!describe this image", true),
        None,
        "an attached image must keep bang-prefixed text in the model turn"
    );
}

#[test]
fn command_parts_parse_bare_slash_command() {
    assert_eq!(
        command_parts("  /status now "),
        Some(("status".to_string(), "now".to_string()))
    );
    assert_eq!(command_parts("/"), None);
    assert_eq!(command_parts("hello"), None);
}

/// The builtin table claims its names and aliases first: an agent's
/// command of the same name, or one named as an alias, is not listed again.
#[test]
fn merge_command_lists_lists_the_table_once() {
    let merged = merge_command_lists(vec![
        SlashCommandSpec::new("clear", "Clear"),
        SlashCommandSpec::new("model", "Agent duplicate"),
        SlashCommandSpec::new("help", "List available commands"),
        SlashCommandSpec::new("deploy", "A skill"),
    ]);
    let names = merged
        .iter()
        .map(|command| command.name.as_str())
        .collect::<Vec<_>>();

    for name in [
        "clear", "model", "mode", "effort", "resume", "keys", "deploy",
    ] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    assert!(!names.contains(&"help"), "`/help` is `/keys`'s alias");
    assert_eq!(names.iter().filter(|name| **name == "model").count(), 1);
    let model = merged
        .iter()
        .find(|command| command.name == "model")
        .expect("model command exists");
    assert_eq!(
        model.description,
        agent::commands::Builtin::Model.description()
    );
    assert_eq!(model.input_hint.as_deref(), Some("provider:model"));
    let mode = merged
        .iter()
        .find(|command| command.name == "mode")
        .expect("mode command exists");
    assert_eq!(mode.aliases, ["permissions"]);
}

/// `/project` is the terminal's and the app's (`CommandScope::TuiAndApp`): an
/// editor manages its own folders, so ACP never lists it, and the name stays
/// free for an agent's own command of that name.
#[test]
fn merge_command_lists_leaves_out_project() {
    let merged = merge_command_lists(Vec::new());
    assert!(merged.iter().all(|command| command.name != "project"));
    assert!(!advertised_command_names(Vec::new()).contains(&"project".to_string()));
    let with_skill = merge_command_lists(vec![SlashCommandSpec::new("project", "A skill")]);
    assert!(with_skill
        .iter()
        .any(|command| command.name == "project" && command.description == "A skill"));
}

#[test]
fn command_help_is_sectioned_not_a_table() {
    let help = format_command_help(&[
        SlashCommandSpec::new("status", "Status"),
        SlashCommandSpec::new("model", "Model").input_hint("provider:model"),
        SlashCommandSpec::new("mcp", "MCP"),
        SlashCommandSpec::new("websearch", "Web search"),
        SlashCommandSpec::new("custom", "Custom"),
    ]);

    assert!(help.starts_with("**Commands**"));
    assert!(help.contains("**Common**"));
    assert!(help.contains("- `/status` - Status"));
    assert!(help.contains("**Configure**"));
    assert!(help.contains("`provider:model`"));
    assert!(help.contains("**Capabilities**"));
    assert!(help.contains("**Web**"));
    assert!(help.contains("**Skills**"));
    assert!(help.contains("**Input**"));
    assert!(!help.contains("| Command |"));
}

#[test]
fn available_commands_expose_hints_and_aliases() {
    let commands = merge_command_lists(Vec::new());
    let available = available_commands(&commands);

    let model = available
        .iter()
        .find(|command| command.name == "model")
        .expect("model is advertised");
    assert!(matches!(
        model.input,
        Some(AvailableCommandInput::Unstructured(ref input))
            if input.hint == "provider:model"
    ));
    let quit = available
        .iter()
        .find(|command| command.name == "quit")
        .expect("exit alias is advertised");
    assert!(quit.description.starts_with("Alias for /exit"));
}

#[tokio::test]
async fn aliases_route_to_canonical_commands_and_unknown_slashes_remain_prompts() {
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
    *state.commands.known.lock().unwrap() = merge_command_lists(Vec::new());

    assert_eq!(
        state.commands.parse("/quit"),
        Some(("exit".to_string(), String::new()))
    );
    assert_eq!(
        state.commands.parse("/websearch"),
        Some(("websearch".to_string(), String::new()))
    );
    // One command for web search: no provider has one of its own.
    for provider in ["/ddg", "/duckduckgo", "/exa", "/tavily", "/langsearch"] {
        assert_eq!(state.commands.parse(provider), None, "{provider}");
    }
    assert_eq!(state.commands.parse("/tmp/report.pdf"), None);
    assert_eq!(state.commands.parse("/not-a-command explain this"), None);
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn invalid_config_selections_return_protocol_errors_without_agent_ops() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: Some("anthropic:test".parse().unwrap()),
        cfg: Arc::new(Config::default()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });

    assert!(state
        .set_config_option("", "model", "openai:".to_string())
        .await
        .is_err());
    assert!(state
        .set_config_option("", "profile", "not-a-profile".to_string())
        .await
        .is_err());
    assert!(state
        .set_config_option("", "unknown", "value".to_string())
        .await
        .is_err());
    assert!(matches!(
        op_rx.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn unset_model_hides_and_rejects_reasoning_effort() {
    let (op_tx, mut op_rx) = mpsc::channel(1);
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

    assert!(state
        .config_options("")
        .iter()
        .all(|option| option.id.0.as_ref() != "effort"));
    assert!(state
        .set_config_option("", "effort", "low".to_string())
        .await
        .is_err());
    assert!(matches!(
        op_rx.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn unset_model_selector_advertises_its_placeholder_as_a_choice() {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig::default();
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    provider
        .models
        .insert("beta".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);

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

    let option = state
        .config_options("")
        .into_iter()
        .find(|option| option.id.0.as_ref() == "model")
        .expect("multiple configured models advertise a selector");
    let SessionConfigKind::Select(select) = option.kind else {
        panic!("model config must be a select option");
    };
    let SessionConfigSelectOptions::Ungrouped(choices) = select.options else {
        panic!("model choices must be ungrouped");
    };

    assert_eq!(select.current_value.0.as_ref(), "");
    assert_eq!(choices[0].value.0.as_ref(), "");
    assert_eq!(choices[0].name, "Choose a model…");
    assert!(choices
        .iter()
        .any(|choice| choice.value == select.current_value));
    assert_eq!(
        choices
            .iter()
            .map(|choice| choice.value.0.as_ref())
            .collect::<Vec<_>>(),
        vec!["", "openai:alpha", "openai:beta"]
    );
}

#[tokio::test]
async fn unset_model_with_one_configured_model_still_advertises_selector() {
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig::default();
    provider
        .models
        .insert("only".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);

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

    let option = state
        .config_options("")
        .into_iter()
        .find(|option| option.id.0.as_ref() == "model")
        .expect("an unset model must expose its sole configured choice");
    let SessionConfigKind::Select(select) = option.kind else {
        panic!("model config must be a select option");
    };
    let SessionConfigSelectOptions::Ungrouped(choices) = select.options else {
        panic!("model choices must be ungrouped");
    };

    assert_eq!(select.current_value.0.as_ref(), "");
    assert_eq!(
        choices
            .iter()
            .map(|choice| choice.value.0.as_ref())
            .collect::<Vec<_>>(),
        vec!["", "openai:only"]
    );
    assert!(choices
        .iter()
        .any(|choice| choice.value == select.current_value));
}

/// A project config that lists a model with no setting of its own (`models:
/// {qwen3: {}}`) still has it in the picker: the project merge filters a model's
/// fields, never the entry.
#[tokio::test]
async fn a_model_a_project_lists_without_settings_is_in_the_picker() {
    let dir = std::env::temp_dir().join(format!("lulu-acp-project-model-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp dir");
    let global = dir.join("global.yaml");
    let project = dir.join("project.yaml");
    std::fs::write(
        &global,
        "providers:\n  openai:\n    base_url: http://127.0.0.1:1/v1\n    models:\n      mine: {}\n",
    )
    .expect("the global config");
    std::fs::write(
        &project,
        "providers:\n  openai:\n    models:\n      qwen3: {}\n      capped: {max_tokens: 9}\n",
    )
    .expect("the project config");
    let cfg = agent::config::load_config_files(&global, Some(&project)).expect("both load");
    std::fs::remove_dir_all(&dir).ok();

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
    let listed: Vec<String> = state
        .configured_models(&state.current_config(), None)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        listed,
        ["openai:capped", "openai:mine", "openai:qwen3"],
        "a project's model entries stay in the picker"
    );
}

#[tokio::test]
async fn local_command_failures_are_marked_without_marking_information() {
    let (op_tx, op_rx) = mpsc::channel(1);
    drop(op_rx);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(StateSeed {
        op_tx,
        event_rx,
        model: None,
        cfg: Arc::new(declared_config()),
        global_config: GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        memory: test_memory(),
        registry: Arc::new(agent::Registry::new()),
    });

    let (profile_info, _) = profile_command(&state, "", "").await.into_parts();
    let (profile_error, _) = profile_command(&state, "", "not-a-profile")
        .await
        .into_parts();
    let (profile_failure, changed) =
        profile_command(&state, "", agent::config::Profile::ALL[0].as_str())
            .await
            .into_parts();
    assert!(!profile_info.starts_with('✗'));
    let profiles: Vec<&str> = agent::config::Profile::ALL
        .iter()
        .map(|profile| profile.as_str())
        .collect();
    assert!(profile_error.starts_with(&format!(
        "✗ {}",
        present::unknown_setting(
            present::SessionSetting::Profile,
            "not-a-profile",
            None,
            &profiles
        )
    )));
    assert!(profile_failure.starts_with("✗ Profile unchanged"));
    assert!(!changed);

    assert!(!model_command(&state, "").await.starts_with('✗'));
    assert!(model_command(&state, "openai:test")
        .await
        .starts_with("✗ Model switch failed"));

    assert!(!mode_command(&state, "", "")
        .await
        .into_parts()
        .0
        .starts_with('✗'));
    assert!(mode_command(&state, "", "unsafe")
        .await
        .into_parts()
        .0
        .starts_with(&format!(
            "✗ {}",
            present::unknown_setting(
                present::SessionSetting::Mode,
                "unsafe",
                None,
                &["manual", "auto", "bypass"]
            )
        )));
    // `cycle` is not a mode: Shift+Tab and the ACP mode selector step through them.
    assert!(mode_command(&state, "", "cycle")
        .await
        .into_parts()
        .0
        .starts_with("✗"));

    assert!(effort_command(&state, "", "")
        .await
        .into_parts()
        .0
        .starts_with("✗ Assign a model"));
    *state.model_choice.model.lock().unwrap() = Some("openai:test".parse().unwrap());
    assert!(!effort_command(&state, "", "")
        .await
        .into_parts()
        .0
        .starts_with('✗'));
    assert!(effort_command(&state, "", "impossible")
        .await
        .into_parts()
        .0
        .starts_with(&format!(
            "✗ {}",
            present::unknown_setting(
                present::SessionSetting::Effort,
                "impossible",
                Some("openai"),
                &agent::providers::effort_level_names(agent::BackendProtocol::OpenAi)
            )
        )));
    let (failed, changed) = effort_command(&state, "", "low").await.into_parts();
    assert!(failed.starts_with("✗ Effort unchanged"), "{failed}");
    assert!(!changed);

    let resumed = |outcome: Resume| match outcome {
        Resume::Done(text, _) => text,
        Resume::ConfirmDelete(id) => panic!("asked to delete {id}"),
    };
    assert!(resumed(resume_command(&state, "load").await).starts_with("✗ Usage:"));
    assert!(
        resumed(resume_command(&state, "load missing").await).starts_with("✗ Session load failed")
    );
    // The id alone loads it, as the TUI's `/resume <id>` does.
    assert!(resumed(resume_command(&state, "missing").await).starts_with("✗ Session load failed"));
    assert!(resumed(resume_command(&state, "delete").await).starts_with("✗ Usage:"));
    assert!(resumed(resume_command(&state, "load a b").await).starts_with("✗ Session load failed"));
    assert!(
        resumed(resume_command(&state, "unknown a").await).starts_with("✗ Unknown resume argument")
    );
    // A delete is never done here: it asks first.
    assert!(matches!(
        resume_command(&state, "delete abc").await,
        Resume::ConfirmDelete(id) if id == "abc"
    ));
}
