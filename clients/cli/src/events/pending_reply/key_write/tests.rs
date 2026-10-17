//! The key write against stores that wait, refuse or panic (§9.12): the run
//! loop keeps drawing and answering keys while the keyring waits, and the
//! result lands once, whatever became of the form or the wait meanwhile.
//!
//! The tests run on a one-thread runtime, so a write made on the loop itself
//! could never be released: it would sit in the store until the store's own
//! deadline and fail the test.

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
use crate::events::keys::{handle_key, KeyAction};
use crate::events::pending_reply::handle_pending_reply;
use crate::events::pending_reply::off_loop::tests::{BlockingStore, Waits, WAIT};
use crate::panels::{ActivePanel, PanelAction, ProvidersSheet};
use crate::runtime::terminal::Frame;
use crate::turn::TurnBlock;
use agent::config_writer::ConfigWriter;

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

    #[allow(
        clippy::panic,
        reason = "a backend that panics is what this store is for"
    )]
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
    #[allow(
        clippy::panic,
        reason = "a backend that panics is what this store is for"
    )]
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
        handle_key(&mut self.app, clear);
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
