//! The key write against stores that wait, refuse or panic (§9.12): the run
//! loop keeps drawing and answering keys while the keyring waits, and the
//! result lands once, whatever became of the form or the wait meanwhile.
//!
//! The tests run on a one-thread runtime, so a write made on the loop itself
//! could never be released: it would sit in the store until the store's own
//! deadline and fail the test.

use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agent::credentials::{
    CredentialError, CredentialStore, ExposeSecret, MemoryStore, SecretString,
};
use agent::AgentOp;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::*;
use crate::config_writer::ConfigWriter;
use crate::events::key_action::dispatch_panel_action;
use crate::events::keys::{handle_key, KeyAction};
use crate::events::pending_reply::handle_pending_reply;
use crate::panels::{ActivePanel, PanelAction, ProvidersSheet};
use crate::runtime::terminal::Frame;
use crate::turn::TurnBlock;

const KEY: &str = "sk-waiting-CANARY-0123456789";
const PROVIDER: &str = "Local Ollama";
/// Longer than any loaded run needs, short enough to end a test that hangs.
const WAIT: Duration = Duration::from_secs(10);

/// A keyring whose `set` waits to be released, saying when it was reached.
struct BlockingStore {
    inner: MemoryStore,
    entered: Mutex<std_mpsc::Sender<()>>,
    release: Mutex<std_mpsc::Receiver<()>>,
}

/// The test's end of a [`BlockingStore`].
struct Gate {
    entered: std_mpsc::Receiver<()>,
    release: std_mpsc::Sender<()>,
}

impl BlockingStore {
    fn new() -> (Self, Gate) {
        let (entered_tx, entered) = std_mpsc::channel();
        let (release, release_rx) = std_mpsc::channel();
        let store = Self {
            inner: MemoryStore::new(),
            entered: Mutex::new(entered_tx),
            release: Mutex::new(release_rx),
        };
        (store, Gate { entered, release })
    }
}

impl Gate {
    /// Wait until the store's `set` has been called.
    fn reached(&self) {
        self.entered
            .recv_timeout(WAIT)
            .expect("the write reached the keyring");
    }

    fn release(&self) {
        self.release.send(()).expect("the store waits");
    }
}

impl CredentialStore for BlockingStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        let _ = self
            .entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
        let released = self
            .release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv_timeout(WAIT);
        match released {
            Ok(()) => self.inner.set(account, secret),
            Err(_) => Err(CredentialError::Backend(
                "the test never released the keyring".to_string(),
            )),
        }
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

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

    #[allow(
        clippy::panic,
        reason = "a backend that panics is what this store is for"
    )]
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

impl Fixture {
    fn new(store: impl CredentialStore + 'static) -> Self {
        let mut cfg = agent::Config::default();
        cfg.providers.insert(
            name(PROVIDER),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                base_url: Some("http://localhost:11434/v1".to_string()),
                ..Default::default()
            },
        );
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
        handle_key(&mut self.app, KeyEvent::from(code))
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
            &self.op_tx,
            &local_tx,
            &self.pending_tx,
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
        handle_pending_reply(&mut self.app, event, &self.op_tx, &self.pending_tx).await;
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
        fixture.app.conversation.pending_blocks.as_slice(),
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
