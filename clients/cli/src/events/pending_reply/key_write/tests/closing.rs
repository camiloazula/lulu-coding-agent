//! Key-write tests of what became of the form or the wait meanwhile, and of a creation's key.

use super::*;

/// Closing the sheet while the keyring waits does not leave a key with no
/// mark: the write ends the way it would have with the form open.
#[tokio::test]
async fn closing_the_sheet_while_the_keyring_waits_still_records_the_key() {
    let (store, gate) = BlockingStore::new();
    let mut fixture = Fixture::new(store);
    let action = fixture.type_the_key();
    fixture.dispatch(action).await;
    gate.reached();

    // `esc` goes back to the list, `esc` again closes the sheet: moving about
    // is not refused.
    assert!(matches!(fixture.press(KeyCode::Esc), KeyAction::None));
    assert!(matches!(fixture.press(KeyCode::Esc), KeyAction::None));
    assert!(!fixture.app.panel.is_open());

    gate.release();
    fixture.deliver().await;

    assert!(fixture.ollama_is_marked());
    assert!(fixture.the_key_is_in_the_keyring("provider:Local Ollama"));
    assert!(fixture.reloaded().is_some(), "the agent learns of the key");
}

/// `ctrl+c` stops waiting for the write, not the write: its result is still
/// applied, as it is after a boundary that invalidated the wait.
#[tokio::test]
async fn a_wait_that_was_stopped_or_invalidated_still_applies_the_result() {
    for invalidate in [false, true] {
        let (store, gate) = BlockingStore::new();
        let mut fixture = Fixture::new(store);
        let action = fixture.type_the_key();
        fixture.dispatch(action).await;
        gate.reached();
        if invalidate {
            fixture.app.invalidate_pending_agent_reply();
        } else {
            assert_eq!(
                fixture.app.abandon_agent_reply_wait(),
                Some(PendingAgentReplyKind::ProviderKey)
            );
        }
        gate.release();
        fixture.deliver().await;

        assert!(fixture.ollama_is_marked(), "invalidate: {invalidate}");
        assert!(fixture.the_key_is_in_the_keyring("provider:Local Ollama"));
        assert!(fixture.reloaded().is_some(), "the agent learns of the key");
        assert!(
            !fixture
                .app
                .conversation
                .transcript
                .pending_blocks
                .iter()
                .any(|block| matches!(block, TurnBlock::System { text } if text.contains("stale"))),
            "a key write is never a stale reply"
        );
    }
}

/// A write handed over while another operation holds the slot is not made,
/// and the form is told, so it is not left saying `saving…`.
#[tokio::test]
async fn a_write_refused_for_a_busy_slot_leaves_the_form_as_it_was() {
    let mut fixture = Fixture::new(MemoryStore::new());
    let action = fixture.type_the_key();
    assert!(fixture
        .app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .is_some());
    fixture.dispatch(action).await;

    assert!(!fixture.the_key_is_in_the_keyring("provider:Local Ollama"));
    assert!(matches!(
        fixture.app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text.contains("the API key was not saved")
    ));
    let screen = fixture.screen();
    assert!(!screen.contains("saving…"), "{screen}");
    assert!(
        fixture.pending_rx.try_recv().is_err(),
        "nothing was started"
    );
}

/// A creation whose file cannot be written takes the key it put in the
/// keyring out again (a second write, also off the loop), then says so.
#[tokio::test]
async fn a_creation_that_cannot_be_saved_takes_its_key_out_again() {
    let mut fixture = Fixture::new(MemoryStore::new());
    let action = fixture.create_with_a_key();
    // The writer refuses a file it cannot read.
    std::fs::write(&fixture.path, "providers: [not: valid").unwrap();
    fixture.dispatch(action).await;
    assert!(fixture.screen().contains("saving…"));

    // The key went in, the file refused, and the undo is under way.
    fixture.deliver().await;
    assert!(fixture.errors().is_empty(), "nothing is said until it ends");
    assert!(fixture.app.pending_reply.pending.is_some());
    fixture.deliver().await;

    let errors = fixture.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].ends_with("Nothing was created."), "{}", errors[0]);
    assert!(!fixture.the_key_is_in_the_keyring("provider:Groq"));
    assert!(fixture.store.get("provider:Groq").unwrap().is_none());
    assert!(!fixture
        .app
        .settings
        .config
        .providers
        .contains_key(&name("Groq")));
    assert!(fixture.reloaded().is_none());
    assert!(fixture.app.pending_reply.pending.is_none());
    let screen = fixture.screen();
    assert!(
        screen.contains("New provider") && !screen.contains("saving…"),
        "the form stays for another try: {screen}"
    );
}

/// A creation with a key is the same wait, and ends with the list on the new
/// provider and a message from the agent's reload.
#[tokio::test]
async fn a_creation_with_a_key_ends_on_the_list_and_reloads_the_agent() {
    let (store, gate) = BlockingStore::new();
    let mut fixture = Fixture::new(store);
    let action = fixture.create_with_a_key();
    fixture.dispatch(action).await;
    gate.reached();
    assert!(!fixture
        .app
        .settings
        .config
        .providers
        .contains_key(&name("Groq")));
    gate.release();
    fixture.deliver().await;

    assert!(fixture
        .app
        .settings
        .config
        .providers
        .contains_key(&name("Groq")));
    assert!(fixture.the_key_is_in_the_keyring("provider:Groq"));
    assert!(fixture.reloaded().is_some());
    let screen = fixture.screen();
    assert!(
        screen.contains("Groq") && !screen.contains("New provider"),
        "{screen}"
    );
}
