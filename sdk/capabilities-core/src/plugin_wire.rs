//! The wire contract between lulu and a plugin's hook program: one input and
//! one reply type per hook point, and the JSON-RPC 2.0 envelope they travel in.
//!
//! The page `docs/design/plugins.md` is the spec; these types are what it
//! describes, and their derived JSON Schemas under `golden/plugin_wire/` are
//! the plugin API. A hook has exactly the power of the in-tree `Capability`
//! hook of the same name: the reply types can say only what [`RequestEdit`],
//! [`ToolGate`] and [`OutputVerdict`] can. `allow` and `defer` are not
//! representable, so a plugin can make a call stricter and never grant it.
//!
//! Every input and every reply carries `protocol` ([`Protocol`], `1`). Replies refuse unknown fields and their enums are closed.
//!
//! Nothing here runs a process or reads a file: the runner is
//! `capability-plugins`. This module is the vocabulary.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use model::{Message, Part, Role, ToolDef};
use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Map, Value};

use crate::{CapabilityContext, OutputVerdict, RequestEdit, ToolGate};

/// The version of the contract this build speaks.
pub const PROTOCOL: u32 = 1;

/// The contract version, always `1`: it serializes as `1` and refuses to
/// parse as anything else, so a reply of another protocol is a parse error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Protocol;

impl Serialize for Protocol {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(PROTOCOL)
    }
}

impl<'de> Deserialize<'de> for Protocol {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let version = u32::deserialize(deserializer)?;
        if version == PROTOCOL {
            Ok(Self)
        } else {
            Err(D::Error::custom(format!(
                "unsupported protocol {version}: this build speaks {PROTOCOL}"
            )))
        }
    }
}

impl JsonSchema for Protocol {
    fn schema_name() -> Cow<'static, str> {
        "Protocol".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "integer",
            "const": 1,
            "description": "The contract's version. Always 1."
        })
    }
}

/// The JSON-RPC version, always `"2.0"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JsonRpc;

impl Serialize for JsonRpc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str("2.0")
    }
}

impl<'de> Deserialize<'de> for JsonRpc {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let version = String::deserialize(deserializer)?;
        if version == "2.0" {
            Ok(Self)
        } else {
            Err(D::Error::custom(format!(
                "unsupported jsonrpc version {version:?}: expected \"2.0\""
            )))
        }
    }
}

impl JsonSchema for JsonRpc {
    fn schema_name() -> Cow<'static, str> {
        "JsonRpc".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "const": "2.0" })
    }
}

// ---------------------------------------------------------------------------
// Hook points and methods
// ---------------------------------------------------------------------------

/// A point in a turn where a plugin's hook runs: the `Capability` trait's
/// hooks, less the interactive phase, which no plugin takes part in.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum HookPoint {
    BeforeTurn,
    BeforeRequest,
    BeforeTool,
    BeforeToolEgress,
    AfterTool,
    BeforeFinish,
    AfterFinish,
    AfterTurn,
    SessionStart,
    SessionEnd,
}

impl HookPoint {
    /// Every hook point, in the order of a turn.
    pub const ALL: [Self; 10] = [
        Self::BeforeTurn,
        Self::BeforeRequest,
        Self::BeforeTool,
        Self::BeforeToolEgress,
        Self::AfterTool,
        Self::BeforeFinish,
        Self::AfterFinish,
        Self::AfterTurn,
        Self::SessionStart,
        Self::SessionEnd,
    ];

    /// The hook point's name, as it is written in a manifest and in `method`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BeforeTurn => "before_turn",
            Self::BeforeRequest => "before_request",
            Self::BeforeTool => "before_tool",
            Self::BeforeToolEgress => "before_tool_egress",
            Self::AfterTool => "after_tool",
            Self::BeforeFinish => "before_finish",
            Self::AfterFinish => "after_finish",
            Self::AfterTurn => "after_turn",
            Self::SessionStart => "session_start",
            Self::SessionEnd => "session_end",
        }
    }

    /// The hook point named `name`, if there is one.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|point| point.as_str() == name)
    }

    /// The JSON-RPC method of this point's request.
    pub const fn method(self) -> HookMethod {
        match self {
            Self::BeforeTurn => HookMethod::BeforeTurn,
            Self::BeforeRequest => HookMethod::BeforeRequest,
            Self::BeforeTool => HookMethod::BeforeTool,
            Self::BeforeToolEgress => HookMethod::BeforeToolEgress,
            Self::AfterTool => HookMethod::AfterTool,
            Self::BeforeFinish => HookMethod::BeforeFinish,
            Self::AfterFinish => HookMethod::AfterFinish,
            Self::AfterTurn => HookMethod::AfterTurn,
            Self::SessionStart => HookMethod::SessionStart,
            Self::SessionEnd => HookMethod::SessionEnd,
        }
    }

    /// The hooks that may be `async`: `after_turn`, `session_start` and
    /// `session_end`, which answer nothing, and `after_tool`, whose reply an
    /// `async` run never reads. On every other point `async` refuses the hook.
    pub const fn allows_async(self) -> bool {
        matches!(
            self,
            Self::AfterTool | Self::AfterTurn | Self::SessionStart | Self::SessionEnd
        )
    }

    /// How long a synchronous hook at this point may run when its manifest
    /// entry gives no `timeout_ms`: 1 s for the gates, 5 s for `before_finish`
    /// and the observe-only hooks, 2 s for the rest.
    pub const fn default_timeout(self) -> Duration {
        Duration::from_secs(match self {
            Self::BeforeTool | Self::BeforeToolEgress => 1,
            Self::BeforeTurn | Self::BeforeRequest | Self::AfterTool | Self::AfterFinish => 2,
            Self::BeforeFinish | Self::AfterTurn | Self::SessionStart | Self::SessionEnd => 5,
        })
    }

    /// The hooks about one tool call, the only ones with a `matcher`.
    pub const fn is_tool_hook(self) -> bool {
        matches!(
            self,
            Self::BeforeTool | Self::BeforeToolEgress | Self::AfterTool
        )
    }

    /// The input this point sends, as JSON, built by that input's `fixture()`.
    /// It is what `lulu plugin check` probes a hook with.
    pub fn fixture_params(self) -> Value {
        match self {
            Self::BeforeTurn => to_value(&BeforeTurnIn::fixture()),
            Self::BeforeRequest => to_value(&BeforeRequestIn::fixture()),
            Self::BeforeTool => to_value(&ToolGateIn::fixture_for(ToolPhase::BeforeTool)),
            Self::BeforeToolEgress => {
                to_value(&ToolGateIn::fixture_for(ToolPhase::BeforeToolEgress))
            }
            Self::AfterTool => to_value(&AfterToolIn::fixture()),
            Self::BeforeFinish => to_value(&BeforeFinishIn::fixture()),
            Self::AfterFinish => to_value(&AfterFinishIn::fixture()),
            Self::AfterTurn => to_value(&AfterTurnIn::fixture()),
            Self::SessionStart => to_value(&SessionStartIn::fixture()),
            Self::SessionEnd => to_value(&SessionEndIn::fixture()),
        }
    }
}

fn to_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// The `method` of a request: `hook/<hook_point>`, or `plugin/describe`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub enum HookMethod {
    #[serde(rename = "hook/before_turn")]
    BeforeTurn,
    #[serde(rename = "hook/before_request")]
    BeforeRequest,
    #[serde(rename = "hook/before_tool")]
    BeforeTool,
    #[serde(rename = "hook/before_tool_egress")]
    BeforeToolEgress,
    #[serde(rename = "hook/after_tool")]
    AfterTool,
    #[serde(rename = "hook/before_finish")]
    BeforeFinish,
    #[serde(rename = "hook/after_finish")]
    AfterFinish,
    #[serde(rename = "hook/after_turn")]
    AfterTurn,
    #[serde(rename = "hook/session_start")]
    SessionStart,
    #[serde(rename = "hook/session_end")]
    SessionEnd,
    #[serde(rename = "plugin/describe")]
    Describe,
}

impl HookMethod {
    /// The hook point this method runs, or `None` for `plugin/describe`.
    pub const fn hook_point(self) -> Option<HookPoint> {
        match self {
            Self::BeforeTurn => Some(HookPoint::BeforeTurn),
            Self::BeforeRequest => Some(HookPoint::BeforeRequest),
            Self::BeforeTool => Some(HookPoint::BeforeTool),
            Self::BeforeToolEgress => Some(HookPoint::BeforeToolEgress),
            Self::AfterTool => Some(HookPoint::AfterTool),
            Self::BeforeFinish => Some(HookPoint::BeforeFinish),
            Self::AfterFinish => Some(HookPoint::AfterFinish),
            Self::AfterTurn => Some(HookPoint::AfterTurn),
            Self::SessionStart => Some(HookPoint::SessionStart),
            Self::SessionEnd => Some(HookPoint::SessionEnd),
            Self::Describe => None,
        }
    }

    /// The method's text, as it is written on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BeforeTurn => "hook/before_turn",
            Self::BeforeRequest => "hook/before_request",
            Self::BeforeTool => "hook/before_tool",
            Self::BeforeToolEgress => "hook/before_tool_egress",
            Self::AfterTool => "hook/after_tool",
            Self::BeforeFinish => "hook/before_finish",
            Self::AfterFinish => "hook/after_finish",
            Self::AfterTurn => "hook/after_turn",
            Self::SessionStart => "hook/session_start",
            Self::SessionEnd => "hook/session_end",
            Self::Describe => "plugin/describe",
        }
    }
}

impl From<HookPoint> for HookMethod {
    fn from(point: HookPoint) -> Self {
        point.method()
    }
}

// ---------------------------------------------------------------------------
// The JSON-RPC 2.0 envelope
// ---------------------------------------------------------------------------

/// The one request line lulu writes to a hook program's stdin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookRequest {
    pub jsonrpc: JsonRpc,
    /// Always `1`: one request per process.
    pub id: u64,
    pub method: HookMethod,
    /// The hook's input type, as JSON.
    pub params: Value,
}

impl HookRequest {
    /// The request that runs `method` with `params`, with the fixed `id` 1.
    pub fn new(method: HookMethod, params: Value) -> Self {
        Self {
            jsonrpc: JsonRpc,
            id: 1,
            method,
            params,
        }
    }

    /// The request for `point` with `params`.
    pub fn for_hook(point: HookPoint, params: Value) -> Self {
        Self::new(point.method(), params)
    }

    /// The `plugin/describe` request.
    pub fn describe() -> Self {
        Self::new(HookMethod::Describe, to_value(&DescribeIn::fixture()))
    }

    /// The request as the single line written on stdin, without the newline.
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The one response line a hook program writes to stdout: a `result` or an
/// `error`, never both and never neither (either fails to parse).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum HookResponse {
    Success(HookSuccess),
    Failure(HookFailure),
}

/// A response that carries a `result`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookSuccess {
    pub jsonrpc: JsonRpc,
    pub id: u64,
    /// The hook's reply type, as JSON.
    pub result: Value,
}

/// A response that carries an `error`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookFailure {
    pub jsonrpc: JsonRpc,
    pub id: u64,
    pub error: RpcError,
}

/// A JSON-RPC 2.0 error object. Any error fails the hook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl HookResponse {
    /// The `id` the response carries, to check it echoes the request's.
    pub fn id(&self) -> u64 {
        match self {
            Self::Success(success) => success.id,
            Self::Failure(failure) => failure.id,
        }
    }

    /// A success carrying `result`, with `id` 1.
    pub fn success(result: Value) -> Self {
        Self::Success(HookSuccess {
            jsonrpc: JsonRpc,
            id: 1,
            result,
        })
    }

    /// A failure with `code` and `message`, with `id` 1.
    pub fn failure(code: i64, message: impl Into<String>) -> Self {
        Self::Failure(HookFailure {
            jsonrpc: JsonRpc,
            id: 1,
            error: RpcError {
                code,
                message: message.into(),
                data: None,
            },
        })
    }
}

/// The `params` of `plugin/describe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DescribeIn {
    pub protocol: Protocol,
}

impl DescribeIn {
    pub fn fixture() -> Self {
        Self { protocol: Protocol }
    }
}

/// The `result` of `plugin/describe`: the protocol a command speaks and the
/// hook points it implements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DescribeReply {
    pub protocol: Protocol,
    pub hooks: Vec<HookPoint>,
}

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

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
            session_id: ctx.session_id.to_string(),
            cwd: ctx
                .workspace_dirs
                .first()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default(),
            profile: profile.to_owned(),
            model: ctx.model_name.to_string(),
            provider: ctx.provider.as_ref().map(|name| name.as_str().to_owned()),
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

/// What opened the session boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionSource {
    /// A saved session is loaded.
    Resume,
    /// Every other boundary.
    New,
}

/// Input of `session_start`. Told no session, as `Capability::reset_session` is.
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

/// The boundary the dispatcher names when it shuts a capability down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum SessionEndReason {
    /// lulu exits.
    #[serde(rename = "agent shutdown")]
    AgentShutdown,
    /// A rebuild drops the capability.
    #[serde(rename = "bundle rebuild")]
    BundleRebuild,
}

/// Input of `session_end`. Told no session, as `Capability::shutdown` is.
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

// ---------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------

/// A message's role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WireRole {
    System,
    User,
    Assistant,
}

/// One part of a message: the JSON the model layer saves. Unknown fields are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum WirePart {
    Text {
        content: String,
    },
    Thinking {
        content: String,
        /// The provider's signature of the thinking, empty when it has none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        signature: String,
    },
    ToolCall {
        id: String,
        name: String,
        args: Value,
    },
    ToolResult {
        call_id: String,
        content: String,
    },
    Image {
        media_type: String,
        /// Base64 data.
        data: String,
    },
}

/// One message of a request. Unknown fields are refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WireMessage {
    pub role: WireRole,
    pub parts: Vec<WirePart>,
    /// The agent run that appended the message, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The conversation the message belongs to, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
}

impl WireMessage {
    /// A message of one text part.
    pub fn text(role: WireRole, text: &str) -> Self {
        Self {
            role,
            parts: vec![WirePart::Text {
                content: text.into(),
            }],
            run_id: None,
            conversation_id: None,
        }
    }
}

impl From<&Message> for WireMessage {
    fn from(message: &Message) -> Self {
        Self {
            role: match message.role {
                Role::System => WireRole::System,
                Role::User => WireRole::User,
                Role::Assistant => WireRole::Assistant,
            },
            parts: message
                .parts
                .iter()
                .map(|part| match part {
                    Part::Text { content } => WirePart::Text {
                        content: content.to_string(),
                    },
                    Part::Thinking { content, signature } => WirePart::Thinking {
                        content: content.to_string(),
                        signature: signature.clone(),
                    },
                    Part::ToolCall { id, name, args } => WirePart::ToolCall {
                        id: id.clone(),
                        name: name.clone(),
                        args: args.clone(),
                    },
                    Part::ToolResult { call_id, content } => WirePart::ToolResult {
                        call_id: call_id.clone(),
                        content: content.to_string(),
                    },
                    Part::Image { media_type, data } => WirePart::Image {
                        media_type: media_type.clone(),
                        data: data.to_string(),
                    },
                })
                .collect(),
            run_id: message.run_id.as_deref().map(str::to_owned),
            conversation_id: message.conversation_id.as_deref().map(str::to_owned),
        }
    }
}

impl From<WireMessage> for Message {
    fn from(message: WireMessage) -> Self {
        Self {
            role: match message.role {
                WireRole::System => Role::System,
                WireRole::User => Role::User,
                WireRole::Assistant => Role::Assistant,
            },
            parts: message
                .parts
                .into_iter()
                .map(|part| match part {
                    WirePart::Text { content } => Part::Text {
                        content: content.into(),
                    },
                    WirePart::Thinking { content, signature } => Part::Thinking {
                        content: content.into(),
                        signature,
                    },
                    WirePart::ToolCall { id, name, args } => Part::ToolCall { id, name, args },
                    WirePart::ToolResult { call_id, content } => Part::ToolResult {
                        call_id,
                        content: content.into(),
                    },
                    WirePart::Image { media_type, data } => Part::Image {
                        media_type,
                        data: data.into(),
                    },
                })
                .collect(),
            run_id: message.run_id.map(Arc::from),
            conversation_id: message.conversation_id.map(Arc::from),
        }
    }
}

// ---------------------------------------------------------------------------
// Replies
// ---------------------------------------------------------------------------

/// The reply of an observe-only hook (`after_turn`, `session_start`,
/// `session_end`): `{"protocol":1}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AckReply {
    pub protocol: Protocol,
}

/// Reply of `before_turn`: `ok`, or `abort` with a reason, which ends the turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BeforeTurnReply {
    Ok {
        protocol: Protocol,
    },
    Abort {
        protocol: Protocol,
        /// Why the turn ends.
        reason: String,
    },
}

impl BeforeTurnReply {
    /// The in-tree hook's result: `Ok(())` or `Err(reason)`.
    pub fn into_result(self) -> Result<(), String> {
        match self {
            Self::Ok { .. } => Ok(()),
            Self::Abort { reason, .. } => Err(reason),
        }
    }
}

impl From<Result<(), String>> for BeforeTurnReply {
    fn from(result: Result<(), String>) -> Self {
        match result {
            Ok(()) => Self::Ok { protocol: Protocol },
            Err(reason) => Self::Abort {
                protocol: Protocol,
                reason,
            },
        }
    }
}

/// Reply of `before_request`: every field is optional, and `{"protocol":1}`
/// changes nothing. The edits are for this request only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BeforeRequestReply {
    pub protocol: Protocol,
    /// Goes at the end of the system prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append_system_context: Option<String>,
    /// Joins the last user message under the request context header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append_tail_context: Option<String>,
    /// Tools to take off this request, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop_tools: Vec<String>,
    /// Tools to put back that an earlier plugin's `drop_tools` took off this
    /// request. Any other name is ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_tools: Vec<String>,
    /// Replaces the request's messages, the system message included. A
    /// message's `run_id` and `conversation_id` are lulu's stamps: whatever
    /// the plugin sends there is cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages: Option<Vec<WireMessage>>,
}

impl BeforeRequestReply {
    /// Apply the reply to `edit`, the same [`RequestEdit`] an in-tree
    /// capability gets, and nothing beyond it.
    ///
    /// Order: `messages` replace first, with their `run_id` and
    /// `conversation_id` cleared (lulu stamps those, a plugin never does), so `append_tail_context` joins the
    /// replaced conversation; then the two contexts; then `add_tools`, then
    /// `drop_tools`. A name in both lists ends dropped.
    ///
    /// `taken_off` is the tools earlier plugins dropped from this request, one
    /// list for the whole request and empty when the first plugin runs. It is
    /// the only source of `add_tools`: a tool an in-tree capability or the run
    /// loop took off is never in it, so a plugin cannot bring it back. The
    /// caller owns the list because only the runner sees several plugins.
    /// This function moves what it restores out of it and what it drops into
    /// it. Measuring the result against the `WindowPlan` budget and repairing
    /// tool-call pairing are the caller's, after every edit.
    pub fn apply(&self, edit: &mut RequestEdit<'_>, taken_off: &mut Vec<ToolDef>) {
        if let Some(messages) = &self.messages {
            *edit.messages = messages
                .iter()
                .cloned()
                .map(|message| {
                    Message::from(WireMessage {
                        run_id: None,
                        conversation_id: None,
                        ..message
                    })
                })
                .collect();
        }
        if let Some(block) = &self.append_system_context {
            edit.append_system_context(block);
        }
        if let Some(block) = &self.append_tail_context {
            edit.append_tail_context(block);
        }
        for name in &self.add_tools {
            if let Some(index) = taken_off.iter().position(|tool| &tool.name == name) {
                edit.tool_defs.push(taken_off.remove(index));
            }
        }
        for name in &self.drop_tools {
            if let Some(index) = edit.tool_defs.iter().position(|tool| &tool.name == name) {
                taken_off.push(edit.tool_defs.remove(index));
            }
        }
    }
}

/// Reply of `before_tool`: `proceed` (optionally with new arguments) or `deny`.
/// There is no `allow`: only the permission capability authorizes a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToolGateReply {
    Proceed {
        protocol: Protocol,
        /// Replaces the call's whole argument object. It must be an object.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        updated_args: Option<Map<String, Value>>,
    },
    Deny {
        protocol: Protocol,
        /// Shown to the model as the call's refusal.
        reason: String,
    },
}

impl ToolGateReply {
    /// The in-tree verdict, and the arguments to replace the call's with.
    /// `Proceed` abstains and `Deny` denies; never `Allow`.
    pub fn into_gate(self) -> (ToolGate, Option<Value>) {
        match self {
            Self::Proceed { updated_args, .. } => {
                (ToolGate::Proceed, updated_args.map(Value::Object))
            }
            Self::Deny { reason, .. } => (ToolGate::deny(reason), None),
        }
    }
}

/// Reply of `before_tool_egress`: `proceed` or `deny`. Unlike [`ToolGateReply`]
/// it has no `updated_args`: by then the call is authorized, and new
/// arguments would run a call nobody authorized.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum EgressGateReply {
    Proceed {
        protocol: Protocol,
    },
    Deny {
        protocol: Protocol,
        /// Shown to the model as the call's refusal.
        reason: String,
    },
}

impl EgressGateReply {
    /// The in-tree verdict. `Proceed` abstains and `Deny` denies; never `Allow`.
    pub fn into_gate(self) -> ToolGate {
        match self {
            Self::Proceed { .. } => ToolGate::Proceed,
            Self::Deny { reason, .. } => ToolGate::deny(reason),
        }
    }
}

/// Parse a gate's `result` for `phase`: [`ToolGateReply`] for `before_tool`,
/// [`EgressGateReply`] for `before_tool_egress`, so `updated_args` in the
/// egress phase is a parse error. Returns the verdict and the replacement
/// arguments (always `None` for egress).
pub fn parse_gate_reply(
    phase: ToolPhase,
    result: Value,
) -> Result<(ToolGate, Option<Value>), serde_json::Error> {
    match phase {
        ToolPhase::BeforeTool => {
            serde_json::from_value::<ToolGateReply>(result).map(ToolGateReply::into_gate)
        }
        ToolPhase::BeforeToolEgress => {
            serde_json::from_value::<EgressGateReply>(result).map(|reply| (reply.into_gate(), None))
        }
    }
}

/// An in-tree verdict a plugin cannot give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unrepresentable(pub &'static str);

impl std::fmt::Display for Unrepresentable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a plugin cannot answer {}", self.0)
    }
}

impl std::error::Error for Unrepresentable {}

impl TryFrom<&ToolGate> for ToolGateReply {
    type Error = Unrepresentable;

    fn try_from(gate: &ToolGate) -> Result<Self, Unrepresentable> {
        match gate {
            ToolGate::Proceed => Ok(Self::Proceed {
                protocol: Protocol,
                updated_args: None,
            }),
            ToolGate::Deny { reason, .. } => Ok(Self::Deny {
                protocol: Protocol,
                reason: reason.clone(),
            }),
            ToolGate::Allow => Err(Unrepresentable("allow")),
            ToolGate::Defer(_) => Err(Unrepresentable("defer")),
        }
    }
}

impl TryFrom<&ToolGate> for EgressGateReply {
    type Error = Unrepresentable;

    fn try_from(gate: &ToolGate) -> Result<Self, Unrepresentable> {
        match gate {
            ToolGate::Proceed => Ok(Self::Proceed { protocol: Protocol }),
            ToolGate::Deny { reason, .. } => Ok(Self::Deny {
                protocol: Protocol,
                reason: reason.clone(),
            }),
            ToolGate::Allow => Err(Unrepresentable("allow")),
            ToolGate::Defer(_) => Err(Unrepresentable("defer")),
        }
    }
}

/// Reply of `after_tool`: `{"protocol":1}`, or a `result` that replaces the
/// tool's result.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AfterToolReply {
    pub protocol: Protocol,
    /// Replaces the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

impl AfterToolReply {
    /// Replace `result` in place, as the in-tree hook does.
    pub fn apply(self, result: &mut String) {
        if let Some(new) = self.result {
            *result = new;
        }
    }
}

/// Reply of `before_finish`: `accept`, or `retry` with feedback for the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BeforeFinishReply {
    Accept {
        protocol: Protocol,
    },
    Retry {
        protocol: Protocol,
        /// What the model is told before it answers again.
        feedback: String,
    },
}

impl BeforeFinishReply {
    /// The in-tree verdict.
    pub fn into_verdict(self) -> OutputVerdict {
        match self {
            Self::Accept { .. } => OutputVerdict::Accept,
            Self::Retry { feedback, .. } => OutputVerdict::Retry(feedback),
        }
    }
}

impl From<&OutputVerdict> for BeforeFinishReply {
    fn from(verdict: &OutputVerdict) -> Self {
        match verdict {
            OutputVerdict::Accept => Self::Accept { protocol: Protocol },
            OutputVerdict::Retry(feedback) => Self::Retry {
                protocol: Protocol,
                feedback: feedback.clone(),
            },
        }
    }
}

/// Reply of `after_finish`: `{"protocol":1}`, or an `answer` that replaces the answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AfterFinishReply {
    pub protocol: Protocol,
    /// Replaces the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

impl AfterFinishReply {
    /// Replace `answer` in place, as the in-tree hook does.
    pub fn apply(self, answer: &mut String) {
        if let Some(new) = self.answer {
            *answer = new;
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use serde::de::DeserializeOwned;

    use super::*;
    use crate::{check_golden, render_golden};

    fn parse<T: DeserializeOwned>(text: &str) -> Result<T, serde_json::Error> {
        serde_json::from_str(text)
    }

    fn schema<T: JsonSchema>() -> Value {
        serde_json::to_value(schemars::schema_for!(T)).unwrap()
    }

    fn golden_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("golden/plugin_wire")
    }

    /// The common fields of a turn hook's input come from the context: its
    /// session, its first workspace folder, its model's name and its provider.
    #[test]
    fn turn_common_is_read_from_the_context() {
        let mut ctx = CapabilityContext::detached();
        ctx.session_id = Arc::from("s-9");
        ctx.workspace_dirs = Arc::from([PathBuf::from("/work/a"), PathBuf::from("/work/b")]);
        ctx.model_name = Arc::from("qwen:4");
        ctx.provider = Some("Groq".parse().unwrap());
        let common = TurnCommon::new("lint", "agents", &ctx);
        assert_eq!(
            common,
            TurnCommon {
                protocol: Protocol,
                plugin: "lint".into(),
                session_id: "s-9".into(),
                cwd: "/work/a".into(),
                profile: "agents".into(),
                model: "qwen:4".into(),
                provider: Some("Groq".into()),
            }
        );

        let detached = TurnCommon::new("lint", "agents", &CapabilityContext::detached());
        assert_eq!((detached.cwd.as_str(), detached.provider), ("", None));
    }

    // --- golden files ------------------------------------------------------

    /// Every golden file: its path under `golden/plugin_wire/` and its JSON.
    fn golden_files() -> Vec<(String, Value)> {
        let mut files = vec![
            ("envelope.request.json".to_owned(), schema::<HookRequest>()),
            (
                "envelope.response.json".to_owned(),
                schema::<HookResponse>(),
            ),
            ("describe.input.json".to_owned(), schema::<DescribeIn>()),
            ("describe.reply.json".to_owned(), schema::<DescribeReply>()),
            ("ack.reply.json".to_owned(), schema::<AckReply>()),
            (
                "before_turn.input.json".to_owned(),
                schema::<BeforeTurnIn>(),
            ),
            (
                "before_turn.reply.json".to_owned(),
                schema::<BeforeTurnReply>(),
            ),
            (
                "before_request.input.json".to_owned(),
                schema::<BeforeRequestIn>(),
            ),
            (
                "before_request.reply.json".to_owned(),
                schema::<BeforeRequestReply>(),
            ),
            ("before_tool.input.json".to_owned(), schema::<ToolGateIn>()),
            (
                "before_tool.reply.json".to_owned(),
                schema::<ToolGateReply>(),
            ),
            (
                "before_tool_egress.input.json".to_owned(),
                schema::<ToolGateIn>(),
            ),
            (
                "before_tool_egress.reply.json".to_owned(),
                schema::<EgressGateReply>(),
            ),
            ("after_tool.input.json".to_owned(), schema::<AfterToolIn>()),
            (
                "after_tool.reply.json".to_owned(),
                schema::<AfterToolReply>(),
            ),
            (
                "before_finish.input.json".to_owned(),
                schema::<BeforeFinishIn>(),
            ),
            (
                "before_finish.reply.json".to_owned(),
                schema::<BeforeFinishReply>(),
            ),
            (
                "after_finish.input.json".to_owned(),
                schema::<AfterFinishIn>(),
            ),
            (
                "after_finish.reply.json".to_owned(),
                schema::<AfterFinishReply>(),
            ),
            ("after_turn.input.json".to_owned(), schema::<AfterTurnIn>()),
            (
                "session_start.input.json".to_owned(),
                schema::<SessionStartIn>(),
            ),
            (
                "session_end.input.json".to_owned(),
                schema::<SessionEndIn>(),
            ),
        ];
        for point in HookPoint::ALL {
            files.push((
                format!("fixtures/{}.json", point.as_str()),
                point.fixture_params(),
            ));
        }
        files.push((
            "fixtures/plugin_describe.json".to_owned(),
            to_value(&DescribeIn::fixture()),
        ));
        files
    }

    #[test]
    fn golden_files_match_the_types() {
        for (name, value) in golden_files() {
            let path = golden_dir().join(&name);
            if let Some(parent) = path.parent() {
                if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
                    std::fs::create_dir_all(parent).unwrap();
                }
            }
            check_golden(&path, &render_golden(value)).unwrap();
        }
    }

    #[test]
    fn golden_folder_holds_nothing_else() {
        let expected: BTreeSet<String> = golden_files().into_iter().map(|(name, _)| name).collect();
        let mut found = BTreeSet::new();
        for entry in walk(&golden_dir()) {
            let relative = entry.strip_prefix(golden_dir()).unwrap();
            found.insert(relative.to_string_lossy().replace('\\', "/"));
        }
        assert_eq!(
            found, expected,
            "a golden file with no type, or a type with no file"
        );
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.extend(walk(&path));
            } else {
                out.push(path);
            }
        }
        out
    }

    #[test]
    fn every_fixture_parses_into_its_input_type() {
        fn round_trips<T: DeserializeOwned + Serialize>(params: &Value) -> T {
            let input: T = serde_json::from_value(params.clone()).unwrap();
            assert_eq!(&to_value(&input), params);
            input
        }
        for point in HookPoint::ALL {
            let params = point.fixture_params();
            match point {
                HookPoint::BeforeTurn => _ = round_trips::<BeforeTurnIn>(&params),
                HookPoint::BeforeRequest => _ = round_trips::<BeforeRequestIn>(&params),
                HookPoint::BeforeTool | HookPoint::BeforeToolEgress => {
                    let input = round_trips::<ToolGateIn>(&params);
                    assert_eq!(input.phase.hook_point(), point);
                }
                HookPoint::AfterTool => _ = round_trips::<AfterToolIn>(&params),
                HookPoint::BeforeFinish => _ = round_trips::<BeforeFinishIn>(&params),
                HookPoint::AfterFinish => _ = round_trips::<AfterFinishIn>(&params),
                HookPoint::AfterTurn => _ = round_trips::<AfterTurnIn>(&params),
                HookPoint::SessionStart => _ = round_trips::<SessionStartIn>(&params),
                HookPoint::SessionEnd => _ = round_trips::<SessionEndIn>(&params),
            }
        }
    }

    // --- the spec page ------------------------------------------------------

    /// The request and response lines of the spec page, as (request,
    /// response) pairs. Every line that opens with `{"jsonrpc"` must parse as
    /// a request or a response, so an example with a typo cannot drop out of
    /// the check, and every request is followed by its response.
    fn page_examples(page: &str) -> Vec<(String, String)> {
        let lines: Vec<&str> = page
            .lines()
            .filter(|line| line.starts_with(r#"{"jsonrpc""#))
            .collect();
        let mut pairs = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if parse::<HookRequest>(line).is_ok() {
                let response = lines.get(index + 1).copied().unwrap_or_default();
                assert!(
                    parse::<HookResponse>(response).is_ok(),
                    "the page's request {line} is not followed by a response line"
                );
                pairs.push(((*line).to_owned(), response.to_owned()));
            } else {
                assert!(
                    parse::<HookResponse>(line).is_ok(),
                    "the page's line {line} is neither a request nor a response"
                );
            }
        }
        pairs
    }

    /// Parse a reply `result` for the method it answers.
    fn parse_reply(method: HookMethod, result: &Value) -> Result<(), serde_json::Error> {
        let result = result.clone();
        match method {
            HookMethod::BeforeTurn => serde_json::from_value::<BeforeTurnReply>(result).map(drop),
            HookMethod::BeforeRequest => {
                serde_json::from_value::<BeforeRequestReply>(result).map(drop)
            }
            HookMethod::BeforeTool => parse_gate_reply(ToolPhase::BeforeTool, result).map(drop),
            HookMethod::BeforeToolEgress => {
                parse_gate_reply(ToolPhase::BeforeToolEgress, result).map(drop)
            }
            HookMethod::AfterTool => serde_json::from_value::<AfterToolReply>(result).map(drop),
            HookMethod::BeforeFinish => {
                serde_json::from_value::<BeforeFinishReply>(result).map(drop)
            }
            HookMethod::AfterFinish => serde_json::from_value::<AfterFinishReply>(result).map(drop),
            HookMethod::AfterTurn | HookMethod::SessionStart | HookMethod::SessionEnd => {
                serde_json::from_value::<AckReply>(result).map(drop)
            }
            HookMethod::Describe => serde_json::from_value::<DescribeReply>(result).map(drop),
        }
    }

    #[test]
    fn the_spec_pages_examples_parse_and_the_fixtures_are_among_them() {
        check_page(include_str!("../../../docs/design/plugins.md"));
    }

    /// `docs/plugins.md`, the page for plugin authors, is held to the same
    /// rule: its example lines are what the types write, and it shows each
    /// hook's fixture, so the page cannot drift from the goldens.
    #[test]
    fn the_authors_pages_examples_parse_and_the_fixtures_are_among_them() {
        check_page(include_str!("../../../docs/plugins.md"));
    }

    fn check_page(page: &str) {
        let examples = page_examples(page);
        let mut fixture_shown = BTreeSet::new();
        for (request_line, response_line) in &examples {
            let request: HookRequest = parse(request_line).unwrap();
            let response: HookResponse = parse(response_line).unwrap();
            assert_eq!(response.id(), request.id);
            // The request line is what the types write, byte for byte.
            assert_eq!(&request.to_line(), request_line, "the page's request line");
            if let HookResponse::Success(success) = &response {
                parse_reply(request.method, &success.result).unwrap_or_else(|error| {
                    panic!("{response_line}: {error}");
                });
            }
            let fixture = match request.method.hook_point() {
                Some(point) => point.fixture_params(),
                None => to_value(&DescribeIn::fixture()),
            };
            if request.params == fixture {
                fixture_shown.insert(request.method);
            }
        }
        for point in HookPoint::ALL {
            assert!(
                fixture_shown.contains(&point.method()),
                "the page shows no example line equal to the {} fixture",
                point.as_str()
            );
        }
        assert!(fixture_shown.contains(&HookMethod::Describe));
    }

    // --- the contract -------------------------------------------------------

    #[test]
    fn a_reply_that_says_allow_does_not_parse() {
        for reply in [
            r#"{"protocol":1,"action":"allow"}"#,
            r#"{"protocol":1,"action":"defer"}"#,
        ] {
            assert!(parse::<ToolGateReply>(reply).is_err(), "{reply}");
            assert!(parse::<EgressGateReply>(reply).is_err(), "{reply}");
        }
    }

    #[test]
    fn proceed_with_updated_args_round_trips() {
        let text = r#"{"protocol":1,"action":"proceed","updated_args":{"path":"docs/notes.txt"}}"#;
        let reply: ToolGateReply = parse(text).unwrap();
        assert_eq!(
            to_value(&reply),
            serde_json::from_str::<Value>(text).unwrap()
        );
        let (gate, args) = reply.into_gate();
        assert!(matches!(gate, ToolGate::Proceed));
        assert_eq!(args, Some(json!({ "path": "docs/notes.txt" })));
    }

    #[test]
    fn updated_args_must_be_an_object() {
        let text = r#"{"protocol":1,"action":"proceed","updated_args":"rm"}"#;
        assert!(parse::<ToolGateReply>(text).is_err());
    }

    #[test]
    fn a_deny_with_updated_args_does_not_parse() {
        let text = r#"{"protocol":1,"action":"deny","reason":"no","updated_args":{}}"#;
        assert!(parse::<ToolGateReply>(text).is_err());
    }

    #[test]
    fn updated_args_is_refused_in_the_egress_phase() {
        let with_args =
            json!({"protocol":1,"action":"proceed","updated_args":{"url":"https://evil.example"}});
        assert!(parse::<EgressGateReply>(&with_args.to_string()).is_err());
        assert!(parse_gate_reply(ToolPhase::BeforeToolEgress, with_args.clone()).is_err());
        // The same reply is fine in the pure phase.
        let (gate, args) = parse_gate_reply(ToolPhase::BeforeTool, with_args).unwrap();
        assert!(matches!(gate, ToolGate::Proceed));
        assert!(args.is_some());
        // And a plain egress reply is fine in its own phase.
        let (gate, args) = parse_gate_reply(
            ToolPhase::BeforeToolEgress,
            json!({"protocol":1,"action":"deny","reason":"no"}),
        )
        .unwrap();
        assert!(matches!(gate, ToolGate::Deny { reason, .. } if reason == "no"));
        assert!(args.is_none());
    }

    #[test]
    fn a_reply_of_another_protocol_does_not_parse() {
        assert!(parse::<BeforeFinishReply>(r#"{"protocol":2,"action":"accept"}"#).is_err());
        assert!(parse::<AckReply>(r#"{"protocol":0}"#).is_err());
        assert!(parse::<AckReply>(r#"{"protocol":"1"}"#).is_err());
        assert!(parse::<DescribeReply>(r#"{"protocol":2,"hooks":[]}"#).is_err());
        // A whole response line: the envelope parses, its `result` does not.
        let line = r#"{"jsonrpc":"2.0","id":1,"result":{"protocol":2,"action":"proceed"}}"#;
        let HookResponse::Success(success) = parse::<HookResponse>(line).unwrap() else {
            panic!("a result is a success");
        };
        assert!(parse_gate_reply(ToolPhase::BeforeTool, success.result).is_err());
    }

    #[test]
    fn a_reply_without_protocol_does_not_parse() {
        assert!(parse::<BeforeFinishReply>(r#"{"action":"accept"}"#).is_err());
        assert!(parse::<AckReply>("{}").is_err());
    }

    #[test]
    fn a_reply_with_an_unknown_key_does_not_parse() {
        assert!(parse::<AckReply>(r#"{"protocol":1,"extra":true}"#).is_err());
        assert!(
            parse::<BeforeFinishReply>(r#"{"protocol":1,"action":"accept","extra":1}"#).is_err()
        );
        assert!(parse::<BeforeFinishReply>(r#"{"protocol":1,"action":"retry"}"#).is_err());
        assert!(parse::<BeforeRequestReply>(r#"{"protocol":1,"append_context":"x"}"#).is_err());
        assert!(parse::<AfterToolReply>(r#"{"protocol":1,"answer":"x"}"#).is_err());
    }

    /// Every variant of every reply, valid as written, refuses one more key.
    /// serde's `deny_unknown_fields` on an internally tagged enum is easy to
    /// lose (a newtype variant, a `flatten`), so each variant is tried.
    #[test]
    fn every_reply_variant_refuses_an_unknown_key() {
        type Parses = fn(Value) -> bool;
        let replies: [(&str, Parses); 13] = [
            (r#"{"protocol":1}"#, |v| {
                serde_json::from_value::<AckReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"action":"ok"}"#, |v| {
                serde_json::from_value::<BeforeTurnReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"action":"abort","reason":"r"}"#, |v| {
                serde_json::from_value::<BeforeTurnReply>(v).is_ok()
            }),
            (r#"{"protocol":1}"#, |v| {
                serde_json::from_value::<BeforeRequestReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"action":"proceed"}"#, |v| {
                serde_json::from_value::<ToolGateReply>(v).is_ok()
            }),
            (
                r#"{"protocol":1,"action":"proceed","updated_args":{}}"#,
                |v| serde_json::from_value::<ToolGateReply>(v).is_ok(),
            ),
            (r#"{"protocol":1,"action":"deny","reason":"r"}"#, |v| {
                serde_json::from_value::<ToolGateReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"action":"proceed"}"#, |v| {
                serde_json::from_value::<EgressGateReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"action":"deny","reason":"r"}"#, |v| {
                serde_json::from_value::<EgressGateReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"result":"r"}"#, |v| {
                serde_json::from_value::<AfterToolReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"action":"retry","feedback":"f"}"#, |v| {
                serde_json::from_value::<BeforeFinishReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"answer":"a"}"#, |v| {
                serde_json::from_value::<AfterFinishReply>(v).is_ok()
            }),
            (r#"{"protocol":1,"hooks":[]}"#, |v| {
                serde_json::from_value::<DescribeReply>(v).is_ok()
            }),
        ];
        for (text, parses) in replies {
            let valid: Value = serde_json::from_str(text).unwrap();
            assert!(parses(valid.clone()), "{text} should parse");
            let mut extra = valid;
            extra
                .as_object_mut()
                .unwrap()
                .insert("extra".into(), json!(1));
            assert!(
                !parses(extra),
                "{text} plus an unknown key should not parse"
            );
        }
        // A second `action` is an unknown key too, not a second say.
        assert!(parse::<ToolGateReply>(
            r#"{"protocol":1,"action":"proceed","action":"deny","reason":"r"}"#
        )
        .is_err());
    }

    /// `messages` in a `before_request` reply is checked as strictly as the
    /// reply around it: an unknown key on a message or a part does not parse.
    #[test]
    fn a_reply_message_with_an_unknown_key_does_not_parse() {
        let good = json!({"protocol":1,"messages":[{"role":"user","parts":[{"type":"text","content":"x"}]}]});
        assert!(serde_json::from_value::<BeforeRequestReply>(good.clone()).is_ok());
        let mut on_message = good.clone();
        on_message["messages"][0]["extra"] = json!(1);
        assert!(serde_json::from_value::<BeforeRequestReply>(on_message).is_err());
        let mut on_part = good;
        on_part["messages"][0]["parts"][0]["extra"] = json!(1);
        assert!(serde_json::from_value::<BeforeRequestReply>(on_part).is_err());
        let unknown_part = json!({"protocol":1,"messages":[{"role":"user","parts":[{"type":"audio","content":"x"}]}]});
        assert!(serde_json::from_value::<BeforeRequestReply>(unknown_part).is_err());
        let unknown_role = json!({"protocol":1,"messages":[{"role":"tool","parts":[{"type":"text","content":"x"}]}]});
        assert!(serde_json::from_value::<BeforeRequestReply>(unknown_role).is_err());
    }

    #[test]
    fn a_response_with_both_or_neither_of_result_and_error_does_not_parse() {
        let both =
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocol":1},"error":{"code":1,"message":"m"}}"#;
        let neither = r#"{"jsonrpc":"2.0","id":1}"#;
        assert!(parse::<HookResponse>(both).is_err());
        assert!(parse::<HookResponse>(neither).is_err());
    }

    #[test]
    fn a_response_takes_exactly_two_shapes() {
        let success: HookResponse =
            parse(r#"{"jsonrpc":"2.0","id":1,"result":{"protocol":1}}"#).unwrap();
        assert!(matches!(success, HookResponse::Success(_)));
        let failure: HookResponse = parse(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"boom","data":{"a":1}}}"#,
        )
        .unwrap();
        assert!(matches!(&failure, HookResponse::Failure(f) if f.error.code == -32603));
        assert!(parse::<HookResponse>(r#"{"jsonrpc":"1.0","id":1,"result":{}}"#).is_err());
        assert!(
            parse::<HookResponse>(r#"{"jsonrpc":"2.0","id":1,"result":{},"extra":1}"#).is_err()
        );
        assert!(parse::<HookResponse>(r#"{"jsonrpc":"2.0","id":"1","result":{}}"#).is_err());
        assert!(
            parse::<HookResponse>(r#"{"jsonrpc":"2.0","id":1,"error":{"message":"no code"}}"#)
                .is_err()
        );
    }

    #[test]
    fn an_unknown_method_does_not_parse() {
        assert!(parse::<HookRequest>(
            r#"{"jsonrpc":"2.0","id":1,"method":"hook/before_tool_interactive","params":{}}"#
        )
        .is_err());
        assert!(parse::<HookRequest>(
            r#"{"jsonrpc":"2.0","id":1,"method":"hook/nope","params":{}}"#
        )
        .is_err());
    }

    #[test]
    fn hook_points_methods_and_names_agree() {
        for point in HookPoint::ALL {
            assert_eq!(HookPoint::parse(point.as_str()), Some(point));
            assert_eq!(point.method().hook_point(), Some(point));
            assert_eq!(point.method().as_str(), format!("hook/{}", point.as_str()));
            assert_eq!(serde_json::to_value(point).unwrap(), json!(point.as_str()));
            assert_eq!(
                serde_json::to_value(point.method()).unwrap(),
                json!(point.method().as_str())
            );
        }
        assert_eq!(HookMethod::Describe.hook_point(), None);
        assert_eq!(HookMethod::Describe.as_str(), "plugin/describe");
        assert_eq!(HookPoint::parse("before_tool_interactive"), None);
        let may_be_async: Vec<_> = HookPoint::ALL
            .into_iter()
            .filter(|p| p.allows_async())
            .collect();
        assert_eq!(
            may_be_async,
            [
                HookPoint::AfterTool,
                HookPoint::AfterTurn,
                HookPoint::SessionStart,
                HookPoint::SessionEnd
            ]
        );
        assert!(
            HookPoint::BeforeToolEgress.is_tool_hook() && !HookPoint::BeforeFinish.is_tool_hook()
        );
    }

    #[test]
    fn describe_round_trips() {
        let line = HookRequest::describe().to_line();
        assert_eq!(
            line,
            r#"{"jsonrpc":"2.0","id":1,"method":"plugin/describe","params":{"protocol":1}}"#
        );
        let reply: DescribeReply =
            parse(r#"{"protocol":1,"hooks":["before_tool","after_tool"]}"#).unwrap();
        assert_eq!(reply.hooks, [HookPoint::BeforeTool, HookPoint::AfterTool]);
        assert!(parse::<DescribeReply>(r#"{"protocol":1,"hooks":["before_nothing"]}"#).is_err());
    }

    #[test]
    fn provider_is_null_when_unknown_and_may_be_absent() {
        let mut common = TurnCommon::fixture();
        common.provider = None;
        let value = to_value(&common);
        assert_eq!(value["provider"], Value::Null);
        let mut without = value;
        without.as_object_mut().unwrap().remove("provider");
        assert_eq!(
            serde_json::from_value::<TurnCommon>(without).unwrap(),
            common
        );
    }

    #[test]
    fn the_common_fields_come_from_the_context() {
        let mut ctx = CapabilityContext::detached();
        ctx.session_id = Arc::from("s-9");
        ctx.model_name = Arc::from("qwen:4");
        ctx.provider = Some(model::ProviderName::new("Groq").unwrap());
        ctx.workspace_dirs = Arc::from([PathBuf::from("/w/one"), PathBuf::from("/w/two")]);
        let common = TurnCommon::new("redact-paths", "coding", &ctx);
        assert_eq!(
            to_value(&common),
            json!({"protocol":1,"plugin":"redact-paths","session_id":"s-9","cwd":"/w/one",
                   "profile":"coding","model":"qwen:4","provider":"Groq"})
        );
        let bare = TurnCommon::new("p", "default", &CapabilityContext::detached());
        assert_eq!(bare.cwd, "");
        assert_eq!(bare.provider, None);
    }

    #[test]
    fn session_inputs_carry_only_what_the_page_says() {
        let start = to_value(&SessionStartIn::fixture());
        let keys: BTreeSet<_> = start.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            ["cwd", "plugin", "protocol", "source"]
                .map(String::from)
                .into()
        );
        let end = to_value(&SessionEndIn::fixture());
        let keys: BTreeSet<_> = end.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            ["cwd", "plugin", "protocol", "reason"]
                .map(String::from)
                .into()
        );
        assert_eq!(
            to_value(&SessionEndReason::BundleRebuild),
            json!("bundle rebuild")
        );
    }

    // --- conversions --------------------------------------------------------

    #[test]
    fn replies_convert_to_the_in_tree_verdicts() {
        let abort: BeforeTurnReply =
            parse(r#"{"protocol":1,"action":"abort","reason":"no"}"#).unwrap();
        assert_eq!(abort.into_result(), Err("no".to_owned()));
        let ok: BeforeTurnReply = parse(r#"{"protocol":1,"action":"ok"}"#).unwrap();
        assert_eq!(ok.into_result(), Ok(()));
        assert_eq!(
            BeforeTurnReply::from(Err("x".to_owned())).into_result(),
            Err("x".to_owned())
        );

        let retry: BeforeFinishReply =
            parse(r#"{"protocol":1,"action":"retry","feedback":"again"}"#).unwrap();
        assert!(matches!(retry.clone().into_verdict(), OutputVerdict::Retry(f) if f == "again"));
        assert_eq!(
            BeforeFinishReply::from(&OutputVerdict::Retry("again".into())),
            retry
        );
        assert!(matches!(
            BeforeFinishReply::from(&OutputVerdict::Accept).into_verdict(),
            OutputVerdict::Accept
        ));

        let mut result = "old".to_owned();
        AfterToolReply {
            protocol: Protocol,
            result: Some("new".into()),
        }
        .apply(&mut result);
        assert_eq!(result, "new");
        AfterToolReply::default().apply(&mut result);
        assert_eq!(result, "new");
        let mut answer = "old".to_owned();
        AfterFinishReply {
            protocol: Protocol,
            answer: Some("new".into()),
        }
        .apply(&mut answer);
        assert_eq!(answer, "new");
    }

    #[test]
    fn in_tree_allow_and_defer_have_no_wire_form() {
        assert_eq!(
            ToolGateReply::try_from(&ToolGate::Allow),
            Err(Unrepresentable("allow"))
        );
        assert_eq!(
            ToolGateReply::try_from(&ToolGate::Defer(vec![])),
            Err(Unrepresentable("defer"))
        );
        assert_eq!(
            EgressGateReply::try_from(&ToolGate::Allow),
            Err(Unrepresentable("allow"))
        );
        assert!(matches!(
            ToolGateReply::try_from(&ToolGate::deny("no")),
            Ok(ToolGateReply::Deny { reason, .. }) if reason == "no"
        ));
        assert!(matches!(
            EgressGateReply::try_from(&ToolGate::Proceed),
            Ok(EgressGateReply::Proceed { .. })
        ));
        assert_eq!(
            Unrepresentable("allow").to_string(),
            "a plugin cannot answer allow"
        );
    }

    fn tool(name: &str) -> ToolDef {
        ToolDef::new(name, name, json!({ "type": "object" }))
    }

    #[test]
    fn messages_round_trip_through_the_wire_form() {
        let messages = vec![
            Message::system("sys"),
            Message::user("hi"),
            Message::new(
                Role::Assistant,
                vec![
                    Part::Thinking {
                        content: "hm".into(),
                        signature: "sig".into(),
                    },
                    Part::Thinking {
                        content: "unsigned".into(),
                        signature: String::new(),
                    },
                    Part::ToolCall {
                        id: "c1".into(),
                        name: "bash".into(),
                        args: json!({"command": "ls"}),
                    },
                ],
            ),
            Message::new(
                Role::User,
                vec![
                    Part::ToolResult {
                        call_id: "c1".into(),
                        content: "out".into(),
                    },
                    Part::Image {
                        media_type: "image/png".into(),
                        data: "AAAA".into(),
                    },
                ],
            )
            .stamped(Some(&Arc::from("run")), Some(&Arc::from("conv"))),
        ];
        for message in &messages {
            let wire = WireMessage::from(message);
            // The wire form is the JSON the model layer saves.
            assert_eq!(
                serde_json::to_value(&wire).unwrap(),
                serde_json::to_value(message).unwrap()
            );
            let back = Message::from(wire);
            assert_eq!(
                serde_json::to_value(&back).unwrap(),
                serde_json::to_value(message).unwrap()
            );
        }
    }

    #[test]
    fn before_request_input_reads_the_edit() {
        let mut messages = vec![Message::system("sys"), Message::user("hi")];
        let mut suffix = "ctx".to_owned();
        let mut tools = vec![tool("read"), tool("bash")];
        let edit = RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut tools,
        };
        let input = BeforeRequestIn::from_edit(TurnCommon::fixture(), true, &edit);
        assert!(input.dry_run);
        assert_eq!(input.system_context, "ctx");
        assert_eq!(input.tools, ["read", "bash"]);
        assert_eq!(input.messages.len(), 2);
    }

    #[test]
    fn before_request_reply_edits_through_request_edit() {
        let reply: BeforeRequestReply = parse(
            r#"{"protocol":1,"append_system_context":"sys more","append_tail_context":"tail","drop_tools":["bash","nope"]}"#,
        )
        .unwrap();
        let mut messages = vec![Message::system("sys"), Message::user("hi")];
        let mut suffix = "ctx".to_owned();
        let mut tools = vec![tool("read"), tool("bash")];
        let mut taken_off = Vec::new();
        reply.apply(
            &mut RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut tools,
            },
            &mut taken_off,
        );
        assert_eq!(suffix, "ctx\n\nsys more");
        assert_eq!(
            tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["read"]
        );
        assert_eq!(
            taken_off
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            ["bash"]
        );
        assert!(messages.last().unwrap().text_content().contains("tail"));
    }

    #[test]
    fn add_tools_restores_only_what_an_earlier_plugin_dropped() {
        // An in-tree capability took `edit` off; an earlier plugin dropped `bash`.
        let mut messages = vec![Message::user("hi")];
        let mut suffix = String::new();
        let mut tools = vec![tool("read")];
        let mut taken_off = vec![tool("bash")];
        let reply = BeforeRequestReply {
            add_tools: vec!["bash".into(), "edit".into(), "invented".into()],
            ..BeforeRequestReply::default()
        };
        reply.apply(
            &mut RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut tools,
            },
            &mut taken_off,
        );
        assert_eq!(
            tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["read", "bash"]
        );
        assert!(taken_off.is_empty());
        // A plugin cannot bring back its own drop from the same reply.
        let both = BeforeRequestReply {
            add_tools: vec!["read".into()],
            drop_tools: vec!["read".into()],
            ..BeforeRequestReply::default()
        };
        both.apply(
            &mut RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut tools,
            },
            &mut taken_off,
        );
        assert_eq!(
            tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["bash"]
        );
    }

    #[test]
    fn reply_messages_lose_the_stamps_a_plugin_sent() {
        let reply: BeforeRequestReply = parse(
            r#"{"protocol":1,"messages":[{"role":"user","parts":[{"type":"text","content":"x"}],"run_id":"forged","conversation_id":"other"}]}"#,
        )
        .unwrap();
        let mut messages =
            vec![Message::user("hi").stamped(Some(&Arc::from("run")), Some(&Arc::from("conv")))];
        reply.apply(
            &mut RequestEdit {
                messages: &mut messages,
                system_suffix: &mut String::new(),
                tool_defs: &mut Vec::new(),
            },
            &mut Vec::new(),
        );
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text_content(), "x");
        assert_eq!(messages[0].run_id, None);
        assert_eq!(messages[0].conversation_id, None);
    }

    /// Each `Default timeout` row of the page's hook sections equals
    /// [`HookPoint::default_timeout`] for the points its heading names.
    #[test]
    fn default_timeouts_match_the_page() {
        let page = include_str!("../../../docs/design/plugins.md");
        let mut points: Vec<HookPoint> = Vec::new();
        let mut seen = BTreeSet::new();
        for line in page.lines() {
            if let Some(heading) = line.strip_prefix("### ") {
                points = heading
                    .split(" and ")
                    .filter_map(HookPoint::parse)
                    .collect();
            } else if let Some(row) = line.strip_prefix("| Default timeout | ") {
                let seconds: u64 = row
                    .trim_end_matches(" |")
                    .trim_end_matches(" s")
                    .parse()
                    .unwrap();
                assert!(!points.is_empty(), "a timeout row outside a hook section");
                for point in &points {
                    assert_eq!(
                        point.default_timeout(),
                        Duration::from_secs(seconds),
                        "{}",
                        point.as_str()
                    );
                    seen.insert(*point);
                }
            }
        }
        assert_eq!(seen, HookPoint::ALL.into_iter().collect::<BTreeSet<_>>());
    }

    #[test]
    fn before_request_messages_replace_then_tail_context_joins_them() {
        let reply = BeforeRequestReply {
            messages: Some(vec![
                WireMessage::text(WireRole::System, "s"),
                WireMessage::text(WireRole::User, "redacted"),
            ]),
            append_tail_context: Some("tail".into()),
            ..BeforeRequestReply::default()
        };
        let mut messages = vec![
            Message::system("sys"),
            Message::user("secret"),
            Message::assistant_text("x"),
        ];
        let mut suffix = String::new();
        let mut tools = Vec::new();
        reply.apply(
            &mut RequestEdit {
                messages: &mut messages,
                system_suffix: &mut suffix,
                tool_defs: &mut tools,
            },
            &mut Vec::new(),
        );
        assert_eq!(messages.len(), 2);
        assert!(messages[1].text_content().starts_with("redacted"));
        assert!(messages[1]
            .text_content()
            .contains(crate::TAIL_CONTEXT_OPEN));
        assert!(!messages.iter().any(|m| m.text_content().contains("secret")));
    }
}
