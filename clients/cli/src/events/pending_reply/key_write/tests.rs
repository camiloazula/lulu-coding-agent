//! The key write against stores that wait, refuse or panic (§9.12): the run
//! loop keeps drawing and answering keys while the keyring waits, and the
//! result lands once, whatever became of the form or the wait meanwhile.
//!
//! The tests run on a one-thread runtime, so a write made on the loop itself
//! could never be released: it would sit in the store until the store's own
//! deadline and fail the test.

use crate::events::senders::LoopSenders;
use std::sync::Arc;

use agent::credentials::{
    CredentialError, CredentialStore, ExposeSecret, MemoryStore, SecretString,
};
use agent::AgentOp;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::*;
use crate::events::key_action::dispatch_panel_action;
use crate::events::key_events::{press_key, KeyAction};
use crate::events::pending_reply::off_loop::tests::{BlockingStore, Waits, WAIT};
use crate::events::pending_reply::settle_pending_reply;
use crate::panels::{ActivePanel, PanelAction, ProvidersSheet};
use crate::runtime::terminal::Frame;
use crate::turn::TurnBlock;
use agent::config_writer::ConfigWriter;
use tokio::sync::mpsc;

const KEY: &str = "sk-waiting-CANARY-0123456789";
const PROVIDER: &str = "Local Ollama";

/// A keyring that says no.
struct DenyingStore;

impl CredentialStore for DenyingStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        Ok(None)
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        Err(CredentialError::Denied("the person said no".to_string()))
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Ok(())
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A keyring whose backend panics.
struct PanickingStore;

impl CredentialStore for PanickingStore {
    fn get(&self, _account: &str) -> Result<Option<SecretString>, CredentialError> {
        Ok(None)
    }

    fn set(&self, _account: &str, _secret: &SecretString) -> Result<(), CredentialError> {
        panic!("the backend blew up");
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Ok(())
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// An app on the Providers tab over a config with one keyless provider, a
/// writer aimed at a throwaway file and `store` as its keyring, and the
/// channels the run loop owns.
struct Fixture {
    app: App,
    store: Arc<dyn CredentialStore>,
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
    op_tx: mpsc::Sender<AgentOp>,
    op_rx: mpsc::Receiver<AgentOp>,
    pending_tx: PendingReplySender,
    pending_rx: mpsc::UnboundedReceiver<PendingReplyEvent>,
}

fn name(value: &str) -> agent::ProviderName {
    agent::ProviderName::new(value).unwrap()
}

/// Groq, with a saved key, and the keyless provider.
fn keyed_config() -> agent::Config {
    let mut cfg = keyless_config();
    cfg.providers.insert(
        name("Groq"),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".to_string()),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&name("Groq"), Some(SecretString::from(KEY.to_string())));
    cfg
}

/// Put Groq's key in `store` as an entry bound to the address its section has.
fn seed_the_key(store: &dyn CredentialStore) {
    agent::credentials::store_provider_key(
        store,
        &keyed_config(),
        &name("Groq"),
        SecretString::from(KEY.to_string()),
    )
    .expect("the fixture's key is stored");
}

fn keyless_config() -> agent::Config {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        name(PROVIDER),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("http://localhost:11434/v1".to_string()),
            ..Default::default()
        },
    );
    cfg
}

impl Fixture {
    fn new(store: impl CredentialStore + 'static) -> Self {
        Self::over(keyless_config(), store)
    }

    /// Groq's key is in the keyring (see [`seed_the_key`]) and its section says
    /// so.
    fn keyed(store: impl CredentialStore + 'static) -> Self {
        seed_the_key(&store);
        Self::over(keyed_config(), store)
    }

    fn over(cfg: agent::Config, store: impl CredentialStore + 'static) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        agent::config::save_config_to_path(&path, &cfg).expect("the fixture config saves");
        let store: Arc<dyn CredentialStore> = Arc::new(store);
        let mut writer = ConfigWriter::new(path.clone());
        writer.set_credentials(Arc::clone(&store));
        let cfg = Arc::new(cfg);
        let mut app = App::new(None, Arc::clone(&cfg), cfg, None, Vec::new());
        app.settings.config_writer = writer;
        let (op_tx, op_rx) = mpsc::channel(8);
        let (pending_tx, pending_rx) = mpsc::unbounded_channel();
        Self {
            app,
            store,
            path,
            _dir: dir,
            op_tx,
            op_rx,
            pending_tx,
            pending_rx,
        }
    }

    fn press(&mut self, code: KeyCode) -> KeyAction {
        press_key(&mut self.app, KeyEvent::from(code))
    }

    fn focus(&mut self, row: &str) {
        self.app.panel.sheet_mut().expect("a sheet").set_focus(row);
    }

    /// Type `text` into the field `row` of the open form and save it.
    fn fill(&mut self, row: &str, text: &str) -> KeyAction {
        self.focus(row);
        self.press(KeyCode::Enter);
        for ch in text.chars() {
            self.press(KeyCode::Char(ch));
        }
        self.press(KeyCode::Enter)
    }

    /// Open the form of the provider and type its key.
    fn type_the_key(&mut self) -> PanelAction {
        self.app.panel = ActivePanel::settings(ProvidersSheet::new(&self.app.settings.config));
        self.focus(&format!("provider:{PROVIDER}"));
        self.press(KeyCode::Enter);
        match self.fill("api-key", KEY) {
            KeyAction::Panel(action @ PanelAction::WriteKey(_)) => action,
            other => panic!("a key write, got {other:?}"),
        }
    }

    /// `Add provider` with a name, a base URL and a key; `Create provider`.
    fn create_with_a_key(&mut self) -> PanelAction {
        self.app.panel = ActivePanel::settings(ProvidersSheet::new(&self.app.settings.config));
        self.focus("add");
        self.press(KeyCode::Enter);
        self.fill("name", "Groq");
        self.fill("base-url", "https://api.groq.com/openai/v1");
        self.fill("api-key", KEY);
        self.focus("create");
        match self.press(KeyCode::Enter) {
            KeyAction::Panel(action @ PanelAction::WriteKey(_)) => action,
            other => panic!("a key write, got {other:?}"),
        }
    }

    async fn dispatch(&mut self, action: PanelAction) {
        let (local_tx, _local_rx) = mpsc::unbounded_channel();
        dispatch_panel_action(
            &mut self.app,
            &LoopSenders::for_test(&self.op_tx, &self.pending_tx).with_local(&local_tx),
            action,
        )
        .await;
    }

    /// The next result the run loop would get, delivered to its handler.
    async fn deliver(&mut self) {
        let event = tokio::time::timeout(WAIT, self.pending_rx.recv())
            .await
            .expect("a result arrives")
            .expect("the channel is open");
        settle_pending_reply(
            &mut self.app,
            event,
            &LoopSenders::for_test(&self.op_tx, &self.pending_tx),
        )
        .await;
    }

    /// The screen as the run loop would draw it now.
    fn screen(&mut self) -> String {
        self.app.refresh_panel();
        let area = Rect::new(0, 0, 100, 30);
        let mut buffer = Buffer::empty(area);
        let mut frame = Frame::for_test(&mut buffer);
        self.app.panel.render(&mut frame, area, true);
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn the_key_is_in_the_keyring(&self, account: &str) -> bool {
        self.store
            .get(account)
            .ok()
            .flatten()
            .is_some_and(|stored| {
                agent::credentials::BoundKey::decode(&stored)
                    .is_ok_and(|bound| bound.key().expose_secret() == KEY)
            })
    }

    /// The errors the transcript has, in order.
    fn errors(&self) -> Vec<String> {
        self.app
            .conversation
            .transcript
            .pending_blocks
            .iter()
            .filter_map(|block| match block {
                TurnBlock::Error { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// The agent reload, when one was sent.
    fn reloaded(&mut self) -> Option<agent::Config> {
        match self.op_rx.try_recv() {
            Ok(AgentOp::ReloadConfig { cfg, .. }) => Some(cfg),
            _ => None,
        }
    }

    fn ollama_is_marked(&self) -> bool {
        self.app.settings.global_config.providers[&name(PROVIDER)].has_keyring_secret
    }
}

// ─── Rename and delete: the same wait, the same order ─────────────────────

/// A keyring that refuses to remove an entry.
struct DeleteDenied(MemoryStore);

impl CredentialStore for DeleteDenied {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.0.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.0.set(account, secret)
    }

    fn delete(&self, _account: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Denied("the person said no".to_string()))
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// The corrupt file the writer refuses to merge over: every save fails.
fn break_the_file(fixture: &Fixture) {
    std::fs::write(&fixture.path, "providers: [not: valid").unwrap();
}

impl Fixture {
    /// The Providers tab on Groq's form.
    fn open_groq(&mut self) {
        self.app.panel = ActivePanel::settings(ProvidersSheet::new(&self.app.settings.config));
        self.focus("provider:Groq");
        self.press(KeyCode::Enter);
    }

    /// Groq's form: rename it to `to`.
    fn rename_groq(&mut self, to: &str) -> PanelAction {
        self.open_groq();
        self.focus("name");
        self.press(KeyCode::Enter);
        let clear = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        press_key(&mut self.app, clear);
        for ch in to.chars() {
            self.press(KeyCode::Char(ch));
        }
        match self.press(KeyCode::Enter) {
            KeyAction::Panel(action @ PanelAction::WriteKey(_)) => action,
            other => panic!("a key write, got {other:?}"),
        }
    }

    /// Groq's form: delete it, asked and confirmed.
    fn delete_groq(&mut self) -> PanelAction {
        self.open_groq();
        self.focus("delete");
        self.press(KeyCode::Enter);
        match self.press(KeyCode::Enter) {
            KeyAction::Panel(action @ PanelAction::WriteKey(_)) => action,
            other => panic!("a key write, got {other:?}"),
        }
    }

    /// The agent reload, when one was sent, with the renames it carries.
    fn reload_with_renames(&mut self) -> Option<Vec<(agent::ProviderName, agent::ProviderName)>> {
        match self.op_rx.try_recv() {
            Ok(AgentOp::ReloadConfig { renames, .. }) => Some(renames),
            _ => None,
        }
    }

    fn entry(&self, account: &str) -> Option<SecretString> {
        self.store.get(account).expect("the store answers")
    }

    fn configured(&self, provider: &str) -> bool {
        self.app
            .settings
            .config
            .providers
            .contains_key(&name(provider))
    }

    fn on_disk(&self) -> agent::Config {
        self.app.settings.config_writer.flush().expect("flushes");
        agent::config::read_config_file(&self.path).expect("the file reads")
    }
}

mod closing;
mod deletions;
mod renames;
mod waits;
