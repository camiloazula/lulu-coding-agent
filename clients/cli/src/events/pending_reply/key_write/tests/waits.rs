//! Key-write tests of the wait: the loop goes on, and a refusal, a missing keyring or a panic.

use super::*;

/// The loop keeps drawing and answering keys while the keyring waits; the
/// result lands once and is the one the form always gave.
#[tokio::test]
async fn the_loop_goes_on_while_the_keyring_waits_and_the_result_lands_once() {
    let (store, gate) = BlockingStore::new();
    let mut fixture = Fixture::new(store);
    let action = fixture.type_the_key();
    fixture.dispatch(action).await;
    gate.reached();

    // The write holds the slot, and the form says so.
    assert_eq!(
        fixture
            .app
            .pending_reply
            .pending
            .map(|pending| pending.kind),
        Some(PendingAgentReplyKind::ProviderKey)
    );
    assert_eq!(
        fixture.app.config_change_blocker(),
        Some("API key save"),
        "no other setting is saved meanwhile"
    );
    let screen = fixture.screen();
    assert!(screen.contains("saving…"), "{screen}");
    assert!(!screen.contains(KEY), "{screen}");

    // A key that would change something is refused with the reason; the rest
    // of the keys, `ctrl+c` among them, are answered at once.
    assert!(matches!(
        fixture.press(KeyCode::Char('x')),
        KeyAction::Notice { text, failed: false } if text.contains("Still waiting for API key save")
    ));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(matches!(
        handle_key(&mut fixture.app, ctrl_c),
        KeyAction::None
    ));
    assert!(matches!(
        handle_key(&mut fixture.app, ctrl_c),
        KeyAction::Quit
    ));
    assert!(
        fixture.pending_rx.try_recv().is_err(),
        "no answer has come yet"
    );
    assert!(!fixture.ollama_is_marked());

    gate.release();
    fixture.deliver().await;

    assert!(fixture.ollama_is_marked());
    assert!(fixture
        .app
        .settings
        .config
        .api_key(&name(PROVIDER))
        .is_some());
    assert!(fixture.the_key_is_in_the_keyring("provider:Local Ollama"));
    let reload = fixture.reloaded().expect("the agent reloads");
    assert!(reload.api_key(&name(PROVIDER)).is_some());
    assert!(fixture.reloaded().is_none(), "the agent reloads once");
    assert!(
        fixture.pending_rx.try_recv().is_err(),
        "the result landed once"
    );
    let screen = fixture.screen();
    assert!(
        screen.contains("••••••••  set") && !screen.contains("saving…"),
        "{screen}"
    );
    assert!(fixture.errors().is_empty());
}

/// A keyring that says no leaves everything as it was, in the words the form
/// always gave, and the form is not left saying `saving…`.
#[tokio::test]
async fn a_refused_write_shows_its_words_and_changes_nothing() {
    let mut fixture = Fixture::new(DenyingStore);
    let action = fixture.type_the_key();
    fixture.dispatch(action).await;
    fixture.deliver().await;

    let errors = fixture.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("denied access"), "{}", errors[0]);
    assert!(
        errors[0].ends_with("It was not saved anywhere."),
        "{}",
        errors[0]
    );
    assert!(!errors[0].contains(KEY));
    assert!(!fixture.ollama_is_marked());
    assert!(fixture
        .app
        .settings
        .config
        .api_key(&name(PROVIDER))
        .is_none());
    assert!(!fixture.app.settings.config.keyring_unavailable());
    assert!(fixture.reloaded().is_none(), "nothing to reload");
    assert!(
        fixture.app.pending_reply.pending.is_none(),
        "the slot is free"
    );
    let screen = fixture.screen();
    assert!(!screen.contains("saving…"), "{screen}");
}

/// A keyring that is not there is found by the write, and remembered.
#[tokio::test]
async fn an_unavailable_keyring_is_said_and_remembered() {
    let mut fixture = Fixture::new(MemoryStore::unavailable());
    let action = fixture.type_the_key();
    fixture.dispatch(action).await;
    fixture.deliver().await;

    let errors = fixture.errors();
    assert!(
        errors[0].contains("no OS keyring is available"),
        "{errors:?}"
    );
    assert!(fixture.app.settings.config.keyring_unavailable());
    assert!(fixture.app.settings.global_config.keyring_unavailable());
    assert!(fixture.app.pending_reply.pending.is_none());
}

/// A backend that panics still answers, so the slot is not held for ever.
#[tokio::test]
async fn a_keyring_that_panics_is_a_refusal() {
    let mut fixture = Fixture::new(PanickingStore);
    let action = fixture.type_the_key();
    fixture.dispatch(action).await;
    fixture.deliver().await;

    let errors = fixture.errors();
    assert!(errors[0].contains("failed unexpectedly"), "{errors:?}");
    assert!(!fixture.ollama_is_marked());
    assert!(fixture.app.pending_reply.pending.is_none());
}
