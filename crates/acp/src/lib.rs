//! ACP frontend for lulu: serves the engine to an editor (the ACP *client*)
//! over stdio, as the ACP *agent*. A parallel frontend to the TUI — it consumes
//! the same `(Sender<EngineOp>, Receiver<EngineEvent>)` the engine exposes and
//! never touches the terminal.
//!
//! v1.2.0 of `agent-client-protocol` has no `Agent` trait: you build a role
//! connection (`Agent.builder()`) and register one handler per message TYPE,
//! then `connect_to(Stdio::new())` drives the JSON-RPC I/O. Handlers share an
//! `AcpState` via `Arc`. This is a single-session adapter: one editor process
//! = one lulu engine = one active conversation (a second `session/new` resets
//! it); multiple concurrent sessions in one process is a documented follow-up.

mod commands;
mod history;
mod presentation;
mod server;
mod settings;
mod terminal;
mod translate;
mod turn;

#[cfg(test)]
use commands::argument_parts;
use commands::{available_commands, command_parts, format_command_help, merge_command_lists};
use presentation::{format_profile_status_markdown, format_profiles_markdown, markdown_table};
use server::text_chunk;
use terminal::bang_shell_command;
#[cfg(test)]
use terminal::run_local_shell;
#[cfg(test)]
use turn::{
    is_terminal_event, is_turn_event, wait_for_permission_or_terminal, PermissionResolution,
};
use turn::{requested_permission_mode, route_engine_events};

pub use server::serve;

#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::schema::v1::{
    AgentCapabilities, AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate,
    CancelNotification, Content, ContentBlock, ContentChunk, CreateTerminalRequest, Implementation,
    InitializeRequest, InitializeResponse, KillTerminalRequest, ListSessionsRequest,
    ListSessionsResponse, LoadSessionRequest, LoadSessionResponse, NewSessionRequest,
    NewSessionResponse, PermissionOption, PermissionOptionKind, PromptCapabilities, PromptRequest,
    PromptResponse, ReleaseTerminalRequest, RequestPermissionOutcome, RequestPermissionRequest,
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

use capabilities_core::SlashOutcome;
use capability_permission::{get_mode, set_mode, Mode};
use config::Config;
use engine::{EngineErrorSource, EngineEvent, EngineOp, SlashCommandSpec};
use model::{ModelRef, Provider};
use std::collections::BTreeMap;
use std::sync::Mutex as StdMutex;
use tokio::sync::{mpsc, oneshot, Mutex};

/// Same hard cap as the TUI's `!cmd` shell escape, so a runaway editor command
/// cannot keep an ACP prompt task alive forever.
const LOCAL_SHELL_TIMEOUT: Duration = Duration::from_mins(2);

#[derive(Clone)]
struct ActiveSession {
    id: SessionId,
    client: ConnectionTo<Client>,
}

/// Shared, `Arc`-cloned into every message handler. Owns the engine channels;
/// `prompt` serializes prompt requests before they touch the single engine;
/// `turn` is the event receiver, locked while streaming engine events.
struct AcpState {
    op_tx: mpsc::Sender<EngineOp>,
    /// ACP clients normally issue one prompt at a time, matching lulu's single
    /// engine turn. Serialize at the adapter boundary so each request consumes
    /// exactly its own ordered segment of the shared engine event stream.
    prompt: Mutex<()>,
    /// Serialize settings transactions that rebuild the bundle or update a
    /// process-global capability knob. This is separate from `prompt`: mode
    /// changes are allowed during a turn, while model/profile/thinking changes
    /// wait for the prompt boundary.
    settings: Mutex<()>,
    /// Turn events forwarded by the continuous engine router. A prompt locks
    /// this receiver for its full model turn; state-only events never enter it.
    turn: Mutex<mpsc::Receiver<EngineEvent>>,
    next_session: AtomicU64,
    next_call: AtomicU64,
    /// Whether the editor advertised ACP `terminal/*` support during
    /// initialization. When present, `!cmd` is executed in the client's
    /// environment and embedded as a terminal tool call.
    client_terminal: AtomicBool,
    /// Slash commands last advertised to the client. A prompt whose leading
    /// `/verb` is in this set is executed as a command rather than sent to the
    /// model. Descriptions are retained so ACP `/help` can include local verbs.
    commands: Arc<StdMutex<Vec<SlashCommandSpec>>>,
    /// The latest editor session to which live command-catalog changes should
    /// be advertised. The engine event router owns no protocol handler, so it
    /// uses this cloneable connection to publish updates directly.
    active_session: Arc<StdMutex<Option<ActiveSession>>>,
    /// The active selection — mutated when the client picks a different model
    /// via `session/set_config_option`. Drives the model + reasoning-effort
    /// config-option dropdowns. Typed: the ACP wire carries a string, but it is
    /// parsed once on the way in and rendered on the way out.
    model: StdMutex<Option<ModelRef>>,
    /// The models each provider's endpoint listed when last asked, as bare
    /// ids: what the model picker shows beyond the config's own entries, so
    /// a local server's whole catalogue is selectable. Fetched at session
    /// start and again when the selection moves to another provider.
    live_models: StdMutex<BTreeMap<Provider, Vec<String>>>,
    /// Where saved sessions are read from for `session/load`, `session/list`
    /// and the `/session` command: the user's store, or a scratch one in
    /// tests.
    store: sessions::SessionStore,
    /// The runtime config, used to enumerate the configured models for the
    /// model dropdown.
    config: StdMutex<Config>,
    /// The writable user-global config. ACP settings persist here without
    /// leaking project-local overlays into `~/.lulu/config.yaml`.
    global_config: StdMutex<Config>,
}

impl AcpState {
    fn new(
        op_tx: mpsc::Sender<EngineOp>,
        event_rx: mpsc::Receiver<EngineEvent>,
        model: Option<ModelRef>,
        config: Arc<Config>,
        global_config: Arc<Config>,
    ) -> Arc<Self> {
        Self::with_store(
            op_tx,
            event_rx,
            model,
            config,
            global_config,
            sessions::SessionStore::default(),
        )
    }

    fn with_store(
        op_tx: mpsc::Sender<EngineOp>,
        event_rx: mpsc::Receiver<EngineEvent>,
        model: Option<ModelRef>,
        config: Arc<Config>,
        global_config: Arc<Config>,
        store: sessions::SessionStore,
    ) -> Arc<Self> {
        let commands = Arc::new(StdMutex::new(Vec::new()));
        let active_session = Arc::new(StdMutex::new(None));
        let (turn_tx, turn_rx) = mpsc::channel(1_024);
        let state = Arc::new(Self {
            op_tx,
            prompt: Mutex::new(()),
            settings: Mutex::new(()),
            turn: Mutex::new(turn_rx),
            next_session: AtomicU64::new(1),
            next_call: AtomicU64::new(1),
            client_terminal: AtomicBool::new(false),
            commands: Arc::clone(&commands),
            active_session: Arc::clone(&active_session),
            model: StdMutex::new(model),
            live_models: StdMutex::new(BTreeMap::new()),
            store,
            config: StdMutex::new((*config).clone()),
            global_config: StdMutex::new((*global_config).clone()),
        });
        tokio::spawn(route_engine_events(
            event_rx,
            turn_tx,
            commands,
            active_session,
        ));
        state
    }
}

#[cfg(test)]
mod protocol_tests;
#[cfg(test)]
mod tests;
