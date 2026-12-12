//! Key-write tests of a rename: each keyring step waited on, and a failed save or a panic.

use super::*;

/// A keyring that holds a key and panics when asked to write one, saying first
/// whether the code that panics runs inside a catch (what a panic hook asks).
struct PanicsOnSet {
    inner: MemoryStore,
    handled: Arc<std::sync::atomic::AtomicBool>,
}

impl CredentialStore for PanicsOnSet {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.inner.get(account)
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        self.handled.store(
            agent::panics::is_handled(),
            std::sync::atomic::Ordering::SeqCst,
        );
        panic!("the rename backend blew up");
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A keyring that does the work of one call and then panics, as a backend that
/// blows up after its side effect has taken hold would.
struct PanicsAfter {
    inner: MemoryStore,
    call: Waits,
}

impl PanicsAfter {
    fn blow_up() -> ! {
        panic!("the backend blew up after the call")
    }
}

impl CredentialStore for PanicsAfter {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.inner.set(account, secret)?;
        if self.call == Waits::Set {
            Self::blow_up();
        }
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)?;
        if self.call == Waits::Delete {
            Self::blow_up();
        }
        Ok(())
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A rename keeps its order (the entry copied, the file written, the old entry
/// out last) with the keyring off the loop at each step: the screen goes on
/// drawing, the form follows the new name as soon as the file has it, and the
/// agent hears of the rename once, at the end.
#[tokio::test]
async fn a_rename_waits_for_the_keyring_step_by_step_and_the_loop_goes_on() {
    let (store, gate) = BlockingStore::new();
    seed_the_key(&store.inner);
    let mut fixture = Fixture::over(keyed_config(), store);
    let action = fixture.rename_groq("Fast Groq");
    fixture.dispatch(action).await;

    // 1. The copy under the new name waits in the keyring.
    gate.reached();
    assert_eq!(
        fixture.app.config_change_blocker(),
        Some("API key save"),
        "no other setting is saved meanwhile"
    );
    let screen = fixture.screen();
    assert!(
        screen.contains("saving…") && !screen.contains(KEY),
        "{screen}"
    );
    assert!(matches!(
        fixture.press(KeyCode::Char('x')),
        KeyAction::Notice { text, failed: false } if text.contains("Still waiting for API key save")
    ));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(matches!(
        handle_key(&mut fixture.app, ctrl_c),
        KeyAction::None
    ));
    assert!(fixture.configured("Groq") && !fixture.configured("Fast Groq"));
    assert!(fixture.pending_rx.try_recv().is_err(), "no answer yet");
    gate.release();
    fixture.deliver().await;

    // 2. The file has the new name; the old entry is still there, and goes last.
    assert!(fixture.configured("Fast Groq") && !fixture.configured("Groq"));
    assert!(fixture.on_disk().providers.contains_key(&name("Fast Groq")));
    assert!(
        fixture.entry("provider:Groq").is_some(),
        "the old entry goes last"
    );
    assert!(fixture.entry("provider:Fast Groq").is_some());
    assert!(
        fixture.reload_with_renames().is_none(),
        "the agent is told at the end"
    );
    gate.reached();
    let screen = fixture.screen();
    assert!(
        screen.contains("Fast Groq") && screen.contains("saving…"),
        "the form follows the name and waits: {screen}"
    );
    gate.release();
    fixture.deliver().await;

    // 3. Done: one entry, under the new name, and the agent reloads with the rename.
    assert!(fixture.entry("provider:Groq").is_none());
    assert!(fixture.the_key_is_in_the_keyring("provider:Fast Groq"));
    assert_eq!(
        fixture.reload_with_renames(),
        Some(vec![(name("Groq"), name("Fast Groq"))])
    );
    assert!(fixture
        .app
        .pending_reply
        .pending
        .is_some_and(|reply| { reply.kind == PendingAgentReplyKind::ConfigReload }));
    assert!(
        fixture.pending_rx.try_recv().is_err(),
        "the result landed once"
    );
    let screen = fixture.screen();
    assert!(
        screen.contains("Fast Groq") && !screen.contains("saving…"),
        "{screen}"
    );
    assert!(fixture.errors().is_empty());
}

/// A rename the file cannot take puts the keyring back as it was (the new entry
/// out again, a job of its own), says so once, and leaves the form on the old
/// name.
#[tokio::test]
async fn a_rename_that_cannot_be_saved_takes_the_new_entry_out_again() {
    let mut fixture = Fixture::keyed(MemoryStore::new());
    let action = fixture.rename_groq("Fast Groq");
    break_the_file(&fixture);
    fixture.dispatch(action).await;

    // The copy was made, the file refused, and the undo is under way.
    fixture.deliver().await;
    assert!(fixture.errors().is_empty(), "nothing is said until it ends");
    assert!(fixture.app.pending_reply.pending.is_some());
    fixture.deliver().await;

    let errors = fixture.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("Could not save the rename of Groq:")
            && errors[0].ends_with("It was not renamed."),
        "{}",
        errors[0]
    );
    assert!(
        fixture.the_key_is_in_the_keyring("provider:Groq"),
        "the key stays"
    );
    assert!(
        fixture.entry("provider:Fast Groq").is_none(),
        "the copy is gone"
    );
    assert!(fixture.configured("Groq") && !fixture.configured("Fast Groq"));
    assert!(fixture.reload_with_renames().is_none());
    assert!(fixture.app.pending_reply.pending.is_none());
    let screen = fixture.screen();
    assert!(
        screen.contains("Groq") && !screen.contains("Fast Groq") && !screen.contains("saving…"),
        "{screen}"
    );
}

/// A keyring that blows up in the middle of a rename is a refusal: nothing is
/// renamed, the slot is free, and the panic ran inside a catch (a terminal's
/// panic hook leaves the terminal alone for it).
#[tokio::test]
async fn a_keyring_that_panics_during_a_rename_changes_nothing() {
    let handled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let store = PanicsOnSet {
        inner: MemoryStore::new(),
        handled: Arc::clone(&handled),
    };
    seed_the_key(&store.inner);
    let mut fixture = Fixture::over(keyed_config(), store);
    let action = fixture.rename_groq("Fast Groq");
    fixture.dispatch(action).await;
    fixture.deliver().await;

    assert!(
        handled.load(std::sync::atomic::Ordering::SeqCst),
        "a caught panic is no reason to restore the terminal"
    );
    let errors = fixture.errors();
    assert!(errors[0].contains("failed unexpectedly"), "{errors:?}");
    assert!(
        errors[0].ends_with("Groq was not renamed."),
        "{}",
        errors[0]
    );
    assert!(fixture.configured("Groq") && !fixture.configured("Fast Groq"));
    assert!(fixture.app.pending_reply.pending.is_none());
    assert!(!fixture.screen().contains("saving…"));
}

/// A keyring that writes the copy and then blows up has the copy taken out
/// again: the refusal is true, and no entry is left under the new name.
#[tokio::test]
async fn a_keyring_that_panics_after_the_copy_leaves_no_copy_behind() {
    let store = PanicsAfter {
        inner: MemoryStore::new(),
        call: Waits::Set,
    };
    seed_the_key(&store.inner);
    let mut fixture = Fixture::over(keyed_config(), store);
    let action = fixture.rename_groq("Fast Groq");
    fixture.dispatch(action).await;
    fixture.deliver().await;

    let errors = fixture.errors();
    assert!(errors[0].ends_with("Groq was not renamed."), "{errors:?}");
    assert!(
        fixture.entry("provider:Fast Groq").is_none(),
        "no stray copy"
    );
    assert!(fixture.the_key_is_in_the_keyring("provider:Groq"));
    assert!(fixture.configured("Groq") && !fixture.configured("Fast Groq"));
    assert!(fixture.app.pending_reply.pending.is_none());
}

/// A keyring that removes the old entry and then blows up: the rename is done,
/// the key is under the new name, and nothing claims the old entry is still there.
#[tokio::test]
async fn a_keyring_that_panics_after_removing_the_old_entry_is_a_finished_rename() {
    let store = PanicsAfter {
        inner: MemoryStore::new(),
        call: Waits::Delete,
    };
    seed_the_key(&store.inner);
    let mut fixture = Fixture::over(keyed_config(), store);
    let action = fixture.rename_groq("Fast Groq");
    fixture.dispatch(action).await;
    fixture.deliver().await;
    fixture.deliver().await;

    assert!(fixture.errors().is_empty(), "{:?}", fixture.errors());
    assert!(fixture.entry("provider:Groq").is_none());
    assert!(fixture.the_key_is_in_the_keyring("provider:Fast Groq"));
    assert!(fixture.configured("Fast Groq") && !fixture.configured("Groq"));
    assert_eq!(
        fixture.reload_with_renames(),
        Some(vec![(name("Groq"), name("Fast Groq"))])
    );
    assert!(fixture
        .app
        .pending_reply
        .pending
        .is_some_and(|reply| { reply.kind == PendingAgentReplyKind::ConfigReload }));
}

/// A keyring that removes the entry of a deleted provider and then blows up:
/// the deletion is refused, and the key it removed is back.
#[tokio::test]
async fn a_keyring_that_panics_after_removing_the_key_gets_it_back() {
    let store = PanicsAfter {
        inner: MemoryStore::new(),
        call: Waits::Delete,
    };
    seed_the_key(&store.inner);
    let mut fixture = Fixture::over(keyed_config(), store);
    let before = fixture.entry("provider:Groq").expect("the key is saved");
    let action = fixture.delete_groq();
    fixture.dispatch(action).await;
    fixture.deliver().await;

    let errors = fixture.errors();
    assert!(
        errors[0].contains("failed unexpectedly") && errors[0].ends_with("It was not deleted."),
        "{errors:?}"
    );
    let after = fixture.entry("provider:Groq").expect("the key is back");
    assert_eq!(after.expose_secret(), before.expose_secret());
    assert!(fixture.configured("Groq"));
    assert!(fixture.on_disk().providers.contains_key(&name("Groq")));
    assert!(fixture.app.pending_reply.pending.is_none());
}

/// A rename handed over while another operation holds the slot is not made.
#[tokio::test]
async fn a_rename_refused_for_a_busy_slot_changes_nothing() {
    let mut fixture = Fixture::keyed(MemoryStore::new());
    let action = fixture.rename_groq("Fast Groq");
    assert!(fixture
        .app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .is_some());
    fixture.dispatch(action).await;

    assert!(fixture.configured("Groq") && !fixture.configured("Fast Groq"));
    assert!(fixture.entry("provider:Fast Groq").is_none());
    assert!(matches!(
        fixture.app.conversation.transcript.pending_blocks.as_slice(),
        [TurnBlock::System { text }] if text.contains("nothing was changed")
    ));
    assert!(!fixture.screen().contains("saving…"));
}
