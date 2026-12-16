//! The advertised commands, and the pages that show and save settings: mode, sandbox, security.

use super::*;

/// What ACP advertises is the builtin table less its terminal-only rows,
/// then the agent's commands (§10): every name and alias of each, once.
#[tokio::test]
async fn the_advertised_commands_are_the_table_and_the_agents() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            initialize_and_open(&cx, &harness.dir.0).await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let advertised: Vec<String> = client
        .updates
        .iter()
        .rev()
        .find_map(|update| match update {
            SessionUpdate::AvailableCommandsUpdate(update) => Some(
                update
                    .available_commands
                    .iter()
                    .map(|command| command.name.clone())
                    .collect(),
            ),
            _ => None,
        })
        .expect("the commands are advertised");
    let mut expected: Vec<String> = agent::commands::Builtin::ALL
        .into_iter()
        .filter(|builtin| builtin.scope().in_acp())
        .flat_map(|builtin| {
            std::iter::once(builtin.name().to_string())
                .chain(builtin.aliases().iter().map(ToString::to_string))
        })
        .collect();
    // The fake agent's own: `clear` and `compact` are the table's
    // already, its skill is new, and its terminal-only `expand` is left out.
    expected.push("agents-skill".to_string());
    expected.sort();
    let mut advertised = advertised;
    advertised.sort();
    assert_eq!(advertised, expected);
}

/// `/settings` ends with the model's engine and limits, a row each, in the
/// words `/model` and `/status` use (`present::model_fact_rows`).
#[tokio::test]
async fn settings_show_the_engine_and_limits_in_the_shared_words() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/settings").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig::default();
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let alpha: ModelRef = "openai:alpha".parse().unwrap();
    let rows =
        agent::present::model_fact_rows(&agent::model_facts::ModelFacts::for_model(&alpha, &cfg));
    assert!(
        text.contains("| Engine | OpenAI, the official endpoint |"),
        "{text}"
    );
    // What each part of a request may take sits among the limits.
    for field in ["Reply room", "Thinking allowance", "Tool result cap"] {
        assert!(text.contains(&format!("| {field} |")), "{field} in {text}");
    }
    for row in rows {
        assert!(
            text.contains(&format!("| {} | {} |", row.field, row.value)),
            "{} in {text}",
            row.field
        );
    }
}

/// `/mode auto` switches the session and saves the default, as the TUI's
/// does; the old name `/permissions` still works, and saves too; `--save` is
/// no word of the command any more.
#[tokio::test]
async fn mode_saves_the_default_under_its_old_name_too() {
    let (config_file, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/mode auto").await?;
            prompt(&cx, &session_id, "/permissions bypass").await?;
            prompt(&cx, &session_id, "/mode auto --save").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("Saved as default: permission mode auto"),
        "{text}"
    );
    assert!(
        text.contains("Saved as default: permission mode bypass"),
        "{text}"
    );
    assert!(
        text.contains("Unknown permission mode 'auto --save'"),
        "{text}"
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.refreshes, 2, "the agent takes each saved config");
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(
        saved.contains(
            "  permission:\n    enabled: true\n    configurations:\n      mode: bypass\n"
        ),
        "the permission capability's mode: {saved}"
    );
}

/// The bare `/sandbox` says the Security page and the usage (an editor has no
/// Settings sheet), and `/sandbox network off` saves the switch as the default
/// every session's next command runs under, in the SDK's words.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[tokio::test]
async fn sandbox_says_its_state_and_saves_a_switch() {
    let (config_file, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/sandbox").await?;
            prompt(&cx, &session_id, "/sandbox network off").await?;
            prompt(&cx, &session_id, "/sandbox sideways").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("## Sandbox"), "{text}");
    assert!(text.contains("In force: on ("), "{text}");
    assert!(
        text.contains("Usage: /sandbox [on | off"),
        "the report is followed by the usage: {text}"
    );
    assert!(
        text.contains("Sandbox network off. Applies from each session's next turn."),
        "{text}"
    );
    assert!(text.contains("Usage: /sandbox"), "{text}");
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.refreshes, 1, "the agent takes the saved config");
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(saved.contains("sandbox_network: false"), "{saved}");
}

/// With the sandbox off, the switches under it are saved and change nothing:
/// `/sandbox network off` says it applies when Sandbox is on, and the page's
/// table says so after each of the four values; turning the sandbox back on
/// takes the words away and keeps the saved value.
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[tokio::test]
async fn sandbox_off_says_the_other_switches_apply_when_it_is_on() {
    use super::harness::run_registered;
    use agent::capabilities_core::{
        sandbox, Capability, CapabilityGroup, CapabilityKind, CapabilitySetting,
    };
    /// The io capability as the page reads it: its name and its settings.
    struct FakeIo;
    impl Capability for FakeIo {
        fn name(&self) -> &'static str {
            sandbox::CAPABILITY
        }
        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("io")
        }
        fn group(&self) -> CapabilityGroup {
            CapabilityGroup::Core
        }
        fn settings(&self) -> &'static [CapabilitySetting] {
            sandbox::SETTINGS
        }
    }
    let registry = agent::Registry::new();
    registry.register(|_| Arc::new(FakeIo));
    let mut cfg = Config::default();
    let mut provider = agent::ProviderConfig {
        effort_levels: Some(openai_levels()),
        ..Default::default()
    };
    provider
        .models
        .insert("alpha".to_string(), agent::config::ModelSettings::default());
    cfg.providers.insert(ProviderName::openai(), provider);
    let (config_file, harness) = run_registered(
        Script::new(),
        cfg,
        Arc::new(registry),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/sandbox off").await?;
            prompt(&cx, &session_id, "/sandbox network off").await?;
            prompt(&cx, &session_id, "/security").await?;
            prompt(&cx, &session_id, "/sandbox on").await?;
            prompt(&cx, &session_id, "/security").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let messages = agent_messages(&client);
    assert!(
        messages
            .iter()
            .any(|message| message == "Sandbox off. Applies from each session's next turn."),
        "{messages:#?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message == "Sandbox network off. Applies when Sandbox is on."),
        "{messages:#?}"
    );
    let pages: Vec<&String> = messages
        .iter()
        .filter(|message| message.starts_with("# Security"))
        .collect();
    assert_eq!(pages.len(), 2, "{pages:#?}");
    let (off, on) = (pages[0], pages[1]);
    assert!(off.contains("| Sandbox | off |"), "{off}");
    assert!(
        off.contains("| Network | off (applies when Sandbox is on) |"),
        "{off}"
    );
    assert!(
        off.contains("| Hide credentials | on (applies when Sandbox is on) |"),
        "{off}"
    );
    assert!(
        off.contains("| Also writable | none (applies when Sandbox is on) |"),
        "{off}"
    );
    assert_eq!(
        off.matches("(applies when Sandbox is on)").count(),
        4,
        "{off}"
    );
    assert!(on.contains("| Network | off |"), "{on}");
    assert!(!on.contains("applies when Sandbox is on"), "{on}");
    let saved = std::fs::read_to_string(&config_file).expect("the default is saved");
    assert!(saved.contains("sandbox_network: false"), "{saved}");
}

/// `/security` prints the Security page, five headings in the SDK's order,
/// from the thread's own mode, and takes no other argument than `keys`.
#[tokio::test]
async fn security_prints_the_page_and_takes_only_the_keys_argument() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/security").await?;
            prompt(&cx, &session_id, "/security now").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    let headings: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .filter(|heading| {
            [
                "Sandbox",
                "Permission mode",
                "Guards",
                "Protected places",
                "Keys",
            ]
            .contains(heading)
        })
        .collect();
    assert_eq!(
        headings,
        [
            "Sandbox",
            "Permission mode",
            "Guards",
            "Protected places",
            "Keys"
        ],
        "{text}"
    );
    assert!(text.contains("| shell | asks before it runs |"), "{text}");
    assert!(text.contains("Usage: /security"), "{text}");
}

/// `/security` is the thread's own mode, not the saved default: A is in
/// `bypass`, B then chose `manual` (which is saved as the default), and each
/// thread's page marks its own mode and says what that mode does with a
/// finding and with lulu's own folders.
#[tokio::test]
async fn security_shows_the_threads_own_mode_not_the_saved_default() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let first = initialize_and_open(&cx, &harness.dir.0).await?;
            cx.send_request(SetSessionModeRequest::new(first.clone(), "bypass"))
                .block_task()
                .await?;
            let second = cx
                .send_request(NewSessionRequest::new(harness.dir.0.clone()))
                .block_task()
                .await?
                .session_id;
            cx.send_request(SetSessionModeRequest::new(second.clone(), "manual"))
                .block_task()
                .await?;
            prompt(&cx, &first, "/security").await?;
            prompt(&cx, &second, "/security").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let pages: Vec<String> = agent_messages(&client)
        .into_iter()
        .filter(|message| message.starts_with("# Security"))
        .collect();
    assert_eq!(pages.len(), 2, "{pages:#?}");
    let (first, second) = (&pages[0], &pages[1]);
    assert!(first.contains("| Bypass (in force) |"), "{first}");
    assert!(!first.contains("| Manual (in force) |"), "{first}");
    assert!(
        first.contains("| shell | runs without asking, but denies"),
        "{first}"
    );
    assert!(
        first.contains("In Bypass: a delete is refused, a write runs without asking"),
        "{first}"
    );
    assert!(second.contains("| Manual (in force) |"), "{second}");
    assert!(
        second.contains("| shell | asks before it runs |"),
        "{second}"
    );
    assert!(
        second.contains("In Manual: a write or delete asks before it runs"),
        "{second}"
    );
}

/// `/security keys env` saves where keys are kept in the user's own config, says
/// it applies at the next start, and `/security keys keyring` takes it back; a
/// wrong word gets the usage. The Keys table marks the saved choice.
#[tokio::test]
async fn security_keys_saves_the_key_store() {
    let (config_file, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/security keys env").await?;
            prompt(&cx, &session_id, "/security").await?;
            prompt(&cx, &session_id, "/security keys memory").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let text = all_agent_text(&harness.client.lock().unwrap());
    assert!(
        text.contains("Provider keys will come from the environment only"),
        "{text}"
    );
    assert!(text.contains("from the next start"), "{text}");
    assert!(text.contains("| Environment (saved) |"), "{text}");
    assert!(
        text.contains("Usage: /security [keys keyring|env]"),
        "{text}"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the setting is saved");
    assert!(saved.contains("key_store: env"), "{saved}");

    let (config_file, _harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/security keys env").await?;
            prompt(&cx, &session_id, "/security keys keyring").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let saved = std::fs::read_to_string(&config_file).expect("the setting is saved");
    assert!(
        !saved.contains("key_store"),
        "the default leaves the file: {saved}"
    );
}

/// A `/security keys env` whose save fails (the file cannot be written over)
/// says so and claims nothing: the answer is a failure, the page still shows the
/// keyring as the saved choice, and the file is as it was.
#[tokio::test]
async fn security_keys_says_when_the_save_fails() {
    let (file, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            let file = harness.dir.0.join("config.yaml");
            // A file that does not parse is never written over.
            std::fs::write(&file, "model: [unclosed\n").expect("break the file");
            prompt(&cx, &session_id, "/security keys env").await?;
            prompt(&cx, &session_id, "/security").await?;
            Ok(file)
        },
    )
    .await;
    let text = all_agent_text(&harness.client.lock().unwrap());
    assert!(
        text.contains("Could not save where provider keys are kept"),
        "{text}"
    );
    assert!(text.contains("Nothing was changed."), "{text}");
    assert!(
        !text.contains("Provider keys will come from the environment only"),
        "the answer claimed a save that did not happen: {text}"
    );
    assert!(!text.contains("| Environment (saved) |"), "{text}");
    assert!(text.contains("| OS keyring (saved) |"), "{text}");
    assert_eq!(
        std::fs::read_to_string(&file).expect("the file"),
        "model: [unclosed\n"
    );
}
