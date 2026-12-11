#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use agent::capabilities_core::Capability;
use agent::present;
use agent::AgentErrorSource;
use agent::ProviderName;
use agent_client_protocol::schema::v1::{SessionConfigKind, SessionConfigSelectOptions};
use std::time::Duration;

struct PendingPermission {
    dropped: Arc<AtomicBool>,
}

impl std::future::Future for PendingPermission {
    type Output = Result<ApprovalAnswer>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::task::Poll::Pending
    }
}

impl Drop for PendingPermission {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

/// The effort levels a test provider declares under `effort_levels` (its
/// protocol's): lulu offers and sends an effort only for levels it can back
/// (#356), and a bare provider backs none.
fn declared_levels(protocol: agent::BackendProtocol) -> Vec<String> {
    agent::providers::effort_level_names(protocol)
        .into_iter()
        .map(String::from)
        .collect()
}

/// A config whose `openai` and `anthropic` providers declare their protocols'
/// levels.
fn declared_config() -> Config {
    let mut cfg = Config::default();
    for (provider, protocol) in [
        (ProviderName::openai(), agent::BackendProtocol::OpenAi),
        (ProviderName::anthropic(), agent::BackendProtocol::Anthropic),
    ] {
        cfg.providers.entry(provider).or_default().effort_levels = Some(declared_levels(protocol));
    }
    cfg
}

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
        AcpState::new(
            op_tx,
            event_rx,
            None,
            Arc::new(cfg.clone()),
            GlobalConfig::new(Arc::new(cfg), scratch_config()),
            test_memory(),
            Arc::new(agent::Registry::new()),
        )
    };
    let none = state(Config::default()).format_providers();
    assert!(none.contains("No providers yet"), "{none}");

    let mut cfg = Config::default();
    cfg.providers.insert(
        agent::ProviderName::new("Groq").unwrap(),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".to_string()),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(
        &agent::ProviderName::new("Groq").unwrap(),
        Some("sk-secret".to_string().into()),
    );
    cfg.providers.insert(
        agent::ProviderName::new("Local").unwrap(),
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
        &agent::ProviderName::new("Local").unwrap(),
        Some("sk-secret-2".to_string().into()),
    );
    cfg.providers
        .get_mut(&agent::ProviderName::new("Local").unwrap())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: "/work/repo/.lulu/config.yaml".into(),
        changed: vec!["base_url"],
        had_key: true,
    });
    let shown = state(cfg).format_providers();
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(cfg.clone()),
        GlobalConfig::new(Arc::new(cfg), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let shown = state.format_web_search(&[]);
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    *state.commands.lock().unwrap() = merge_command_lists(Vec::new());

    assert_eq!(
        state.parse_command("/quit"),
        Some(("exit".to_string(), String::new()))
    );
    assert_eq!(
        state.parse_command("/websearch"),
        Some(("websearch".to_string(), String::new()))
    );
    // One command for web search: no provider has one of its own.
    for provider in ["/ddg", "/duckduckgo", "/exa", "/tavily", "/langsearch"] {
        assert_eq!(state.parse_command(provider), None, "{provider}");
    }
    assert_eq!(state.parse_command("/tmp/report.pdf"), None);
    assert_eq!(state.parse_command("/not-a-command explain this"), None);
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn invalid_config_selections_return_protocol_errors_without_agent_ops() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        Some("anthropic:test".parse().unwrap()),
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );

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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );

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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );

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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );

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
/// fields, never the entry (#287).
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(declared_config()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );

    let (profile_info, _) = state.profile_command("", "").await;
    let (profile_error, _) = state.profile_command("", "not-a-profile").await;
    let (profile_failure, changed) = state
        .profile_command("", agent::config::Profile::ALL[0].as_str())
        .await;
    assert!(!profile_info.starts_with('✗'));
    let profiles: Vec<&str> = agent::config::Profile::ALL
        .iter()
        .map(|profile| profile.as_str())
        .collect();
    assert!(profile_error.starts_with(&format!(
        "✗ {}",
        present::unknown_setting(present::Setting::Profile, "not-a-profile", None, &profiles)
    )));
    assert!(profile_failure.starts_with("✗ Profile unchanged"));
    assert!(!changed);

    assert!(!state.model_command("").await.starts_with('✗'));
    assert!(state
        .model_command("openai:test")
        .await
        .starts_with("✗ Model switch failed"));

    assert!(!state.mode_command("", "").await.0.starts_with('✗'));
    assert!(state
        .mode_command("", "unsafe")
        .await
        .0
        .starts_with(&format!(
            "✗ {}",
            present::unknown_setting(
                present::Setting::Mode,
                "unsafe",
                None,
                &["manual", "auto", "bypass"]
            )
        )));
    // `cycle` is not a mode: Shift+Tab and the ACP mode selector step through them.
    assert!(state.mode_command("", "cycle").await.0.starts_with("✗"));

    assert!(state
        .effort_command("", "")
        .await
        .0
        .starts_with("✗ Assign a model"));
    *state.model.lock().unwrap() = Some("openai:test".parse().unwrap());
    assert!(!state.effort_command("", "").await.0.starts_with('✗'));
    assert!(state
        .effort_command("", "impossible")
        .await
        .0
        .starts_with(&format!(
            "✗ {}",
            present::unknown_setting(
                present::Setting::Effort,
                "impossible",
                Some("openai"),
                &agent::providers::effort_level_names(agent::BackendProtocol::OpenAi)
            )
        )));
    let (failed, changed) = state.effort_command("", "low").await;
    assert!(failed.starts_with("✗ Effort unchanged"), "{failed}");
    assert!(!changed);

    let resumed = |outcome: Resume| match outcome {
        Resume::Done(text, _) => text,
        Resume::ConfirmDelete(id) => panic!("asked to delete {id}"),
    };
    assert!(resumed(state.resume_command("load").await).starts_with("✗ Usage:"));
    assert!(
        resumed(state.resume_command("load missing").await).starts_with("✗ Session load failed")
    );
    // The id alone loads it, as the TUI's `/resume <id>` does.
    assert!(resumed(state.resume_command("missing").await).starts_with("✗ Session load failed"));
    assert!(resumed(state.resume_command("delete").await).starts_with("✗ Usage:"));
    assert!(resumed(state.resume_command("load a b").await).starts_with("✗ Session load failed"));
    assert!(
        resumed(state.resume_command("unknown a").await).starts_with("✗ Unknown resume argument")
    );
    // A delete is never done here: it asks first.
    assert!(matches!(
        state.resume_command("delete abc").await,
        Resume::ConfirmDelete(id) if id == "abc"
    ));
}

/// A mode change applies to its session and is saved as the configured
/// default: the agent is told, the config is written, and a thread opened
/// after starts in it. A thread that ran before the change keeps what it ran
/// at, as the agent says (`SessionSettingKept`), until its own boundary
/// returns it to the configured default.
#[tokio::test]
async fn a_mode_change_is_saved_as_the_default_for_new_threads() {
    use capability_permission::PermissionConfigExt;
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let mut configured = Config::default();
    configured.set_permission_mode("auto");
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(configured.clone()),
        GlobalConfig::new(Arc::new(configured), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let agent = tokio::spawn(async move {
        let Some(AgentOp::SetSessionSetting {
            session_id,
            name,
            value,
            reply,
        }) = op_rx.recv().await
        else {
            panic!("expected a live-setting change");
        };
        assert_eq!((session_id.as_str(), name.as_str()), ("thread-a", "mode"));
        let _ = reply.send(Ok(value));
    });

    state
        .apply_permission_mode("thread-a", Mode::Bypass)
        .await
        .unwrap();
    agent.await.unwrap();

    assert_eq!(state.session_mode("thread-a"), Mode::Bypass);
    for cfg in [
        state.current_config(),
        state.global_config.lock().unwrap().clone(),
    ] {
        assert_eq!(
            cfg.permission_mode().as_deref(),
            Some("bypass"),
            "the choice is the saved default"
        );
    }
    assert_eq!(
        state.session_mode("thread-b"),
        Mode::Bypass,
        "a thread opened after starts in it"
    );
    // A thread that ran before keeps what it ran at, as the agent said.
    state.session_settings.kept(
        "thread-c",
        capability_permission::MODE_SETTING,
        "auto",
        None,
    );
    assert_eq!(state.session_mode("thread-c"), Mode::Auto);
    // A boundary for another session leaves it; its own returns it to the
    // configured default.
    state
        .session_boundary("thread-a", async { Ok(()) })
        .await
        .unwrap();
    assert_eq!(state.session_mode("thread-c"), Mode::Auto);
    state
        .session_boundary("thread-c", async { Ok(()) })
        .await
        .unwrap();
    assert_eq!(state.session_mode("thread-c"), Mode::Bypass);
}

/// An effort change waits out a model switch in flight (`switch_model`
/// holds `settings` until the agent adopts the new model), then validates
/// and records the level against the provider the switch landed on: `none`
/// is an `openai` level, not an `anthropic` one, and an accepted `high` is
/// filed under `anthropic`.
#[tokio::test]
async fn an_effort_change_waits_for_a_model_switch_in_flight() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        Some("openai:test".parse().unwrap()),
        Arc::new(declared_config()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    // Stand in for `switch_model`: hold `settings`, let the effort change
    // start, then adopt the new model and release.
    let switch_to_anthropic = |state: &Arc<AcpState>| {
        *state.model.lock().unwrap() = Some("anthropic:test".parse().unwrap());
    };
    async fn waits<F: std::future::Future>(change: &mut std::pin::Pin<&mut F>) {
        for _ in 0..8 {
            tokio::select! {
                biased;
                _ = change.as_mut() => panic!("an effort change ran during a model switch"),
                () = tokio::task::yield_now() => {}
            }
        }
    }

    let settings = state.settings.lock().await;
    let config_option = state.set_config_option("thread-a", "effort", "none".to_string());
    let command = state.effort_command("thread-a", "none");
    tokio::pin!(config_option, command);
    waits(&mut config_option).await;
    waits(&mut command).await;
    assert!(op_rx.try_recv().is_err(), "nothing sent mid-switch");
    switch_to_anthropic(&state);
    drop(settings);
    assert!(
        config_option.await.is_err(),
        "`none` is not an Anthropic level"
    );
    let (text, changed) = command.await;
    assert_eq!(
        text,
        format!(
            "✗ {}",
            present::unknown_setting(
                present::Setting::Effort,
                "none",
                Some("anthropic"),
                &agent::providers::effort_level_names(agent::BackendProtocol::Anthropic)
            )
        )
    );
    assert!(!changed);
    assert!(op_rx.try_recv().is_err());

    *state.model.lock().unwrap() = Some("openai:test".parse().unwrap());
    let settings = state.settings.lock().await;
    let change = state.set_config_option("thread-a", "effort", "high".to_string());
    tokio::pin!(change);
    waits(&mut change).await;
    switch_to_anthropic(&state);
    drop(settings);
    let agent = async {
        let Some(AgentOp::SetSessionSetting {
            name, value, reply, ..
        }) = op_rx.recv().await
        else {
            panic!("expected an effort change");
        };
        assert_eq!((name.as_str(), value.as_str()), ("effort", "high"));
        let _ = reply.send(Ok(value));
    };
    let (result, ()) = tokio::join!(change, agent);
    result.unwrap();
    assert_eq!(
        state.session_effort("thread-a", &ProviderName::anthropic()),
        "high"
    );
    assert_eq!(
        state
            .session_settings
            .effort("thread-a", &ProviderName::openai()),
        None,
        "not filed under the outgoing provider"
    );
}

#[tokio::test]
async fn event_router_drains_state_updates_and_refreshes_commands() {
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (event_tx, event_rx) = mpsc::channel(8);
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );

    // More state events than the source channel can hold proves the pump
    // runs independently of a model chat consumer.
    for used_tokens in 0..32 {
        event_tx
            .send(AgentEvent::ContextUsage {
                used_tokens,
                window_tokens: 100,
                split: agent::ContextSplit::default(),
            })
            .await
            .unwrap();
    }
    event_tx
        .send(AgentEvent::SlashCommandsUpdated {
            commands: vec![SlashCommandSpec::new("fresh-skill", "Fresh skill")],
        })
        .await
        .unwrap();
    // A mode change the agent confirmed mid-turn is state, not turn output:
    // it updates that session's mode and never reaches the prompt stream.
    event_tx
        .send(AgentEvent::SessionSettingChanged {
            session_id: "thread-a".to_string(),
            name: "mode".to_string(),
            value: "bypass".to_string(),
            was: None,
        })
        .await
        .unwrap();
    // A thread that ran before a new default keeps what it ran at: state too.
    event_tx
        .send(AgentEvent::SessionSettingKept {
            session_id: "thread-c".to_string(),
            name: "mode".to_string(),
            value: "manual".to_string(),
            provider: None,
        })
        .await
        .unwrap();
    event_tx
        .send(AgentEvent::TextDelta {
            data: "turn marker".to_string(),
        })
        .await
        .unwrap();

    let event = tokio::time::timeout(Duration::from_secs(2), async {
        state.turn.lock().await.recv().await
    })
    .await
    .expect("turn event should not be blocked behind state updates")
    .expect("turn router should stay open");
    assert!(matches!(
        event,
        AgentEvent::TextDelta { ref data } if data == "turn marker"
    ));
    assert_eq!(state.session_mode("thread-a"), Mode::Bypass);
    assert_eq!(state.session_mode("thread-b"), Mode::Auto);
    assert_eq!(state.session_mode("thread-c"), Mode::Manual);
    assert_eq!(
        state.parse_command("/fresh-skill details"),
        Some(("fresh-skill".to_string(), "details".to_string()))
    );
}

#[tokio::test]
async fn agent_cancel_interrupts_and_drops_an_outstanding_permission_request() {
    let (event_tx, mut event_rx) = mpsc::channel(1);
    event_tx
        .send(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            message: "cancelled".to_string(),
        })
        .await
        .unwrap();
    let dropped = Arc::new(AtomicBool::new(false));

    let resolution = wait_for_permission_or_terminal(
        PendingPermission {
            dropped: Arc::clone(&dropped),
        },
        &mut event_rx,
        &mut std::collections::VecDeque::new(),
    )
    .await;

    assert!(matches!(
        resolution,
        PermissionResolution::Terminal(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            ..
        })
    ));
    assert!(
        dropped.load(Ordering::SeqCst),
        "dropping the ACP request future auto-cancels the client permission dialog"
    );
}

/// An event that arrives while the permission request is open (the call's
/// own start, which travels apart from the request) is kept for after the
/// answer, in order, never dropped.
#[tokio::test]
async fn events_during_a_permission_request_are_held_for_after_it() {
    let (event_tx, mut event_rx) = mpsc::channel(4);
    for data in ["one", "two"] {
        event_tx
            .send(AgentEvent::ThinkingDelta {
                data: data.to_string(),
            })
            .await
            .unwrap();
    }
    let answer = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        Ok(ApprovalAnswer::AllowOnce)
    };
    let mut held = std::collections::VecDeque::new();

    let resolution = wait_for_permission_or_terminal(answer, &mut event_rx, &mut held).await;

    assert!(matches!(
        resolution,
        PermissionResolution::Client(Ok(ApprovalAnswer::AllowOnce))
    ));
    let held: Vec<_> = held
        .into_iter()
        .map(|(event, _)| match event {
            AgentEvent::ThinkingDelta { data } => data,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(held, ["one", "two"]);
}

#[tokio::test]
async fn permission_failure_cancels_the_agent_and_drains_its_terminal_event() {
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let drain_state = Arc::clone(&state);
    let drain = tokio::spawn(async move {
        let mut rx = drain_state.turn.lock().await;
        drain_state.cancel_and_drain_turn(&mut rx).await
    });

    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), op_rx.recv())
            .await
            .expect("cancel op should not hang"),
        Some(AgentOp::Cancel)
    ));
    // The agent ends every turn with `TurnIdle`, an error's too.
    event_tx
        .send(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            message: "cancelled".to_string(),
        })
        .await
        .unwrap();
    event_tx.send(AgentEvent::TurnIdle).await.unwrap();

    let terminal = tokio::time::timeout(Duration::from_secs(2), drain)
        .await
        .expect("terminal drain should not hang")
        .expect("drain task should not panic");
    assert!(matches!(
        terminal,
        Some(AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            ..
        })
    ));
    // The turn's `TurnIdle` was read too: none is left for the next prompt.
    assert!(state.turn.lock().await.try_recv().is_err());
}

#[tokio::test]
async fn live_notification_failure_cancels_and_drains_through_turn_idle() {
    // Build a real SDK connection, then close its peer and drive one send
    // through the connection actor. Subsequent session notifications fail
    // synchronously, matching an editor disconnect during a live stream.
    let (transport, peer) = agent_client_protocol::Channel::duplex();
    let (connection_tx, connection_rx) = oneshot::channel();
    let connection = tokio::spawn(async move {
        Agent
            .builder()
            .connect_with(transport, async move |cx| {
                let _ = connection_tx.send(cx.clone());
                std::future::pending::<Result<()>>().await
            })
            .await
    });
    let cx = tokio::time::timeout(Duration::from_secs(2), connection_rx)
        .await
        .expect("connection should start")
        .expect("connection should be published");
    drop(peer);
    let _ = cx.send_notification(SessionNotification::new(
        SessionId::from("disconnect-probe"),
        SessionUpdate::AgentMessageChunk(text_chunk("probe")),
    ));
    let connection_result = tokio::time::timeout(Duration::from_secs(2), connection)
        .await
        .expect("closed connection should settle")
        .expect("connection task should not panic");
    assert!(connection_result.is_err());

    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (event_tx, event_rx) = mpsc::channel(4);
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let failed_state = Arc::clone(&state);
    let failed = tokio::spawn(async move {
        let mut rx = failed_state.turn.lock().await;
        failed_state
            .chunk_or_cancel_turn(
                &cx,
                &SessionId::from("lulu-test"),
                SessionUpdate::AgentThoughtChunk(text_chunk("still working")),
                &mut rx,
            )
            .await
    });

    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), op_rx.recv())
            .await
            .expect("notification failure should send cancel"),
        Some(AgentOp::Cancel)
    ));
    // Done is output completion only. The failure path must continue
    // draining until the agent's true TurnIdle boundary.
    event_tx
        .send(AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        })
        .await
        .unwrap();
    event_tx.send(AgentEvent::TurnIdle).await.unwrap();

    let failure = tokio::time::timeout(Duration::from_secs(2), failed)
        .await
        .expect("failure drain should not hang")
        .expect("failure task should not panic");
    assert!(failure.is_err());
    assert!(matches!(
        state.turn.lock().await.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[test]
fn output_done_is_not_the_agent_idle_boundary() {
    let done = AgentEvent::Done {
        input_tokens: 1,
        output_tokens: 1,
    };
    assert!(is_turn_event(&done));
    assert!(!is_terminal_event(&done));
    assert!(is_turn_event(&AgentEvent::TurnIdle));
    assert!(is_terminal_event(&AgentEvent::TurnIdle));
}

#[test]
fn a_rejected_draft_notice_belongs_to_the_turn() {
    let rejected = AgentEvent::DraftRejected {
        capability: "grounding".to_string(),
        reason: "unsupported".to_string(),
        draft_solid_bytes: None,
    };
    assert!(
        is_turn_event(&rejected),
        "dropped events never reach the editor"
    );
    assert!(!is_terminal_event(&rejected), "the retry follows");
}

/// A server with no model and no agent behind it, and a prompt of `thread`
/// running on it, for a test that works below the protocol.
fn state_running(thread: &SessionId) -> (Arc<AcpState>, turn::Running, mpsc::Receiver<AgentOp>) {
    let (op_tx, op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let running = state.mark_running(thread);
    (state, running, op_rx)
}

/// What the call's update carries: its status, its title and its one text.
async fn local_shell(
    cmd: &str,
    folder: &std::path::Path,
    timeout: Duration,
) -> (ToolCallStatus, String, String) {
    let (_state, running, _ops) = state_running(&SessionId::new("thread-a"));
    let run = running
        .start_shell(cmd, folder.to_path_buf(), timeout)
        .expect("the prompt was not cancelled");
    let (fields, stop) = terminal::settle_local_shell(&running, cmd, folder, run).await;
    assert_eq!(stop, StopReason::EndTurn);
    let text = match fields.content.as_deref() {
        Some(
            [ToolCallContent::Content(Content {
                content: ContentBlock::Text(text),
                ..
            })],
        ) => text.text.clone(),
        other => panic!("one text content, got {other:?}"),
    };
    (
        fields.status.expect("a status"),
        fields.title.expect("a title"),
        text,
    )
}

/// What the TUI shows for the same command: the step row's words and the
/// rows under it, from the step `agent::shell::run` ends with.
async fn tui_shows(cmd: &str, folder: &std::path::Path, timeout: Duration) -> (String, String) {
    let block = agent::shell::run(cmd.to_string(), folder.to_path_buf(), timeout).await;
    let agent::turn::Block::ToolCall {
        name,
        label,
        status,
        result,
        ..
    } = block
    else {
        panic!("a step");
    };
    let rows = agent::turn::steps::output(&name, status, result.as_deref())
        .into_iter()
        .map(|(row, _)| row)
        .collect::<Vec<_>>()
        .join("\n");
    (label.text(), rows)
}

/// A `!cmd` that exits 0 and prints something shows what it printed.
#[tokio::test]
async fn a_local_shell_run_shows_what_it_printed() {
    let folder = std::env::temp_dir();
    let (status, title, text) =
        local_shell("printf acp-bang", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(status, ToolCallStatus::Completed);
    assert!(title.starts_with("Run printf acp-bang · "), "{title}");
    assert_eq!(text, "acp-bang");
}

/// A line ending the command printed as `\r\n` is shown as the TUI shows it,
/// a row to a line: the step's rows, not the raw summary.
#[tokio::test]
async fn a_local_shell_run_shows_its_lines_as_the_tui_does() {
    let folder = std::env::temp_dir();
    let cmd = "printf 'a\\r\\nb'";
    let (_, _, text) = local_shell(cmd, &folder, agent::shell::TIMEOUT).await;
    assert_eq!(text, "a\nb");
    let (_, rows) = tui_shows(cmd, &folder, agent::shell::TIMEOUT).await;
    assert_eq!(text, rows);
}

/// Exit 0 with no output says `exit 0`, the SDK's words, as the TUI's row.
#[tokio::test]
async fn a_local_shell_run_with_no_output_says_exit_0() {
    let folder = std::env::temp_dir();
    let (status, title, text) = local_shell("true", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(status, ToolCallStatus::Completed);
    assert_eq!(text, "exit 0");
    let (label, rows) = tui_shows("true", &folder, agent::shell::TIMEOUT).await;
    assert!(title.starts_with(&format!("{label} · ")), "{title}");
    assert_eq!(text, rows);
}

/// A non-zero exit fails with `exit N`, and with the output after it.
#[tokio::test]
async fn a_local_shell_run_that_exits_non_zero_fails_with_its_exit() {
    let folder = std::env::temp_dir();
    for (cmd, wanted) in [
        ("exit 7", "exit 7"),
        ("echo out; echo err >&2; exit 3", "exit 3: out\nerr"),
    ] {
        let (status, _, text) = local_shell(cmd, &folder, agent::shell::TIMEOUT).await;
        assert_eq!(status, ToolCallStatus::Failed, "{cmd}");
        assert_eq!(text, wanted, "{cmd}");
        let (_, rows) = tui_shows(cmd, &folder, agent::shell::TIMEOUT).await;
        assert_eq!(text, rows, "{cmd}");
    }
}

/// A command that runs past the timeout is killed and fails with the SDK's
/// words for it.
#[tokio::test]
async fn a_local_shell_run_past_its_timeout_fails() {
    let folder = std::env::temp_dir();
    let timeout = Duration::from_millis(100);
    let (status, _, text) = local_shell("sleep 30", &folder, timeout).await;
    assert_eq!(status, ToolCallStatus::Failed);
    assert_eq!(text, "command timed out after 0s");
    let (_, rows) = tui_shows("sleep 30", &folder, timeout).await;
    assert_eq!(text, rows);
}

/// A folder that is gone is not run in: the step says so, as the TUI's does.
#[tokio::test]
async fn a_local_shell_run_in_a_missing_folder_is_not_run() {
    let folder = std::env::temp_dir().join(format!("lulu-acp-gone-{}", std::process::id()));
    let (status, _, text) = local_shell("pwd", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(status, ToolCallStatus::Failed);
    assert_eq!(text, present::shell_folder_gone(&folder.to_string_lossy()));
    let (_, rows) = tui_shows("pwd", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(text, rows);
}

/// A `!cmd` runs in the folder it is given: two sessions of one server have
/// a folder each.
#[tokio::test]
async fn a_local_shell_run_is_in_the_folder_it_is_given() {
    for which in 0..2 {
        let folder = std::env::temp_dir().join(format!(
            "lulu-acp-shell-folder-{}-{which}",
            std::process::id()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let (status, _, text) = local_shell("pwd", &folder, agent::shell::TIMEOUT).await;
        let wanted = folder.canonicalize().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(status, ToolCallStatus::Completed, "{text}");
        assert_eq!(text, wanted.to_string_lossy());
    }
}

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
    let state = AcpState::new(
        op_tx,
        event_rx,
        Some("openai:alpha".parse().unwrap()),
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let options = state.config_options("");
    let ids: Vec<&str> = options.iter().map(|o| o.id.0.as_ref()).collect();
    assert_eq!(ids, ["mode", "model", "effort", "profile"]);
    let category = |id: &str| {
        options
            .iter()
            .find(|o| o.id.0.as_ref() == id)
            .and_then(|o| o.category.clone())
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        Some("openai:alpha".parse().unwrap()),
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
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
    let values: Vec<&str> = choices.iter().map(|c| c.value.0.as_ref()).collect();
    assert_eq!(
        values,
        ["openai:alpha", "openai:beta", "openai:qwen3:latest"]
    );
    assert_eq!(select.current_value.0.as_ref(), "openai:alpha");
}

/// A provider with a custom `base_url` and no key still lists its models in
/// the picker: local servers need no key (#194), so the refresh must ask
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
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
    let values: Vec<&str> = choices.iter().map(|c| c.value.0.as_ref()).collect();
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        Some("Lab Server:lab-model".parse().unwrap()),
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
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
    let values: Vec<&str> = choices.iter().map(|c| c.value.0.as_ref()).collect();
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        Some(ModelRef::new(ollama.clone(), "qwen3:latest")),
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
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
        choices.iter().map(|c| c.value.0.to_string()).collect()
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(cfg),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    state.refresh_live_models_within(LOOPBACK_TIMEOUT).await;
    let text = state.model_command("").await;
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

/// Session memory on a directory that is never created unless a test saves:
/// these tests must never touch the user's `~/.lulu/sessions`.
/// Where a unit test's state would save a default: a scratch file, never
/// the user's own config. No unit test saves one.
fn scratch_config() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("lulu-acp-tests-config-{}.yaml", std::process::id()))
}

fn test_memory() -> Arc<dyn agent::capabilities_core::SessionMemory> {
    Arc::new(capability_memory::FileMemory::at(
        std::env::temp_dir().join(format!("lulu-acp-tests-unused-{}", std::process::id())),
    ))
}

/// One of each `AgentEvent` variant, with the name of each. The match names
/// every variant, so a new one fails to compile here, in `is_turn_event` and
/// in the turn loop until it has a place.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn one_of_each_event() -> Vec<(&'static str, AgentEvent)> {
    let events = vec![
        AgentEvent::TextDelta { data: "a".into() },
        AgentEvent::ThinkingDelta { data: "b".into() },
        AgentEvent::ToolStart {
            name: "read".into(),
            label: agent::capabilities_core::tool_label("read", &serde_json::json!({})),
            args: serde_json::json!({}),
            call_id: "c1".into(),
        },
        AgentEvent::ToolArgsRewritten {
            call_id: "c1".into(),
            label: agent::capabilities_core::tool_label("read", &serde_json::json!({"path": "b"})),
            args: serde_json::json!({"path": "b"}),
        },
        AgentEvent::ToolCalling {
            verb: Some("Edit".into()),
        },
        AgentEvent::HookRunning {
            label: Some("Checking the call".into()),
        },
        AgentEvent::StreamQuiet {
            quiet_ms: Some(12_000),
        },
        AgentEvent::ToolProgress {
            call_id: "c1".into(),
            chunk: "line\n".into(),
            spent: false,
        },
        AgentEvent::ToolEnd {
            call_id: "c1".into(),
            result: "{}".into(),
            held: None,
        },
        AgentEvent::DraftRejected {
            capability: "grounding".into(),
            reason: "unsupported".into(),
            draft_solid_bytes: None,
        },
        AgentEvent::TurnIncomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::Stalled,
                promised: String::new(),
                recovery_spent: false,
            },
        },
        AgentEvent::RequestStart {
            n: 1,
            model: "m".into(),
            sent: Arc::new(agent::sent::RequestSent::of_system("sys")),
        },
        AgentEvent::RequestEnd {
            n: 1,
            ending: agent::RequestEnding::Answered,
            usage: agent::model::Usage::default(),
            cache_reported: true,
            usage_reported: false,
            first_token_ms: Some(5),
            stop: None,
            broke: None,
        },
        AgentEvent::UsageUpdate {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
        AgentEvent::Error {
            message: "boom".into(),
            source: AgentErrorSource::Run,
        },
        AgentEvent::Compacted {
            before: 4,
            after: 2,
            in_turn: false,
            summary: None,
        },
        AgentEvent::Compacting,
        AgentEvent::PromptCut {
            expected: 9,
            reported: 4,
        },
        AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::RepeatCut {
            dropped: 600,
            bytes: 2_400,
        },
        AgentEvent::ContextUsage {
            used_tokens: 1,
            window_tokens: 2,
            split: agent::ContextSplit::default(),
        },
        AgentEvent::SlashCommandsUpdated {
            commands: Vec::new(),
        },
        AgentEvent::SessionSaved {
            session_id: "s".into(),
        },
        AgentEvent::SessionSettingChanged {
            session_id: "s".into(),
            name: "effort".into(),
            value: "high".into(),
            was: None,
        },
        AgentEvent::SessionCleared,
        AgentEvent::Nudged {
            kind: agent::NudgeKind::EmptyReply,
            text: Some("Your last reply was empty.".into()),
            calls: Vec::new(),
        },
        AgentEvent::Shed {
            n: 2,
            results: 1,
            tokens: 100,
            calls: Vec::new(),
        },
        AgentEvent::ModelChanged {
            was: None,
            is: None,
        },
        AgentEvent::ToolsChanged {
            added: vec!["bash".into()],
            removed: Vec::new(),
            changed: Vec::new(),
        },
        AgentEvent::WorkingSetChanged {
            session_id: "s".into(),
            change: agent::capabilities_core::ChangeEvent {
                path: "a.rs".into(),
                file: None,
            },
        },
        AgentEvent::ApprovalRequest {
            approval_id: 1,
            tool_name: "bash".into(),
            label: agent::capabilities_core::tool_label("bash", &serde_json::json!({})),
            args: serde_json::json!({}),
            call_id: "c2".into(),
            session_rule: None,
            findings: Vec::new(),
        },
    ];
    events
        .into_iter()
        .map(|event| {
            let name = match &event {
                AgentEvent::TextDelta { .. } => "TextDelta",
                AgentEvent::ThinkingDelta { .. } => "ThinkingDelta",
                AgentEvent::ToolStart { .. } => "ToolStart",
                AgentEvent::ToolArgsRewritten { .. } => "ToolArgsRewritten",
                AgentEvent::ToolCalling { .. } => "ToolCalling",
                AgentEvent::HookRunning { .. } => "HookRunning",
                AgentEvent::StreamQuiet { .. } => "StreamQuiet",
                AgentEvent::ToolProgress { .. } => "ToolProgress",
                AgentEvent::ToolEnd { .. } => "ToolEnd",
                AgentEvent::DraftRejected { .. } => "DraftRejected",
                AgentEvent::TurnIncomplete { .. } => "TurnIncomplete",
                AgentEvent::RequestStart { .. } => "RequestStart",
                AgentEvent::RequestEnd { .. } => "RequestEnd",
                AgentEvent::UsageUpdate { .. } => "UsageUpdate",
                AgentEvent::Done { .. } => "Done",
                AgentEvent::TurnIdle => "TurnIdle",
                AgentEvent::Error { .. } => "Error",
                AgentEvent::Compacted { .. } => "Compacted",
                AgentEvent::Compacting => "Compacting",
                AgentEvent::PromptCut { .. } => "PromptCut",
                AgentEvent::ThinkingCut { .. } => "ThinkingCut",
                AgentEvent::ThinkingRepeat { .. } => "ThinkingRepeat",
                AgentEvent::RepeatCut { .. } => "RepeatCut",
                AgentEvent::ContextUsage { .. } => "ContextUsage",
                AgentEvent::SlashCommandsUpdated { .. } => "SlashCommandsUpdated",
                AgentEvent::SessionSaved { .. } => "SessionSaved",
                AgentEvent::SessionSettingChanged { .. } => "SessionSettingChanged",
                AgentEvent::SessionSettingKept { .. } => "SessionSettingKept",
                AgentEvent::SessionReset { .. } => "SessionReset",
                AgentEvent::SessionCleared => "SessionCleared",
                AgentEvent::WorkingSetChanged { .. } => "WorkingSetChanged",
                AgentEvent::ApprovalRequest { .. } => "ApprovalRequest",
                AgentEvent::Nudged { .. } => "Nudged",
                AgentEvent::Shed { .. } => "Shed",
                AgentEvent::ModelChanged { .. } => "ModelChanged",
                AgentEvent::ToolsChanged { .. } => "ToolsChanged",
            };
            (name, event)
        })
        .collect()
}

/// Every event variant goes through the router without a panic, and only
/// the turn's own reach the turn: the rest have no ACP wire equivalent.
#[tokio::test]
async fn every_event_variant_has_its_place_in_the_router() {
    let sample = one_of_each_event();
    let mut names: Vec<&str> = sample.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), sample.len(), "one of each");

    let (agent_tx, agent_rx) = mpsc::channel(sample.len());
    let (turn_tx, mut turn_rx) = mpsc::channel(sample.len());
    let mut forwarded = Vec::new();
    for (name, event) in sample {
        if is_turn_event(&event) {
            forwarded.push(name);
        }
        agent_tx.send(event).await.unwrap();
    }
    drop(agent_tx);
    route_agent_events(
        agent_rx,
        turn_tx,
        Arc::new(StdMutex::new(Vec::new())),
        Arc::new(StdMutex::new(None)),
        SessionSettings::default(),
        std::sync::Weak::new(),
    )
    .await;

    let mut reached = Vec::new();
    while let Ok(event) = turn_rx.try_recv() {
        reached.push(event);
    }
    assert_eq!(reached.len(), forwarded.len());
    assert_eq!(
        forwarded,
        [
            "TextDelta",
            "ThinkingDelta",
            "ToolStart",
            "ToolArgsRewritten",
            "ToolEnd",
            "DraftRejected",
            "TurnIncomplete",
            "RequestStart",
            "RequestEnd",
            "Done",
            "TurnIdle",
            "Error",
            "Compacted",
            "Compacting",
            "PromptCut",
            "ThinkingCut",
            "ThinkingRepeat",
            "RepeatCut",
            "Nudged",
            "Shed",
            "ApprovalRequest",
        ]
    );
}

/// `session/cancel` stops an `/aside` waiting on its side agent: the
/// answer is dropped (`None`), as the TUI's `esc` drops the card, and the
/// prompt ends at once instead of when the model answers.
#[tokio::test]
async fn a_cancel_stops_an_aside_in_flight() {
    // A provider that takes the request and never answers.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let held = tokio::spawn(async move {
        let mut sockets = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            sockets.push(socket);
        }
    });
    let mut cfg = Config::default();
    let provider = cfg.providers.entry(ProviderName::openai()).or_default();
    provider.base_url = Some(base_url);
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        Some("openai:alpha".parse().unwrap()),
        Arc::new(cfg.clone()),
        GlobalConfig::new(Arc::new(cfg), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let thread = SessionId::new("thread-a");
    let running = state.mark_running(&thread);
    let asking = Arc::clone(&state);
    let aside = tokio::spawn(async move { asking.aside_command(&running, "", "why?").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!aside.is_finished(), "the provider never answers");

    state.cancel_prompt(&thread).await;
    let answer = tokio::time::timeout(Duration::from_secs(2), aside)
        .await
        .expect("the cancel stops the aside")
        .unwrap();
    assert_eq!(answer, None);
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Cancel)));
    held.abort();
}

/// A cancel that lands after a run was started in the shell record but before
/// the run began waiting is not lost: the run ends at once, `Cancelled`, and a
/// command it would have run is never started.
#[tokio::test]
async fn a_cancel_before_a_run_waits_still_stops_it() {
    let folder = std::env::temp_dir().join(format!("lulu-acp-cancel-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let thread = SessionId::new("thread-a");
    let (state, running, mut op_rx) = state_running(&thread);
    let cmd = "touch started; sleep 30";
    let run = running
        .start_shell(cmd, folder.clone(), agent::shell::TIMEOUT)
        .expect("not cancelled yet");
    state.cancel_prompt(&thread).await;
    let (fields, stop) = tokio::time::timeout(
        Duration::from_secs(5),
        terminal::settle_local_shell(&running, cmd, &folder, run),
    )
    .await
    .expect("the cancel stops the run");
    assert_eq!(stop, StopReason::Cancelled);
    assert_eq!(fields.status, Some(ToolCallStatus::Failed));
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Cancel)));
    let started = folder.join("started").exists();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(!started, "a run that was cancelled first never starts");
}

/// A cancel that finds the prompt running before its first step marks it, and
/// the step is not taken: no run starts, no watch is taken. A cancel for
/// another thread marks nothing, and the mark lasts as long as the prompt: the
/// next one is not cancelled.
#[tokio::test]
async fn a_cancel_before_the_first_step_keeps_it_from_starting() {
    let (thread, other) = (SessionId::new("thread-a"), SessionId::new("thread-b"));
    let (state, running, mut op_rx) = state_running(&thread);
    state.cancel_prompt(&other).await;
    assert!(running.begin_step(|_| ()).is_some(), "another thread's");
    state.cancel_prompt(&thread).await;
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Cancel)));
    assert!(running.begin_step(|_| ()).is_none());
    let folder = std::env::temp_dir();
    assert!(running
        .start_shell("touch never", folder, agent::shell::TIMEOUT)
        .is_none());
    drop(running);
    let next = state.mark_running(&thread);
    assert!(next.begin_step(|_| ()).is_some(), "a new prompt");
    assert!(op_rx.try_recv().is_err(), "only the one `Cancel`");
}

/// A cancel waits for room on the agent's queue outside the mutex, and a
/// prompt that ended while it waited is not marked: a prompt of the thread that
/// runs by then was sent after the cancel and is left alone.
#[tokio::test]
async fn a_cancel_waiting_for_room_misses_a_prompt_sent_after_it() {
    let thread = SessionId::new("thread-a");
    let (op_tx, mut op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx.clone(),
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    let running = state.mark_running(&thread);
    // The queue is full, so the cancel waits for room.
    op_tx.send(AgentOp::NewSession).await.unwrap();
    // A prompt of the thread waiting for the lock: the cancel marks it in the
    // same hold of the mutex in which it finds the running prompt, so its
    // wake says the cancel has found the old one.
    let waiting = state.queue_prompt(&thread);
    let cancelling = Arc::clone(&state);
    let waiting_thread = thread.clone();
    let cancel = tokio::spawn(async move { cancelling.cancel_prompt(&waiting_thread).await });
    tokio::time::timeout(Duration::from_secs(5), waiting.cancelled())
        .await
        .expect("the cancel found the running prompt");
    assert!(!cancel.is_finished(), "no room yet");
    drop(waiting);
    // The prompt ends, and another of the thread runs, before there is room.
    drop(running);
    let later = state.mark_running(&thread);
    assert!(matches!(op_rx.recv().await, Some(AgentOp::NewSession)));
    tokio::time::timeout(Duration::from_secs(2), cancel)
        .await
        .expect("the cancel gets its room")
        .unwrap();
    assert!(later.begin_step(|_| ()).is_some(), "sent after the cancel");
    assert!(
        op_rx.try_recv().is_err(),
        "no `Cancel` for a prompt it missed"
    );
}

/// The boot's one-time notices (an ignored `api_key:` line, say) reach the first reply and no other.
#[tokio::test]
async fn startup_notices_are_taken_once() {
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(Config::default()), scratch_config()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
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
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.yaml");
    let y = agent::ProviderName::new("Y").unwrap();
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
    loaded.claim_key_mark(&agent::ProviderName::openai());
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (_event_tx, event_rx) = mpsc::channel(1);
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(Config::default()),
        GlobalConfig::new(Arc::new(loaded), file.clone()),
        test_memory(),
        Arc::new(agent::Registry::new()),
    );
    // Another process enters Y's key, then this one saves a default.
    let mut other = agent::config::read_config_file(&file).unwrap();
    other.apply_key_change(&y, Some(SecretString::from("k".to_string())));
    agent::config::save_config_to_path(&file, &other).unwrap();
    state
        .save_default("conversation", |config| {
            config.profile = Some("claude".to_string());
        })
        .await;

    let document = state.global_config.lock().unwrap();
    assert!(
        document.providers[&y].has_keyring_secret,
        "the mark as written"
    );
    assert_eq!(
        document.changed_this_session,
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
    let state = AcpState::new(
        op_tx,
        event_rx,
        None,
        Arc::new(cfg.clone()),
        GlobalConfig::new(Arc::new(cfg), scratch_config()),
        test_memory(),
        Arc::new(registry),
    );
    let sid = SessionId::new("websearch");

    let shown = state.websearch_command(&sid, "websearch", "").await;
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

    let said = state
        .websearch_command(&sid, "websearch", "beta-search")
        .await;
    assert_eq!(said, present::web_search_chosen("beta-search"));
    assert!(state
        .current_config()
        .plugins_off()
        .contains(&alpha.display().to_string()));
    let again = state
        .websearch_command(&sid, "websearch", "beta-search")
        .await;
    assert_eq!(again, present::web_search_already("beta-search"));
    let unknown = state.websearch_command(&sid, "websearch", "brave").await;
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
