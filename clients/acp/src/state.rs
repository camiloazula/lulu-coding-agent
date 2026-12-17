//! The state every handler shares: the agent's channels, the threads, the
//! settings and the config files, each behind its own lock.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Arc;
use std::sync::Mutex as StdMutex;

use tokio::sync::{mpsc, oneshot, Mutex};

use super::{
    message, route_agent_events, turn, AgentEvent, AgentOp, AskError, Client, Config, ConnectionTo,
    ModelRef, ProviderName, SessionId, SessionSettings, SlashCommandSpec,
};

#[derive(Clone)]
pub(crate) struct ActiveSession {
    pub(crate) id: SessionId,
    pub(crate) client: ConnectionTo<Client>,
    /// The session-memory id this thread's turns run in: the thread's own id
    /// unless `/session load <id>` pointed the thread at another saved
    /// conversation. Every agent op for the thread names it.
    pub(crate) conversation: String,
    /// The working directory the editor opened the thread in, where a
    /// replacement conversation id is reserved.
    pub(crate) cwd: std::path::PathBuf,
}

/// Shared, `Arc`-cloned into every message handler. Owns the agent channels;
/// `prompt` serializes prompt requests before they touch the single agent;
/// `turn` is the event receiver, locked while streaming agent events.
pub(crate) struct AcpState {
    pub(crate) op_tx: mpsc::Sender<AgentOp>,
    /// ACP clients normally issue one prompt at a time, matching lulu's single
    /// agent turn. Serialize at the adapter boundary so each request consumes
    /// exactly its own ordered segment of the shared agent event stream.
    pub(crate) prompt: Mutex<()>,
    /// The thread whose prompt holds [`Self::prompt`] now, and the prompts
    /// waiting for it: a `session/cancel` names a thread, and stops only that
    /// thread's prompts, the running one and the waiting alike.
    pub(crate) prompts: Arc<StdMutex<turn::Prompts>>,
    /// Serialize settings transactions that rebuild the bundle or update a
    /// process-global capability knob. This is separate from `prompt`: mode,
    /// effort and profile changes (per-session live settings, no rebuild) are
    /// allowed during a turn, while model changes wait for the prompt
    /// boundary. An effort change takes this lock alone: its levels and its
    /// per-provider slot follow the model, so it waits out a switch.
    pub(crate) settings: Mutex<()>,
    /// Turn events forwarded by the continuous agent router. A prompt locks
    /// this receiver for its full model turn; state-only events never enter it.
    pub(crate) turn: Mutex<mpsc::Receiver<AgentEvent>>,
    pub(crate) next_session: AtomicU64,
    pub(crate) next_call: AtomicU64,
    /// The ids of the messages sent live (`messageId`): each chunk's.
    pub(crate) messages: message::Messages,
    /// Whether the editor advertised ACP `terminal/*` support during
    /// initialization. When present, `!cmd` is executed in the client's
    /// environment and embedded as a terminal tool call.
    pub(crate) client_terminal: AtomicBool,
    /// Slash commands last advertised to the client. A prompt whose leading
    /// `/verb` is in this set is executed as a command rather than sent to the
    /// model. Descriptions are retained so ACP `/help` can include local verbs.
    pub(crate) commands: Arc<StdMutex<Vec<SlashCommandSpec>>>,
    /// The latest editor session to which live command-catalog changes should
    /// be advertised. The agent event router owns no protocol handler, so it
    /// uses this cloneable connection to publish updates directly.
    pub(crate) active_session: Arc<StdMutex<Option<ActiveSession>>>,
    /// The folder each thread was opened in, by thread id: what its own `!cmd`
    /// runs in. The active session is only the last one opened, so it cannot
    /// say where another thread's command runs.
    pub(crate) thread_folders: StdMutex<BTreeMap<String, std::path::PathBuf>>,
    /// The active selection — mutated when the client picks a different model
    /// via `session/set_config_option`. Drives the model + reasoning-effort
    /// config-option dropdowns. Typed: the ACP wire carries a string, but it is
    /// parsed once on the way in and rendered on the way out.
    pub(crate) model: StdMutex<Option<ModelRef>>,
    /// The models each provider's endpoint listed when last asked, as bare
    /// ids: what the model picker shows beyond the config's own entries, so
    /// a local server's whole catalogue is selectable. Fetched at session
    /// start and again when the selection moves to another provider.
    pub(crate) live_models: StdMutex<BTreeMap<ProviderName, Vec<String>>>,
    /// One-time notices from the client's boot (an ignored `api_key:` line, the
    /// keyring warnings), shown at the start of the first reply and then gone.
    pub(crate) startup_notices: StdMutex<Vec<String>>,
    /// The agent's workspace folders ([`ServeConfig::workspace_dirs`]).
    pub(crate) workspace_dirs: StdMutex<Vec<std::path::PathBuf>>,
    /// The bundle's session memory: where `session/load`, `session/list` and
    /// the `/session` command list, load, and delete saved sessions. The
    /// user's store in production, a scratch one in tests.
    pub(crate) memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    /// The capability registry the agent was built from: `/capabilities` and
    /// `/websearch` list its capabilities and plugins, and no other agent's.
    pub(crate) registry: Arc<agent::Registry>,
    /// The runtime config, used to enumerate the configured models for the
    /// model dropdown.
    pub(crate) config: StdMutex<Config>,
    /// The writable user-global config. ACP settings persist here without
    /// leaking project-local overlays into the Lulu home's `config.yaml`.
    pub(crate) global_config: StdMutex<Config>,
    /// Where [`Self::global_config`] is saved: the client's choice, the
    /// user's `config.yaml` in the Lulu home for `lulu acp`.
    pub(crate) config_file: std::path::PathBuf,
    /// Woken by `session/cancel`: what the session agent's `Cancel` and the shell
    /// record's stop do not reach, an `/aside` waiting on its side agent and a
    /// `!cmd` the editor's terminal runs, stops too. A run takes it with
    /// [`AcpState::cancel_watch`], as its first step ([`turn::Running::begin_step`]).
    pub(crate) cancel_signal: tokio::sync::Notify,
    /// Held by a test to keep a prompt that has started from taking its first
    /// step.
    #[cfg(test)]
    pub(crate) before_first_step: Mutex<()>,
    /// The permission mode and reasoning effort each conversation chose, as
    /// the agent confirmed them, shared with the event router. A boundary for
    /// one conversation drops its own only, as the agent does (see
    /// [`session_settings`]).
    pub(crate) session_settings: SessionSettings,
    /// The ids of the config options last sent to the editor for each
    /// conversation, in order: the router compares them to the options now (a
    /// detected engine adds the `thinking` one) and announces the list when
    /// they differ.
    pub(crate) sent_option_ids: StdMutex<BTreeMap<String, Vec<String>>>,
    /// The keys MCP servers are owed from the credential store, and the store
    /// (`agent::server_keys`): set by the client's boot. With none, the config
    /// options list no key.
    pub(crate) server_keys: StdMutex<Option<agent::server_keys::KeyBook>>,
    /// The servers plugins bundle that are owed keys, as the last look at the
    /// plugin folders found them (`settings::read_server_keys`): the config
    /// options are built on every step, so they never read the folders.
    pub(crate) plugin_key_servers: StdMutex<Vec<agent::capabilities_core::ServerSecrets>>,
}

/// The user-global config ACP edits, and the file it is saved to: the
/// client's choice (`lulu acp` passes the Lulu home's `config.yaml`).
pub(crate) struct GlobalConfig {
    config: Arc<Config>,
    file: std::path::PathBuf,
}

impl GlobalConfig {
    pub(crate) const fn new(cfg: Arc<Config>, file: std::path::PathBuf) -> Self {
        Self { config: cfg, file }
    }
}

impl AcpState {
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub(crate) fn new(
        op_tx: mpsc::Sender<AgentOp>,
        event_rx: mpsc::Receiver<AgentEvent>,
        model: Option<ModelRef>,
        cfg: Arc<Config>,
        global_config: GlobalConfig,
        memory: Arc<dyn agent::capabilities_core::SessionMemory>,
        registry: Arc<agent::Registry>,
    ) -> Arc<Self> {
        let commands = Arc::new(StdMutex::new(Vec::new()));
        let active_session = Arc::new(StdMutex::new(None));
        let session_settings = SessionSettings::default();
        let (turn_tx, turn_rx) = mpsc::channel(1_024);
        Arc::new_cyclic(|weak| {
            tokio::spawn(route_agent_events(
                event_rx,
                turn_tx,
                Arc::clone(&commands),
                Arc::clone(&active_session),
                session_settings.clone(),
                weak.clone(),
            ));
            Self {
                op_tx,
                prompt: Mutex::new(()),
                prompts: Arc::default(),
                settings: Mutex::new(()),
                turn: Mutex::new(turn_rx),
                next_session: AtomicU64::new(1),
                next_call: AtomicU64::new(1),
                messages: message::Messages::default(),
                client_terminal: AtomicBool::new(false),
                commands,
                active_session,
                thread_folders: StdMutex::new(BTreeMap::new()),
                model: StdMutex::new(model),
                live_models: StdMutex::new(BTreeMap::new()),
                startup_notices: StdMutex::new(Vec::new()),
                workspace_dirs: StdMutex::new(Vec::new()),
                memory,
                registry,
                config: StdMutex::new((*cfg).clone()),
                global_config: StdMutex::new((*global_config.config).clone()),
                config_file: global_config.file,
                cancel_signal: tokio::sync::Notify::new(),
                #[cfg(test)]
                before_first_step: Mutex::new(()),
                session_settings,
                sent_option_ids: StdMutex::new(BTreeMap::new()),
                server_keys: StdMutex::new(None),
                plugin_key_servers: StdMutex::new(Vec::new()),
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
}
