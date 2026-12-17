//! The read of an external edit (config files, then the keys) on a thread of its
//! own: the event loop goes on while the keyring waits, and what comes back is
//! applied once, or read again.
//!
//! The tests run on a one-thread runtime, so a read made on the loop itself could
//! never be released: it would sit in the store until the store's own deadline.

use crate::events::senders::LoopSenders;
use std::sync::Arc;

use agent::credentials::{CredentialStore, ExposeSecret, MemoryStore, SecretString};
use agent::AgentOp;
use crossterm::event::{KeyCode, KeyEvent};

use super::*;
use crate::events::key_events::{press_key, KeyAction};
use crate::events::pending_reply::off_loop::tests::{BlockingStore, Waits, WAIT};
use crate::events::pending_reply::{settle_pending_reply, PendingReplyEvent};
use crate::turn::TurnBlock;
use agent::config_writer::ConfigWriter;
use tokio::sync::mpsc;

const KEY: &str = "sk-reading-CANARY-0123456789";

fn groq() -> agent::ProviderName {
    agent::ProviderName::new("Groq").unwrap()
}

/// What the file holds: Groq, marked as having a key (a file holds no key).
fn on_disk() -> agent::Config {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        groq(),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".to_string()),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    cfg
}

fn loaded() -> agent::config::LoadedConfig {
    agent::config::LoadedConfig {
        merged: on_disk(),
        global: on_disk(),
    }
}

/// Groq's key, as the keyring holds it.
fn seed_the_key(store: &dyn CredentialStore) {
    agent::credentials::store_provider_key(
        store,
        &on_disk(),
        &groq(),
        SecretString::from(KEY.to_string()),
    )
    .expect("the fixture's key is stored");
}

struct Fixture {
    app: App,
    op_tx: mpsc::Sender<AgentOp>,
    op_rx: mpsc::Receiver<AgentOp>,
    pending_tx: pending_reply::PendingReplySender,
    pending_rx: mpsc::UnboundedReceiver<PendingReplyEvent>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new(store: impl CredentialStore + 'static) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = ConfigWriter::new(dir.path().join("config.yaml"));
        writer.set_credentials(Arc::new(store));
        let cfg = Arc::new(on_disk());
        let mut app = App::new(None, Arc::clone(&cfg), cfg, None, Vec::new());
        app.settings.config_writer = writer;
        let (op_tx, op_rx) = mpsc::channel(8);
        let (pending_tx, pending_rx) = mpsc::unbounded_channel();
        Self {
            app,
            op_tx,
            op_rx,
            pending_tx,
            pending_rx,
            _dir: dir,
        }
    }

    fn read(&mut self) -> bool {
        start_config_read(&mut self.app, &self.pending_tx, 0, || Ok(loaded()))
    }

    /// The result the run loop would get next, delivered to its handler.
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

    fn reload(&mut self) -> Option<agent::Config> {
        match self.op_rx.try_recv() {
            Ok(AgentOp::ReloadConfig { cfg, .. }) => Some(cfg),
            _ => None,
        }
    }

    fn said(&self) -> Vec<String> {
        self.app
            .conversation
            .transcript
            .pending_blocks
            .iter()
            .filter_map(|block| match block {
                TurnBlock::System { text } | TurnBlock::Error { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }
}

/// The keys are fetched while the loop answers keys, and the config the agent
/// gets holds them; nothing else starts meanwhile, and a second read is refused.
#[tokio::test]
async fn the_keyring_is_read_off_the_loop_and_the_agent_gets_the_key() {
    let (store, gate) = BlockingStore::waiting(Waits::Get);
    seed_the_key(&store.inner);
    let mut fixture = Fixture::new(store);
    assert!(fixture.read());
    gate.reached();

    assert_eq!(
        fixture.app.pending_agent_reply_label(),
        Some("config reload"),
        "the slot is held"
    );
    assert_eq!(fixture.app.config_change_blocker(), Some("config reload"));
    assert!(!fixture.read(), "one read at a time");
    // The loop answers keys while the keyring waits.
    assert!(matches!(
        press_key(&mut fixture.app, KeyEvent::from(KeyCode::Char('x'))),
        KeyAction::None
    ));
    assert_eq!(fixture.app.composer.input_buf, "x");
    assert!(fixture.pending_rx.try_recv().is_err(), "no answer yet");

    gate.release();
    fixture.deliver().await;

    let cfg = fixture.reload().expect("the agent is sent the config");
    assert_eq!(
        cfg.api_key(&groq())
            .map(|key| key.expose_secret().to_string()),
        Some(KEY.to_string())
    );
    assert!(
        fixture
            .app
            .pending_reply
            .pending
            .is_some_and(|pending| pending.kind == PendingAgentReplyKind::ConfigReload),
        "the read's slot became the reload's"
    );
    assert!(fixture.reload().is_none(), "sent once");
}

/// A turn that started while the read ran is not the moment to swap the agent's
/// config: what was read is dropped, and the watcher reads the file once more.
#[tokio::test]
async fn a_read_that_lands_during_a_turn_is_read_again() {
    let mut fixture = Fixture::new(MemoryStore::new());
    assert!(fixture.read());
    fixture.app.turn.is_streaming = true;
    fixture.deliver().await;

    assert!(fixture.reload().is_none());
    assert!(fixture.app.settings.config_reload_wanted);
    assert!(fixture.app.pending_reply.pending.is_none());
}

/// `ctrl+c` stops waiting, not the read: its result is not applied after that,
/// and the watcher reads again.
#[tokio::test]
async fn a_stopped_wait_reads_again() {
    let mut fixture = Fixture::new(MemoryStore::new());
    assert!(fixture.read());
    assert_eq!(
        fixture.app.abandon_agent_reply_wait(),
        Some(PendingAgentReplyKind::ConfigRead)
    );
    fixture.deliver().await;

    assert!(fixture.reload().is_none());
    assert!(fixture.app.settings.config_reload_wanted);
    assert!(fixture.app.pending_reply.pending.is_none());
}

/// A read that blows up is said, once, and frees the slot; it is not retried
/// (the same panic would come back at every tick). It ran inside a catch, so a
/// terminal's panic hook leaves the terminal alone.
#[tokio::test]
async fn a_read_that_panics_says_so_and_frees_the_slot() {
    let handled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let record = Arc::clone(&handled);
    let mut fixture = Fixture::new(MemoryStore::new());
    assert!(start_config_read(
        &mut fixture.app,
        &fixture.pending_tx,
        0,
        move || {
            record.store(
                agent::panics::is_handled(),
                std::sync::atomic::Ordering::SeqCst,
            );
            panic!("the read blew up")
        }
    ));
    fixture.deliver().await;

    assert!(
        handled.load(std::sync::atomic::Ordering::SeqCst),
        "caught, so the terminal stays as it is"
    );
    assert_eq!(
        fixture.said(),
        ["Config reload skipped: the config read failed unexpectedly."]
    );
    assert!(fixture.reload().is_none());
    assert!(!fixture.app.settings.config_reload_wanted);
    assert!(fixture.app.pending_reply.pending.is_none());
}
