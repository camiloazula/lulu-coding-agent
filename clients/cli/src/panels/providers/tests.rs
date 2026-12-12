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

mod create;
mod delete;
mod key_saving;
mod key_variable;
mod keyring_faults;
mod list;
mod project_defined;
mod rename;
mod repointing;
