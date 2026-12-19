//! The state every handler shares: the agent's channels, the threads, the
//! settings and the config files, each behind its own lock.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Arc;
use std::sync::Mutex as StdMutex;

use tokio::sync::{mpsc, oneshot, Mutex};

use super::commands::CommandList;
use super::settings::{ModelChoice, SentOptions, ServerKeyBooks};
use super::threads::Threads;
use super::{
    message, prompts, route_agent_events, AgentEvent, AgentOp, AskError, Config, ModelRef,
    SessionSettings,
};
use super::{settings::ConfigFiles, GlobalConfig};

/// Shared, `Arc`-cloned into every message handler. Owns the agent channels;
/// `queue.prompt` serializes prompt requests before they touch the single
/// agent; `queue.turn` is the event receiver, locked while streaming agent
/// events.
pub(crate) struct AcpState {
    pub(crate) op_tx: mpsc::Sender<AgentOp>,
    /// The prompts: the lock that serializes them, the queue that waits for
    /// it, the turn's events and the cancel signal ([`prompts::PromptQueue`]).
    pub(crate) queue: prompts::PromptQueue,
    /// The threads the editor opened, the one last opened, and the folders
    /// they work in ([`Threads`]).
    pub(crate) threads: Threads,
    pub(crate) next_call: AtomicU64,
    /// The ids of the messages sent live (`messageId`): each chunk's.
    pub(crate) messages: message::Messages,
    /// Whether the editor advertised ACP `terminal/*` support during
    /// initialization. When present, `!cmd` is executed in the client's
    /// environment and embedded as a terminal tool call.
    pub(crate) client_terminal: AtomicBool,
    /// The slash commands last advertised to the client ([`CommandList`]).
    pub(crate) commands: CommandList,
    /// The model in use and what each provider's endpoint lists
    /// ([`ModelChoice`]).
    pub(crate) model_choice: ModelChoice,
    /// The config in force, the user-global one and its file, and the lock
    /// a settings change holds ([`ConfigFiles`]).
    pub(crate) config_files: ConfigFiles,
    /// What each thread's editor was sent of the config options
    /// ([`SentOptions`]).
    pub(crate) sent_options: SentOptions,
    /// The keys the MCP servers are owed ([`ServerKeyBooks`]).
    pub(crate) key_books: ServerKeyBooks,
    /// One-time notices from the client's boot (an ignored `api_key:` line, the
    /// keyring warnings), shown at the start of the first reply and then gone.
    pub(crate) startup_notices: StdMutex<Vec<String>>,
    /// The bundle's session memory: where `session/load`, `session/list` and
    /// the `/session` command list, load, and delete saved sessions. The
    /// user's store in production, a scratch one in tests.
    pub(crate) memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    /// The capability registry the agent was built from: `/capabilities` and
    /// `/websearch` list its capabilities and plugins, and no other agent's.
    pub(crate) registry: Arc<agent::Registry>,
    /// The permission mode and reasoning effort each conversation chose, as
    /// the agent confirmed them, shared with the event router. A boundary for
    /// one conversation drops its own only, as the agent does (see
    /// [`session_settings`]).
    pub(crate) session_settings: SessionSettings,
}

/// What a new [`AcpState`] is made from: a started agent's channels and
/// model, the config in force and the user-global one, the session memory
/// and the registry the agent was built from.
pub(crate) struct StateSeed {
    pub(crate) op_tx: mpsc::Sender<AgentOp>,
    pub(crate) event_rx: mpsc::Receiver<AgentEvent>,
    pub(crate) model: Option<ModelRef>,
    pub(crate) cfg: Arc<Config>,
    pub(crate) global_config: GlobalConfig,
    pub(crate) memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    pub(crate) registry: Arc<agent::Registry>,
}

impl AcpState {
    pub(crate) fn new(seed: StateSeed) -> Arc<Self> {
        let StateSeed {
            op_tx,
            event_rx,
            model,
            cfg,
            global_config,
            memory,
            registry,
        } = seed;
        let commands = CommandList::default();
        let threads = Threads::new();
        let session_settings = SessionSettings::default();
        let (turn_tx, turn_rx) = mpsc::channel(1_024);
        Arc::new_cyclic(|weak| {
            tokio::spawn(route_agent_events(
                event_rx,
                turn_tx,
                Arc::clone(&commands.known),
                Arc::clone(&threads.active_session),
                session_settings.clone(),
                weak.clone(),
            ));
            Self {
                op_tx,
                queue: prompts::PromptQueue::new(turn_rx),
                threads,
                next_call: AtomicU64::new(1),
                messages: message::Messages::default(),
                client_terminal: AtomicBool::new(false),
                commands,
                model_choice: ModelChoice {
                    model: StdMutex::new(model),
                    live_models: StdMutex::new(BTreeMap::new()),
                },
                config_files: ConfigFiles {
                    settings: Mutex::new(()),
                    config: StdMutex::new((*cfg).clone()),
                    global_config: StdMutex::new((*global_config.config).clone()),
                    config_file: global_config.file,
                    homes: global_config.homes,
                },
                sent_options: SentOptions {
                    sent_option_ids: StdMutex::new(BTreeMap::new()),
                },
                key_books: ServerKeyBooks {
                    server_keys: StdMutex::new(None),
                    plugin_key_servers: StdMutex::new(Vec::new()),
                },
                startup_notices: StdMutex::new(Vec::new()),
                memory,
                registry,
                session_settings,
            }
        })
    }

    /// Send the agent the op `make` builds around a reply channel, and wait
    /// for its reply: an agent that is gone is `ChannelClosed`, one that
    /// dropped the reply `ReplyDropped`.
    pub(crate) async fn ask<R, E>(
        &self,
        make: impl FnOnce(oneshot::Sender<R>) -> AgentOp,
    ) -> Result<R, AskError<E>> {
        let (reply, answer) = oneshot::channel();
        self.op_tx
            .send(make(reply))
            .await
            .map_err(|_| AskError::ChannelClosed)?;
        answer.await.map_err(|_| AskError::ReplyDropped)
    }

    /// [`Self::ask`] for an op whose reply is a `Result`: its error is
    /// `AskError::Op`.
    pub(crate) async fn ask_for<T, E>(
        &self,
        make: impl FnOnce(oneshot::Sender<Result<T, E>>) -> AgentOp,
    ) -> Result<T, AskError<E>> {
        self.ask(make).await?.map_err(AskError::Op)
    }

    pub(crate) fn set_startup_notices(&self, notices: Vec<String>) {
        if let Ok(mut held) = self.startup_notices.lock() {
            *held = notices;
        }
    }

    /// The notices not yet shown, once: a second call finds none.
    pub(crate) fn take_startup_notices(&self) -> Vec<String> {
        self.startup_notices
            .lock()
            .map(|mut held| std::mem::take(&mut *held))
            .unwrap_or_default()
    }
}
