//! Pending-reply tests of model, effort and config replies: stale ones, reloads, MCP rebuilds.

use super::*;
use crate::events::senders::LoopSenders;

#[tokio::test]
async fn active_reply_applies_continuation() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange {
                result: Ok(Ok(Some("openai:new".parse().unwrap()))),
            },
        ),
    )
    .await;

    assert_eq!(app.settings.model, Some("openai:new".parse().unwrap()));
    assert!(app.pending_reply.pending.is_none());
}

/// Choosing a model keeps the settings sheet open, so the Effort tab
/// opened after the swap lists the new provider's levels, not the ones
/// the sheet opened with; with no model at first, it lists some at all.
#[tokio::test]
async fn a_model_swap_in_the_settings_sheet_changes_the_effort_tab() {
    use crate::events::key_events::press_key;
    use crate::panels::SettingsTab;
    use agent::providers::effort_level_names;
    use agent::BackendProtocol;
    use crossterm::event::{KeyCode, KeyEvent};

    for before in [Some("anthropic:claude-test"), None] {
        let mut app = test_app();
        app.settings.model = before.map(|model| model.parse().unwrap());
        crate::slash::info::open(&mut app, SettingsTab::Model, None);
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ModelChange)
            .unwrap();
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ModelChange {
                    result: Ok(Ok(Some("openai:gpt-test".parse().unwrap()))),
                },
            ),
        )
        .await;
        assert!(app.panel.is_open(), "{before:?}: the sheet stays open");

        for _ in 0..4 {
            press_key(&mut app, KeyEvent::from(KeyCode::Right));
        }

        assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Effort));
        let rows: Vec<&str> = app
            .panel
            .sheet()
            .unwrap()
            .rows()
            .iter()
            .map(|row| row.id.as_str())
            .collect();
        // A locked `thinking` row first (no engine has a switch here), then
        // the provider's own levels.
        let mut expected = vec!["thinking"];
        expected.extend(effort_level_names(BackendProtocol::OpenAi));
        assert_eq!(rows, expected, "{before:?}");
    }
}

/// The Effort tab reached before the swap's reply came in is built
/// again on the next frame, from the provider the agent adopted.
#[tokio::test]
async fn an_effort_tab_open_while_the_model_swaps_follows_the_new_provider() {
    use crate::panels::SettingsTab;
    use agent::providers::effort_level_names;
    use agent::BackendProtocol;

    let mut app = test_app();
    app.settings.model = Some("anthropic:claude-test".parse().unwrap());
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();
    crate::slash::info::open(&mut app, SettingsTab::Effort, None);
    let rows = |app: &App| -> Vec<String> {
        let sheet = app.panel.sheet().unwrap();
        sheet.rows().iter().map(|row| row.id.clone()).collect()
    };
    let with_thinking = |levels: Vec<&'static str>| {
        let mut rows = vec!["thinking".to_string()];
        rows.extend(levels.into_iter().map(str::to_string));
        rows
    };
    assert_eq!(
        rows(&app),
        with_thinking(effort_level_names(BackendProtocol::Anthropic))
    );

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange {
                result: Ok(Ok(Some("openai:gpt-test".parse().unwrap()))),
            },
        ),
    )
    .await;
    app.refresh_panel();

    assert_eq!(
        rows(&app),
        with_thinking(effort_level_names(BackendProtocol::OpenAi))
    );
    assert_eq!(app.panel.settings_tab(), Some(SettingsTab::Effort));
}

#[test]
fn second_pending_reply_is_refused_while_first_is_in_flight() {
    let mut app = test_app();
    assert!(app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .is_some());
    assert!(app
        .begin_agent_reply(PendingAgentReplyKind::Compact)
        .is_none());
}

#[tokio::test]
async fn abandoned_late_reply_still_applies_authoritative_state() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();
    app.abandon_agent_reply_wait();

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange {
                result: Ok(Ok(Some("openai:late".parse().unwrap()))),
            },
        ),
    )
    .await;

    assert_eq!(app.settings.model, Some("openai:late".parse().unwrap()));
    assert!(app.pending_reply.pending.is_none());
}

#[tokio::test]
async fn stale_reply_cannot_clobber_newer_state() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();
    app.settings.model = Some("openai:user-choice".parse().unwrap());
    app.invalidate_pending_agent_reply();

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange {
                result: Ok(Ok(Some("openai:stale".parse().unwrap()))),
            },
        ),
    )
    .await;

    assert_eq!(
        app.settings.model,
        Some("openai:user-choice".parse().unwrap())
    );
    assert!(app.pending_reply.pending.is_none());
}

#[tokio::test]
async fn model_change_failure_keeps_error_semantics() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ModelChange {
                result: Ok(Err(RebuildError::BuildTracking {
                    label: "invalid model".to_string(),
                })),
            },
        ),
    )
    .await;

    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(crate::turn::TurnBlock::Error { text })
            if text.contains("Model change failed: invalid model")
    ));
}

#[tokio::test]
async fn external_config_commit_waits_for_successful_agent_reply() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
        .unwrap();
    let runtime = agent::Config {
        profile: Some("claude".to_string()),
        ..agent::Config::default()
    };
    let global = runtime.clone();

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ConfigReload {
                success_message: None,
                commit: Some(Box::new(ConfigCommit::new(runtime, global, 0))),
                renames: Vec::new(),
                result: Ok(Err(RebuildError::BuildTracking {
                    label: "bad provider".to_string(),
                })),
            },
        ),
    )
    .await;

    assert!(app.settings.config.profile.is_none());
    assert!(app.settings.global_config.profile.is_none());

    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
        .unwrap();
    let runtime = agent::Config {
        profile: Some("claude".to_string()),
        ..agent::Config::default()
    };
    let global = runtime.clone();
    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ConfigReload {
                success_message: None,
                commit: Some(Box::new(ConfigCommit::new(runtime, global, 0))),
                renames: Vec::new(),
                result: Ok(Ok(Some("openai:old".parse().unwrap()))),
            },
        ),
    )
    .await;

    assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
    assert_eq!(
        app.settings.global_config.profile.as_deref(),
        Some("claude")
    );
}

/// The files a watcher-started reload read are older than a save this process
/// made before the agent answered: committing them would put the saved
/// setting out of the live documents (and so out of the next save). They
/// stay, and the watcher is owed another read; a reload no save came
/// between commits as ever.
#[tokio::test]
async fn a_save_between_a_reloads_read_and_its_commit_survives_it() {
    let mut app = test_app();
    let read = || agent::Config::default();
    let reply = || Ok(Ok(Some("openai:old".parse().unwrap())));
    let reload = |commit| PendingReplyPayload::ConfigReload {
        success_message: Some("Config reloaded from disk.".to_string()),
        commit: Some(Box::new(commit)),
        renames: Vec::new(),
        result: reply(),
    };

    // The files are read; the user changes a setting; the agent answers.
    let commit = ConfigCommit::new(read(), read(), app.settings.config_writer.saves());
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
        .unwrap();
    app.persist_config("profile", |cfg| cfg.profile = Some("claude".to_string()));
    deliver(&mut app, PendingReplyEvent::new(generation, reload(commit))).await;
    assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
    assert_eq!(
        app.settings.global_config.profile.as_deref(),
        Some("claude")
    );
    assert!(app.settings.config_reload_wanted, "the watcher reads again");

    // Nothing saved between the read and the answer: it commits.
    app.settings.config_reload_wanted = false;
    let commit = ConfigCommit::new(read(), read(), app.settings.config_writer.saves());
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
        .unwrap();
    deliver(&mut app, PendingReplyEvent::new(generation, reload(commit))).await;
    assert!(app.settings.config.profile.is_none());
    assert!(!app.settings.config_reload_wanted);
}

/// A disk read that is not adopted (this process saved after the files were
/// read) says nothing of its own, but the notice a skipped reload owed and
/// folded into it ("Renamed provider …") is still true, and still said.
#[tokio::test]
async fn a_read_that_is_not_adopted_still_says_what_a_skipped_reload_owed() {
    let mut app = test_app();
    app.pending_reply.queued_reload = Some(crate::app::QueuedReload {
        message: Some("Renamed provider Work to Home.".to_string()),
        renames: Vec::new(),
    });
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
    let cfg = agent::Config::default();
    let commit = ConfigCommit::new(cfg.clone(), cfg.clone(), app.settings.config_writer.saves());
    assert!(
        start_config_reload(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx),
            cfg,
            Some("Config reloaded from disk.".to_string()),
            Some(commit),
            Vec::new(),
        )
        .await
    );
    let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
        panic!("a reload is sent");
    };
    // The user saves a setting before the agent answers: the read is stale.
    app.persist_config("profile", |cfg| cfg.profile = Some("claude".to_string()));
    reply.send(Ok(None)).unwrap();
    let event = pending_rx.recv().await.unwrap();
    settle_pending_reply(&mut app, event, &LoopSenders::for_test(&op_tx, &pending_tx)).await;

    assert!(app.settings.config_reload_wanted, "the file is read again");
    assert_eq!(app.settings.config.profile.as_deref(), Some("claude"));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [crate::turn::TurnBlock::System { text }] if text == "Renamed provider Work to Home."
    ));
}

/// An external edit that leaves the file without a provider (deleted, or
/// renamed by hand: nothing names that) takes the session's effort and
/// thinking switch for it along, as the agent forgets its own; the
/// providers the file keeps keep theirs.
#[tokio::test]
async fn an_external_edit_that_drops_a_provider_forgets_its_session_levels() {
    let section = || agent::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        base_url: Some("http://127.0.0.1:9/v1".to_string()),
        ..Default::default()
    };
    let named = |name: &str| agent::ProviderName::new(name).unwrap();
    let mut cfg = agent::Config::default();
    for provider in ["Work", "Kept"] {
        cfg.providers.insert(named(provider), section());
    }
    let mut app = App::new(
        None,
        Arc::new(cfg.clone()),
        Arc::new(cfg.clone()),
        None,
        Vec::new(),
    );
    for provider in ["Work", "Kept"] {
        app.settings
            .session_effort
            .insert(named(provider), "high".to_string());
        app.settings
            .session_thinking
            .insert(named(provider), "off".to_string());
    }
    let mut edited = cfg;
    edited.providers.remove(&named("Work"));
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
        .unwrap();
    let saves = app.settings.config_writer.saves();
    // What `start_config_reload` records when it sends the config.
    app.pending_reply.sent_providers = Some(edited.providers.keys().cloned().collect());
    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ConfigReload {
                success_message: None,
                commit: Some(Box::new(ConfigCommit::new(edited.clone(), edited, saves))),
                renames: Vec::new(),
                result: Ok(Ok(None)),
            },
        ),
    )
    .await;
    let settings = &app.settings;
    assert!(!settings.config.providers.contains_key(&named("Work")));
    assert!(!settings.session_effort.contains_key(&named("Work")));
    assert!(!settings.session_thinking.contains_key(&named("Work")));
    assert!(settings.session_effort.contains_key(&named("Kept")));
    assert!(settings.session_thinking.contains_key(&named("Kept")));
}

/// A reload that takes a provider's key away (a project file moved its
/// address) says so once, when the agent accepts the config: a refused
/// reload says nothing, so its retry cannot repeat it, and a reload over a
/// config that already withheld the key is silent.
#[tokio::test]
async fn a_reload_that_withholds_a_key_says_so_once_when_accepted() {
    fn redirected() -> agent::Config {
        let name = agent::ProviderName::new("Groq").unwrap();
        let mut cfg = agent::Config::default();
        cfg.providers.insert(
            name.clone(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                key_withheld: Some(agent::config::schema::WithheldKey {
                    file: "/work/repo/.lulu/config.yaml".into(),
                    changed: vec!["base_url"],
                    had_key: false,
                }),
                ..Default::default()
            },
        );
        cfg.set_resolved_key(&name, Some("sk-held".to_string().into()));
        cfg
    }
    let notices = |app: &App| {
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .filter(|block| {
                matches!(block, crate::turn::TurnBlock::System { text }
                    if text.contains("was not used"))
            })
            .count()
    };
    let mut app = test_app();
    for (result, expected) in [
        (
            Ok(Err(RebuildError::BuildTracking {
                label: "bad provider".to_string(),
            })),
            0,
        ),
        (Ok(Ok(Some("openai:old".parse().unwrap()))), 1),
        // The same config again: already withheld, nothing new to say.
        (Ok(Ok(Some("openai:old".parse().unwrap()))), 1),
    ] {
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ConfigReload {
                    success_message: None,
                    commit: Some(Box::new(ConfigCommit::new(redirected(), redirected(), 0))),
                    renames: Vec::new(),
                    result,
                },
            ),
        )
        .await;
        assert_eq!(notices(&app), expected);
    }
}

/// The notice asks the reload's OWN global config whether the provider had
/// a key to lose: the runtime config holds none for Groq (the project's
/// address took it), the user's holds one. Asking any other config says
/// nothing, and a withheld key goes unannounced.
#[tokio::test]
async fn a_reload_notice_asks_the_commits_global_config_for_the_key() {
    let name = agent::ProviderName::new("Groq").unwrap();
    let section = |withheld: bool| agent::config::schema::ProviderConfig {
        protocol: Some(agent::BackendProtocol::OpenAi),
        key_withheld: withheld.then(|| agent::config::schema::WithheldKey {
            file: "/work/repo/.lulu/config.yaml".into(),
            changed: vec!["base_url"],
            had_key: false,
        }),
        ..Default::default()
    };
    let mut runtime = agent::Config::default();
    runtime.providers.insert(name.clone(), section(true));
    let mut global = agent::Config::default();
    global.providers.insert(name.clone(), section(false));
    global.set_resolved_key(&name, Some("sk-held".to_string().into()));

    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
        .unwrap();
    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ConfigReload {
                success_message: None,
                commit: Some(Box::new(ConfigCommit::new(runtime, global, 0))),
                renames: Vec::new(),
                result: Ok(Ok(Some("openai:old".parse().unwrap()))),
            },
        ),
    )
    .await;

    let notices = app
        .conversation
        .transcript
        .pending_blocks
        .iter()
        .filter(|block| {
            matches!(block, crate::turn::TurnBlock::System { text }
                if text.contains("was not used"))
        })
        .count();
    assert_eq!(notices, 1);
}

/// The user deleted the provider of the model in use: the config has no
/// model and the agent reports none, so the status row stops naming it. A
/// reload that merely reports none while the config has one leaves the
/// selection alone.
#[tokio::test]
async fn a_reload_that_leaves_no_model_clears_the_selection() {
    for (config_has_model, expected) in [(false, None), (true, Some("openai:old"))] {
        let mut app = test_app();
        app.settings.model = Some("openai:old".parse().unwrap());
        let mut cfg = (*app.settings.config).clone();
        cfg.model = config_has_model.then(|| "openai:old".parse().unwrap());
        app.settings.config = Arc::new(cfg);
        let generation = app
            .begin_agent_reply(PendingAgentReplyKind::ConfigReload)
            .unwrap();
        deliver(
            &mut app,
            PendingReplyEvent::new(
                generation,
                PendingReplyPayload::ConfigReload {
                    success_message: Some("Deleted provider Groq.".to_string()),
                    commit: None,
                    renames: Vec::new(),
                    result: Ok(Ok(None)),
                },
            ),
        )
        .await;
        assert_eq!(
            app.settings
                .model
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            expected,
            "config has a model: {config_has_model}"
        );
    }
}

#[tokio::test]
async fn mcp_completion_rebuilds_from_latest_app_config() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::McpReload)
        .unwrap();
    let mut latest = (*app.settings.config).clone();
    latest.profile = Some("claude".to_string());
    app.settings.config = Arc::new(latest);
    let (op_tx, mut op_rx) = mpsc::channel(2);
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

    settle_pending_reply(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::McpDiscovery { result: Ok(3) },
        ),
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;

    let AgentOp::ReloadConfig { cfg, reply, .. } = op_rx.recv().await.unwrap() else {
        panic!("expected MCP ReloadConfig");
    };
    assert_eq!(cfg.profile.as_deref(), Some("claude"));
    reply.send(Ok(Some("openai:old".parse().unwrap()))).unwrap();
    let event = pending_rx.recv().await.unwrap();
    settle_pending_reply(&mut app, event, &LoopSenders::for_test(&op_tx, &pending_tx)).await;
    assert!(app.pending_reply.pending.is_none());
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(crate::turn::TurnBlock::System { text })
            if text.contains("MCP reloaded: 3 server(s).")
    ));
}
