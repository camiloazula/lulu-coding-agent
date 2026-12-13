//! Hook points and methods: where a plugin's hook runs, and the JSON-RPC
//! method each point is called by.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::inputs::{
    AfterFinishIn, AfterToolIn, AfterTurnIn, BeforeFinishIn, BeforeRequestIn, BeforeTurnIn,
    SessionEndIn, SessionStartIn, ToolGateIn, ToolPhase,
};

/// A point in a turn where a plugin's hook runs: the in-tree hooks, less
/// the interactive phase, which no plugin takes part in.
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

pub(super) fn to_value<T: Serialize>(value: &T) -> Value {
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
