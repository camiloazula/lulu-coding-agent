//! Key-action tests of a renamed or deleted provider: its effort, its reload, a held slot.

use super::*;
use crate::events::senders::LoopSenders;

/// An app on the provider `Work` (model `Work:m`), whose session `s-1`
/// chose effort `high`, and the config the providers form leaves behind
/// when it renames `Work` to `Home`.
fn app_that_chose_high_on_work() -> (App, agent::Config) {
    let work = agent::ProviderName::new("Work").unwrap();
    let mut cfg = agent::Config {
        model: Some("Work:m".parse().unwrap()),
        ..agent::Config::default()
    };
    cfg.providers.insert(
        work.clone(),
        agent::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            effort_levels: Some(crate::app::test_effort_levels()),
            ..Default::default()
        },
    );
    let mut app = App::new(
        cfg.model.clone(),
        Arc::new(cfg.clone()),
        Arc::new(cfg.clone()),
        None,
        vec![],
    );
    app.session_id = Some("s-1".to_string());
    app.session_setting_changed("s-1", "effort", "high");
    assert_eq!(app.reasoning_words(), "Effort: high");
    let mut renamed = cfg;
    assert!(renamed.rename_provider(&work, &agent::ProviderName::new("Home").unwrap()));
    (app, renamed)
}

fn renamed_action() -> PanelAction {
    PanelAction::ProviderRenamed {
        from: agent::ProviderName::new("Work").unwrap(),
        to: agent::ProviderName::new("Home").unwrap(),
        message: "Renamed provider Work to Home.".to_string(),
    }
}

/// The providers form renamed the provider the session chose an effort
/// for: the reload names the rename, and once the agent answers, the
/// status row still shows the level under the new name.
#[tokio::test]
async fn a_renamed_provider_keeps_the_sessions_effort_on_the_status_bar() {
    let (mut app, renamed) = app_that_chose_high_on_work();
    app.settings.config = Arc::new(renamed);
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        renamed_action(),
    )
    .await;

    let Ok(AgentOp::ReloadConfig {
        cfg,
        renames,
        reply,
        ..
    }) = op_rx.try_recv()
    else {
        panic!("the rename reloads the agent");
    };
    assert_eq!(
        renames,
        [(
            agent::ProviderName::new("Work").unwrap(),
            agent::ProviderName::new("Home").unwrap()
        )],
        "the op names the rename"
    );
    assert!(cfg
        .providers
        .contains_key(&agent::ProviderName::new("Home").unwrap()));
    reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;

    assert_eq!(app.model_label(), "Home:m");
    assert_eq!(app.reasoning_words(), "Effort: high");
    assert!(
        !app.settings
            .session_effort
            .contains_key(&agent::ProviderName::new("Work").unwrap()),
        "it moved, it was not copied"
    );
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text == "Renamed provider Work to Home."
    ));
}

/// A reload that fails moves nothing: the agent kept its bundle (and the
/// level under the old name), so the TUI keeps its copy there too.
#[tokio::test]
async fn a_rename_whose_reload_fails_moves_nothing() {
    let (mut app, renamed) = app_that_chose_high_on_work();
    app.settings.config = Arc::new(renamed);
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        renamed_action(),
    )
    .await;
    let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
        panic!("the rename reloads the agent");
    };
    reply
        .send(Err(agent::op_loop::RebuildError::BuildTracking {
            label: "boom".to_string(),
        }))
        .unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;

    assert_eq!(
        app.settings.model,
        Some("Work:m".parse().unwrap()),
        "the agent kept its model"
    );
    assert_eq!(app.reasoning_words(), "Effort: high");
    assert!(app
        .settings
        .session_effort
        .contains_key(&agent::ProviderName::new("Work").unwrap()));
}

/// A model change in flight holds the slot: the agent's answer to it, which
/// the caller sends and then delivers.
async fn hold_the_slot(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    op_rx: &mut mpsc::Receiver<AgentOp>,
    pending_tx: &PendingReplySender,
) -> tokio::sync::oneshot::Sender<Result<Option<agent::ModelRef>, agent::op_loop::RebuildError>> {
    pending_reply::start_model_change(
        app,
        &LoopSenders::for_test(op_tx, pending_tx),
        "Work:m".parse().unwrap(),
    )
    .await;
    let Ok(AgentOp::SetModel { reply, .. }) = op_rx.try_recv() else {
        panic!("the model change reaches the agent");
    };
    reply
}

/// A rename whose reload `begin` refuses (another reply is pending) sends
/// nothing at once and moves nothing, so the agent and the TUI agree for the
/// moment; the reload is not lost: it is sent, with the rename and the
/// message, when the reply that held the slot lands, and both sides then
/// move the level.
#[tokio::test]
async fn a_rename_skipped_for_a_pending_reply_is_sent_when_the_slot_frees() {
    let (mut app, renamed) = app_that_chose_high_on_work();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
    let held = hold_the_slot(&mut app, &op_tx, &mut op_rx, &pending_tx).await;
    app.settings.config = Arc::new(renamed);

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        renamed_action(),
    )
    .await;

    assert!(op_rx.try_recv().is_err(), "nothing sent to the agent yet");
    assert_eq!(app.reasoning_words(), "Effort: high");
    assert!(app
        .settings
        .session_effort
        .contains_key(&agent::ProviderName::new("Work").unwrap()));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }]
            if text.starts_with("Still waiting for") && text.ends_with("the config reload follows it.")
    ));

    // The held reply lands; the skipped reload goes out as it was meant.
    held.send(Ok(None)).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    let Ok(AgentOp::ReloadConfig {
        cfg,
        renames,
        reply,
        ..
    }) = op_rx.try_recv()
    else {
        panic!("the skipped reload is sent");
    };
    assert_eq!(
        renames,
        [(
            agent::ProviderName::new("Work").unwrap(),
            agent::ProviderName::new("Home").unwrap()
        )]
    );
    assert!(cfg
        .providers
        .contains_key(&agent::ProviderName::new("Home").unwrap()));
    reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    assert_eq!(app.reasoning_words(), "Effort: high");
    assert!(!app
        .settings
        .session_effort
        .contains_key(&agent::ProviderName::new("Work").unwrap()));
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::System { text }) if text == "Renamed provider Work to Home."
    ));
    // Sent once: nothing is left owed.
    assert!(op_rx.try_recv().is_err());
    assert!(app.pending_reply.queued_reload.is_none());
}

/// Several reloads skipped while one reply is pending are one reload: their
/// messages join, their renames follow in order, and the config sent is the
/// TUI's as it is then.
#[tokio::test]
async fn skipped_reloads_are_one_reload_with_all_they_owed() {
    let (mut app, renamed) = app_that_chose_high_on_work();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
    let held = hold_the_slot(&mut app, &op_tx, &mut op_rx, &pending_tx).await;
    app.settings.config = Arc::new(renamed);

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        renamed_action(),
    )
    .await;
    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        PanelAction::ReloadConfigWithMessage("Skills refreshed.".to_string()),
    )
    .await;
    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        PanelAction::ReloadConfig,
    )
    .await;
    assert!(op_rx.try_recv().is_err());

    held.send(Ok(None)).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    let Ok(AgentOp::ReloadConfig { renames, reply, .. }) = op_rx.try_recv() else {
        panic!("one reload is sent");
    };
    assert_eq!(renames.len(), 1);
    assert!(op_rx.try_recv().is_err(), "one, not three");
    reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::System { text })
            if text == "Renamed provider Work to Home. Skills refreshed."
    ));
}

/// `app` after the user deleted `Work` (its model went with it): the config
/// without it, and the one with it for adding it back.
fn delete_work(app: &mut App) -> agent::Config {
    let work = agent::ProviderName::new("Work").unwrap();
    let with_work = (*app.settings.config).clone();
    let mut without = with_work.clone();
    without.remove_provider(&work);
    without.model = None;
    app.settings.config = Arc::new(without);
    app.settings.model = None;
    with_work
}

/// A deleted provider takes the session's effort and thinking switch with it
/// when the agent has rebuilt without it, not before: a rebuild that fails
/// leaves the agent with its level (and the status row with it), so a
/// provider added again meanwhile shows what the agent would send. Once the
/// agent has rebuilt, a provider added under that name starts at the default.
#[tokio::test]
async fn a_deleted_provider_leaves_its_effort_when_the_agent_has_rebuilt() {
    let (mut app, _renamed) = app_that_chose_high_on_work();
    let work = agent::ProviderName::new("Work").unwrap();
    app.settings
        .session_thinking
        .insert(work.clone(), "off".to_string());
    let with_work = delete_work(&mut app);
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
    let reload = || PanelAction::ReloadConfigWithMessage("Deleted provider Work.".to_string());

    // The rebuild fails: the agent still has the level, and so does the TUI.
    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        reload(),
    )
    .await;
    let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
        panic!("the deletion reloads the agent");
    };
    assert!(app.settings.session_effort.contains_key(&work), "not yet");
    reply
        .send(Err(agent::op_loop::RebuildError::BuildTracking {
            label: "boom".to_string(),
        }))
        .unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    assert!(app.settings.session_effort.contains_key(&work));
    assert!(app.settings.session_thinking.contains_key(&work));

    // The next one succeeds: both sides forget it.
    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        reload(),
    )
    .await;
    let Ok(AgentOp::ReloadConfig { reply, .. }) = op_rx.try_recv() else {
        panic!("the deletion reloads the agent");
    };
    reply.send(Ok(None)).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    assert!(!app.settings.session_effort.contains_key(&work));
    assert!(!app.settings.session_thinking.contains_key(&work));

    // A provider of that name is added again: it runs at the default.
    app.settings.config = Arc::new(with_work);
    app.settings.model = Some("Work:m".parse().unwrap());
    assert_eq!(app.reasoning_words(), "Effort: low");
}

/// The agent also forgets a provider when a model change or a saved setting
/// hands it a config without it (a rename whose reload failed leaves the
/// agent's `Work` unrenamed): the TUI follows on a model change's answer and
/// when it sends the setting, so a provider named `Work` added later shows
/// the default the agent will send.
#[tokio::test]
async fn a_config_sent_with_a_model_change_or_a_setting_forgets_the_providers_it_lost() {
    let work = agent::ProviderName::new("Work").unwrap();
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();

    // A saved setting sends the TUI's config, which has `Home` and not `Work`.
    let (mut app, renamed) = app_that_chose_high_on_work();
    app.settings.config = Arc::new(renamed);
    app.refresh_agent_config(&op_tx).await;
    assert!(matches!(
        op_rx.try_recv(),
        Ok(AgentOp::RefreshConfig { .. })
    ));
    assert!(!app.settings.session_effort.contains_key(&work));

    // A model change does the same when the agent answers.
    let (mut app, renamed) = app_that_chose_high_on_work();
    app.settings.config = Arc::new(renamed);
    let held = hold_the_slot(&mut app, &op_tx, &mut op_rx, &pending_tx).await;
    assert!(app.settings.session_effort.contains_key(&work), "not yet");
    held.send(Ok(None)).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    assert!(!app.settings.session_effort.contains_key(&work));
}

/// Reloads skipped while a reply was pending are folded into the next reload
/// that starts, a disk read included, so the agent hears of the renames in
/// the order they happened (a reload that went first without them would make
/// it forget the old name the rename then moves).
#[tokio::test]
async fn a_waiting_rename_goes_out_with_the_next_reload_that_starts() {
    let (mut app, renamed) = app_that_chose_high_on_work();
    app.settings.config = Arc::new(renamed.clone());
    app.pending_reply.queued_reload = Some(crate::app::QueuedReload {
        message: Some("Renamed provider Work to Home.".to_string()),
        renames: vec![(
            agent::ProviderName::new("Work").unwrap(),
            agent::ProviderName::new("Home").unwrap(),
        )],
    });
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (pending_tx, mut pending_rx) = mpsc::unbounded_channel();
    let commit = pending_reply::ConfigCommit::new(renamed.clone(), renamed.clone(), 0);

    assert!(
        pending_reply::start_config_reload(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx),
            renamed,
            Some("Config reloaded from disk.".to_string()),
            Some(commit),
            Vec::new(),
        )
        .await
    );

    let Ok(AgentOp::ReloadConfig { renames, reply, .. }) = op_rx.try_recv() else {
        panic!("a reload is sent");
    };
    assert_eq!(renames.len(), 1, "the waiting rename rides along");
    assert!(app.pending_reply.queued_reload.is_none());
    reply.send(Ok(Some("Home:m".parse().unwrap()))).unwrap();
    let event = pending_rx.recv().await.unwrap();
    pending_reply::settle_pending_reply(
        &mut app,
        event,
        &LoopSenders::for_test(&op_tx, &pending_tx),
    )
    .await;
    assert_eq!(app.reasoning_words(), "Effort: high");
    assert!(matches!(
        app.conversation.transcript.pending_blocks.last(),
        Some(TurnBlock::System { text })
            if text == "Renamed provider Work to Home. Config reloaded from disk."
    ));
}

/// Renames that wait together compose: `a` to `b`, then `b` to `c` is `a` to
/// `c`; `a` to `b` and back is nothing.
#[test]
fn waiting_renames_compose() {
    let name = |name: &str| agent::ProviderName::new(name).unwrap();
    let wait = |renames: &[(&str, &str)]| crate::app::QueuedReload {
        message: None,
        renames: renames
            .iter()
            .map(|(from, to)| (name(from), name(to)))
            .collect(),
    };
    let chained = wait(&[("a", "b"), ("x", "y")]).then(wait(&[("b", "c")]));
    assert_eq!(
        chained.renames,
        [(name("a"), name("c")), (name("x"), name("y"))]
    );
    assert!(wait(&[("a", "b")])
        .then(wait(&[("b", "a")]))
        .renames
        .is_empty());
}

#[tokio::test]
async fn panel_guards_render_as_notices() {
    let mut app = app();
    app.start_stream();
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    dispatch_panel_action(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        PanelAction::McpReload,
    )
    .await;

    assert!(matches!(
        app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text.contains("current turn")
    ));
}
