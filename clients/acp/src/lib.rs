//! ACP frontend for lulu: serves the agent to an editor (the ACP *client*)
//! over stdio, as the ACP *agent*. A parallel frontend to the TUI — it consumes
//! the same `(Sender<AgentOp>, Receiver<AgentEvent>)` the agent exposes and
//! never touches the terminal.
//!
//! v2.2 of `agent-client-protocol` has no `Agent` trait: you build a role
//! connection (`Agent.builder()`) and register one handler per message TYPE,
//! then `connect_to(Stdio::new())` drives the JSON-RPC I/O. Handlers share an
//! `AcpState` via `Arc`. One editor process is one lulu agent serving
//! several threads (`session/new` opens another, each with its own folder and
//! conversation), but one prompt at a time: prompts are serialized, and a
//! `session/cancel` stops the thread it names, never another's.

mod commands;
mod error;
mod history;
mod message;
mod presentation;
mod server;
mod session_settings;
mod settings;
mod step;
mod terminal;
mod translate;
mod turn;

#[cfg(test)]
use commands::Resume;
use commands::{available_commands, command_parts, format_command_help, merge_command_lists};
use error::{AskError, SettingsError};
use presentation::{format_profiles_markdown, markdown_table};
use server::text_chunk;
use terminal::bang_shell_command;
use turn::route_agent_events;
#[cfg(test)]
use turn::{
    is_terminal_event, is_turn_event, settle_answer, wait_for_permission_or_terminal,
    PermissionResolution,
};

pub use server::{serve, ServeConfig};

/// Every name and alias of the commands ACP advertises before any skill's:
/// the builtin table's, less the terminal's own. The `lulu` catalog test
/// checks them as it checks the TUI's (a command never names one web search
/// provider).
#[must_use]
pub fn local_command_names() -> Vec<String> {
    advertised_command_names(Vec::new())
}

/// Every name and alias ACP advertises when the agent offers `commands`:
/// the builtin table's, then the agent's, each but those scoped to the
/// terminal UI alone (`CommandScope::Tui`) or to the terminal and the app
/// (`CommandScope::TuiAndApp`, `/project`). The `lulu` catalog test passes the TUI's
/// catalog through it, so a terminal-only command never reaches an editor.
#[must_use]
pub fn advertised_command_names(commands: Vec<SlashCommandSpec>) -> Vec<String> {
    merge_command_lists(commands)
        .into_iter()
        .flat_map(|command| std::iter::once(command.name).chain(command.aliases))
        .collect()
}

#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Arc;

use agent_client_protocol::schema::v1::{
    AgentCapabilities, AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate,
    CancelNotification, ConfigOptionUpdate, Content, ContentBlock, ContentChunk,
    CreateTerminalRequest, CurrentModeUpdate, Implementation, InitializeRequest,
    InitializeResponse, KillTerminalRequest, ListSessionsRequest, ListSessionsResponse,
    LoadSessionRequest, LoadSessionResponse, NewSessionRequest, NewSessionResponse,
    PermissionOption, PermissionOptionKind, PromptCapabilities, PromptRequest, PromptResponse,
    ReleaseTerminalRequest, RequestPermissionOutcome, RequestPermissionRequest,
    SessionCapabilities, SessionConfigOption, SessionConfigOptionCategory,
    SessionConfigOptionValue, SessionConfigSelectOption, SessionId, SessionInfo,
    SessionListCapabilities, SessionMode, SessionModeState, SessionNotification, SessionUpdate,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse, SetSessionModeRequest,
    SetSessionModeResponse, StopReason, Terminal, TerminalId, TextContent, ToolCall,
    ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
    UnstructuredCommandInput, WaitForTerminalExitRequest,
};
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::{
    on_receive_dispatch, on_receive_notification, on_receive_request, util, Agent, Client,
    ConnectionTo, Dispatch, Error, Result, Stdio,
};

use agent::capabilities_core::SlashOutcome;
use agent::model::{ModelRef, ProviderName};
use agent::Config;
use agent::{AgentEvent, AgentOp, ApprovalAnswer, SlashCommandSpec};
use capability_permission::Mode;
use session_settings::SessionSettings;
use std::collections::BTreeMap;
use std::sync::Mutex as StdMutex;
use tokio::sync::{mpsc, oneshot, Mutex};

#[derive(Clone)]
struct ActiveSession {
    id: SessionId,
    client: ConnectionTo<Client>,
    /// The session-memory id this thread's turns run in: the thread's own id
    /// unless `/session load <id>` pointed the thread at another saved
    /// conversation. Every agent op for the thread names it.
    conversation: String,
    /// The working directory the editor opened the thread in, where a
    /// replacement conversation id is reserved.
    cwd: std::path::PathBuf,
}

/// Shared, `Arc`-cloned into every message handler. Owns the agent channels;
/// `prompt` serializes prompt requests before they touch the single agent;
/// `turn` is the event receiver, locked while streaming agent events.
struct AcpState {
    op_tx: mpsc::Sender<AgentOp>,
    /// ACP clients normally issue one prompt at a time, matching lulu's single
    /// agent turn. Serialize at the adapter boundary so each request consumes
    /// exactly its own ordered segment of the shared agent event stream.
    prompt: Mutex<()>,
    /// The thread whose prompt holds [`Self::prompt`] now, and the prompts
    /// waiting for it: a `session/cancel` names a thread, and stops only that
    /// thread's prompts, the running one and the waiting alike.
    prompts: Arc<StdMutex<turn::Prompts>>,
    /// Serialize settings transactions that rebuild the bundle or update a
    /// process-global capability knob. This is separate from `prompt`: mode,
    /// effort and profile changes (per-session live settings, no rebuild) are
    /// allowed during a turn, while model changes wait for the prompt
    /// boundary. An effort change takes this lock alone: its levels and its
    /// per-provider slot follow the model, so it waits out a switch.
    settings: Mutex<()>,
    /// Turn events forwarded by the continuous agent router. A prompt locks
    /// this receiver for its full model turn; state-only events never enter it.
    turn: Mutex<mpsc::Receiver<AgentEvent>>,
    next_session: AtomicU64,
    next_call: AtomicU64,
    /// The ids of the messages sent live (`messageId`): each chunk's.
    messages: message::Messages,
    /// Whether the editor advertised ACP `terminal/*` support during
    /// initialization. When present, `!cmd` is executed in the client's
    /// environment and embedded as a terminal tool call.
    client_terminal: AtomicBool,
    /// Slash commands last advertised to the client. A prompt whose leading
    /// `/verb` is in this set is executed as a command rather than sent to the
    /// model. Descriptions are retained so ACP `/help` can include local verbs.
    commands: Arc<StdMutex<Vec<SlashCommandSpec>>>,
    /// The latest editor session to which live command-catalog changes should
    /// be advertised. The agent event router owns no protocol handler, so it
    /// uses this cloneable connection to publish updates directly.
    active_session: Arc<StdMutex<Option<ActiveSession>>>,
    /// The folder each thread was opened in, by thread id: what its own `!cmd`
    /// runs in. The active session is only the last one opened, so it cannot
    /// say where another thread's command runs.
    thread_folders: StdMutex<BTreeMap<String, std::path::PathBuf>>,
    /// The active selection — mutated when the client picks a different model
    /// via `session/set_config_option`. Drives the model + reasoning-effort
    /// config-option dropdowns. Typed: the ACP wire carries a string, but it is
    /// parsed once on the way in and rendered on the way out.
    model: StdMutex<Option<ModelRef>>,
    /// The models each provider's endpoint listed when last asked, as bare
    /// ids: what the model picker shows beyond the config's own entries, so
    /// a local server's whole catalogue is selectable. Fetched at session
    /// start and again when the selection moves to another provider.
    live_models: StdMutex<BTreeMap<ProviderName, Vec<String>>>,
    /// One-time notices from the client's boot (an ignored `api_key:` line, the
    /// keyring warnings), shown at the start of the first reply and then gone.
    startup_notices: StdMutex<Vec<String>>,
    /// The agent's workspace folders ([`ServeConfig::workspace_dirs`]).
    workspace_dirs: StdMutex<Vec<std::path::PathBuf>>,
    /// The bundle's session memory: where `session/load`, `session/list` and
    /// the `/session` command list, load, and delete saved sessions. The
    /// user's store in production, a scratch one in tests.
    memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    /// The capability registry the agent was built from: `/capabilities` and
    /// `/websearch` list its capabilities and plugins, and no other agent's.
    registry: Arc<agent::Registry>,
    /// The runtime config, used to enumerate the configured models for the
    /// model dropdown.
    config: StdMutex<Config>,
    /// The writable user-global config. ACP settings persist here without
    /// leaking project-local overlays into the Lulu home's `config.yaml`.
    global_config: StdMutex<Config>,
    /// Where [`Self::global_config`] is saved: the client's choice, the
    /// user's `config.yaml` in the Lulu home for `lulu acp`.
    config_file: std::path::PathBuf,
    /// Woken by `session/cancel`: what the session agent's `Cancel` and the shell
    /// record's stop do not reach, an `/aside` waiting on its side agent and a
    /// `!cmd` the editor's terminal runs, stops too. A run takes it with
    /// [`AcpState::cancel_watch`], as its first step ([`turn::Running::begin_step`]).
    cancel_signal: tokio::sync::Notify,
    /// Held by a test to keep a prompt that has started from taking its first
    /// step.
    #[cfg(test)]
    before_first_step: Mutex<()>,
    /// The permission mode and reasoning effort each conversation chose, as
    /// the agent confirmed them, shared with the event router. A boundary for
    /// one conversation drops its own only, as the agent does (see
    /// [`session_settings`]).
    session_settings: SessionSettings,
    /// The ids of the config options last sent to the editor for each
    /// conversation, in order: the router compares them to the options now (a
    /// detected engine adds the `thinking` one) and announces the list when
    /// they differ.
    sent_option_ids: StdMutex<BTreeMap<String, Vec<String>>>,
    /// The keys MCP servers are owed from the credential store, and the store
    /// (`agent::server_keys`): set by the client's boot. With none, the config
    /// options list no key.
    server_keys: StdMutex<Option<agent::server_keys::KeyBook>>,
    /// The servers plugins bundle that are owed keys, as the last look at the
    /// plugin folders found them (`settings::read_server_keys`): the config
    /// options are built on every step, so they never read the folders.
    plugin_key_servers: StdMutex<Vec<agent::capabilities_core::ServerSecrets>>,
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
    fn new(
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
}

#[cfg(test)]
mod protocol_tests;
#[cfg(test)]
mod tests;
