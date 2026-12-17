//! Providers tab tests of keyrings that garble, wobble or cannot read, through a rename.

use super::*;

// --- Round-2 review of the rename ----------------------------------------

/// A keyring that garbles every write after the fixture's and refuses every
/// delete: what it holds under the new name never reads back.
struct Garbling {
    folding: bool,
    inner: MemoryStore,
    sets: std::sync::atomic::AtomicUsize,
}

impl Garbling {
    fn new(folding: bool) -> Self {
        Self {
            folding,
            inner: MemoryStore::new(),
            sets: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn account(&self, account: &str) -> String {
        if self.folding {
            account.to_lowercase()
        } else {
            account.to_string()
        }
    }
}

impl CredentialStore for Garbling {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
        self.inner.get(&self.account(account))
    }
    fn set(
        &self,
        account: &str,
        secret: &agent::credentials::SecretString,
    ) -> Result<(), CredentialError> {
        let nth = self.sets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let text = agent::credentials::ExposeSecret::expose_secret(secret);
        let stored = if nth == 0 {
            text.to_string()
        } else {
            format!("{text}-garbled")
        };
        self.inner.set(&self.account(account), &stored.into())
    }
    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Backend("refused".into()))
    }
    fn is_available(&self) -> bool {
        true
    }
}

/// A copy that does not read back, in a keyring that holds one entry for both
/// spellings and refuses the delete: the old entry is corrupt too, and the person
/// is told, not left with "not renamed" and a bad key on the next start.
#[test]
fn a_copy_that_corrupts_the_only_entry_is_said() {
    let mut setup = Setup::with_store(config(None), Garbling::new(true));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "groq") else {
        panic!("a message");
    };
    assert!(text.contains("was not renamed"), "{text}");
    assert!(text.contains("lost its key"), "{text}");
}

/// The same failure on a keyring that tells the spellings apart: the old entry is
/// intact, so it is not written again and the leftover copy is no news.
#[test]
fn a_bad_copy_leaves_an_intact_old_entry_alone() {
    let mut setup = Setup::with_store(config(None), Garbling::new(false));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "groq") else {
        panic!("a message");
    };
    assert!(text.contains("was not renamed"), "{text}");
    assert!(!text.contains("lost its key"), "{text}");
    assert_eq!(
        keyring_key(&setup, "provider:Groq").as_deref(),
        Some("sk-groq")
    );
}

/// The key that is copied is the keyring's, not the session's older copy: another
/// process may have changed it since this one started.
#[test]
fn a_rename_copies_the_keyrings_key_not_the_sessions() {
    let mut setup = Setup::new(config(None));
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &config(None),
        &name("Groq"),
        "sk-newer".to_string().into(),
    )
    .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit("name", "Fast Groq"),
        PanelAction::ProviderRenamed { .. }
    ));
    assert_eq!(
        keyring_key(&setup, "provider:Fast Groq").as_deref(),
        Some("sk-newer")
    );
}

/// A save that does not finish in time may still land: the rename says the
/// outcome is unknown and takes no key back, so whichever name the file ends up
/// with finds its key.
#[test]
fn a_save_that_times_out_leaves_both_keyring_entries() {
    let mut setup = Setup::new(config(None));
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(Arc::clone(&store));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("may or may not have been renamed"), "{text}");
    assert!(!text.contains("It was not renamed"), "{text}");
    for account in ["provider:Groq", "provider:Fast Groq"] {
        assert_eq!(
            keyring_key(&setup, account).as_deref(),
            Some("sk-groq"),
            "{account}"
        );
    }
}

/// A project that only restates the model on the provider (the user's own value)
/// still names it: the rename is refused.
#[test]
fn a_project_that_restates_the_model_keeps_the_rename_from_here() {
    let mut setup = Setup::new(config(Some("Groq:llama")));
    Arc::make_mut(&mut setup.cfg)
        .from_project
        .model_in_project_config = true;
    setup.sheet.refresh(&setup.cfg, &setup.global);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(text.contains("also set in this project's config"), "{text}");
}

/// A keyring that holds one entry for both spellings, whose `nth` read (counted
/// from the rename's first) fails once, and whose delete can remove the entry and
/// still report a failure.
struct Wobbly {
    inner: Folding,
    gets: std::sync::atomic::AtomicUsize,
    failing_get: usize,
    delete_removes_then_fails: bool,
}

impl Wobbly {
    fn new(failing_get: usize, delete_removes_then_fails: bool) -> Self {
        Self {
            inner: Folding(MemoryStore::new()),
            gets: std::sync::atomic::AtomicUsize::new(0),
            failing_get,
            delete_removes_then_fails,
        }
    }
}

impl CredentialStore for Wobbly {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
        let nth = self.gets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if nth == self.failing_get {
            return Err(CredentialError::Backend("flaky".into()));
        }
        self.inner.get(account)
    }
    fn set(
        &self,
        account: &str,
        secret: &agent::credentials::SecretString,
    ) -> Result<(), CredentialError> {
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)?;
        if self.delete_removes_then_fails {
            return Err(CredentialError::Backend("removed, then failed".into()));
        }
        Ok(())
    }
    fn is_available(&self) -> bool {
        true
    }
}

/// After a copy whose read-back failed once on a keyring with one entry for both
/// spellings, the original is still there or the person is told it is not: the
/// delete of "the copy" took the only entry with it, and nothing may be silent.
#[test]
fn a_read_back_that_fails_once_never_leaves_the_keyring_empty_and_silent() {
    for removes_then_fails in [false, true] {
        let mut setup = Setup::with_store(config(None), Wobbly::new(2, removes_then_fails));
        setup.focus("provider:Groq");
        setup.press(KeyCode::Enter);
        let PanelAction::Message(text) = setup.edit("name", "groq") else {
            panic!("a message");
        };
        assert!(text.contains("was not renamed"), "{text}");
        let kept = keyring_key(&setup, "provider:Groq");
        assert!(
            kept.as_deref() == Some("sk-groq") || text.contains("lost its key"),
            "removes_then_fails={removes_then_fails}: entry {kept:?}, message {text}"
        );
    }
}

/// A rename onto a name whose keyring account already holds a key that is not
/// this provider's (an orphan: nothing in the config names it) is refused, and
/// both entries stay as they were. Once the orphan is gone the same rename goes
/// through.
#[test]
fn a_rename_onto_an_orphaned_keyring_entry_is_refused() {
    let mut setup = Setup::new(config(None));
    let orphan = agent::credentials::SecretString::from("orphan-entry".to_string());
    setup
        .writer
        .credentials()
        .set("provider:Fast Groq", &orphan)
        .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(
        text.contains("already holds a key under Fast Groq") && text.contains("was not renamed"),
        "{text}"
    );
    assert_eq!(
        agent::credentials::ExposeSecret::expose_secret(
            &setup
                .writer
                .credentials()
                .get("provider:Fast Groq")
                .unwrap()
                .expect("the orphan is still there")
        ),
        "orphan-entry"
    );
    assert_eq!(
        keyring_key(&setup, "provider:Groq").as_deref(),
        Some("sk-groq")
    );
    let saved = setup.on_disk();
    assert!(saved.providers.contains_key(&name("Groq")));
    assert!(!saved.providers.contains_key(&name("Fast Groq")));

    // The control: with the orphan removed the rename moves the key.
    setup
        .writer
        .credentials()
        .delete("provider:Fast Groq")
        .unwrap();
    assert!(matches!(
        setup.edit("name", "Fast Groq"),
        PanelAction::ProviderRenamed { .. }
    ));
    assert_eq!(
        keyring_key(&setup, "provider:Fast Groq").as_deref(),
        Some("sk-groq")
    );
    assert!(keyring_key(&setup, "provider:Groq").is_none());
}

/// How a read of the account a [`CannotRead`] guards goes wrong.
#[derive(Clone, Copy)]
enum ReadFails {
    Errors,
    Panics,
}

/// A keyring that cannot read one account while armed.
struct CannotRead {
    inner: MemoryStore,
    account: &'static str,
    how: ReadFails,
    armed: Arc<std::sync::atomic::AtomicBool>,
}

impl CannotRead {
    fn new(account: &'static str, how: ReadFails) -> (Self, Arc<std::sync::atomic::AtomicBool>) {
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let store = Self {
            inner: MemoryStore::new(),
            account,
            how,
            armed: Arc::clone(&armed),
        };
        (store, armed)
    }
}

impl CredentialStore for CannotRead {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
        if account == self.account && self.armed.load(std::sync::atomic::Ordering::SeqCst) {
            match self.how {
                ReadFails::Errors => return Err(CredentialError::Backend("flaky".into())),
                ReadFails::Panics => panic!("the backend blew up in get"),
            }
        }
        self.inner.get(account)
    }
    fn set(
        &self,
        account: &str,
        secret: &agent::credentials::SecretString,
    ) -> Result<(), CredentialError> {
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }
    fn is_available(&self) -> bool {
        true
    }
}

/// An entry the keyring cannot read may hold a newer key than the session's
/// copy (another process stored it): the rename is refused instead of copying
/// the older key under the new name and deleting the newer one with the old.
#[test]
fn a_rename_whose_entry_cannot_be_read_does_not_copy_the_sessions_key() {
    let (store, armed) = CannotRead::new("provider:Groq", ReadFails::Errors);
    // The session holds `sk-groq` (the fixture's); another process stored a
    // newer key in the keyring.
    let mut setup = Setup::with_store(config(None), store);
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &config(None),
        &name("Groq"),
        "sk-newer".to_string().into(),
    )
    .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    armed.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(text.contains("Could not read the key of Groq"), "{text}");
    assert!(text.contains("was not renamed"), "{text}");
    assert!(
        keyring_key(&setup, "provider:Fast Groq").is_none(),
        "no copy of the older key"
    );
    assert_eq!(
        keyring_key(&setup, "provider:Groq").as_deref(),
        Some("sk-newer"),
        "the newer key is where it was"
    );
    assert!(setup.on_disk().providers.contains_key(&name("Groq")));
}

/// A provider marked as having a key whose entry is gone and which no session
/// holds has nothing to copy, but an entry under the new name is still not its
/// own: taking the name over would hand the renamed provider an orphan's key.
#[test]
fn a_rename_with_no_key_to_copy_does_not_take_over_an_orphan() {
    let mut fixture = config(None);
    fixture.set_resolved_key(&name("Groq"), None);
    let mut setup = Setup::with_store(fixture, MemoryStore::new());
    setup.writer.credentials().delete("provider:Groq").unwrap();
    let orphan = agent::credentials::SecretString::from("orphan-entry".to_string());
    setup
        .writer
        .credentials()
        .set("provider:Fast Groq", &orphan)
        .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(
        text.contains("already holds a key under Fast Groq") && text.contains("was not renamed"),
        "{text}"
    );
    assert!(setup.on_disk().providers.contains_key(&name("Groq")));
    assert!(!setup.on_disk().providers.contains_key(&name("Fast Groq")));

    // The control: with no orphan there is nothing to copy and the rename goes on.
    setup
        .writer
        .credentials()
        .delete("provider:Fast Groq")
        .unwrap();
    assert!(matches!(
        setup.edit("name", "Fast Groq"),
        PanelAction::ProviderRenamed { .. }
    ));
    assert!(keyring_key(&setup, "provider:Fast Groq").is_none());
}

/// A target account that cannot be looked at (the read fails, or the backend
/// blows up) refuses the rename: whatever is there is not known to be this
/// provider's, so nothing is written and both entries stay.
#[test]
fn a_rename_whose_target_cannot_be_looked_at_is_refused() {
    for (how, words) in [
        (
            ReadFails::Errors,
            "Could not check the OS keyring for a key under Fast Groq",
        ),
        (
            ReadFails::Panics,
            "failed unexpectedly while checking for a key under Fast Groq",
        ),
    ] {
        let (store, armed) = CannotRead::new("provider:Fast Groq", how);
        let mut setup = Setup::with_store(config(None), store);
        let orphan = agent::credentials::SecretString::from("orphan-entry".to_string());
        setup
            .writer
            .credentials()
            .set("provider:Fast Groq", &orphan)
            .unwrap();
        setup.focus("provider:Groq");
        setup.press(KeyCode::Enter);
        armed.store(true, std::sync::atomic::Ordering::SeqCst);
        let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
            panic!("a message");
        };
        armed.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(text.contains(words), "{text}");
        assert!(text.contains("Groq was not renamed"), "{text}");
        assert_eq!(
            agent::credentials::ExposeSecret::expose_secret(
                &setup
                    .writer
                    .credentials()
                    .get("provider:Fast Groq")
                    .unwrap()
                    .expect("the entry is still there")
            ),
            "orphan-entry"
        );
        assert_eq!(
            keyring_key(&setup, "provider:Groq").as_deref(),
            Some("sk-groq")
        );
        assert!(setup.on_disk().providers.contains_key(&name("Groq")));
        assert!(!setup.on_disk().providers.contains_key(&name("Fast Groq")));
    }
}
