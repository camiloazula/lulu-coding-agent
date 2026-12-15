//! Resuming a run that ended deferred.
//!
//! A deferred run ends on an assistant message whose tool calls are not all
//! answered: the calls before the first deferral ran and their results follow
//! in a user message; the rest have none. A resumed run takes that history
//! unchanged plus the caller's decisions, runs the unanswered calls (against
//! their original ids, through the same gates) as its first step, appends
//! their results as a NEW user message, and then continues the model loop as
//! usual. The caller-supplied history is never rewritten, so both routes to a
//! decision produce the same transcript shape except that a resumed batch's
//! results may be split across two consecutive user messages, which every
//! provider accepts.
//!
//! A deferral never coincides with a structured `_return_output` call: that
//! terminal call answers every call of its turn itself, before any tool is
//! dispatched.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

use model::{CallDecision, Message, Part, ResumeDecision, Role};

use crate::run::close::LoopNext;
use crate::run::open::open_run::OpenRun;
use crate::run::stream::StreamedCall;
use crate::run::tools::tool_batch::settle_batch;
use crate::run::tools::tool_calls::run_tool_calls;
use crate::run::{Deps, RunError};

/// One unanswered tool call at the end of a history.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::run) struct PendingCall {
    pub(in crate::run) id: String,
    pub(super) name: String,
    pub(super) args: serde_json::Value,
}

/// A validated resume: the calls to run, in the model's order, and the
/// caller's decision for each call it answered.
#[derive(Debug)]
pub(in crate::run) struct ResumePlan {
    pub(in crate::run) calls: Vec<PendingCall>,
    pub(in crate::run) decisions: HashMap<String, ResumeDecision>,
}

/// The tool calls of the history's last assistant message that no later
/// message answers, in order. Only tool-result messages may follow that
/// assistant message; anything else means the conversation moved on and
/// nothing is pending.
pub(in crate::run) fn pending_calls(history: &[Message]) -> Vec<PendingCall> {
    let mut answered: HashSet<&str> = HashSet::new();
    for message in history.iter().rev() {
        match message.role {
            Role::User => {
                for part in &message.parts {
                    let Part::ToolResult { call_id, .. } = part else {
                        return Vec::new();
                    };
                    answered.insert(call_id.as_str());
                }
            }
            Role::Assistant => {
                return message
                    .parts
                    .iter()
                    .filter_map(|part| match part {
                        Part::ToolCall { id, name, args } if !answered.contains(id.as_str()) => {
                            Some(PendingCall {
                                id: id.clone(),
                                name: name.clone(),
                                args: args.clone(),
                            })
                        }
                        _ => None,
                    })
                    .collect();
            }
            Role::System => return Vec::new(),
        }
    }
    Vec::new()
}

/// Check `decisions` against the history's pending calls. Every decision
/// must name a pending call, at most once. A pending call without a decision
/// is allowed: it goes through the gates again (and may defer again).
pub(in crate::run) fn plan_resume(
    history: &[Message],
    decisions: Vec<CallDecision>,
) -> Result<ResumePlan, RunError> {
    let calls = pending_calls(history);
    if calls.is_empty() {
        return Err(RunError::Resume(
            "the history does not end on unanswered tool calls".to_string(),
        ));
    }
    let mut by_id = HashMap::new();
    for CallDecision { call_id, decision } in decisions {
        if !calls.iter().any(|call| call.id == call_id) {
            return Err(RunError::Resume(format!(
                "no unanswered tool call has id `{call_id}`"
            )));
        }
        if by_id.insert(call_id.clone(), decision).is_some() {
            return Err(RunError::Resume(format!(
                "more than one decision for tool call `{call_id}`"
            )));
        }
    }
    Ok(ResumePlan {
        calls,
        decisions: by_id,
    })
}

/// The resumed run's first step: run the pending calls with the caller's
/// decisions exactly as the loop runs a model's batch, then settle it
/// (results, guards, a further deferral), and go round again unless that
/// ended the run.
pub(in crate::run) async fn run_resumed_calls<D: Deps>(
    run: &mut OpenRun<'_, D>,
    plan: &ResumePlan,
) -> LoopNext {
    let iteration_n = run.state.begin_iteration();
    let span = tracing::info_span!(
        "agent.resume",
        iteration.n = iteration_n,
        resume.calls = plan.calls.len(),
        resume.decisions = plan.decisions.len(),
        mlflow.spanType = "AGENT",
    );
    // A history that holds an id twice runs each with the last call of
    // that id, as the maps by id this was built from did.
    let calls: Vec<StreamedCall> = plan
        .calls
        .iter()
        .map(|call| {
            let last = plan
                .calls
                .iter()
                .rfind(|other| other.id == call.id)
                .unwrap_or(call);
            StreamedCall::whole(call.id.clone(), last.name.clone(), last.args.to_string())
        })
        .collect();
    let batch = run_tool_calls(run, &calls, &plan.decisions, &span).await;
    match settle_batch(run, batch).await {
        ControlFlow::Break(next) => next,
        ControlFlow::Continue(()) => LoopNext::Again,
    }
}

#[cfg(test)]
mod tests;
