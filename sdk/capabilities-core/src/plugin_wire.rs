//! The wire contract between lulu and a plugin's hook program: one input and
//! one reply type per hook point, and the JSON-RPC 2.0 envelope they travel in.
//!
//! The page `docs/design/plugins.md` is the spec; these types are what it
//! describes, and their derived JSON Schemas under `golden/plugin_wire/` are
//! the plugin API. A hook has exactly the power of the in-tree hook (its hook
//! trait's method) of the same name: the reply types can say only what
//! [`RequestEdit`](crate::RequestEdit), [`ToolGate`](crate::ToolGate) and
//! [`OutputVerdict`](crate::OutputVerdict) can. `allow` and `defer` are not
//! representable, so a plugin can make a call stricter and never grant it.
//!
//! Every input and every reply carries `protocol` ([`Protocol`], `1`). Replies refuse unknown fields and their enums are closed.
//!
//! Nothing here runs a process or reads a file: the runner is
//! `capability-plugins`. This module is the vocabulary.

mod envelope;
mod hook_points;
mod inputs;
mod messages;
mod replies;

pub use crate::lifecycle::{SessionEndReason, SessionSource};
pub use envelope::{
    DescribeIn, DescribeReply, HookFailure, HookRequest, HookResponse, HookSuccess, JsonRpc,
    Protocol, RpcError, PROTOCOL,
};
pub use hook_points::{HookMethod, HookPoint};
pub use inputs::{
    AfterFinishIn, AfterToolIn, AfterTurnIn, BeforeFinishIn, BeforeRequestIn, BeforeTurnIn,
    SessionEndIn, SessionStartIn, ToolGateIn, ToolPhase, TurnCommon,
};
pub use messages::{WireMessage, WirePart, WireRole};
pub use replies::{
    parse_gate_reply, AckReply, AfterFinishReply, AfterToolReply, BeforeFinishReply,
    BeforeRequestReply, BeforeTurnReply, EgressGateReply, ToolGateReply, Unrepresentable,
};

#[cfg(test)]
mod tests;
