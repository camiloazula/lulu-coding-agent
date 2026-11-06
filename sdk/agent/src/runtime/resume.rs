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

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use model::{CallDecision, Decision, Message, Part, Role};

use super::run_state::RunState;
use super::turn_history::TurnHistory;
use super::{AgentError, RunEvent, Runner};

/// One unanswered tool call at the end of a history.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PendingCall {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) args: serde_json::Value,
}

/// A validated resume: the calls to run, in the model's order, and the
/// caller's decision for each call it answered.
#[derive(Debug)]
pub(super) struct ResumePlan {
    pub(super) calls: Vec<PendingCall>,
    pub(super) decisions: HashMap<String, Decision>,
}

/// The tool calls of the history's last assistant message that no later
/// message answers, in order. Only tool-result messages may follow that
/// assistant message; anything else means the conversation moved on and
/// nothing is pending.
pub(super) fn pending_calls(history: &[Message]) -> Vec<PendingCall> {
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
pub(super) fn plan_resume(
    history: &[Message],
    decisions: Vec<CallDecision>,
) -> Result<ResumePlan, AgentError> {
    let calls = pending_calls(history);
    if calls.is_empty() {
        return Err(AgentError::Resume(
            "the history does not end on unanswered tool calls".to_string(),
        ));
    }
    let mut by_id = HashMap::new();
    for CallDecision { call_id, decision } in decisions {
        if !calls.iter().any(|call| call.id == call_id) {
            return Err(AgentError::Resume(format!(
                "no unanswered tool call has id `{call_id}`"
            )));
        }
        if by_id.insert(call_id.clone(), decision).is_some() {
            return Err(AgentError::Resume(format!(
                "more than one decision for tool call `{call_id}`"
            )));
        }
    }
    Ok(ResumePlan {
        calls,
        decisions: by_id,
    })
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// The resumed run's first step: run the pending calls with the caller's
    /// decisions exactly as the loop runs a model's batch, then settle it
    /// (results, guards, a further deferral). `Break` ends the run.
    pub(super) async fn run_resumed_calls(
        &self,
        deps: &D,
        state: &mut RunState,
        history: &mut TurnHistory,
        plan: &ResumePlan,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> ControlFlow<()> {
        let iteration_n = state.begin_iteration();
        let span = tracing::info_span!(
            "agent.resume",
            iteration.n = iteration_n,
            resume.calls = plan.calls.len(),
            resume.decisions = plan.decisions.len(),
            mlflow.spanType = "AGENT",
        );
        let order: Vec<String> = plan.calls.iter().map(|call| call.id.clone()).collect();
        let names: HashMap<String, String> = plan
            .calls
            .iter()
            .map(|call| (call.id.clone(), call.name.clone()))
            .collect();
        let args: HashMap<String, String> = plan
            .calls
            .iter()
            .map(|call| (call.id.clone(), call.args.to_string()))
            .collect();
        let batch = self
            .run_tool_calls(
                deps,
                iteration_n,
                &state.total_usage,
                &span,
                tx,
                &order,
                &names,
                &args,
                &mut state.call_counts,
                &mut state.result_seen,
                &mut state.work_ledger,
                &mut state.gathering,
                &mut state.edit_streaks,
                &state.run_id,
                &plan.decisions,
            )
            .await;
        self.settle_batch(state, history, batch, tx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str) -> Part {
        Part::ToolCall {
            id: id.into(),
            name: "write".into(),
            args: serde_json::json!({"n": id}),
        }
    }

    fn result(id: &str) -> Part {
        Part::ToolResult {
            call_id: id.into(),
            content: "ok".into(),
        }
    }

    fn ids(calls: &[PendingCall]) -> Vec<&str> {
        calls.iter().map(|call| call.id.as_str()).collect()
    }

    fn decide(id: &str) -> CallDecision {
        CallDecision {
            call_id: id.into(),
            decision: Decision::Approve,
        }
    }

    #[test]
    fn every_call_of_a_trailing_assistant_message_is_pending() {
        let history = vec![
            Message::user("go"),
            Message::new(Role::Assistant, vec![call("a"), call("b")]),
        ];
        let pending = pending_calls(&history);
        assert_eq!(ids(&pending), ["a", "b"]);
        assert_eq!(pending[0].args, serde_json::json!({"n": "a"}));
    }

    #[test]
    fn answered_calls_are_not_pending_even_across_messages() {
        let history = vec![
            Message::user("go"),
            Message::new(Role::Assistant, vec![call("a"), call("b"), call("c")]),
            Message::new(Role::User, vec![result("a")]),
            Message::new(Role::User, vec![result("c")]),
        ];
        assert_eq!(ids(&pending_calls(&history)), ["b"]);
    }

    #[test]
    fn nothing_is_pending_once_the_conversation_moved_on() {
        let finished = vec![Message::user("go"), Message::assistant_text("done")];
        assert!(pending_calls(&finished).is_empty());
        let all_answered = vec![
            Message::new(Role::Assistant, vec![call("a")]),
            Message::new(Role::User, vec![result("a")]),
        ];
        assert!(pending_calls(&all_answered).is_empty());
        let new_prompt = vec![
            Message::new(Role::Assistant, vec![call("a")]),
            Message::user("never mind"),
        ];
        assert!(pending_calls(&new_prompt).is_empty());
        assert!(pending_calls(&[]).is_empty());
    }

    #[test]
    fn a_resume_rejects_a_history_with_nothing_pending() {
        let history = vec![Message::user("go"), Message::assistant_text("done")];
        let error = plan_resume(&history, vec![decide("a")]).unwrap_err();
        assert!(matches!(error, AgentError::Resume(_)), "{error}");
    }

    #[test]
    fn a_resume_rejects_unknown_and_duplicate_decisions() {
        let history = vec![Message::new(Role::Assistant, vec![call("a")])];
        let unknown = plan_resume(&history, vec![decide("zzz")]).unwrap_err();
        assert!(unknown.to_string().contains("`zzz`"), "{unknown}");
        let twice = plan_resume(&history, vec![decide("a"), decide("a")]).unwrap_err();
        assert!(twice.to_string().contains("more than one"), "{twice}");
    }

    #[test]
    fn a_resume_may_leave_pending_calls_undecided() {
        let history = vec![Message::new(Role::Assistant, vec![call("a"), call("b")])];
        let plan = plan_resume(&history, vec![decide("b")]).expect("valid resume");
        assert_eq!(ids(&plan.calls), ["a", "b"]);
        assert_eq!(plan.decisions.len(), 1);
        assert_eq!(plan.decisions.get("b"), Some(&Decision::Approve));
    }
}
