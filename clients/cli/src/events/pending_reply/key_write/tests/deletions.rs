//! Key-write tests of a deletion: the wait, the forgotten levels, and a key put back.

use super::*;

/// Deleting a provider with a key: the entry leaves the keyring off the loop,
/// the section after it; the form ends with the list, and the agent reloads.
#[tokio::test]
async fn a_deletion_waits_for_the_keyring_and_the_loop_goes_on() {
    let (store, gate) = BlockingStore::waiting(Waits::Delete);
    seed_the_key(&store.inner);
    let mut fixture = Fixture::over(keyed_config(), store);
    let action = fixture.delete_groq();
    fixture.dispatch(action).await;

    gate.reached();
    let screen = fixture.screen();
    assert!(screen.contains("saving…"), "{screen}");
    assert!(matches!(
        fixture.press(KeyCode::Char('x')),
        KeyAction::Notice { text, failed: false } if text.contains("Still waiting for API key save")
    ));
    assert!(
        fixture.configured("Groq"),
        "not deleted before the keyring answers"
    );
    assert!(fixture.on_disk().providers.contains_key(&name("Groq")));
    gate.release();
    fixture.deliver().await;

    assert!(!fixture.configured("Groq"));
    assert!(!fixture.on_disk().providers.contains_key(&name("Groq")));
    assert!(fixture.entry("provider:Groq").is_none());
    assert!(fixture.reload_with_renames().is_some(), "the agent reloads");
    let screen = fixture.screen();
    assert!(
        screen.contains("Providers") && !screen.contains("saving…"),
        "the form is done: {screen}"
    );
    assert!(fixture.errors().is_empty());
}

/// A deleted provider takes the session's own effort and thinking switch with
/// it once the agent has rebuilt without it (it forgets its own then); another
/// provider's stay.
#[tokio::test]
async fn a_deletion_forgets_the_sessions_levels_for_the_provider() {
    let mut fixture = Fixture::keyed(MemoryStore::new());
    for provider in ["Groq", PROVIDER] {
        fixture
            .app
            .settings
            .session_effort
            .insert(name(provider), "high".to_string());
        fixture
            .app
            .settings
            .session_thinking
            .insert(name(provider), "off".to_string());
    }
    let action = fixture.delete_groq();
    fixture.dispatch(action).await;
    fixture.deliver().await;

    assert!(!fixture.configured("Groq"));
    assert!(
        fixture
            .app
            .settings
            .session_effort
            .contains_key(&name("Groq")),
        "the agent has not rebuilt yet"
    );
    let Ok(AgentOp::ReloadConfig { reply, .. }) = fixture.op_rx.try_recv() else {
        panic!("the agent reloads");
    };
    reply.send(Ok(None)).unwrap();
    fixture.deliver().await;
    let settings = &fixture.app.settings;
    assert!(!settings.session_effort.contains_key(&name("Groq")));
    assert!(!settings.session_thinking.contains_key(&name("Groq")));
    assert!(settings.session_effort.contains_key(&name(PROVIDER)));
    assert!(settings.session_thinking.contains_key(&name(PROVIDER)));
}

/// A keyring that will not give the key up keeps the provider.
#[tokio::test]
async fn a_deletion_the_keyring_refuses_keeps_the_provider_and_its_key() {
    let mut fixture = Fixture::keyed(DeleteDenied(MemoryStore::new()));
    let action = fixture.delete_groq();
    fixture.dispatch(action).await;
    fixture.deliver().await;

    let errors = fixture.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("Could not remove the key of Groq from the OS keyring:")
            && errors[0].ends_with("It was not deleted."),
        "{}",
        errors[0]
    );
    assert!(fixture.configured("Groq"));
    assert!(fixture.on_disk().providers.contains_key(&name("Groq")));
    assert!(fixture.the_key_is_in_the_keyring("provider:Groq"));
    assert!(fixture.reload_with_renames().is_none());
    assert!(fixture.app.pending_reply.pending.is_none());
    assert!(!fixture.screen().contains("saving…"));
}

/// A deletion the file cannot take puts the entry back exactly as it was (a
/// job of its own, off the loop) and keeps the provider.
#[tokio::test]
async fn a_deletion_that_cannot_be_saved_puts_the_key_back() {
    let mut fixture = Fixture::keyed(MemoryStore::new());
    let before = fixture.entry("provider:Groq").expect("the key is saved");
    let action = fixture.delete_groq();
    break_the_file(&fixture);
    fixture.dispatch(action).await;

    // The entry went, the file refused, and the key is going back.
    fixture.deliver().await;
    assert!(fixture.errors().is_empty(), "nothing is said until it ends");
    assert!(fixture.app.pending_reply.pending.is_some());
    fixture.deliver().await;

    let errors = fixture.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("Could not save the deletion of Groq:")
            && errors[0].ends_with("It was not deleted."),
        "{}",
        errors[0]
    );
    let after = fixture.entry("provider:Groq").expect("the key is back");
    assert_eq!(after.expose_secret(), before.expose_secret(), "as it was");
    assert!(fixture.configured("Groq"));
    assert!(fixture.reload_with_renames().is_none());
    assert!(fixture.app.pending_reply.pending.is_none());
    assert!(!fixture.screen().contains("saving…"));
}

/// A keyring that removes the entry and then fails, and cannot be read after:
/// nothing can be asked of it, so what was read before comes back unasked.
struct ReadsFailAfterDelete {
    inner: Arc<MemoryStore>,
    deleted: std::sync::atomic::AtomicBool,
}

impl CredentialStore for ReadsFailAfterDelete {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        if self.deleted.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(CredentialError::Backend("it cannot be read".to_string()));
        }
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)?;
        self.deleted
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Err(CredentialError::Backend(
            "it failed after removing".to_string(),
        ))
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A removal that took the entry and then failed, with reads failing too, still
/// ends with the entry back: "it was not deleted" is then true.
#[tokio::test]
async fn a_removal_that_failed_after_taking_the_entry_puts_it_back_unread() {
    let inner = Arc::new(MemoryStore::new());
    seed_the_key(inner.as_ref());
    let before = inner
        .get("provider:Groq")
        .unwrap()
        .expect("the key is saved");
    let store = ReadsFailAfterDelete {
        inner: Arc::clone(&inner),
        deleted: std::sync::atomic::AtomicBool::new(false),
    };
    let mut fixture = Fixture::over(keyed_config(), store);
    let action = fixture.delete_groq();
    fixture.dispatch(action).await;
    fixture.deliver().await;

    let errors = fixture.errors();
    assert!(errors[0].ends_with("It was not deleted."), "{errors:?}");
    let after = inner
        .get("provider:Groq")
        .unwrap()
        .expect("the key is back");
    assert_eq!(after.expose_secret(), before.expose_secret());
    assert!(fixture.configured("Groq"));
}
