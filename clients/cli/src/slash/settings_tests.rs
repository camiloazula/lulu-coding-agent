//! §10: the canonical command names and their aliases, `/settings` and the
//! commands that open one of its tabs, and slash results as notices.

use crate::events::senders::LoopSenders;
use std::sync::Arc;

use agent::AgentOp;
use capability_permission::PermissionConfigExt;
use crossterm::event::{KeyCode, KeyEvent};
use tokio::sync::mpsc;

use super::catalog::builtin_for_verb;
use super::*;
use crate::app::App;
use crate::panels::{ActivePanel, SettingsTab};
use crate::turn::TurnBlock;

fn app() -> App {
    App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    )
}

/// `command` typed with an agent that answers nothing.
async fn run(app: &mut App, command: &str) -> SlashAction {
    let (op_tx, _op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    run_slash(app, &LoopSenders::for_test(&op_tx, &pending_tx), command).await
}

fn focused(app: &App) -> Option<String> {
    app.panel
        .sheet()
        .and_then(|sheet| sheet.focused().map(|row| row.id.clone()))
}

/// Every old name is an alias of its canonical command (§10): one catalog
/// entry, one palette row.
#[test]
fn every_alias_names_its_canonical_command() {
    for (alias, name) in [
        ("permissions", "mode"),
        ("session", "resume"),
        ("sessions", "resume"),
        ("help", "keys"),
        ("quit", "exit"),
    ] {
        let command = builtin_for_verb(alias).unwrap_or_else(|| panic!("/{alias}"));
        assert_eq!(command.name, name, "/{alias}");
        assert!(command.aliases.contains(&alias), "/{alias}");
        let by_name = builtin_for_verb(name).unwrap_or_else(|| panic!("/{name}"));
        assert_eq!(by_name.name, name);
    }
    assert!(is_builtin_verb("/settings"));
    // `/thinking` is its own command now: thinking on or off, apart from the
    // effort level `/effort` sets.
    let thinking = builtin_for_verb("thinking").expect("/thinking");
    assert_eq!(thinking.name, "thinking");
    assert!(COMMANDS.iter().any(|command| command.name == "thinking"));
    // The old names are aliases, not commands of their own.
    for old in ["permissions", "session", "sessions", "help"] {
        assert!(
            !COMMANDS.iter().any(|command| command.name == old),
            "/{old}"
        );
    }
}

/// Each command and each of its aliases opens the same sheet, on the same
/// tab and row (§10), and says nothing in the transcript.
#[tokio::test]
async fn every_name_and_alias_opens_its_tab_with_its_row_focused() {
    let cases: [(&[&str], Option<SettingsTab>, Option<&str>); 11] = [
        (
            &["/mode", "/permissions"],
            Some(SettingsTab::Permissions),
            Some("auto"),
        ),
        (&["/effort", "/thinking"], Some(SettingsTab::Effort), None),
        (&["/profile"], Some(SettingsTab::Profile), Some("agents")),
        (&["/model"], Some(SettingsTab::Model), None),
        (&["/capabilities"], Some(SettingsTab::Capabilities), None),
        (&["/mcp"], Some(SettingsTab::Integrations), Some("mcp")),
        // Its row is the provider chosen (`slash/tests.rs`); this registry
        // holds none.
        (&["/websearch"], Some(SettingsTab::Integrations), None),
        (&["/logger"], Some(SettingsTab::Logs), Some("logging")),
        (&["/telemetry"], Some(SettingsTab::Logs), Some("telemetry")),
        (&["/keys", "/help"], None, None),
        (&["/resume", "/session", "/sessions"], None, None),
    ];
    for (commands, tab, row) in cases {
        for command in commands {
            let mut app = app();
            let action = run(&mut app, command).await;
            assert_eq!(action, SlashAction::Continue, "{command}");
            assert!(app.panel.is_open(), "{command}");
            assert_eq!(app.panel.settings_tab(), tab, "{command}");
            if let Some(row) = row {
                assert_eq!(focused(&app).as_deref(), Some(row), "{command}");
            }
            assert!(
                app.conversation.transcript.pending_blocks.is_empty(),
                "{command} says nothing"
            );
        }
    }
    // `/effort` opens on the session's level; `/thinking` on the thinking row
    // where the engine has a switch, else on the level too.
    let mut app = app();
    run(&mut app, "/effort").await;
    assert_eq!(focused(&app), Some(app.effort_level()));
    run(&mut app, "/thinking").await;
    assert_eq!(focused(&app), Some(app.effort_level()));
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        agent::ProviderName::openai(),
        agent::ProviderConfig {
            engine: Some(agent::model::EngineChoice::Named(
                agent::model::Engine::LlamaCpp,
            )),
            ..Default::default()
        },
    );
    let mut switch = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(cfg.clone()),
        Arc::new(cfg),
        None,
        vec![],
    );
    run(&mut switch, "/thinking").await;
    assert_eq!(focused(&switch).as_deref(), Some("thinking:on"));
    run(&mut app, "/help").await;
    assert!(matches!(app.panel, ActivePanel::Keys(_)));
    run(&mut app, "/sessions").await;
    assert!(matches!(app.panel, ActivePanel::Session(_)));
}

/// `/settings` opens on the tab last shown: the one a command opened, or
/// the one `←` `→` moved to. The first time, it is Model.
#[tokio::test]
async fn settings_opens_on_the_tab_last_used() {
    let mut app = app();
    assert_eq!(app.settings_tab, SettingsTab::Model);
    run(&mut app, "/logger").await;
    app.panel = ActivePanel::None;
    run(&mut app, "/settings").await;
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Logs));

    // `←` from Logs is Integrations, then the sheet closes.
    crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Left));
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Integrations));
    crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Esc));
    assert!(!app.panel.is_open());
    run(&mut app, "/settings").await;
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Integrations));
}

/// The alias with arguments is the command with arguments:
/// `/permissions bypass` switches the session, saves the default, and says
/// so in one notice.
#[tokio::test]
async fn permissions_bypass_switches_and_saves() {
    let mut app = app();
    app.session_id = Some("s-1".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/permissions bypass",
    )
    .await;

    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { session_id, name, value, .. })
            if session_id == "s-1" && name == "mode" && value == "bypass"
    ));
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { cfg, .. })
            if cfg.permission_mode().as_deref() == Some("bypass")
    ));
    assert_eq!(
        app.settings.global_config.permission_mode().as_deref(),
        Some("bypass")
    );
    assert!(!app.panel.is_open());
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Saved as default: permission mode bypass"
    ));
    // Drawn as §9.9's notice: `→` and the one line.
    let lines =
        crate::turn::render::block_to_lines(&app.conversation.transcript.pending_blocks[0], 80);
    let drawn: String = lines[0]
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(drawn, "  → Saved as default: permission mode bypass");

    // `/mode` is the same command.
    run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/mode manual",
    )
    .await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::SetSessionSetting { name, value, .. }) if name == "mode" && value == "manual"
    ));
}

/// `/resume <id>` loads that session; `/session load <id>` still does.
#[tokio::test]
async fn resume_with_an_id_loads_the_session() {
    for command in ["/resume 3fa2c1", "/session load 3fa2c1", "/sessions 3fa2c1"] {
        let mut app = app();
        let (op_tx, mut op_rx) = mpsc::channel(1);
        let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
        run_slash(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx),
            command,
        )
        .await;
        assert!(
            matches!(
                op_rx.try_recv(),
                Ok(AgentOp::LoadSession { session_id, .. }) if session_id == "3fa2c1"
            ),
            "{command}"
        );
    }
    let mut app = app();
    run(&mut app, "/resume a b").await;
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::Error { text }] if text.contains("/resume [id]")
    ));
}

/// No slash result renders as a tool row (§9.6): every builtin, bare and
/// with a wrong argument, with the agent gone, reports through notices and
/// errors only.
#[tokio::test]
async fn no_slash_result_renders_as_a_tool_row() {
    for command in COMMANDS {
        for arg in ["", " bogus", " a:b"] {
            let mut app = app();
            let (op_tx, op_rx) = mpsc::channel(1);
            drop(op_rx);
            let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
            let typed = format!("/{}{arg}", command.name);
            run_slash(
                &mut app,
                &LoopSenders::for_test(&op_tx, &pending_tx),
                &typed,
            )
            .await;
            assert!(
                !app.conversation
                    .transcript
                    .pending_blocks
                    .iter()
                    .any(|block| matches!(block, TurnBlock::ToolCall { .. })),
                "{typed}: {:?}",
                app.conversation.transcript.pending_blocks
            );
        }
    }
    // Nor do the results of the agent's own commands.
    let mut app = app();
    let (op_tx, _op_rx) = mpsc::channel(1);
    dispatch::apply_outcome(
        &mut app,
        &op_tx,
        "/skill",
        agent::capabilities_core::SlashOutcome::SysMsg("Reloaded.".to_string()),
    )
    .await;
    dispatch::apply_outcome(
        &mut app,
        &op_tx,
        "/skill",
        agent::capabilities_core::SlashOutcome::Unhandled,
    )
    .await;
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }, TurnBlock::Error { .. }] if text == "Reloaded."
    ));
}

/// `/sandbox` opens Settings › Security on the sandbox switch; a form sets
/// one, saves it as the default and says it applies to every session
/// (`agent::commands::sandbox`).
#[cfg(all(unix, not(lulu_no_sandbox)))]
#[tokio::test]
async fn sandbox_opens_io_and_a_form_saves_its_switch() {
    use agent::capabilities_core::sandbox::{Settings, CAPABILITY, SANDBOX};
    let mut tui = app();
    // The registry `lulu` builds, io in it.
    tui.settings.capabilities.registry = Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    assert_eq!(run(&mut tui, "/sandbox").await, SlashAction::Continue);
    assert_eq!(tui.panel.settings_tab(), Some(SettingsTab::Security));
    let switch = agent::capability_rows::setting_id(CAPABILITY, SANDBOX);
    assert_eq!(focused(&tui), Some(switch));

    let mut tui = app();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    run_slash(
        &mut tui,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/sandbox network off",
    )
    .await;
    assert!(!Settings::from_config(&tui.settings.global_config).network);
    assert!(!Settings::from_config(&tui.settings.config).network);
    assert!(Settings::from_config(&tui.settings.config).enabled);
    assert!(
        op_rx.try_recv().is_ok(),
        "the agent is handed the new config"
    );

    let mut tui = app();
    run(&mut tui, "/sandbox sideways").await;
    assert!(Settings::from_config(&tui.settings.global_config).enabled);
    assert!(
        tui.conversation
            .transcript
            .pending_blocks
            .iter()
            .any(|block| format!("{block:?}").contains("Usage: /sandbox")),
        "{:?}",
        tui.conversation.transcript.pending_blocks
    );
}

/// `/security keys env` saves where keys are kept in the user's own config and
/// says it applies at the next start, without a sheet; `keys keyring` takes it
/// back.
#[tokio::test]
async fn security_keys_saves_the_key_store_and_says_it_applies_at_the_next_start() {
    use agent::config::KeyStore;
    let mut tui = app();
    run(&mut tui, "/security keys env").await;
    assert!(!tui.panel.is_open());
    assert_eq!(tui.settings.config.key_store(), KeyStore::Env);
    assert_eq!(tui.settings.global_config.key_store(), KeyStore::Env);
    assert!(
        tui.conversation
            .transcript
            .pending_blocks
            .iter()
            .any(|block| format!("{block:?}").contains("next start")),
        "{:?}",
        tui.conversation.transcript.pending_blocks
    );
    run(&mut tui, "/security keys keyring").await;
    assert_eq!(tui.settings.config.key_store(), KeyStore::Keyring);
    assert_eq!(tui.settings.global_config.key_store, None);
}

/// `/security` opens Settings › Security on the sandbox switch, and takes no
/// other argument than `keys` (`agent::commands::security`).
#[tokio::test]
async fn security_opens_its_tab_and_takes_only_the_keys_argument() {
    let mut tui = app();
    assert_eq!(run(&mut tui, "/security").await, SlashAction::Continue);
    assert_eq!(tui.panel.settings_tab(), Some(SettingsTab::Security));
    assert_eq!(tui.settings_tab, SettingsTab::Security);

    let mut tui = app();
    run(&mut tui, "/security now").await;
    assert!(!tui.panel.is_open());
    assert!(
        tui.conversation
            .transcript
            .pending_blocks
            .iter()
            .any(|block| format!("{block:?}").contains("Usage: /security")),
        "{:?}",
        tui.conversation.transcript.pending_blocks
    );
}
