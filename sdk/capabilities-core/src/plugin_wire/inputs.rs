//! Inputs: what lulu sends each hook point.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::envelope::Protocol;
use super::hook_points::HookPoint;
use super::messages::{WireMessage, WireRole};
use crate::{CapabilityContext, RequestEdit, SessionEndReason, SessionSource};

/// The fields every turn hook's input starts with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnCommon {
    pub protocol: Protocol,
    /// The plugin's name.
    pub plugin: String,
    /// The session.
    pub session_id: String,
    /// The session's workspace folder. The hook itself runs in the plugin's folder.
    pub cwd: String,
    /// The profile in use.
    pub profile: String,
    /// The model's name.
    pub model: String,
    /// The provider's name, or `null` when lulu does not know it.
    #[serde(default)]
    pub provider: Option<String>,
}

impl TurnCommon {
    /// The common fields of a hook that runs inside the turn `ctx` describes,
    /// for `plugin` under `profile`. `cwd` is the first workspace folder, empty
    /// when the context has none.
    pub fn new(plugin: &str, profile: &str, ctx: &CapabilityContext) -> Self {
        Self {
            protocol: Protocol,
            plugin: plugin.to_owned(),
            session_id: ctx.session.id.to_string(),
            cwd: ctx
                .session
                .workspace_dirs
                .first()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default(),
            profile: profile.to_owned(),
            model: ctx.model.name.to_string(),
            provider: ctx
                .model
                .provider
                .as_ref()
                .map(|name| name.as_str().to_owned()),
        }
    }

    /// The common fields of every fixture.
    pub fn fixture() -> Self {
        Self {
            protocol: Protocol,
            plugin: "redact-paths".into(),
            session_id: "s-1".into(),
            cwd: "/home/me/app".into(),
            profile: "default".into(),
            model: "m".into(),
            provider: Some("p".into()),
        }
    }
}

/// Input of `before_turn`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BeforeTurnIn {
    #[serde(flatten)]
    pub common: TurnCommon,
}

impl BeforeTurnIn {
    pub fn fixture() -> Self {
        Self {
            common: TurnCommon::fixture(),
        }
    }
}

/// Input of `before_request`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BeforeRequestIn {
    #[serde(flatten)]
    pub common: TurnCommon,
    /// `true` when lulu only measures the next request (the context gauge,
    /// `/context`): nothing is sent.
    pub dry_run: bool,
    /// The request's messages, the base system prompt first.
    pub messages: Vec<WireMessage>,
    /// The text earlier capabilities appended to the system prompt.
    pub system_context: String,
    /// The names of the tools the request advertises.
    pub tools: Vec<String>,
}

impl BeforeRequestIn {
    /// The input for the request `edit` holds now.
    pub fn from_edit(common: TurnCommon, dry_run: bool, edit: &RequestEdit<'_>) -> Self {
        Self {
            common,
            dry_run,
            messages: edit.messages.iter().map(WireMessage::from).collect(),
            system_context: edit.system_suffix.clone(),
            tools: edit
                .tool_defs
                .iter()
                .map(|tool| tool.name.clone())
                .collect(),
        }
    }

    pub fn fixture() -> Self {
        Self {
            common: TurnCommon::fixture(),
            dry_run: false,
            messages: vec![
                WireMessage::text(WireRole::System, "You are lulu."),
                WireMessage::text(WireRole::User, "fix the build"),
            ],
            system_context: "Working directory: /home/me/app".into(),
            tools: vec!["read".into(), "write".into(), "bash".into()],
        }
    }
}

/// The two gate phases a plugin takes part in. There is no interactive phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolPhase {
    /// The pure phase: no prompts, no network, before the permission capability asks.
    BeforeTool,
    /// After a read-only call has passed, or a writable call was authorized.
    BeforeToolEgress,
}

impl ToolPhase {
    /// The hook point of this phase.
    pub const fn hook_point(self) -> HookPoint {
        match self {
            Self::BeforeTool => HookPoint::BeforeTool,
            Self::BeforeToolEgress => HookPoint::BeforeToolEgress,
        }
    }
}

/// Input of `before_tool` and `before_tool_egress`: the same, with the phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolGateIn {
    #[serde(flatten)]
    pub common: TurnCommon,
    pub phase: ToolPhase,
    /// The model's id for this tool call. `after_tool` gets the same id, so
    /// a plugin can match a call to its result.
    pub call_id: String,
    /// The tool's name.
    pub name: String,
    /// Whether the tool only reads.
    pub read_only: bool,
    /// The call's arguments.
    pub args: Value,
}

impl ToolGateIn {
    /// The probe input of `phase`.
    pub fn fixture_for(phase: ToolPhase) -> Self {
        match phase {
            ToolPhase::BeforeTool => Self {
                common: TurnCommon::fixture(),
                phase,
                call_id: "c-1".into(),
                name: "bash".into(),
                read_only: false,
                args: json!({ "command": "rm -rf build" }),
            },
            ToolPhase::BeforeToolEgress => Self {
                common: TurnCommon::fixture(),
                phase,
                call_id: "c-2".into(),
                name: "web_fetch".into(),
                read_only: true,
                args: json!({ "url": "https://example.com" }),
            },
        }
    }

    /// The `before_tool` probe input.
    pub fn fixture() -> Self {
        Self::fixture_for(ToolPhase::BeforeTool)
    }
}

/// Input of `after_tool`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AfterToolIn {
    #[serde(flatten)]
    pub common: TurnCommon,
    /// The model's id for this tool call, the one its gates were given.
    pub call_id: String,
    /// The tool's name.
    pub name: String,
    /// The effective arguments the tool ran with.
    pub args: Value,
    /// The result text, before it enters history.
    pub result: String,
}

impl AfterToolIn {
    pub fn fixture() -> Self {
        Self {
            common: TurnCommon::fixture(),
            call_id: "c-1".into(),
            name: "bash".into(),
            args: json!({ "command": "pwd" }),
            result: "/home/me/app".into(),
        }
    }
}

/// Input of `before_finish`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BeforeFinishIn {
    #[serde(flatten)]
    pub common: TurnCommon,
    /// The model's final answer.
    pub draft: String,
}

impl BeforeFinishIn {
    pub fn fixture() -> Self {
        Self {
            common: TurnCommon::fixture(),
            draft: "Done.".into(),
        }
    }
}

/// Input of `after_finish`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AfterFinishIn {
    #[serde(flatten)]
    pub common: TurnCommon,
    /// The accepted text answer.
    pub answer: String,
}

impl AfterFinishIn {
    pub fn fixture() -> Self {
        Self {
            common: TurnCommon::fixture(),
            answer: "Edited /home/me/app/main.rs.".into(),
        }
    }
}

/// Input of `after_turn`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AfterTurnIn {
    #[serde(flatten)]
    pub common: TurnCommon,
}

impl AfterTurnIn {
    pub fn fixture() -> Self {
        Self {
            common: TurnCommon::fixture(),
        }
    }
}

/// Input of `session_start`. Told no session: a session boundary has none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionStartIn {
    pub protocol: Protocol,
    pub plugin: String,
    pub cwd: String,
    pub source: SessionSource,
}

impl SessionStartIn {
    pub fn fixture() -> Self {
        Self {
            protocol: Protocol,
            plugin: "redact-paths".into(),
            cwd: "/home/me/app".into(),
            source: SessionSource::Resume,
        }
    }
}

/// Input of `session_end`. Told no session: a session boundary has none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionEndIn {
    pub protocol: Protocol,
    pub plugin: String,
    pub cwd: String,
    pub reason: SessionEndReason,
}

impl SessionEndIn {
    pub fn fixture() -> Self {
        Self {
            protocol: Protocol,
            plugin: "redact-paths".into(),
            cwd: "/home/me/app".into(),
            reason: SessionEndReason::AgentShutdown,
        }
    }
}
