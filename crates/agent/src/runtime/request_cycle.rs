use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::{history, RequestEdit};
use model::{CompletionRequest, ToolChoice, ToolDef, Usage};

use super::lifecycle::catch_hook;
use super::request::{
    append_transient_user_context, fold_system_suffix, post_hook_request_tokens,
    validate_and_repair_request_working_copy,
};
use super::turn_history::TurnHistory;
use super::work_ledger::WorkLedger;
use super::{Agent, AgentError, AgentEvent, PROACTIVE_KEEP_RECENT};

pub(super) struct RequestBuildAbort {
    pub(super) history_event: Option<(history::HistoryKind, String)>,
}

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    #[allow(
        clippy::too_many_arguments,
        reason = "request assembly needs the current turn state but owns no state itself"
    )]
    pub(super) async fn build_iteration_request(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        history: &mut TurnHistory,
        tool_defs: &[ToolDef],
        tool_defs_tokens: usize,
        work_ledger: &WorkLedger,
        next_tool_choice: &mut ToolChoice,
        tx: &mpsc::Sender<AgentEvent<O>>,
    ) -> Result<CompletionRequest, RequestBuildAbort> {
        let budget_ladder = capabilities_core::budget::effective_ladder(self.model.as_ref());
        // Keep this subagent turn under its context window. A deep
        // investigation accumulates tool results that are re-sent every
        // iteration; shed the oldest bodies (stubbed, tool-call pairing
        // preserved) once the request estimate crosses the budget, so the
        // turn can't blow the window mid-run. `keep` shrinks each pass so
        // an already-oversized history is driven down rather than looping.
        {
            let mut keep = PROACTIVE_KEEP_RECENT;
            while {
                let messages = history.to_vec();
                model::estimate::request_tokens_with_tools_cost(
                    &self.system_prompt,
                    &messages,
                    tool_defs_tokens,
                ) > budget_ladder.proactive
            } && history.shed_tail_tool_results(keep)
            {
                keep = keep.saturating_sub(1);
            }

            // Floor: if even after shedding every stale tool-result body the
            // request still exceeds the *hard* window, the model cannot
            // service it. Calling anyway makes a weak model thrash — it
            // re-reads the very files whose results we just stubbed, blows
            // the budget again, and eventually gives up with empty output
            // (surfacing as the opaque "node produced no output"). Fail fast
            // with an actionable message instead of spinning to nothing.
            if budget_ladder.is_bounded() {
                let messages = history.to_vec();
                let needed = model::estimate::request_tokens_with_tools_cost(
                    &self.system_prompt,
                    &messages,
                    tool_defs_tokens,
                );
                if needed > budget_ladder.hard_window {
                    let window = budget_ladder.hard_window;
                    let message = format!(
                        "context window too small: this turn needs ~{needed} tokens but \
                 the window is {window}. Raise context_window from /model settings \
                 or use a model with a larger context window."
                    );
                    let _ = tx
                        .send(AgentEvent::Error(AgentError::Budget(message)))
                        .await;
                    return Err(RequestBuildAbort {
                        history_event: None,
                    });
                }
            }
        }

        // Build this request's messages + tool list as a WORKING COPY, then
        // let each capability's before_request edit it (compaction shed,
        // per-turn prompt injection, tool filtering). Durable history is
        // never touched, so the prefix/tail contract and tool-call/result
        // pairing both hold.
        let mut req_messages = history.request_messages(&self.system_prompt);
        if let Some(ledger) = work_ledger.render() {
            append_transient_user_context(&mut req_messages, &ledger);
        }
        let mut req_tools = tool_defs.to_vec();
        // Reasoning depth for this request: defaults to none and is set by the
        // `thinking` capability's `before_request` hook. There is no
        // agent-level thinking field — thinking is a capability now.
        let mut req_thinking: Option<String> = None;
        let request_context =
            self.hook_ctx_with_window(deps, iteration_n, total_usage, run_id, budget_ladder.window);
        if let Some(ctx) = &request_context {
            let mut system_suffix = String::new();
            {
                let mut edit = RequestEdit {
                    messages: &mut req_messages,
                    system_suffix: &mut system_suffix,
                    tool_defs: &mut req_tools,
                    thinking: &mut req_thinking,
                };
                for cap in self.capabilities.iter() {
                    catch_hook(
                        cap.before_request(ctx, &mut edit),
                        cap.name(),
                        "before_request",
                    )
                    .await;
                }
            }
            if !system_suffix.is_empty() {
                fold_system_suffix(&mut req_messages, &system_suffix);
            }
        }

        match validate_and_repair_request_working_copy(&mut req_messages) {
            Ok(repair) if repair.changed() => {
                tracing::warn!(
                    dropped_tool_calls = repair.dropped_tool_calls,
                    dropped_tool_results = repair.dropped_tool_results,
                    dropped_empty_messages = repair.dropped_empty_messages,
                    "repaired invalid before_request working copy"
                );
            }
            Ok(_) => {}
            Err(reason) => {
                let err = AgentError::Capability(format!(
                    "before_request hooks produced an invalid request: {reason}"
                ));
                let summary = err.to_string();
                let _ = tx.send(AgentEvent::Error(err)).await;
                return Err(RequestBuildAbort {
                    history_event: Some((history::HistoryKind::TurnErrored, summary)),
                });
            }
        }

        {
            let mut keep = PROACTIVE_KEEP_RECENT;
            while post_hook_request_tokens(&req_messages, &req_tools) > budget_ladder.soft_input
                && capabilities_core::budget::shed_stale_tool_results(
                    capabilities_core::budget::ToolResultShedTarget::RequestWorkingCopy(
                        &mut req_messages,
                    ),
                    keep,
                )
            {
                keep = keep.saturating_sub(1);
            }
            let needed = post_hook_request_tokens(&req_messages, &req_tools);
            if needed > budget_ladder.usable_input {
                let hard_budget = budget_ladder.usable_input;
                let message = format!(
                    "context window too small after request assembly: this request needs \
             ~{needed} input tokens plus output reserve, but the usable input \
             budget is {hard_budget}. Raise context_window from /model settings \
             or use a model with a larger effective context."
                );
                let _ = tx
                    .send(AgentEvent::Error(AgentError::Budget(message)))
                    .await;
                return Err(RequestBuildAbort {
                    history_event: Some((
                        history::HistoryKind::TurnErrored,
                        "context window too small after request assembly".to_string(),
                    )),
                });
            }
        }

        let redaction_hits = if let Some(context) = &request_context {
            capability_redaction::scrub_messages_for_session(
                &mut req_messages,
                &context.session_state,
            )
        } else {
            capability_redaction::scrub_messages(&mut req_messages)
        };
        if redaction_hits > 0 {
            tracing::debug!(
                pattern_kinds = redaction_hits,
                "redacted secrets from outgoing request"
            );
        }

        Ok(CompletionRequest {
            messages: req_messages,
            tools: req_tools,
            thinking: req_thinking,
            max_tokens: None,
            // `Required` for one request after an empty terminal turn, else
            // `Auto`. `take` resets to `Auto` so the force never persists.
            tool_choice: std::mem::take(next_tool_choice),
        })
    }
}
