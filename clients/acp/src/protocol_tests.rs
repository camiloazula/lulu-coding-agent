//! The ACP server driven over the wire.
//!
//! Every test here speaks JSON-RPC to the real handlers through an
//! in-memory duplex transport, with a fake agent on the other side of the op
//! and event channels playing the turns each test scripts (`script.rs`), so
//! what an editor sends and receives is what
//! is tested: session creation, config options, a prompt whose tool call
//! needs the client's permission, a mention, a reopened session, and the
//! `/clear` that must keep a thread's id. The unit tests in `tests.rs` cover
//! the pieces; these cover the seams between them, where the bugs were.

use agent::ProviderName;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use agent::capabilities_core::SessionRule;
use agent::model::{Message, Part, Role};
use agent::AgentErrorSource;
use agent_client_protocol::schema::v1::{
    ClientCapabilities, CreateTerminalResponse, EmbeddedResource, EmbeddedResourceResource,
    InitializeRequest, KillTerminalResponse, ListSessionsRequest, LoadSessionRequest,
    NewSessionRequest, PromptRequest, ReleaseTerminalResponse, RequestPermissionOutcome,
    RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
    SessionConfigOption, SetSessionConfigOptionRequest, SetSessionModeRequest, TerminalExitStatus,
    TextResourceContents, WaitForTerminalExitResponse,
};
use agent_client_protocol::{Channel, ConnectionTo};
use serde_json::json;
use tokio::sync::mpsc;

use super::server::serve_on;
use super::*;

mod asides;
mod cancel;
mod command_output;
mod command_pins;
mod commands;
mod compaction;
mod drafts;
mod editor;
mod fake_agent;
mod harness;
mod load;
mod options;
mod permission;
mod plugin_keys;
mod request_pins;
mod retry;
mod script;
mod sessions;
mod settings;
mod settle;
mod steps;
mod updates;
mod wire_pins;

use editor::{ClientSide, LATE_ANSWER_WAIT};
use fake_agent::{FakeAgent, Seen, NEXT_RESERVED_ID, RESERVED_ID};
use harness::{
    alpha_config, initialize_and_open, lulu_home, openai_levels, prompt, run, run_with,
    saved_session, user_home, write_global_plugin, write_project_plugin, write_skill, Harness,
    TempDir,
};
use script::{approval_turn, approval_turn_with, bash_question, echo_hi, Ask, Call, Script, Turn};
use updates::{
    agent_messages, all_agent_text, call_ends, call_statuses, chunk_messages, message_texts,
    option_value, select_choices, shown, thought_texts, update_kinds, Shown,
};
