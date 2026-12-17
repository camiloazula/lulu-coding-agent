//! Slash tests of the commands that open a panel: help, skills and profile.

use super::*;
use crate::events::senders::LoopSenders;

#[tokio::test]
async fn help_slash_dispatch_opens_panel_without_output_block() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/help",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Keys(_)));
    assert!(app.conversation.transcript.pending_blocks.is_empty());
}

#[tokio::test]
async fn skills_slash_dispatch_opens_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/skills",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(app.panel, panels::ActivePanel::Skills(_)));
}

#[tokio::test]
async fn profile_slash_dispatch_opens_panel() {
    let mut app = App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    );
    let (op_tx, _op_rx) = mpsc::channel(1);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();

    let action = run_slash(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "/profile",
    )
    .await;

    assert_eq!(action, SlashAction::Continue);
    assert!(matches!(
        app.panel.settings_tab(),
        Some(panels::SettingsTab::Profile)
    ));
}
