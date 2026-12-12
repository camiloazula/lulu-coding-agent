#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::panels::sheet::RowKind;
use crate::panels::NextAction;
use agent::credentials::{CredentialError, CredentialStore, MemoryStore};
use agent::provider_ops::{KeyJob, Next};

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
        // A store that refuses (a test's) has no key to hold for Groq.
        // Entered for the address the fixture's Groq has.
        agent::credentials::store_provider_key(
            store.as_ref(),
            &cfg,
            &name("Groq"),
            "sk-groq".to_string().into(),
        )
        .ok();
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

    /// A key as the run loop gets it, but a key write it starts is finished
    /// on the spot (`KeyJob::run_to_end`): what comes back is the action the
    /// loop would take after it.
    fn press_with(&mut self, code: KeyCode, modifiers: KeyModifiers) -> PanelAction {
        match self.press_raw(code, modifiers) {
            PanelAction::WriteKey(job) => {
                let store = Arc::clone(self.writer.credentials());
                let (settled, next) = job.run_to_end(
                    store.as_ref(),
                    &mut self.cfg,
                    &mut self.global,
                    &self.writer,
                );
                self.sheet.key_write_settled(&settled, &self.cfg);
                next.into_action()
            }
            action => action,
        }
    }

    /// A key as the run loop gets it, a key write left for it to run.
    fn press_raw(&mut self, code: KeyCode, modifiers: KeyModifiers) -> PanelAction {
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

    /// The key in the keyring entry of `who`, as a start would read it.
    fn stored_key(&self, who: &str) -> Option<String> {
        agent::credentials::read_provider_key(self.writer.credentials().as_ref(), &name(who))
            .expect("the keyring answers")
            .map(|bound| {
                let bound = bound.expect("in the format lulu writes");
                agent::credentials::ExposeSecret::expose_secret(bound.key()).to_string()
            })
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

// --- The provider form ------------------------------------------------------

impl Setup {
    /// Type `text` into field `row` of the open form and save it.
    fn edit(&mut self, row: &str, text: &str) -> PanelAction {
        self.focus(row);
        self.press(KeyCode::Enter);
        // The field starts from what is saved: clear it first.
        self.press_with(KeyCode::Char('u'), KeyModifiers::CONTROL);
        for ch in text.chars() {
            self.press(KeyCode::Char(ch));
        }
        self.press(KeyCode::Enter)
    }

    /// Choose `row` in the picker that `link` opens.
    fn pick(&mut self, link: &str, row: &str) -> PanelAction {
        self.focus(link);
        self.press(KeyCode::Enter);
        self.focus(row);
        self.press(KeyCode::Enter)
    }

    fn row(&self, id: &str) -> Row {
        self.sheet
            .sheet()
            .rows()
            .iter()
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("no row {id}: {:?}", self.ids()))
            .clone()
    }

    /// Open `Add provider`.
    fn add(&mut self) {
        self.focus("add");
        self.press(KeyCode::Enter);
        assert_eq!(self.sheet.sheet().title(), "New provider");
    }

    /// Create a provider `name` at `base_url` with `key`, through the form.
    fn create(&mut self, name: &str, base_url: &str, key: Option<&str>) -> PanelAction {
        self.add();
        self.edit("name", name);
        self.edit("base-url", base_url);
        if let Some(key) = key {
            self.edit("api-key", key);
        }
        self.focus("create");
        self.press(KeyCode::Enter)
    }
}

fn empty_setup() -> Setup {
    Setup::new(Config::default())
}

/// A keyring that treats account names without regard to case (the Windows
/// Credential Manager): `Groq` and `groq` are one entry. A [`MemoryStore`] is
/// the case-sensitive one (the Secret Service): two entries.
struct Folding(MemoryStore);

impl CredentialStore for Folding {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
        self.0.get(&account.to_lowercase())
    }
    fn set(
        &self,
        account: &str,
        secret: &agent::credentials::SecretString,
    ) -> Result<(), CredentialError> {
        self.0.set(&account.to_lowercase(), secret)
    }
    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.0.delete(&account.to_lowercase())
    }
    fn is_available(&self) -> bool {
        true
    }
}

/// The key `Groq` holds in `setup`'s keyring, whichever spelling asks.
fn keyring_key(setup: &Setup, account: &str) -> Option<String> {
    setup
        .writer
        .credentials()
        .get(account)
        .unwrap()
        .map(|stored| {
            // The entry holds the key with its address; the key is what is asked.
            let bound =
                agent::credentials::BoundKey::decode(&stored).expect("in the format lulu writes");
            agent::credentials::ExposeSecret::expose_secret(bound.key()).to_string()
        })
}

// --- A key written off the event loop ----------------------------------------

/// A keyring that refuses every write: the person said no.
struct DenyingStore(MemoryStore);

impl CredentialStore for DenyingStore {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
        self.0.get(account)
    }

    fn set(
        &self,
        _account: &str,
        _secret: &agent::credentials::SecretString,
    ) -> Result<(), CredentialError> {
        Err(CredentialError::Denied("the person said no".to_string()))
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.0.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

impl Setup {
    /// Open Local Ollama's form (no key yet) and type `key` into its key
    /// field; the action `enter` gives is the key write the loop is handed.
    fn type_a_key(&mut self, key: &str) -> PanelAction {
        self.focus("provider:Local Ollama");
        self.press(KeyCode::Enter);
        self.focus("api-key");
        self.press(KeyCode::Enter);
        for ch in key.chars() {
            self.press(KeyCode::Char(ch));
        }
        self.press_raw(KeyCode::Enter, KeyModifiers::NONE)
    }

    /// The key write `action` hands the loop, run to its end.
    fn finish(&mut self, action: PanelAction) -> PanelAction {
        let PanelAction::WriteKey(job) = action else {
            panic!("a key write, got {action:?}");
        };
        let store = Arc::clone(self.writer.credentials());
        let (settled, next) = job.run_to_end(
            store.as_ref(),
            &mut self.cfg,
            &mut self.global,
            &self.writer,
        );
        self.sheet.key_write_settled(&settled, &self.cfg);
        next.into_action()
    }
}

/// The form hands the loop the write instead of making it: nothing is in the
/// keyring or the config yet, the key row says `saving…`, no other edit
/// lands, and the key is nowhere a `Debug` or a row could print it.
#[test]
fn a_key_is_handed_to_the_loop_and_the_row_says_saving() {
    const KEY: &str = "sk-saving-CANARY-0123456789";
    let mut setup = Setup::new(config(None));
    let action = setup.type_a_key(KEY);
    assert!(matches!(action, PanelAction::WriteKey(_)), "{action:?}");
    assert!(
        !format!("{action:?}").contains(KEY),
        "the key is not in Debug"
    );

    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "saving…".to_string()
        }
    );
    assert!(setup
        .writer
        .credentials()
        .get("provider:Local Ollama")
        .unwrap()
        .is_none());
    assert!(!setup.cfg.providers[&name("Local Ollama")].has_keyring_secret);

    // Meanwhile no other edit lands.
    let before = setup.cfg.provider_base_url(&name("Local Ollama"));
    assert!(matches!(
        setup.edit("base-url", "http://elsewhere.example/v1"),
        PanelAction::None
    ));
    assert_eq!(setup.cfg.provider_base_url(&name("Local Ollama")), before);

    // The keyring answered: the row is a set key again.
    let next = setup.finish(action);
    assert!(matches!(next, PanelAction::ReloadConfig), "{next:?}");
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "••••••••  set".to_string()
        }
    );
    assert!(setup.global.providers[&name("Local Ollama")].has_keyring_secret);
}

/// While a key is written the hint row offers no `enter edit`: nothing changes
/// until the keyring answers, and the keymap says so instead of a notice after
/// the press. When the write ends the edit is back.
#[test]
fn while_a_key_saves_the_hint_row_offers_no_edit() {
    let offers_edit = |setup: &Setup| {
        setup
            .sheet
            .sheet()
            .keymap()
            .bindings()
            .iter()
            .any(|binding| binding.action == crate::keymap::Action::Edit)
    };
    let mut setup = Setup::new(config(None));
    let action = setup.type_a_key("sk-saving");
    setup.focus("base-url");
    assert!(!offers_edit(&setup), "no edit while the key saves");
    setup.finish(action);
    setup.focus("base-url");
    assert!(offers_edit(&setup), "the edit is back once it ends");
}

/// A refusal puts everything back: the key row is `not set` again, the config
/// has no mark, and the words are the ones the form always gave.
#[test]
fn a_refused_key_write_puts_everything_back() {
    let mut setup = Setup::with_store(config(None), DenyingStore(MemoryStore::new()));
    let action = setup.type_a_key("sk-refused");
    assert!(matches!(action, PanelAction::WriteKey(_)));

    let PanelAction::Message(text) = setup.finish(action) else {
        panic!("a message");
    };
    assert!(text.contains("denied access"), "{text}");
    assert!(text.ends_with("It was not saved anywhere."), "{text}");
    assert!(!text.contains("sk-refused"), "{text}");
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "not set".to_string()
        }
    );
    assert!(!setup.cfg.providers[&name("Local Ollama")].has_keyring_secret);
    assert!(!setup.global.providers[&name("Local Ollama")].has_keyring_secret);
    assert!(
        !setup.cfg.keyring_unavailable(),
        "a refusal is not an absence"
    );
    assert!(!setup.on_disk().providers[&name("Local Ollama")].has_keyring_secret);
}

/// A keyring found to be absent is remembered, as it was when the form wrote
/// on the loop.
#[test]
fn an_unavailable_keyring_is_remembered_by_the_write_that_found_it() {
    let mut setup = Setup::with_store(config(None), MemoryStore::unavailable());
    let action = setup.type_a_key("sk-nowhere");
    let PanelAction::Message(text) = setup.finish(action) else {
        panic!("a message");
    };
    assert!(text.contains("no OS keyring is available"), "{text}");
    assert!(setup.cfg.keyring_unavailable() && setup.global.keyring_unavailable());
}

/// A new provider with a typed key is not created until the keyring has the
/// key: the form stays, saying `saving…`, then the list takes over.
#[test]
fn a_new_provider_waits_for_its_key_and_then_the_list_takes_over() {
    let mut setup = empty_setup();
    setup.add();
    setup.edit("name", "Groq");
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let action = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE);
    assert!(matches!(action, PanelAction::WriteKey(_)), "{action:?}");

    assert_eq!(
        setup.sheet.sheet().title(),
        "New provider",
        "still the form"
    );
    assert!(setup.cfg.providers.is_empty(), "nothing is created yet");
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "saving…".to_string()
        }
    );
    assert!(
        matches!(setup.press(KeyCode::Enter), PanelAction::None),
        "a second create is ignored"
    );

    let next = setup.finish(action);
    assert!(matches!(
        next,
        PanelAction::ReloadConfigWithMessage(ref text) if text == "Created provider Groq."
    ));
    assert_eq!(setup.sheet.sheet().title(), "Providers");
    assert_eq!(
        setup.sheet.sheet().focused().map(|row| row.id.as_str()),
        Some("provider:Groq")
    );
    assert!(setup.on_disk().providers[&name("Groq")].has_keyring_secret);
}

/// A refused creation leaves the form open with its draft, for another try.
#[test]
fn a_refused_creation_keeps_the_form_and_its_draft() {
    let mut setup = Setup::with_store(Config::default(), DenyingStore(MemoryStore::new()));
    setup.add();
    setup.edit("name", "Groq");
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let action = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE);

    let PanelAction::Message(text) = setup.finish(action) else {
        panic!("a message");
    };
    assert!(text.ends_with("Nothing was created."), "{text}");
    assert_eq!(setup.sheet.sheet().title(), "New provider");
    assert!(setup.cfg.providers.is_empty());
    assert_eq!(
        setup.row("api-key").kind,
        RowKind::Value {
            value: None,
            unset: "••••••••  set".to_string()
        },
        "the typed key is still held, and the row no longer says saving"
    );
    assert_eq!(
        setup.row("name").kind,
        RowKind::Value {
            value: Some("Groq".to_string()),
            unset: "not set".to_string()
        }
    );
}

/// `esc` while the keyring waits leaves the form, and the write still ends
/// whole: the key and its mark, or (for a creation) the provider with them.
#[test]
fn leaving_the_form_while_a_key_is_written_does_not_undo_the_write() {
    // An existing provider.
    let mut setup = Setup::new(config(None));
    let action = setup.type_a_key("sk-left");
    setup.press(KeyCode::Esc);
    assert_eq!(setup.sheet.sheet().title(), "Providers", "left the form");
    setup.finish(action);
    assert!(setup.global.providers[&name("Local Ollama")].has_keyring_secret);
    assert!(setup.cfg.api_key(&name("Local Ollama")).is_some());
    assert!(setup
        .writer
        .credentials()
        .get("provider:Local Ollama")
        .unwrap()
        .is_some());

    // A new provider.
    let mut setup = empty_setup();
    setup.add();
    setup.edit("name", "Groq");
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    setup.edit("api-key", "sk-x");
    setup.focus("create");
    let action = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE);
    setup.press(KeyCode::Esc);
    assert_eq!(setup.sheet.sheet().title(), "Providers");
    setup.finish(action);
    assert!(setup.on_disk().providers[&name("Groq")].has_keyring_secret);
    assert!(setup
        .writer
        .credentials()
        .get("provider:Groq")
        .unwrap()
        .is_some());
    assert_eq!(setup.ids(), ["provider:Groq", "add"], "the list shows it");
}

// --- The API key variable ----------------------------------------------------

/// The row sits under the API key row, is plain text (not a secret), and
/// saving a name writes the NAME to the file (never a value) and the list's
/// provider keeps working; clearing it removes the setting again.
#[test]
fn the_api_key_variable_row_saves_a_name_and_clears_it() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    let ids: Vec<String> = setup.ids();
    let at = |id: &str| ids.iter().position(|row| row == id).unwrap();
    assert_eq!(at("api-key-env"), at("api-key") + 1, "{ids:?}");
    let row = setup.row("api-key-env");
    assert_eq!(row.label, "API key variable");
    assert!(!row.secret, "a variable name is not a secret");
    assert_eq!(
        row.kind,
        RowKind::Value {
            value: None,
            unset: "not set".to_string()
        }
    );

    let action = setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
    assert_eq!(
        setup.row("api-key-env").kind,
        RowKind::Value {
            value: Some("LULU_TEST_KEY_NEVER_SET".to_string()),
            unset: "not set".to_string()
        }
    );
    let saved = setup.on_disk();
    assert_eq!(
        saved.providers[&name("Local Ollama")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_KEY_NEVER_SET")
    );
    let text = std::fs::read_to_string(&setup.path).unwrap();
    assert!(
        text.contains("api_key_env: LULU_TEST_KEY_NEVER_SET"),
        "{text}"
    );
    assert!(
        !text.contains("sk-groq") && !text.contains("api_key:"),
        "{text}"
    );

    setup.edit("api-key-env", "");
    assert_eq!(
        setup.on_disk().providers[&name("Local Ollama")].api_key_env,
        None
    );
    assert_eq!(
        setup.row("api-key-env").kind,
        RowKind::Value {
            value: None,
            unset: "not set".to_string()
        }
    );
}

/// A name that is no environment variable name is refused where it is typed,
/// and nothing is saved.
#[test]
fn an_invalid_variable_name_is_refused_in_the_form() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    for bad in [
        "2KEY", "GROQ KEY", "KEY=1", "A-B", "$X", "PATH", "HOME", "LC_ALL",
    ] {
        let PanelAction::Message(text) = setup.edit("api-key-env", bad) else {
            panic!("a message for {bad}");
        };
        assert!(
            text.contains("letters, digits and `_`, not starting with a digit"),
            "{text}"
        );
    }
    assert_eq!(setup.on_disk().providers[&name("Groq")].api_key_env, None);
}

/// A new provider takes the variable with the rest of the form, and `Create
/// provider` writes it; a bad name from a hand-edited file shows as ignored and
/// carries no terminal control.
#[test]
fn a_new_provider_takes_the_variable_and_a_bad_stored_one_shows_as_ignored() {
    let mut setup = empty_setup();
    setup.add();
    setup.edit("name", "Fast");
    setup.edit("base-url", "http://localhost:8080/v1");
    setup.edit("api-key-env", "LULU_TEST_FAST_KEY_NEVER_SET");
    setup.focus("create");
    setup.press(KeyCode::Enter);
    assert_eq!(
        setup.on_disk().providers[&name("Fast")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_FAST_KEY_NEVER_SET")
    );

    let mut hostile = config(None);
    hostile
        .providers
        .get_mut(&name("Groq"))
        .unwrap()
        .api_key_env = Some("\u{1b}]0;PWNED\u{7}".to_string());
    let mut setup = Setup::new(hostile);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let row = setup.row("api-key-env");
    assert!(row.failed, "an invalid name is drawn as a failure");
    assert!(row.detail.contains("it is ignored"), "{}", row.detail);
    let RowKind::Value { value, .. } = &row.kind else {
        panic!("a value row");
    };
    assert!(
        value
            .as_deref()
            .is_some_and(|text| text.chars().all(|ch| !crate::sanitize::is_hostile(ch))),
        "{value:?}"
    );
}

/// The Providers list says `API key from $NAME` while a variable is the key.
#[test]
fn the_list_names_the_variable_a_key_comes_from() {
    let cfg = config(None);
    let mut summaries = provider_summaries(&cfg);
    let groq = summaries
        .iter_mut()
        .find(|summary| summary.name == name("Groq"))
        .unwrap();
    groq.key = ProviderKey::FromVariable;
    groq.key_variable = Some("GROQ_KEY".to_string());
    let rows = rows_from(summaries, &cfg);
    assert_eq!(
        rows[0].kind,
        RowKind::Link {
            value: "API key from $GROQ_KEY".to_string()
        }
    );
    assert!(!rows[0].quiet && !rows[0].failed, "a key is in use: plain");
}

/// While a set variable is the key in use, the API key row says so instead of
/// `•••• set`: `from $NAME`, or `overridden by $NAME` when a saved key sits
/// beside it. The row stays a secret field and never shows a value.
#[test]
fn the_key_row_says_when_a_variable_is_the_key_in_use() {
    let from = form::variable_key_row("GROQ_KEY", false);
    assert_eq!(
        from.kind,
        RowKind::Value {
            value: Some("from $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    assert!(from.secret);
    let over = form::variable_key_row("GROQ_KEY", true);
    assert_eq!(
        over.kind,
        RowKind::Value {
            value: Some("overridden by $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    assert!(
        over.detail.contains("a key saved here is kept")
            || over.detail.contains("A key saved here is kept")
    );
}

/// The `rows()` wiring of the API key row to a variable that IS set, through
/// the form's own environment reader (no process variable is touched): the row
/// says `from $NAME`, `overridden by $NAME` beside a held key, and plain
/// `not set` when the variable is not set.
#[test]
fn the_form_shows_a_set_variable_as_the_key_in_use() {
    let mut cfg = config(None);
    cfg.set_resolved_key(&name("Groq"), None);
    cfg.providers.get_mut(&name("Groq")).unwrap().api_key_env = Some("GROQ_KEY".to_string());
    let set = |var: &str| (var == "GROQ_KEY").then(|| "sk-from-the-variable".to_string());
    let unset = |_: &str| None;
    let key_kind = |cfg: &Config, env: agent::provider_form::EnvReader| {
        form::rows_for_in(&name("Groq"), cfg, env)
            .into_iter()
            .find(|row| row.id == "api-key")
            .unwrap()
            .kind
    };

    assert_eq!(
        key_kind(&cfg, &set),
        RowKind::Value {
            value: Some("from $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    cfg.set_resolved_key(&name("Groq"), Some("sk-groq".to_string().into()));
    assert_eq!(
        key_kind(&cfg, &set),
        RowKind::Value {
            value: Some("overridden by $GROQ_KEY".to_string()),
            unset: "not set".to_string()
        }
    );
    // The variable is not set: the held key is the one in use.
    assert_eq!(
        key_kind(&cfg, &unset),
        RowKind::Value {
            value: None,
            unset: "••••••••  set".to_string()
        }
    );
}

/// A tab where Groq exists only in the merged view (a project file defines it
/// and its address): the user's own config has no section for it, and no key
/// is held.
fn project_only_groq() -> Setup {
    let mut cfg = config(None);
    cfg.set_resolved_key(&name("Groq"), None);
    cfg.providers
        .get_mut(&name("Groq"))
        .unwrap()
        .has_keyring_secret = false;
    let mut setup = Setup::new(cfg);
    let mut global = (*setup.global).clone();
    global.providers.remove(&name("Groq"));
    setup.global = Arc::new(global);
    setup
}

/// A variable named for a provider only the PROJECT gives an address is saved
/// in the user's file and withheld in this session, as the next start will do:
/// the route test decides, the row keeps the saved name and says it is not used
/// here. A provider the user's own file has takes it at once.
#[test]
fn a_variable_for_a_project_defined_provider_is_withheld_not_dropped() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
    assert_eq!(
        setup.on_disk().providers[&name("Groq")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_KEY_NEVER_SET"),
        "saved in the user's file"
    );
    assert_eq!(
        setup
            .cfg
            .key_withheld(&name("Groq"))
            .map(|w| &w.changed[..]),
        Some(&["base_url"][..]),
        "withheld in the merged view, as the loader will at the next start"
    );
    let row = setup.row("api-key-env");
    assert_eq!(
        row.kind,
        RowKind::Value {
            value: Some("LULU_TEST_KEY_NEVER_SET".to_string()),
            unset: "not set".to_string()
        },
        "the saved name is shown"
    );
    assert!(
        row.detail.contains("Not used in this project"),
        "{}",
        row.detail
    );

    // A provider the user's own file has takes it at once.
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert_eq!(
        setup.cfg.providers[&name("Local Ollama")]
            .api_key_env
            .as_deref(),
        Some("LULU_TEST_KEY_NEVER_SET")
    );
    assert!(setup.cfg.key_withheld(&name("Local Ollama")).is_none());
}

/// Any other edit gives the user's file a section for a project-defined
/// provider (it takes the protocol along), without the address: a file having
/// a section is not the test, the route is. A variable typed after such an edit
/// is still withheld, or its value would go as the bearer token to the
/// project's address for the rest of the session.
#[test]
fn a_variable_after_another_edit_is_still_withheld_for_a_project_defined_provider() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("strict-tools");
    setup.press(KeyCode::Enter);
    assert!(
        setup.global.providers.contains_key(&name("Groq")),
        "the edit gave the user's file a section"
    );
    setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_some());
}

/// A key typed for a provider whose address only a project file gives is NOT
/// stored: the keyring would bind it to the user's own file, which has no
/// address for it, and outside this project it would go to the protocol's
/// cloud. The person is told to set the address in their own config first;
/// nothing is written and nothing is sent.
#[test]
fn a_key_typed_for_a_project_defined_provider_is_refused_until_the_address_is_set() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit_raw("api-key", "sk-typed-CANARY");
    let PanelAction::Message(text) = action else {
        panic!("a message, not a key write: {action:?}");
    };
    assert!(
        text.starts_with("Set the Base URL here first: this provider's address comes from "),
        "{text}"
    );
    assert!(
        text.contains("project config") && !text.contains("CANARY"),
        "{text}"
    );
    assert!(setup.cfg.api_key(&name("Groq")).is_none());
    // The fixture's own entry is all the keyring has: the typed key reached it not.
    assert_eq!(
        setup.stored_key("Groq").as_deref(),
        Some("sk-groq"),
        "nothing reached the keyring"
    );
    assert!(
        !setup.on_disk().providers.contains_key(&name("Groq"))
            || !setup.on_disk().providers[&name("Groq")].has_keyring_secret
    );
}

/// The same when a project overrides the address of a provider the user's own
/// file has: the form shows the project's address, the key would be for the
/// file's.
#[test]
fn a_key_typed_for_a_provider_a_project_moved_is_refused() {
    let mut setup = moved_by_project();
    setup.writer.credentials().delete("provider:Groq").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit_raw("api-key", "sk-typed") else {
        panic!("a message");
    };
    assert!(
        text.starts_with("Set the Base URL here first")
            && text.contains("/work/repo/.lulu/config.yaml"),
        "{text}"
    );
    assert!(setup
        .writer
        .credentials()
        .get("provider:Groq")
        .unwrap()
        .is_none());
}

/// The mark follows every edit, not only a key or a variable: a project-defined
/// provider's key is withheld, and the user setting the address in their own
/// config through the form (the advice of the message) frees it in this session,
/// as the next start would; editing something else leaves it withheld. The key
/// typed after the address is set is bound to it.
#[test]
fn setting_the_address_of_a_project_defined_provider_frees_its_key() {
    let mut setup = project_only_groq();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("api-key-env", "LULU_TEST_KEY_NEVER_SET");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_some());

    // Something else: still withheld.
    setup.focus("strict-tools");
    setup.press(KeyCode::Enter);
    assert!(setup.cfg.key_withheld(&name("Groq")).is_some());

    // The project's own address, set in the user's file: the key is theirs.
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_none());
    // A key typed now is saved, for the address the person sees and the file has.
    setup.edit("api-key", "sk-typed");
    assert_eq!(
        setup.recorded("Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-typed".to_string()
        )
    );
    assert!(setup.cfg.api_key(&name("Groq")).is_some());
    // An address typed afterwards is the user's own: nothing is withheld.
    setup.edit("base-url", "https://proxy.example/v1");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_none());
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://proxy.example/v1"),
        "the key moved with the address"
    );
}

/// A keyless local provider the project defines is withheld by the route test
/// like any other (any edit gives the user's file a section), but there is no
/// key to lose: the key row is not a warning.
#[test]
fn a_keyless_project_defined_provider_gets_no_key_warning() {
    let mut setup = Setup::new(config(None));
    let mut global = (*setup.global).clone();
    global.providers.remove(&name("Local Ollama"));
    setup.global = Arc::new(global);
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    setup.focus("strict-tools");
    setup.press(KeyCode::Enter);
    assert!(setup.cfg.key_withheld(&name("Local Ollama")).is_some());
    let row = setup.row("api-key");
    assert!(!row.failed, "no key to lose, no warning");
    assert!(
        !row.detail.contains("Not used in this project"),
        "{}",
        row.detail
    );
}

/// A key typed for a provider that is not withheld is plain: no notice.
#[test]
fn a_key_typed_for_a_provider_nobody_changed_says_nothing() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    let action = setup.edit("api-key", "sk-typed");
    assert!(matches!(action, PanelAction::ReloadConfig), "{action:?}");
    assert!(setup.cfg.api_key(&name("Local Ollama")).is_some());
}

/// Another process created `Y` with a key for its own address after this tab
/// loaded; this tab, stale, creates its own keyless `Y`. The file ends with
/// this tab's address and no mark: the other process's key is never fetched for
/// an address it was not given for.
#[test]
fn a_keyless_create_does_not_take_the_mark_another_process_saved() {
    let mut setup = empty_setup();
    let mut other = Config::default();
    other.add_provider(
        name("Y"),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://localhost:3/v1".to_string()),
            ..Default::default()
        },
    );
    other.apply_key_change(&name("Y"), Some("sk-other".to_string().into()));
    agent::config::save_config_to_path(&setup.path, &other).expect("the other process saves");

    assert!(matches!(
        setup.create("Y", "http://localhost:2/v1", None),
        PanelAction::ReloadConfigWithMessage(_)
    ));
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Y")).as_deref(),
        Some("http://localhost:2/v1")
    );
    assert!(!saved.providers[&name("Y")].has_keyring_secret);
}

/// The person edits the address or the protocol of a provider that has a key:
/// this tab chose where it points, so the mark stays with its key (the file
/// still holds the old address when the save is made).
#[test]
fn editing_the_address_or_protocol_of_a_provider_with_a_key_keeps_its_mark() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit("base-url", "https://proxy.example/v1"),
        PanelAction::ReloadConfig
    ));
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );
    assert!(saved.providers[&name("Groq")].has_keyring_secret);

    // A fresh tab, so the address edit above has claimed nothing here.
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.pick("protocol", "protocol:anthropic-compatible");
    let saved = setup.on_disk();
    assert_eq!(
        saved.protocol_of(&name("Groq")),
        Some(agent::BackendProtocol::Anthropic)
    );
    assert!(saved.providers[&name("Groq")].has_keyring_secret);
}

/// Choosing an engine fills an empty address with its usual one: that is the
/// person pointing the provider somewhere, and its key's mark stays.
#[test]
fn choosing_an_engine_that_fills_the_address_keeps_the_mark() {
    let mut cfg = config(None);
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url = None;
    let mut setup = Setup::new(cfg);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.pick("engine", "engine:ollama");
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Groq")).as_deref(),
        Some("http://localhost:11434/v1")
    );
    assert!(saved.providers[&name("Groq")].has_keyring_secret);
}

/// Another process re-pointed Groq to a proxy and entered the proxy's key;
/// this tab, stale, confirms the address row unchanged (the editor opens
/// filled). The file ends at this tab's address with no mark: the proxy's key
/// is never fetched for Groq's own server.
#[test]
fn confirming_the_address_unchanged_does_not_take_the_key_another_process_entered() {
    let mut setup = Setup::new(config(None));
    let mut other = config(None);
    other.claim_key_mark(&name("Groq"));
    other.provider_mut(&name("Groq")).base_url = Some("https://proxy.example/v1".to_string());
    other.apply_key_change(&name("Groq"), Some("sk-proxy".to_string().into()));
    agent::config::save_config_to_path(&setup.path, &other).expect("the other process saves");

    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    let saved = setup.on_disk();
    assert_eq!(
        saved.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert!(!saved.providers[&name("Groq")].has_keyring_secret);
}

// --- Round-2 review of the rename (#260) ----------------------------------------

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
    Arc::make_mut(&mut setup.cfg).model_in_project_config = true;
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

// --- A key is bound to the address it was entered for (#281) -----------------

/// A keyring that answers reads and deletes and refuses every write.
struct NoWrites(Arc<dyn CredentialStore>);

impl CredentialStore for NoWrites {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<agent::credentials::SecretString>, CredentialError> {
        self.0.get(account)
    }
    fn set(
        &self,
        _account: &str,
        _secret: &agent::credentials::SecretString,
    ) -> Result<(), CredentialError> {
        Err(CredentialError::Denied("no".to_string()))
    }
    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.0.delete(account)
    }
    fn is_available(&self) -> bool {
        true
    }
}

impl Setup {
    /// The address and key the entry of `who` records.
    fn recorded(&self, who: &str) -> (Option<String>, String, String) {
        let bound =
            agent::credentials::read_provider_key(self.writer.credentials().as_ref(), &name(who))
                .expect("the keyring answers")
                .expect("an entry")
                .expect("in the format lulu writes");
        (
            bound.address().base_url.clone(),
            bound.address().protocol.clone(),
            agent::credentials::ExposeSecret::expose_secret(bound.key()).to_string(),
        )
    }

    /// What a start would hold for `who` from the file and the keyring now.
    fn hydrated(&self, who: &str) -> (Option<String>, Vec<name_refusal::Pair>) {
        let mut cfg = self.on_disk();
        let outcome =
            agent::credentials::hydrate_keys(&mut cfg, self.writer.credentials().as_ref());
        (
            cfg.resolved_keys
                .get(&name(who))
                .map(|key| agent::credentials::ExposeSecret::expose_secret(key).to_string()),
            outcome.refused,
        )
    }

    /// Enter on the open field editor, as the run loop gets it.
    fn edit_raw(&mut self, row: &str, text: &str) -> PanelAction {
        self.focus(row);
        self.press(KeyCode::Enter);
        self.press_with(KeyCode::Char('u'), KeyModifiers::CONTROL);
        for ch in text.chars() {
            self.press(KeyCode::Char(ch));
        }
        self.press_raw(KeyCode::Enter, KeyModifiers::NONE)
    }
}

mod name_refusal {
    pub(super) type Pair = (agent::ProviderName, agent::credentials::KeyRefusal);
}

/// The form's key write records the address the provider has: the key typed for
/// Local Ollama is bound to its `base_url` and protocol.
#[test]
fn a_key_typed_in_the_form_is_stored_with_its_address() {
    let mut setup = Setup::new(config(None));
    let PanelAction::WriteKey(job) = setup.type_a_key("sk-ollama") else {
        panic!("a key write");
    };
    let store = Arc::clone(setup.writer.credentials());
    job.run_to_end(
        store.as_ref(),
        &mut setup.cfg,
        &mut setup.global,
        &setup.writer,
    );
    assert_eq!(
        setup.recorded("Local Ollama"),
        (
            Some("http://localhost:11434/v1".to_string()),
            "openai".to_string(),
            "sk-ollama".to_string()
        )
    );
    assert_eq!(
        setup.hydrated("Local Ollama").0.as_deref(),
        Some("sk-ollama")
    );
}

/// Changing the base URL of a provider with a saved key moves the key with it:
/// the entry is rewritten for the new address and the key is used there.
#[test]
fn re_pointing_a_provider_moves_its_saved_key_to_the_new_address() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let action = setup.edit_raw("base-url", "https://proxy.example/v1");
    let PanelAction::WriteKey(job) = action else {
        panic!("a key write, not a bare edit: {action:?}");
    };
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "nothing changes until the keyring has moved the key"
    );
    let store = Arc::clone(setup.writer.credentials());
    let (settled, next) = job.run_to_end(
        store.as_ref(),
        &mut setup.cfg,
        &mut setup.global,
        &setup.writer,
    );
    assert!(settled.saved && !settled.created);
    assert!(matches!(next.into_action(), PanelAction::ReloadConfig));
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://proxy.example/v1")
    );
    assert_eq!(
        setup.on_disk().provider_base_url(&name("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
    assert!(setup.cfg.api_key(&name("Groq")).is_some());
}

/// The protocol is half of the address: switching it moves the key's protocol.
#[test]
fn re_pointing_the_protocol_moves_the_saved_key_too() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.pick("protocol", "protocol:anthropic-compatible");
    assert_eq!(setup.recorded("Groq").1, "anthropic");
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
}

/// A provider with no saved key is re-pointed at once, as any setting: no key
/// write, nothing to move.
#[test]
fn re_pointing_a_provider_without_a_saved_key_is_a_plain_edit() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Local Ollama");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit_raw("base-url", "http://localhost:9999/v1"),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        setup
            .cfg
            .provider_base_url(&name("Local Ollama"))
            .as_deref(),
        Some("http://localhost:9999/v1")
    );
}

/// A spelling of the same address is no re-pointing: the key stays as it is.
#[test]
fn restating_the_address_moves_nothing() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(matches!(
        setup.edit_raw("base-url", "https://API.groq.com/openai/v1/"),
        PanelAction::ReloadConfig
    ));
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "the entry was not touched"
    );
}

/// A keyring that refuses the move changes nothing, and says why: the provider
/// keeps its address and its key keeps working there.
#[test]
fn a_keyring_that_refuses_the_move_leaves_the_provider_as_it_was() {
    let mut setup = Setup::new(config(None));
    let inner = Arc::clone(setup.writer.credentials());
    setup.writer.set_credentials(Arc::new(NoWrites(inner)));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("base-url", "https://proxy.example/v1") else {
        panic!("a message");
    };
    assert!(
        text.contains("Could not move the saved key of Groq")
            && text.contains("Nothing was changed"),
        "{text}"
    );
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert_eq!(
        setup.on_disk().provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
}

/// A file that cannot be written after the key moved puts the old address back
/// in the entry: the file and the entry still agree.
#[test]
fn a_re_pointing_whose_save_fails_puts_the_old_address_back() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    let PanelAction::Message(text) = setup.edit("base-url", "https://proxy.example/v1") else {
        panic!("a message");
    };
    assert!(text.contains("It was not made"), "{text}");
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "the entry is back at the address the file has"
    );
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
}

/// An entry entered for another address is not this change's to move: it stays
/// as it is, and a start still refuses it.
#[test]
fn a_re_pointing_does_not_launder_a_key_entered_for_another_address() {
    let mut setup = Setup::new(config(None));
    let mut elsewhere = config(None);
    elsewhere.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://other.example/v1".to_string());
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &elsewhere,
        &name("Groq"),
        "sk-elsewhere".to_string().into(),
    )
    .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("base-url", "https://proxy.example/v1");
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://other.example/v1")
    );
    let (held, refused) = setup.hydrated("Groq");
    assert_eq!(held, None);
    assert_eq!(
        refused,
        [(name("Groq"), agent::credentials::KeyRefusal::OtherAddress)]
    );
}

/// With the keyring known to be unreachable the edit is made and the message
/// says the saved key stays recorded for the old address.
#[test]
fn re_pointing_with_an_unreachable_keyring_says_the_key_stays_behind() {
    let mut cfg = config(None);
    cfg.set_keyring_unavailable(true);
    let mut setup = Setup::new(cfg);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::ReloadConfigWithMessage(text) =
        setup.edit_raw("base-url", "https://proxy.example/v1")
    else {
        panic!("a message with the reload");
    };
    assert!(text.contains("enter it again"), "{text}");
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://proxy.example/v1")
    );
}

/// Renaming copies the entry as it is, address and all.
#[test]
fn a_rename_copies_the_address_with_the_key() {
    let mut setup = Setup::new(config(None));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("name", "Fast Groq");
    assert_eq!(
        setup.recorded("Fast Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-groq".to_string()
        )
    );
    assert_eq!(setup.hydrated("Fast Groq").0.as_deref(), Some("sk-groq"));
}

/// The move never makes a key match an address it was not entered for: an entry
/// bound elsewhere is still refused under the new name.
#[test]
fn a_rename_does_not_launder_a_key_entered_for_another_address() {
    let mut setup = Setup::new(config(None));
    let mut elsewhere = config(None);
    elsewhere.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://other.example/v1".to_string());
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &elsewhere,
        &name("Groq"),
        "sk-elsewhere".to_string().into(),
    )
    .unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("name", "Fast Groq");
    let (held, refused) = setup.hydrated("Fast Groq");
    assert_eq!(held, None);
    assert_eq!(
        refused,
        [(
            name("Fast Groq"),
            agent::credentials::KeyRefusal::OtherAddress
        )]
    );
}

/// A key this process holds that the keyring does not give (a locked keyring at
/// boot) is bound to the provider's address when a rename has to copy it.
#[test]
fn a_rename_binds_the_sessions_copy_to_the_providers_address() {
    let mut setup = Setup::new(config(None));
    setup.writer.credentials().delete("provider:Groq").unwrap();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("name", "Fast Groq");
    assert_eq!(
        setup.recorded("Fast Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-groq".to_string()
        )
    );
}

// --- A project moved the address of a provider with a saved key -------------

/// A tab where the user's own file has Groq at its address with a bound key in
/// the keyring, and a project file moved the address: the merged view comes
/// from `hydrate_pair`, as at boot, so it holds the key withheld.
fn moved_by_project() -> Setup {
    let mut setup = Setup::new(config(None));
    let mut global = config(None);
    global.set_resolved_key(&name("Groq"), None);
    let mut merged = global.clone();
    let section = merged.providers.get_mut(&name("Groq")).unwrap();
    section.base_url = Some("https://project.example/v1".to_string());
    section.key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["base_url"],
        had_key: false,
    });
    let outcome = agent::credentials::hydrate_pair(
        &mut merged,
        &mut global,
        setup.writer.credentials().as_ref(),
    );
    assert!(outcome.is_complete(), "{outcome:?}");
    setup.cfg = Arc::new(merged);
    setup.global = Arc::new(global);
    setup
}

/// The merged view holds the key a project withheld: nothing is sent, and the
/// form warns that the key is not used here.
#[test]
fn a_key_a_project_withheld_is_held_and_the_form_warns() {
    let mut setup = moved_by_project();
    assert!(
        setup.cfg.api_key(&name("Groq")).is_none(),
        "nothing is sent"
    );
    assert!(setup.cfg.resolved_keys.contains_key(&name("Groq")));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let row = setup.row("api-key");
    assert!(row.failed, "the key row is a warning");
    assert!(
        row.detail.contains("Not used in this project"),
        "{}",
        row.detail
    );
}

/// A deletion whose file cannot be written puts the key back in the keyring,
/// though a project moved the provider's address.
#[test]
fn a_failed_delete_keeps_the_key_though_a_project_moved_the_address() {
    let mut setup = moved_by_project();
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(setup.stored_key("Groq").as_deref(), Some("sk-groq"));
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "bound to the user's own address"
    );
}

/// The advice of the withheld notice, setting the address in the user's own
/// config, frees the key fetched at start in this session.
#[test]
fn setting_the_address_frees_a_key_fetched_at_start() {
    let mut setup = moved_by_project();
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.edit("base-url", "https://api.groq.com/openai/v1");
    assert!(setup.cfg.key_withheld(&name("Groq")).is_none());
    assert_eq!(
        agent::credentials::ExposeSecret::expose_secret(&setup.cfg.api_key(&name("Groq")).unwrap()),
        "sk-groq"
    );
}

/// An engine pick that fills the empty base URL of a provider with a saved key
/// is a re-pointing too: the key's entry moves to the engine's usual address,
/// and the key is used there.
#[test]
fn an_engine_pick_that_fills_the_address_moves_the_saved_key() {
    let mut cfg = config(None);
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url = None;
    let mut setup = Setup::new(cfg);
    assert_eq!(setup.recorded("Groq").0, None, "entered for the cloud");
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("engine");
    setup.press(KeyCode::Enter);
    setup.focus("engine:ollama");
    let PanelAction::WriteKey(job) = setup.press_raw(KeyCode::Enter, KeyModifiers::NONE) else {
        panic!("a key write");
    };
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")),
        None,
        "nothing changes until the keyring has moved the key"
    );
    let store = Arc::clone(setup.writer.credentials());
    job.run_to_end(
        store.as_ref(),
        &mut setup.cfg,
        &mut setup.global,
        &setup.writer,
    );
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("http://localhost:11434/v1")
    );
    assert_eq!(
        setup.hydrated("Groq"),
        (Some("sk-groq".to_string()), vec![])
    );
}

/// A re-pointing whose save does not finish in time may still land: the entry
/// is not moved back, and the person is told it may or may not have been made.
#[test]
fn a_re_pointing_whose_save_times_out_takes_nothing_back() {
    let mut setup = Setup::new(config(None));
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(Arc::clone(&store));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.edit("base-url", "https://proxy.example/v1") else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("may or may not have been made"), "{text}");
    assert_eq!(
        setup.recorded("Groq").0.as_deref(),
        Some("https://proxy.example/v1"),
        "the entry is where the save may put the file"
    );
    assert_eq!(
        setup.cfg.provider_base_url(&name("Groq")).as_deref(),
        Some("https://api.groq.com/openai/v1"),
        "the documents did not move"
    );
}

/// A key the keyring refused shows `not set` with the reason on the row: the
/// start's notice scrolls away, the row stays.
#[test]
fn the_key_row_says_why_a_saved_key_is_not_used() {
    use agent::credentials::KeyRefusal;
    for (refusal, words) in [
        (KeyRefusal::OtherAddress, "entered for another address"),
        (KeyRefusal::Unreadable, "could not be read"),
        (KeyRefusal::NewerLulu, "written by a newer lulu"),
    ] {
        let mut cfg = config(None);
        cfg.set_resolved_key(&name("Groq"), None);
        cfg.refused_keys.insert(name("Groq"), refusal);
        let mut setup = Setup::new(cfg);
        setup.focus("provider:Groq");
        setup.press(KeyCode::Enter);
        let row = setup.row("api-key");
        assert!(row.failed && row.detail.contains(words), "{}", row.detail);
    }
    // A key that is in use needs no such word.
    let mut cfg = config(None);
    cfg.refused_keys
        .insert(name("Groq"), KeyRefusal::OtherAddress);
    let mut setup = Setup::new(cfg);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    assert!(!setup.row("api-key").detail.contains("another address"));
}

/// The restore reads the user's own document: the key entered for the address
/// the entry records is the one it holds, whether or not the merged view holds a
/// withheld one.
#[test]
fn a_failed_delete_restores_the_user_documents_key_with_its_binding() {
    let mut setup = moved_by_project();
    let mut merged = (*setup.cfg).clone();
    merged.set_resolved_key(&name("Groq"), None);
    setup.cfg = Arc::new(merged);
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(
        setup.recorded("Groq"),
        (
            Some("https://api.groq.com/openai/v1".to_string()),
            "openai".to_string(),
            "sk-groq".to_string()
        )
    );
}

/// A key the session does not hold (the keyring refused it as bound to another
/// address) is still in the keyring after a deletion that cannot be saved: the
/// entry is put back exactly as it was.
#[test]
fn a_failed_delete_puts_back_an_entry_the_session_does_not_hold() {
    let mut setup = Setup::new(config(None));
    let mut elsewhere = config(None);
    elsewhere.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://other.example/v1".to_string());
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &elsewhere,
        &name("Groq"),
        "sk-elsewhere".to_string().into(),
    )
    .unwrap();
    for config in [&mut setup.cfg, &mut setup.global] {
        Arc::make_mut(config).set_resolved_key(&name("Groq"), None);
    }
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(
        setup.recorded("Groq"),
        (
            Some("https://other.example/v1".to_string()),
            "openai".to_string(),
            "sk-elsewhere".to_string()
        ),
        "as it was"
    );
}

/// Another process entered a newer key since this one started: a deletion that
/// cannot be saved puts that entry back, not the session's older key.
#[test]
fn a_failed_delete_does_not_overwrite_a_newer_key_with_the_sessions() {
    let mut setup = Setup::new(config(None));
    agent::credentials::store_provider_key(
        setup.writer.credentials().as_ref(),
        &config(None),
        &name("Groq"),
        "sk-newer".to_string().into(),
    )
    .unwrap();
    std::fs::write(&setup.path, "providers: [not: valid").unwrap();
    setup.focus("provider:Groq");
    setup.press_with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("It was not deleted."), "{text}");
    assert_eq!(setup.stored_key("Groq").as_deref(), Some("sk-newer"));
}

/// What the copy of a rename was made for must still be true when the config is
/// written: with the old provider gone, or the new name taken, between the two,
/// nothing is saved as renamed (the file would have neither name), the copy is
/// taken out again, and the words say so.
#[test]
fn a_rename_whose_providers_changed_meanwhile_is_refused_and_the_copy_taken_out() {
    type Change = fn(&mut Arc<Config>);
    let gone: Change = |doc| {
        Arc::make_mut(doc).remove_provider(&name("Groq"));
    };
    let taken: Change = |doc| {
        Arc::make_mut(doc).add_provider(
            name("Fast Groq"),
            agent::config::schema::ProviderConfig::default(),
        );
    };
    for change in [gone, taken] {
        let mut setup = Setup::new(config(None));
        let store = Arc::clone(setup.writer.credentials());
        let job = KeyJob::rename(name("Groq"), name("Fast Groq"), None);
        let copied = job.write().run(store.as_ref());
        assert!(store.get("provider:Fast Groq").unwrap().is_some());
        // Another change lands between the copy and the commit.
        change(&mut setup.cfg);
        change(&mut setup.global);

        let finished = job.finish(copied, &mut setup.cfg, &mut setup.global, &setup.writer);
        let Next::Step(undo) = finished.next else {
            panic!("the copy is taken out again: {:?}", finished.next);
        };
        let taken_out = undo.write().run(store.as_ref());
        let done = undo.finish(taken_out, &mut setup.cfg, &mut setup.global, &setup.writer);
        assert!(
            matches!(&done.next, Next::Refused(words) if words.contains("changed meanwhile")
                && words.ends_with("It was not renamed.")),
            "{:?}",
            done.next
        );
        assert!(store.get("provider:Fast Groq").unwrap().is_none());
        assert_eq!(setup.stored_key("Groq").as_deref(), Some("sk-groq"));
        assert!(setup.on_disk().providers.contains_key(&name("Groq")));
        assert!(!setup.on_disk().providers.contains_key(&name("Fast Groq")));
    }
}

/// A save that does not finish in time may still land: the deletion says the
/// outcome is unknown and does not put the key back (a deletion that landed
/// would leave it behind for a provider that is gone).
#[test]
fn a_deletion_whose_save_times_out_does_not_put_the_key_back() {
    let mut setup = Setup::new(config(None));
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(Arc::clone(&store));
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("delete");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("may or may not have been deleted"), "{text}");
    assert!(!text.contains("It was not deleted"), "{text}");
    assert!(
        store.get("provider:Groq").unwrap().is_none(),
        "not put back"
    );
    assert!(
        setup.cfg.providers.contains_key(&name("Groq")),
        "the documents are as they were"
    );
}

/// A deletion whose save times out, with the keyring unreachable for the
/// removal, does not claim the key is gone: it may remain there.
#[test]
fn a_timed_out_deletion_with_no_keyring_says_the_key_may_remain() {
    let mut setup = Setup::with_store(config(None), MemoryStore::unavailable());
    let store = Arc::clone(setup.writer.credentials());
    setup.writer = ConfigWriter::stalled();
    setup.writer.set_credentials(store);
    setup.focus("provider:Groq");
    setup.press(KeyCode::Enter);
    setup.focus("delete");
    setup.press(KeyCode::Enter);
    let PanelAction::Message(text) = setup.press(KeyCode::Enter) else {
        panic!("a message");
    };
    assert!(text.contains("did not finish"), "{text}");
    assert!(text.contains("its key may remain there"), "{text}");
    assert!(!text.contains("is gone"), "{text}");
}

mod create;
mod list;
mod rename;
