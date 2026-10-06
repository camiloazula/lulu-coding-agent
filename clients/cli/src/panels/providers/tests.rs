use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::panels::sheet::RowKind;
use agent::credentials::{CredentialError, CredentialStore, MemoryStore};

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

/// Groq and a local Ollama (no key), with `model` in use.
fn config(model: Option<&str>) -> Config {
    let mut cfg = Config {
        model: model.map(|model| model.parse().unwrap()),
        ..Config::default()
    };
    for (provider, base_url, marked) in [
        ("Groq", "https://api.groq.com/openai/v1", true),
        ("Local Ollama", "http://localhost:11434/v1", false),
    ] {
        cfg.providers.insert(
            name(provider),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some(base_url.to_string()),
                has_keyring_secret: marked,
                ..Default::default()
            },
        );
    }
    cfg.set_resolved_key(&name("Groq"), Some("sk-groq".to_string().into()));
    cfg
}

fn tmp_path() -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "lulu-providers-tab-{}-{}.yaml",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// The tab over a config file that already holds `cfg`'s providers, a writer
/// aimed at it and a keyring that holds Groq's key.
struct Setup {
    path: std::path::PathBuf,
    writer: ConfigWriter,
    cfg: Arc<Config>,
    global: Arc<Config>,
    sheet: ProvidersSheet,
}

impl Setup {
    fn new(cfg: Config) -> Self {
        Self::with_store(cfg, MemoryStore::new())
    }

    fn with_store(cfg: Config, store: impl CredentialStore + 'static) -> Self {
        let path = tmp_path();
        agent::config::save_config_to_path(&path, &cfg).expect("the fixture config saves");
        let mut writer = ConfigWriter::new(path.clone());
        let store: Arc<dyn CredentialStore> = Arc::new(store);
        store
            .set("provider:Groq", &"sk-groq".to_string().into())
            .unwrap();
        writer.set_credentials(store);
        let sheet = ProvidersSheet::new(&cfg);
        let cfg = Arc::new(cfg);
        Self {
            path,
            writer,
            global: Arc::clone(&cfg),
            cfg,
            sheet,
        }
    }

    fn press_with(&mut self, code: KeyCode, modifiers: KeyModifiers) -> PanelAction {
        SheetOwner::handle_key(
            &mut self.sheet,
            KeyEvent::new(code, modifiers),
            &mut self.cfg,
            &mut self.global,
            &self.writer,
        )
    }

    fn press(&mut self, code: KeyCode) -> PanelAction {
        self.press_with(code, KeyModifiers::NONE)
    }

    fn focus(&mut self, id: &str) {
        self.sheet.sheet_mut().set_focus(id);
    }

    fn ids(&self) -> Vec<String> {
        self.sheet
            .sheet()
            .rows()
            .iter()
            .map(|row| row.id.clone())
            .collect()
    }

    /// The file as the next start would load it.
    fn on_disk(&self) -> Config {
        self.writer.flush().expect("the writer flushes");
        agent::config::read_config_file(&self.path).expect("the file reads")
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        std::fs::remove_file(&self.path).ok();
    }
}

#[test]
fn each_configured_provider_is_a_link_then_add_provider() {
    let setup = Setup::new(config(None));
    assert_eq!(
        setup.ids(),
        ["provider:Groq", "provider:Local Ollama", "add"],
        "in name order, then the action"
    );
    let rows = setup.sheet.sheet().rows();
    assert_eq!(
        rows[0].kind,
        RowKind::Link {
            value: "API key set".to_string()
        }
    );
    assert_eq!(
        rows[0].description,
        "openai-compatible · https://api.groq.com/openai/v1"
    );
    assert!(!rows[0].quiet && !rows[0].failed);
    assert_eq!(
        rows[1].kind,
        RowKind::Link {
            value: "no API key".to_string()
        }
    );
    assert!(rows[1].quiet, "no key is drawn in hint");
    assert!(rows[2].apart && rows[2].undeletable);
    assert_eq!(
        rows[0].detail,
        "Provider  base URL https://api.groq.com/openai/v1 · API key set · native tool calls"
    );
    assert_eq!(setup.sheet.sheet().title(), "Providers");
}

#[test]
fn a_provider_without_a_base_url_shows_its_protocols_own_address() {
    let mut cfg = Config::default();
    cfg.with_default_providers();
    let sheet = ProvidersSheet::new(&cfg);
    let rows = sheet.sheet().rows();
    assert_eq!(rows[0].label, "anthropic");
    assert_eq!(
        rows[0].description,
        "anthropic-compatible · https://api.anthropic.com"
    );
    assert_eq!(rows[1].label, "openai");
    assert_eq!(
        rows[1].description,
        "openai-compatible · https://api.openai.com/v1"
    );
}

#[test]
fn a_keyring_that_is_known_unavailable_says_so_in_err() {
    let mut cfg = config(None);
    cfg.set_resolved_key(&name("Groq"), None);
    cfg.set_keyring_unavailable(true);
    let sheet = ProvidersSheet::new(&cfg);
    let groq = &sheet.sheet().rows()[0];
    assert_eq!(
        groq.kind,
        RowKind::Link {
            value: "keyring unavailable".to_string()
        }
    );
    assert!(groq.failed);
}

#[test]
fn enter_opens_the_providers_details_and_esc_goes_back_then_closes() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    assert!(matches!(setup.press(KeyCode::Enter), PanelAction::None));
    assert_eq!(setup.sheet.sheet().title(), "Groq provider");
    let ids: Vec<&str> = setup
        .sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(ids, ["api-key", "base-url", "strict-tools", "engine"]);

    assert!(matches!(setup.press(KeyCode::Esc), PanelAction::None));
    assert_eq!(setup.sheet.sheet().title(), "Providers", "back to the list");
    assert!(matches!(setup.press(KeyCode::Esc), PanelAction::Close));
}

#[test]
fn add_provider_says_it_comes_next() {
    let mut setup = Setup::new(config(None));
    setup.focus("add");
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("edit config.yaml for now"), "{text}");
}

#[test]
fn ctrl_d_is_not_offered_on_add_provider() {
    let mut setup = Setup::new(config(None));
    setup.focus("add");
    let keymap = setup.sheet.sheet().keymap();
    assert!(
        !keymap
            .bindings()
            .iter()
            .any(|binding| binding.label() == "ctrl+d"),
        "{:?}",
        keymap
            .bindings()
            .iter()
            .map(|b| b.label())
            .collect::<Vec<_>>()
    );
    setup.focus("provider:Groq");
    assert!(setup
        .sheet
        .sheet()
        .keymap()
        .bindings()
        .iter()
        .any(|binding| binding.label() == "ctrl+d"));
}

#[test]
fn ctrl_d_asks_and_esc_keeps_the_provider() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    assert!(matches!(
        setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL),
        PanelAction::None
    ));
    assert!(matches!(setup.press(KeyCode::Esc), PanelAction::None));
    assert!(setup.cfg.providers.contains_key(&name("Groq")));
    assert!(setup.on_disk().providers.contains_key(&name("Groq")));
}

/// `ctrl+d` then `enter` deletes the entry and its keyring entry, and the
/// agent is told to reload.
#[test]
fn deleting_a_provider_removes_its_entry_and_its_keyring_key() {
    let mut fixture = config(Some("Local Ollama:qwen"));
    fixture.set_effort(&name("Groq"), "high");
    let mut setup = Setup::new(fixture);
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::ReloadConfigWithMessage(text) = setup.press(KeyCode::Enter) else {
        panic!("a reload");
    };
    assert_eq!(text, "Deleted provider Groq.");

    assert!(!setup.cfg.providers.contains_key(&name("Groq")));
    assert!(!setup.global.providers.contains_key(&name("Groq")));
    assert_eq!(setup.cfg.resolved_key_names().count(), 0);
    assert!(
        setup
            .writer
            .credentials()
            .get("provider:Groq")
            .unwrap()
            .is_none(),
        "the keyring entry went with it"
    );
    let saved = setup.on_disk();
    assert!(!saved.providers.contains_key(&name("Groq")));
    assert!(saved.providers.contains_key(&name("Local Ollama")));
    assert_eq!(
        saved.effort(&name("Groq")),
        agent::config::DEFAULT_EFFORT,
        "its saved effort went with it"
    );
    assert_eq!(
        saved.model.map(|model| model.to_string()).as_deref(),
        Some("Local Ollama:qwen"),
        "another provider's model stays"
    );
    assert_eq!(setup.ids(), ["provider:Local Ollama", "add"]);
}

/// The model in use goes with its provider, and the write allows it.
#[test]
fn deleting_the_provider_of_the_model_in_use_clears_the_model() {
    let mut setup = Setup::new(config(Some("Groq:llama")));
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::ReloadConfigWithMessage(text) = setup.press(KeyCode::Enter) else {
        panic!("a reload");
    };
    assert!(text.contains("pick another in the Model tab"), "{text}");
    assert!(setup.cfg.model.is_none() && setup.global.model.is_none());
    assert!(setup.on_disk().model.is_none(), "the file lost it too");
}

/// The last provider can be deleted: the user's own action passes the
/// write's fail-safes, which still refuse every other empty document.
#[test]
fn the_last_provider_can_be_deleted() {
    let mut setup = Setup::new(config(Some("Groq:llama")));
    for provider in ["Local Ollama", "Groq"] {
        setup.focus(&format!("provider:{provider}"));
        setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert!(matches!(
            setup.press(KeyCode::Enter),
            PanelAction::ReloadConfigWithMessage(_)
        ));
    }
    assert!(setup.cfg.providers.is_empty());
    let saved = setup.on_disk();
    assert!(saved.providers.is_empty() && saved.model.is_none());
    assert_eq!(setup.ids(), ["add"]);
    assert_eq!(
        setup.sheet.sheet().focused().map(|row| row.id.as_str()),
        Some("add"),
        "the action is where the cursor is"
    );
    assert_eq!(
        setup.sheet.sheet().focused().map(|row| row.detail.as_str()),
        Some("No providers yet. Add one to get started.")
    );
}

/// A keyring that refuses to give the key up keeps the provider: no secret is
/// left with nothing pointing at it.
#[test]
fn a_keyring_that_refuses_keeps_the_provider() {
    struct Refusing(MemoryStore);
    impl CredentialStore for Refusing {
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
            self.0.set(account, secret)
        }
        fn delete(&self, _account: &str) -> Result<(), CredentialError> {
            Err(CredentialError::Denied("the user said no".into()))
        }
        fn is_available(&self) -> bool {
            true
        }
    }
    let mut setup = Setup::with_store(config(None), Refusing(MemoryStore::new()));
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted"), "{text}");
    assert!(setup.cfg.providers.contains_key(&name("Groq")));
    assert!(setup.on_disk().providers.contains_key(&name("Groq")));
}

/// An unreachable keyring must not make a provider undeletable; the message
/// says its key may remain.
#[test]
fn an_unavailable_keyring_does_not_keep_the_provider() {
    let mut setup = Setup::new(config(None));
    setup
        .writer
        .set_credentials(Arc::new(MemoryStore::unavailable()));
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::ReloadConfigWithMessage(text) = setup.press(KeyCode::Enter) else {
        panic!("a reload");
    };
    assert!(text.contains("its key may remain there"), "{text}");
    assert!(!setup.on_disk().providers.contains_key(&name("Groq")));
}

/// A provider only the project's config declares is that file's to remove.
#[test]
fn a_projects_provider_is_not_deleted_from_here() {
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
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("comes from this project's config"), "{text}");
    assert!(setup.cfg.providers.contains_key(&name("Project Only")));
}

/// A list that has changed under it (a reload) is read again.
#[test]
fn a_refresh_reads_the_config_again() {
    let mut setup = Setup::new(config(None));
    let mut changed = (*setup.cfg).clone();
    changed.providers.remove(&name("Local Ollama"));
    setup.sheet.refresh(&changed, &changed);
    assert_eq!(setup.ids(), ["provider:Groq", "add"]);
}

/// A write that fails after the keyring entry went puts the held key back, so
/// the file's mark is true, and says nothing was deleted; the key from the
/// environment is never what goes back.
#[test]
fn a_failed_write_puts_the_key_back_in_the_keyring() {
    let mut setup = Setup::new(config(None));
    // The writer refuses to overwrite a file it cannot read.
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert!(
        setup.cfg.providers.contains_key(&name("Groq")),
        "nothing changed"
    );
    let back = setup.writer.credentials().get("provider:Groq").unwrap();
    assert_eq!(
        agent::credentials::ExposeSecret::expose_secret(&back.expect("the key is back")),
        "sk-groq"
    );
}
