//! A permission request to the editor, and its wait against the turn's
//! events.

use std::collections::VecDeque;
use std::future::Future;
use std::time::Instant;

use super::super::{mpsc, AgentEvent, ApprovalAnswer, Result};
use super::is_terminal_event;

/// What an `AgentEvent::ApprovalRequest` asks the editor about.
pub(crate) struct PermissionAsk {
    pub(crate) tool_name: String,
    /// The call as a person reads it: the title of its `tool_call`.
    pub(crate) title: String,
    pub(crate) args: serde_json::Value,
    pub(crate) call_id: String,
    pub(crate) session_rule: Option<String>,
    /// What made the gate judge the call risky: a line of the request's
    /// content for each (`present::risk_row`).
    pub(crate) findings: Vec<agent::model::RiskFinding>,
}

pub(crate) enum PermissionResolution {
    Client(Result<ApprovalAnswer>),
    Terminal(AgentEvent),
    ChannelClosed,
}

/// Await the editor's permission decision and the agent terminal stream at
/// the same time. The agent can terminate independently when `session/cancel`
/// arrives; waiting only on the client request would otherwise wedge the ACP
/// prompt until the permission dialog eventually answered.
pub(crate) async fn wait_for_permission_or_terminal(
    permission: impl Future<Output = Result<ApprovalAnswer>>,
    rx: &mut mpsc::Receiver<AgentEvent>,
    held: &mut VecDeque<(AgentEvent, Instant)>,
) -> PermissionResolution {
    tokio::pin!(permission);
    loop {
        tokio::select! {
            result = &mut permission => return PermissionResolution::Client(result),
            event = rx.recv() => match event {
                Some(event) if is_terminal_event(&event) => {
                    return PermissionResolution::Terminal(event);
                }
                // What the run sends while it waits (a hook's word) is kept
                // for after the answer, never lost, with when it arrived.
                Some(event) => held.push_back((event, Instant::now())),
                None => return PermissionResolution::ChannelClosed,
            }
        }
    }
}
