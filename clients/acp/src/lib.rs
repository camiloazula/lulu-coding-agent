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
mod prompts;
mod server;
mod session_settings;
mod settings;
mod state;
mod step;
mod terminal;
mod threads;
mod translate;
mod turn;

#[cfg(test)]
use commands::{
    aside_command, effort_command, mode_command, model_command, profile_command, resume_command,
    websearch_command, Resume,
};
use commands::{available_commands, command_parts, format_command_help, merge_command_lists};
use error::{AskError, SettingsError};
use presentation::{
    current_model_label, format_capabilities, format_logger, format_profiles_markdown,
    format_providers, format_telemetry, format_web_search, markdown_table,
};
use server::text_chunk;
use settings::GlobalConfig;
use state::{AcpState, StateSeed};
use terminal::bang_shell_command;
use threads::ActiveSession;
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
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;
#[cfg(test)]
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
use std::sync::Mutex as StdMutex;
use tokio::sync::{mpsc, oneshot};

#[cfg(test)]
mod protocol_tests;
#[cfg(test)]
mod tests;
