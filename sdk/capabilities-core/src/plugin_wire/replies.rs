//! Replies: what a hook may answer at each point, and how an answer becomes
//! the in-tree verdict.

use model::{Message, ToolDef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::envelope::Protocol;
use super::inputs::ToolPhase;
use super::messages::WireMessage;
use crate::{OutputVerdict, RequestEdit, ToolGate};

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
    /// Why the turn ends, when the hook ends it; `None` lets it run.
    #[must_use]
    pub fn abort_reason(self) -> Option<String> {
        match self {
            Self::Ok { .. } => None,
            Self::Abort { reason, .. } => Some(reason),
        }
    }

    /// The reply that ends the turn for `reason`, or lets it run on `None`:
    /// the other way of [`Self::abort_reason`].
    #[must_use]
    pub fn from_abort_reason(reason: Option<String>) -> Self {
        match reason {
            None => Self::Ok { protocol: Protocol },
            Some(reason) => Self::Abort {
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
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "a plugin cannot answer {}", self.0)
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
