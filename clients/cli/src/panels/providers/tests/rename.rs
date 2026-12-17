//! Providers tab tests of renames: what moves with a provider, what a project holds, the keyring.

use super::*;

/// Renaming moves everything that names the provider: the section with its
/// models, the model in use, the saved effort and the keyring account.
#[test]
fn renaming_a_provider_moves_its_model_effort_and_keyring_entry() {
    let mut fixture = config(Some("Groq:llama"));
    fixture.set_effort(&name("Groq"), "high");
    let mut setup = Setup::new(fixture);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit("name", "Fast Groq");
    // The reload names the rename, so the session's effort follows the name.
    assert!(matches!(
        action,
        PanelAction::ProviderRenamed { ref from, ref to, ref message }
            if *from == name("Groq")
                && *to == name("Fast Groq")
                && message == "Renamed provider Groq to Fast Groq."
    ));
    assert_eq!(setup.sheet.sheet().title(), "Fast Groq", "the form follows");
    assert_eq!(
        setup.global.save_base.changed_this_session,
        agent::config::schema::SessionChanges::default(),
        "a save ends the claims it acted on"
    );

    let saved = setup.on_disk();
    assert!(!saved.providers.contains_key(&name("Groq")));
    assert!(saved.providers[&name("Fast Groq")].has_keyring_secret);
    assert_eq!(saved.model.as_ref().unwrap().to_string(), "Fast Groq:llama");
    assert_eq!(saved.effort(&name("Fast Groq")), "high");
    assert_eq!(
        setup.cfg.model.as_ref().unwrap().to_string(),
        "Fast Groq:llama"
    );
    let store = setup.writer.credentials();
    assert!(
        store.get("provider:Groq").unwrap().is_none(),
        "the old account is gone"
    );
    // The key moved with the address it was entered for.
    assert_eq!(setup.stored_key("Fast Groq").as_deref(), Some("sk-groq"));
    let moved = agent::credentials::read_provider_key(store.as_ref(), &name("Fast Groq"))
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        moved.address().base_url.as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert_eq!(moved.address().protocol, "openai");
    // The key is still held for the session.
    assert!(setup.cfg.api_key(&name("Fast Groq")).is_some());
}

/// A rename that cannot finish puts everything back: a keyring that cannot
/// take the new entry, a name taken, a file that cannot be written.
#[test]
fn a_rename_that_fails_changes_nothing() {
    // The keyring cannot hold the new account.
    struct NoNewAccounts(MemoryStore);
    impl CredentialStore for NoNewAccounts {
        fn get(
            &self,
            account: &str,
        ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
            self.0.get(account)
        }
        fn set(
            &self,
            account: &str,
            secret: &agent::credentials::SecretString,
        ) -> Result<(), CredentialError> {
            if account == "provider:Fast Groq" {
                return Err(CredentialError::Backend("full".into()));
            }
            self.0.set(account, secret)
        }
        fn delete(&self, account: &str) -> Result<(), CredentialError> {
            self.0.delete(account)
        }
        fn is_available(&self) -> bool {
            true
        }
    }
    let mut setup = Setup::with_store(
        config(Some("Groq:llama")),
        NoNewAccounts(MemoryStore::new()),
    );
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(text.contains("Groq was not renamed"), "{text}");
    assert!(setup.cfg.providers.contains_key(&name("Groq")));
    assert_eq!(setup.cfg.model.as_ref().unwrap().to_string(), "Groq:llama");
    assert!(setup
        .writer
        .credentials()
        .get("provider:Groq")
        .unwrap()
        .is_some());
    assert!(setup
        .writer
        .credentials()
        .get("provider:Fast Groq")
        .unwrap()
        .is_none());
    assert_eq!(setup.sheet.sheet().title(), "Groq");

    // A name that is taken.
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Local Ollama") else {
        panic!("a message");
    };
    assert!(text.contains("already exists"), "{text}");

    // The file cannot be written: the new keyring entry is removed again.
    let mut setup = Setup::new(config(None));
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(text.contains("It was not renamed"), "{text}");
    let store = setup.writer.credentials();
    assert!(
        store.get("provider:Fast Groq").unwrap().is_none(),
        "rolled back"
    );
    assert!(store.get("provider:Groq").unwrap().is_some());
    assert!(setup.cfg.providers.contains_key(&name("Groq")));
}

/// A provider only the project config declares is renamed there, not here.
#[test]
fn a_projects_provider_is_not_renamed_from_here() {
    let mut setup = Setup::new(config(None));
    Arc::make_mut(&mut setup.cfg).providers.insert(
        name("Project Only"),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    setup.sheet.refresh(&setup.cfg, &setup.global);
    setup.focus("provider:Project Only");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Renamed") else {
        panic!("a message");
    };
    assert!(text.contains("comes from this project's config"), "{text}");
}

/// The pickers state their trail under the provider they belong to, and `esc`
/// goes back one level at a time.
#[test]
fn a_picker_states_its_trail_and_esc_goes_back_one_level() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("engine");
    setup.press(KeyCode::Enter);
    assert_eq!(setup.sheet.sheet().title(), "Engine");
    assert_eq!(setup.sheet.sheet().beneath_titles(), ["Groq"]);
    setup.press(KeyCode::Esc);
    assert_eq!(setup.sheet.sheet().title(), "Groq");
    setup.press(KeyCode::Esc);
    assert_eq!(setup.sheet.sheet().title(), "Providers");
}

// --- Renames, creations and the keyring --------------------------------------

/// A legacy section has no protocol of its own (its name says it): renamed, it
/// takes the protocol along, or the file would no longer load.
#[test]
fn renaming_a_legacy_provider_keeps_it_loadable() {
    let mut cfg = Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    cfg.providers
        .get_mut(&ProviderName::anthropic())
        .unwrap()
        .protocol = None;
    cfg.set_resolved_key(&ProviderName::anthropic(), Some("sk-a".to_string().into()));
    let mut setup = Setup::new(cfg);
    setup.focus("provider:anthropic");
    setup.press(KeyCode::Enter);
    let action = setup.edit("name", "Claude Proxy");
    assert!(
        matches!(action, PanelAction::ProviderRenamed { .. }),
        "{action:?}"
    );
    let saved = setup.on_disk();
    assert_eq!(
        saved.protocol_of(&name("Claude Proxy")),
        Some(agent::BackendProtocol::Anthropic)
    );
    assert_eq!(saved.unresolved_protocol(), None);
}

/// Without a base URL a provider talks to its protocol's own cloud: switching
/// the protocol or clearing the URL of one with no cloud of its own there is
/// refused, so its key never goes to another vendor's server.
#[test]
fn a_provider_is_never_left_pointing_at_another_vendors_cloud() {
    // `anthropic` with a key and no base URL: openai-compatible would send the
    // Anthropic key to OpenAI.
    let mut cfg = Config::default();
    crate::app::with_cloud_providers(&mut cfg);
    cfg.set_resolved_key(&ProviderName::anthropic(), Some("sk-a".to_string().into()));
    let mut setup = Setup::new(cfg);
    setup.focus("provider:anthropic");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.pick("protocol", "protocol:openai-compatible") else {
        panic!("a message");
    };
    assert!(text.contains("Set a base URL first"), "{text}");
    assert_eq!(
        setup.cfg.protocol_of(&ProviderName::anthropic()),
        Some(agent::BackendProtocol::Anthropic),
        "unchanged"
    );

    // Clearing the base URL of a custom provider is refused too.
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("base-url");
    setup.press(KeyCode::Enter);
    setup.press_with(KeyCode::Char('u'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("Set a base URL first"), "{text}");
    assert!(setup.cfg.provider_base_url(&name("Groq")).is_some());

    // With a base URL the protocol may change.
    let mut with_url = Config::default();
    crate::app::with_cloud_providers(&mut with_url);
    with_url
        .providers
        .get_mut(&ProviderName::anthropic())
        .unwrap()
        .base_url = Some("https://proxy.example/v1".to_string());
    let mut setup = Setup::new(with_url);
    setup.focus("provider:anthropic");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.pick("protocol", "protocol:openai-compatible"),
        PanelAction::ReloadConfig
    ));
}

/// A creation that cannot reach the file leaves nothing behind: not the
/// provider, and not the key it had put in the keyring.
#[test]
fn a_creation_that_cannot_be_saved_removes_its_key_again() {
    let mut setup = empty_setup();
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.add();
    setup.edit("name", "Brand New");
    setup.edit("base-url", "https://x.example/v1");
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("Nothing was created"), "{text}");
    assert!(setup.cfg.providers.is_empty());
    assert!(setup
        .writer
        .credentials()
        .get("provider:Brand New")
        .unwrap()
        .is_none());
}

/// A project that also sets the provider keeps its old name there: renaming
/// only here would leave it pointing at nothing, so it is refused.
#[test]
fn a_provider_the_project_also_sets_is_not_renamed_from_here() {
    let mut setup = Setup::new(config(None));
    Arc::make_mut(&mut setup.cfg)
        .providers
        .get_mut(&name("Groq"))
        .unwrap()
        .base_url = Some("https://project.example/v1".to_string());
    setup.sheet.refresh(&setup.cfg, &setup.global);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(text.contains("also set in this project's config"), "{text}");
}

/// Whatever the project sets about the provider, not only its address and
/// protocol, keeps the rename from here: its section under the old name would
/// have no protocol left and the project config would fail to load.
#[test]
fn any_field_a_project_sets_keeps_the_rename_from_here() {
    type Project = fn(&mut agent::config::schema::ProviderConfig);
    let projects: [(&str, Project); 7] = [
        // The project only restates the user's own values: it still has a
        // section under the old name, which the rename would leave without a
        // protocol.
        ("a restated section", |section| {
            section.in_project_config = true;
        }),
        ("allow_insecure_http", |section| {
            section.allow_insecure_http = Some(true);
        }),
        ("engine", |section| {
            section.engine = Some(agent::model::EngineChoice::Auto);
        }),
        ("api_key_env", |section| {
            section.project_api_key_env = Some(agent::config::schema::ProjectKeyVariable {
                name: "SOME_VARIABLE".to_string(),
                file: None,
            });
        }),
        ("constrain_tools", |section| {
            section.constrain_tools = Some(false);
        }),
        ("extra_body", |section| {
            section.extra_body = serde_json::json!({"top_k": 5}).as_object().cloned();
        }),
        ("models", |section| {
            section.models.entry("llama".to_string()).or_default();
        }),
    ];
    for (field, set) in projects {
        let mut setup = Setup::new(config(None));
        set(Arc::make_mut(&mut setup.cfg)
            .providers
            .get_mut(&name("Groq"))
            .unwrap());
        setup.sheet.refresh(&setup.cfg, &setup.global);
        setup.focus("provider:Groq");
        setup.press(KeyCode::Enter);
        let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
            panic!("{field}: a message");
        };
        assert!(
            text.contains("also set in this project's config"),
            "{field}: {text}"
        );
        assert!(
            setup.on_disk().providers.contains_key(&name("Groq")),
            "{field}: the file is untouched"
        );
    }
    // The control: a project that sets nothing about it does not stop a rename.
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit("name", "Fast Groq"),
        PanelAction::ProviderRenamed { .. }
    ));
}

/// A project that picks another model on the provider the user's own config
/// already uses for its model keeps the rename from here too: on the next start
/// its model would name a provider that no longer exists.
#[test]
fn a_project_model_on_the_same_provider_keeps_the_rename_from_here() {
    let mut setup = Setup::new(config(Some("Groq:llama")));
    Arc::make_mut(&mut setup.cfg).model = Some("Groq:projects-own".parse().unwrap());
    setup.sheet.refresh(&setup.cfg, &setup.global);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "Fast Groq") else {
        panic!("a message");
    };
    assert!(text.contains("also set in this project's config"), "{text}");
    // The control: the user's own model on it does not.
    let mut setup = Setup::new(config(Some("Groq:llama")));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit("name", "Fast Groq"),
        PanelAction::ProviderRenamed { .. }
    ));
}

/// The rename `Groq` -> `groq` on a case-sensitive keyring (a plain
/// [`MemoryStore`], which the first assertion proves): the entry ends up under
/// the new spelling and the old one is gone, not left behind holding the key.
#[test]
fn a_case_only_rename_moves_the_key_in_a_case_sensitive_keyring() {
    let mut setup = Setup::new(config(None));
    let store = Arc::clone(setup.writer.credentials());
    store
        .set("provider:groq", &"another".to_string().into())
        .unwrap();
    assert_eq!(
        setup.stored_key("Groq").as_deref(),
        Some("sk-groq"),
        "the store tells the two spellings apart"
    );
    store.delete("provider:groq").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit("name", "groq");
    assert!(
        matches!(action, PanelAction::ProviderRenamed { ref message, .. }
            if message == "Renamed provider Groq to groq."),
        "{action:?}"
    );
    assert!(
        store.get("provider:Groq").unwrap().is_none(),
        "the old spelling's entry is gone"
    );
    assert_eq!(setup.stored_key("groq").as_deref(), Some("sk-groq"));
}

/// A case-only rename whose file cannot be saved leaves the keyring as it was:
/// on a case-sensitive one the new spelling's entry goes again, on a folding one
/// (one entry for both) the key stays under the old name.
#[test]
fn a_case_only_rename_that_cannot_be_saved_leaves_the_keyring_as_it_was() {
    let mut setup = Setup::new(config(None));
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "groq") else {
        panic!("a message");
    };
    assert!(text.contains("It was not renamed"), "{text}");
    let store = setup.writer.credentials();
    assert!(store.get("provider:groq").unwrap().is_none(), "rolled back");
    assert!(store.get("provider:Groq").unwrap().is_some());

    let mut setup = Setup::with_store(config(None), Folding(MemoryStore::new()));
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("name", "groq") else {
        panic!("a message");
    };
    assert!(text.contains("It was not renamed"), "{text}");
    assert!(
        !text.contains("lost its key"),
        "the key was put back: {text}"
    );
    assert!(setup
        .writer
        .credentials()
        .get("provider:Groq")
        .unwrap()
        .is_some());
}

/// A keyring that holds one entry for two spellings and refuses a write at a
/// chosen moment: from the `refuse_from`th `set` on (the fixture's own is the
/// first), or any `set` after a `delete`.
struct Flaky {
    inner: Folding,
    sets: std::sync::atomic::AtomicUsize,
    refuse_from: usize,
    deleted: std::sync::atomic::AtomicBool,
    refuse_after_delete: bool,
}

impl Flaky {
    fn new(refuse_from: usize, refuse_after_delete: bool) -> Self {
        Self {
            inner: Folding(MemoryStore::new()),
            sets: std::sync::atomic::AtomicUsize::new(0),
            refuse_from,
            deleted: std::sync::atomic::AtomicBool::new(false),
            refuse_after_delete,
        }
    }
}

impl CredentialStore for Flaky {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
        self.inner.get(account)
    }
    fn set(
        &self,
        account: &str,
        secret: &agent::credentials::SecretString,
    ) -> Result<(), CredentialError> {
        use std::sync::atomic::Ordering::SeqCst;
        let nth = self.sets.fetch_add(1, SeqCst);
        if nth >= self.refuse_from || (self.refuse_after_delete && self.deleted.load(SeqCst)) {
            return Err(CredentialError::Backend("full".into()));
        }
        self.inner.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.deleted
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.inner.delete(account)
    }
    fn is_available(&self) -> bool {
        true
    }
}

/// On a keyring that holds one entry for both spellings, a copy that fails wrote
/// nothing: the rename deletes nothing (the new entry IS the old one) and the
/// key stays.
#[test]
fn a_copy_that_fails_on_a_folding_keyring_deletes_nothing() {
    let mut setup = Setup::with_store(config(None), Flaky::new(1, false));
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
    assert!(setup.cfg.providers.contains_key(&name("Groq")));
}

/// A folding keyring that deletes the key with the old entry and then refuses to
/// write it back: the person is told to enter it again.
#[test]
fn a_rename_that_loses_the_key_says_so() {
    let mut setup = Setup::with_store(config(None), Flaky::new(usize::MAX, true));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit("name", "groq");
    assert!(
        matches!(action, PanelAction::ProviderRenamed { ref message, .. }
            if message.contains("lost its key: enter it again in /provider")),
        "{action:?}"
    );
}

/// A keyring that cannot write again is not asked to delete: the entry is
/// written before the old one goes, so a refusal there loses nothing.
#[test]
fn a_keyring_that_cannot_write_again_loses_nothing_in_a_rename() {
    let mut setup = Setup::with_store(config(None), Flaky::new(2, false));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit("name", "groq");
    assert!(
        matches!(action, PanelAction::ProviderRenamed { ref message, .. }
            if message.contains("could not be removed") && !message.contains("lost")),
        "{action:?}"
    );
    assert_eq!(
        keyring_key(&setup, "provider:groq").as_deref(),
        Some("sk-groq")
    );
}

/// A keyring that treats account names without regard to case holds one entry
/// for `Groq` and `groq`: a case-only rename must not delete the key it just
/// wrote.
#[test]
fn a_case_only_rename_keeps_the_key_in_a_case_insensitive_keyring() {
    let mut setup = Setup::with_store(config(None), Folding(MemoryStore::new()));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit("name", "groq"),
        PanelAction::ProviderRenamed { .. }
    ));
    assert!(
        setup
            .writer
            .credentials()
            .get("provider:groq")
            .unwrap()
            .is_some(),
        "the key survived the rename"
    );
}
