//! `/plugins`, and a server's or a plugin's key as a config option.

use super::*;

/// `/plugins` lists the rows the sheets draw, as text: each plugin with its
/// state in the skills sheet's words, its folder, and its hooks.
#[tokio::test]
async fn plugins_lists_the_sheets_rows_and_a_filter_narrows_them() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            write_project_plugin(&harness.dir.0, "acp-alpha");
            write_project_plugin(&harness.dir.0, "acp-beta");
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/plugins").await?;
            prompt(&cx, &session_id, "/plugins beta").await?;
            prompt(&cx, &session_id, "/plugins nothing-like-it").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("### acp-alpha"), "{text}");
    assert!(text.contains("### acp-beta"), "{text}");
    assert!(
        text.contains("Asks before it loads · .lulu/plugins/acp-alpha"),
        "{text}"
    );
    assert!(
        text.contains("Project plugins ask before they load"),
        "{text}"
    );
    assert!(
        text.contains("No plugin has \"nothing-like-it\" in its name."),
        "{text}"
    );
    assert_eq!(
        text.matches("### acp-alpha").count(),
        1,
        "the filtered list leaves acp-alpha out"
    );
}

/// The config `mcp` holding one server the user configured, `mine`, that is
/// owed the key `MINE_KEY`.
fn config_with_a_keyed_server() -> Config {
    let mut cfg = Config::default();
    cfg.capabilities.insert(
        "mcp".to_string(),
        agent::config::schema::CapabilityEntry {
            enabled: true,
            configurations: [(
                "servers".to_string(),
                serde_json::json!({"mine": {"transport": "stdio", "command": "my-server",
                    "secrets": [{"env": "MINE_KEY", "label": "Mine key",
                                 "url": "https://example.com/keys"}]}}),
            )]
            .into_iter()
            .collect(),
        },
    );
    cfg
}

/// A key an MCP server is owed is a setting of the server in the config
/// options: the option lists its state in the words `/status` prints and says
/// how to set it in a terminal. It never takes the key: a value sent through
/// the editor is refused with nothing written, and the refusal does not hold
/// it. `check` reads the keyring again (the key was set in a terminal), and
/// `forget` clears a kept key through the one shared op.
#[tokio::test]
async fn a_servers_key_is_a_config_option_that_takes_no_key_and_forgets() {
    use agent::credentials::{CredentialStore as _, MemoryStore, SecretString};
    use agent::server_keys::KeyBook;
    const VALUE: &str = "srch-0123456789abcdef-THE-KEY";
    const OPTION: &str = "key:mcp:mine:MINE_KEY";
    const ACCOUNT: &str = "mcp:mine:MINE_KEY";
    let store = Arc::new(MemoryStore::new());
    let kept = store.clone();
    let ((opened, refusal, after_refusal, checked, forgot), _) = run_with(
        Script::new(),
        config_with_a_keyed_server(),
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness.state.set_server_keys(KeyBook::new(store.clone()));
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let session_id = session.session_id;
            let opened = session.config_options.unwrap_or_default();
            let refusal = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    OPTION,
                    VALUE,
                ))
                .block_task()
                .await
                .err()
                .map(|error| format!("{error:?}"));
            let after_refusal = store.get(ACCOUNT).unwrap().is_some();
            // Set in a terminal (`lulu keys set`), then checked from the editor.
            store
                .set(ACCOUNT, &SecretString::from(VALUE.to_string()))
                .unwrap();
            let checked = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    OPTION,
                    "check",
                ))
                .block_task()
                .await?
                .config_options;
            let forgot = cx
                .send_request(SetSessionConfigOptionRequest::new(
                    session_id, OPTION, "forget",
                ))
                .block_task()
                .await?
                .config_options;
            Ok((opened, refusal, after_refusal, checked, forgot))
        },
    )
    .await;

    let word = |options: &[SessionConfigOption]| option_value(options, OPTION);
    assert_eq!(word(&opened), "missing");
    assert_eq!(word(&checked), "set");
    assert_eq!(word(&forgot), "missing");

    let refusal = refusal.expect("a key sent as the value is refused");
    assert!(
        refusal.contains("Nothing was saved: lulu takes no key through the editor."),
        "{refusal}"
    );
    assert!(
        refusal.contains(r#"lulu keys set \"mcp:mine:MINE_KEY\""#),
        "{refusal}"
    );
    assert!(!refusal.contains(VALUE) && !refusal.contains("0123456789abcdef"));
    assert!(!after_refusal, "the refused key was not written");

    let option = opened
        .iter()
        .find(|option| option.id.0.as_ref() == OPTION)
        .unwrap();
    let wire = serde_json::to_value(option).unwrap();
    assert_eq!(wire["name"], "Mine key (mine)");
    assert_eq!(
        wire["description"],
        "Get a key at example.com. Set it in a terminal with \
         `lulu keys set \"mcp:mine:MINE_KEY\"` (it reads the key hidden), then check again."
    );
    assert_eq!(
        select_choices(&opened, OPTION),
        [
            ("missing".to_string(), "key missing: Mine key".to_string()),
            ("check".to_string(), "Check the keyring again".to_string()),
        ],
        "nothing to forget while none is kept"
    );
    assert_eq!(
        select_choices(&checked, OPTION),
        [
            ("set".to_string(), "key set: Mine key".to_string()),
            ("check".to_string(), "Check the keyring again".to_string()),
            ("forget".to_string(), "Forget the key".to_string()),
        ],
        "the choices say it in /status's words"
    );
    for options in [&opened, &checked, &forgot] {
        let everything = serde_json::to_string(options).unwrap();
        assert!(!everything.contains(VALUE) && !everything.contains("0123456789abcdef"));
    }
    assert!(kept.get(ACCOUNT).unwrap().is_none(), "forget cleared it");
}

/// A store that leaves the OS keyring alone by the person's choice
/// (`key_store: env`), and holds nothing.
struct KeyringOff;

impl agent::credentials::CredentialStore for KeyringOff {
    fn get(
        &self,
        _account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, agent::credentials::CredentialError> {
        Err(agent::credentials::CredentialError::Off("off".to_string()))
    }

    fn set(
        &self,
        account: &str,
        _secret: &agent::credentials::SecretString,
    ) -> Result<(), agent::credentials::CredentialError> {
        self.get(account).map(|_| ())
    }

    fn delete(&self, account: &str) -> Result<(), agent::credentials::CredentialError> {
        self.get(account).map(|_| ())
    }

    fn is_available(&self) -> bool {
        false
    }

    fn off_because(&self) -> Option<&str> {
        Some("key_store: env")
    }
}

/// Where the keyring is off by choice a server's key is read from lulu's
/// environment (here the variable the user's config maps it to): its option
/// has one choice, where it comes from and whether it is set, offers no
/// keyring to check nor key to forget, and says to export the variable; a key
/// sent as the value, and `forget`, are refused with the variable named.
#[tokio::test]
async fn a_servers_key_under_env_is_one_read_only_choice_that_names_its_variable() {
    use agent::server_keys::KeyBook;
    const VALUE: &str = "srch-0123456789abcdef-THE-KEY";
    const OPTION: &str = "key:mcp:mine:MINE_KEY";
    const SOURCE: &str = "LULU_ACP_ENVTEST_MINE_KEY";
    std::env::remove_var(SOURCE);
    let mut cfg = config_with_a_keyed_server();
    cfg.set_capability_config_value(
        "mcp",
        "secret_env",
        serde_json::json!({"mine": {"MINE_KEY": SOURCE}}),
    );
    let ((opened, sent, forgotten, checked), _) = run_with(
        Script::new(),
        cfg,
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(KeyringOff)));
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let session_id = session.session_id;
            let opened = session.config_options.unwrap_or_default();
            let ask = async |value: &'static str| {
                cx.send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    OPTION,
                    value,
                ))
                .block_task()
                .await
                .map(|answered| answered.config_options)
                .map_err(|error| format!("{error:?}"))
            };
            let sent = ask(VALUE).await;
            let forgotten = ask("forget").await;
            let checked = ask("check").await;
            Ok((opened, sent, forgotten, checked))
        },
    )
    .await;

    let words = format!("From ${SOURCE} · not set — export it before starting lulu");
    assert_eq!(
        select_choices(&opened, OPTION),
        [("missing".to_string(), words)],
        "nothing to check or forget"
    );
    let option = opened
        .iter()
        .find(|option| option.id.0.as_ref() == OPTION)
        .unwrap();
    let wire = serde_json::to_value(option).unwrap();
    assert_eq!(wire["name"], "Mine key (mine)");
    assert_eq!(
        wire["description"],
        format!(
            "Get a key at example.com. Export {SOURCE} before you start lulu: a server's key is \
             read from lulu's environment when the server starts."
        )
    );
    let sent = sent.expect_err("a key sent as the value is refused");
    assert!(
        sent.contains(&format!("Export {SOURCE} before you start lulu")),
        "{sent}"
    );
    assert!(
        !sent.contains("lulu keys set") && !sent.contains(VALUE),
        "{sent}"
    );
    let forgotten = forgotten.expect_err("nothing to forget is a refusal");
    assert!(forgotten.contains(&format!("${SOURCE}")), "{forgotten}");
    assert!(
        checked.is_ok(),
        "a check of an environment that cannot change is no error"
    );
}

/// Where the keyring is off by choice a plugin's key is read from nothing
/// until the person allows it: its option says so and has the choice `use`
/// (`Use $VAR`), the one act that writes the mapping to the user's config, after
/// which the option says where it is read from and offers `stop` to take it
/// back. The editor sending `use` for a key that waits for nothing is refused.
#[tokio::test]
async fn a_plugins_key_under_env_waits_for_use_and_stop_takes_it_back() {
    use agent::server_keys::KeyBook;
    const OPTION: &str = "key:mcp:acp-env/acp-env:ENV_KEY";
    let ((opened, used, stopped, config_after_use, config_after_stop), _) = run_with(
        Script::new(),
        Config::default(),
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(KeyringOff)));
            harness
                .state
                .set_workspace_dirs(vec![harness.dir.0.clone()]);
            let dir = write_project_plugin(&harness.dir.0, "acp-env");
            std::fs::write(
                dir.join("mcp.json"),
                r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                    "mcpServers":{"acp-env":{"type":"stdio","command":"server"}}}"#,
            )
            .unwrap();
            std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
            std::fs::write(
                dir.join("dev.lulu/hooks.json"),
                r#"{"protocol":1,"secrets":[{"server":"acp-env","env":"ENV_KEY","label":"Env key"}]}"#,
            )
            .unwrap();
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            let session_id = session.session_id;
            let opened = session.config_options.unwrap_or_default();
            let ask = async |value: &'static str| {
                cx.send_request(SetSessionConfigOptionRequest::new(
                    session_id.clone(),
                    OPTION,
                    value,
                ))
                .block_task()
                .await
                .map(|answered| answered.config_options)
                .map_err(|error| format!("{error:?}"))
            };
            let used = ask("use").await;
            let config_after_use = harness
                .state
                .current_config()
                .capability_config_value("mcp", "secret_env")
                .cloned();
            let stopped = ask("stop").await;
            let config_after_stop = harness
                .state
                .current_config()
                .capability_config_value("mcp", "secret_env")
                .cloned();
            Ok((opened, used, stopped, config_after_use, config_after_stop))
        },
    )
    .await;

    assert_eq!(
        select_choices(&opened, OPTION),
        [
            (
                "missing".to_string(),
                "Not read until you allow it: Use $ENV_KEY".to_string()
            ),
            ("use".to_string(), "Use $ENV_KEY".to_string()),
        ]
    );
    let used = used.expect("allowing is accepted");
    assert_eq!(
        select_choices(&used, OPTION),
        [
            (
                "missing".to_string(),
                "From $ENV_KEY · not set — export it before starting lulu".to_string()
            ),
            ("stop".to_string(), "Stop using $ENV_KEY".to_string()),
        ]
    );
    assert_eq!(
        config_after_use,
        Some(serde_json::json!({"acp-env/acp-env": {"ENV_KEY": "ENV_KEY"}}))
    );
    stopped.expect("taking it back is accepted");
    assert_eq!(config_after_stop, None);
}

/// `/plugins` lists, under a plugin whose server is owed a key, the key's
/// state in the words `/status` prints: a missing one is said there.
#[tokio::test]
async fn plugins_says_a_plugins_missing_key_under_it() {
    use agent::credentials::MemoryStore;
    use agent::server_keys::KeyBook;
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(MemoryStore::new())));
            let dir = write_project_plugin(&harness.dir.0, "acp-keyed");
            std::fs::write(
                dir.join("mcp.json"),
                r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                "mcpServers":{"local":{"type":"stdio","command":"server"}}}"#,
            )
            .unwrap();
            std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
            std::fs::write(
                dir.join("dev.lulu/hooks.json"),
                r#"{"protocol":1,"secrets":[{"server":"local","env":"SEARCH_API_KEY",
                "label":"Search API key","url":"https://example.com/keys"}]}"#,
            )
            .unwrap();
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/plugins acp-keyed").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("### acp-keyed"), "{text}");
    assert!(text.contains("\nkey missing: Search API key\n"), "{text}");
}

/// A key a plugin's server is owed is named for the server as the transcript
/// and `/status` name it: the plugin's main server (named like its plugin) by
/// the plugin's name, another by `plugin/server`, and, when the user
/// configured a server of the plugin's name, which keeps it, the plugin's main
/// server by `plugin/plugin`. The option's id keeps the server's id: it is
/// the key's account.
#[tokio::test]
async fn a_plugin_servers_key_option_is_named_for_the_server_as_the_model_sees_it() {
    use agent::credentials::MemoryStore;
    use agent::server_keys::KeyBook;
    let keyed_plugin = |workspace: &Path| {
        let dir = write_project_plugin(workspace, "acp-exa");
        std::fs::write(
            dir.join("mcp.json"),
            r#"{"$schema":"https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                "mcpServers":{"acp-exa":{"type":"stdio","command":"server"},
                              "other":{"type":"stdio","command":"server"}}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            r#"{"protocol":1,"secrets":[
                {"server":"acp-exa","env":"EXA_KEY","label":"Exa key"},
                {"server":"other","env":"OTHER_KEY","label":"Other key"}]}"#,
        )
        .unwrap();
    };
    let names = |options: &[SessionConfigOption]| -> Vec<(String, String)> {
        options
            .iter()
            .filter(|option| option.id.0.starts_with("key:mcp:acp-exa/"))
            .map(|option| {
                let value = serde_json::to_value(option).unwrap();
                (
                    option.id.0.to_string(),
                    value["name"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let pair = |id: &str, name: &str| (id.to_owned(), name.to_owned());

    let (opened, _) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(MemoryStore::new())));
            harness
                .state
                .set_workspace_dirs(vec![harness.dir.0.clone()]);
            keyed_plugin(&harness.dir.0);
            let session = {
                cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                    .block_task()
                    .await?;
                cx.send_request(NewSessionRequest::new(harness.dir.0.clone()))
                    .block_task()
                    .await?
            };
            Ok(session.config_options.unwrap_or_default())
        },
    )
    .await;
    assert_eq!(
        names(&opened),
        [
            pair("key:mcp:acp-exa/acp-exa:EXA_KEY", "Exa key (acp-exa)"),
            pair(
                "key:mcp:acp-exa/other:OTHER_KEY",
                "Other key (acp-exa/other)"
            ),
        ]
    );

    let mut cfg = config_with_a_keyed_server();
    cfg.capabilities
        .get_mut("mcp")
        .unwrap()
        .configurations
        .insert(
            "servers".to_string(),
            serde_json::json!({"acp-exa": {"transport": "stdio", "command": "mine"}}),
        );
    let ((opened,), _) = run_with(
        Script::new(),
        cfg,
        "allow",
        Some("openai:alpha"),
        async move |cx, harness| {
            harness
                .state
                .set_server_keys(KeyBook::new(Arc::new(MemoryStore::new())));
            harness
                .state
                .set_workspace_dirs(vec![harness.dir.0.clone()]);
            keyed_plugin(&harness.dir.0);
            cx.send_request(InitializeRequest::new(ProtocolVersion::LATEST))
                .block_task()
                .await?;
            let session = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?;
            Ok((session.config_options.unwrap_or_default(),))
        },
    )
    .await;
    assert_eq!(
        names(&opened),
        [
            pair(
                "key:mcp:acp-exa/acp-exa:EXA_KEY",
                "Exa key (acp-exa/acp-exa)"
            ),
            pair(
                "key:mcp:acp-exa/other:OTHER_KEY",
                "Other key (acp-exa/other)"
            ),
        ]
    );
}
