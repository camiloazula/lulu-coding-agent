use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::{history, RequestEdit, ToolIdentity};
use model::{CompletionRequest, Part, Role, ToolChoice, ToolDef, Usage};

use crate::effort::Ceiling;

use super::call_memory::CallMemory;
use super::request::{
    append_transient_user_context, fold_system_suffix, post_hook_request_tokens,
    request_floor_tokens, shed_for_send, swap_transient_user_context,
    validate_and_repair_request_working_copy, work_done,
};
use super::run_state::InTurnPass;
use super::sent::{Added, Parts, Unscrubbed};
use super::shed_report::ShedReport;
use super::turn_history::TurnHistory;
use super::{AgentError, RunEvent, Runner, PROACTIVE_KEEP_RECENT};

pub(super) struct RequestBuildAbort {
    pub(super) history_event: Option<(history::HistoryKind, String)>,
    /// Refused for its size, but the saved conversation is the larger part
    /// of the request: compact it and build again before refusing.
    pub(super) compact_first: bool,
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// What a request means to do about reasoning for a session in `state`
    /// (see [`crate::effort::request_reasoning`]): the engine's profile says
    /// whether thinking can be turned off on its own.
    fn reasoning_for(
        &self,
        plan: &capabilities_core::budget::WindowPlan,
        state: &capabilities_core::SessionState,
        ceiling: Ceiling,
        max_tokens: Option<u32>,
    ) -> Option<model::Reasoning> {
        let profile = self.model.engine_profile();
        // The thinking allowance goes through the engine's cap where the
        // profile records one, and is nothing to send where the plan leaves
        // none; elsewhere the effort level is what the engine is asked for,
        // `max_tokens` bounds the thinking, and the client-side cut-off
        // (`thinking_guard`) is only a fallback where nothing on the request
        // controls it. With `max_tokens` known (near the window's end it
        // shrinks) the cap stays under it, and gives way to the effort where
        // no room is left. An engine that honours the effort hint as well
        // gets the level beside the cap. The `ceiling` is how far this turn
        // has lowered the reasoning (a stop for thinking too long).
        let allowance = match max_tokens {
            Some(max) => plan.reasoning_allowance.min(plan.thinking_room(max)),
            None => plan.reasoning_allowance,
        };
        let cap = (profile.thinking.cap.value() == Some(true) && allowance > 0).then_some(
            crate::effort::Cap {
                tokens: allowance,
                with_level: profile.thinking.effort.value() == Some(true),
            },
        );
        crate::effort::request_reasoning(
            self.effort.as_ref(),
            self.thinking.as_ref(),
            profile.thinking.has_off_switch(),
            cap,
            state,
            ceiling,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "request assembly needs the current turn state but owns no state itself"
    )]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) async fn build_iteration_request(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        history: &mut TurnHistory,
        tool_defs: &[ToolDef],
        tool_defs_tokens: usize,
        memory: &mut CallMemory,
        next_tool_choice: &mut ToolChoice,
        ceiling: Ceiling,
        gathering_stopped: bool,
        request_count: &capabilities_core::budget::RequestCount,
        in_turn_pass: InTurnPass,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> Result<(CompletionRequest, Parts), RequestBuildAbort> {
        let mut window_plan = capabilities_core::budget::effective_plan(self.model.as_ref());
        // Every size below is the estimate corrected by what the server last
        // reported (`RequestCount`). The ratio was learned on a whole request
        // as sent, so the post-hook checks act on real tokens; the pre-hook
        // checks size history without the context the capabilities inject
        // later, so they undercount by about that context, as before.
        let model_name = self.model.name().to_string();
        let counted = |estimate: usize| request_count.count(&model_name, estimate);
        let request_context = self.hook_ctx(deps, iteration_n, total_usage, run_id);
        let session_state = request_context.as_ref().map(|ctx| &ctx.session_state);
        // Before refusing for size, compaction of the saved conversation may
        // make room, once, when that conversation is the larger part.
        let compact_first = |history: &TurnHistory| {
            in_turn_pass.is_open()
                && history.carried_is_larger()
                && request_context
                    .as_ref()
                    .is_some_and(super::in_turn_compaction::available)
        };
        // Keep this subagent turn under its context window. A deep
        // investigation accumulates tool results that are re-sent every
        // iteration; shed the oldest bodies (stubbed, tool-call pairing
        // preserved) once the request estimate crosses the budget, so the
        // turn can't blow the window mid-run. `keep` shrinks each pass so
        // an already-oversized history is driven down rather than looping.
        // What misleads goes first (failures, superseded reads: `poison`),
        // then the oldest bodies.
        let resolve = |name: &str| ToolIdentity::parse(self.resolve_tool_name(name));
        // What was shed to fit, for the trace: measured before the first cut
        // and after the last, of the history and then of the request.
        let mut shed_report = ShedReport::default();
        let label = |name: &str, args: &serde_json::Value| self.tool_label(name, args).text();
        {
            let mut keep = PROACTIVE_KEEP_RECENT;
            loop {
                let messages = history.to_vec();
                let size = counted(model::estimate::request_tokens_with_tools_cost(
                    &self.system_prompt,
                    &messages,
                    tool_defs_tokens,
                ));
                if size <= window_plan.proactive {
                    shed_report.after(size, &messages, &mut memory.shed_said, &label);
                    break;
                }
                shed_report.before(size, &messages);
                if history.shed_tail_poisoned(&resolve) {
                    continue;
                }
                // The stubs invite a re-run, once: the guards forget the call
                // the first time its result is shed (`CallMemory::on_shed`).
                let shed = history.shed_tail_tool_results(keep, &mut |shed| memory.on_shed(shed));
                if shed.is_empty() {
                    shed_report.after(size, &messages, &mut memory.shed_said, &label);
                    break;
                }
                keep = keep.saturating_sub(1);
            }

            // Floor: if even after shedding every stale tool-result body the
            // request still exceeds the *hard* window, the model cannot
            // service it. Calling anyway makes a weak model thrash — it
            // re-reads the very files whose results we just stubbed, blows
            // the budget again, and eventually gives up with empty output
            // (surfacing as the opaque "node produced no output"). Fail fast
            // with an actionable message instead of spinning to nothing.
            if window_plan.is_bounded() {
                // Measured as the working copy can be sent: the shedding below goes
                // down to every body once there are more than it keeps, and
                // sheds none of a few, so they are shed here the same way,
                // the carried conversation's included.
                let messages = shed_for_send(history.to_vec());
                let estimate = model::estimate::request_tokens_with_tools_cost(
                    &self.system_prompt,
                    &messages,
                    tool_defs_tokens,
                );
                let mut needed = counted(estimate);
                // Close to the limit, the engine's own count decides.
                if needed > window_plan.hard_input
                    && window_plan.near(needed, window_plan.hard_input)
                {
                    if let Some(exact) = super::exact_count::exact_count(
                        self.model.as_ref(),
                        request_count,
                        shed_for_send(history.request_messages(&self.system_prompt)),
                        tool_defs.to_vec(),
                        {
                            let fresh = capabilities_core::SessionState::default();
                            self.reasoning_for(
                                &window_plan,
                                session_state.unwrap_or(&fresh),
                                ceiling,
                                None,
                            )
                        },
                        estimate,
                        session_state,
                    )
                    .await
                    {
                        needed = exact;
                    }
                }
                // A limit learned from a refusal for memory is left to the
                // check after assembly, which measures the request as sent
                // against the smallest it could become.
                if needed > window_plan.hard_input
                    && binding_memory_limit(window_plan, &self.model.limits()).is_none()
                {
                    if compact_first(history) {
                        return Err(RequestBuildAbort {
                            history_event: None,
                            compact_first: true,
                        });
                    }
                    let message = context_full(
                        needed,
                        window_plan,
                        &self.model.limits(),
                        in_turn_pass.refusal_words(),
                    );
                    let _ = tx.send(RunEvent::Error(AgentError::Budget(message))).await;
                    return Err(RequestBuildAbort {
                        history_event: None,
                        compact_first: false,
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
        // What was added to the request, and by whom, for the trace.
        let mut added = Added::default();
        let mut ledger = memory.ledger.render();
        if let Some(ledger) = &ledger {
            append_transient_user_context(&mut req_messages, &work_done(ledger));
        }
        let mut req_tools = tool_defs.to_vec();
        // Reasoning effort for this request: the level the session holds now,
        // so a change mid-turn reaches the very next request. With no session
        // (a generic runner) the configured default applies.
        let fresh_state = capabilities_core::SessionState::default();
        let reasoning_state = request_context
            .as_ref()
            .map_or(&fresh_state, |ctx| &ctx.session_state);
        let req_reasoning = self.reasoning_for(&window_plan, reasoning_state, ceiling, None);
        // A revert since the last answer goes at the end of this request; it
        // is forgotten once the model has answered (`process_iteration`).
        let mut system_suffix = String::new();
        if let Some(ctx) = &request_context {
            let mut edit = RequestEdit {
                messages: &mut req_messages,
                system_suffix: &mut system_suffix,
                tool_defs: &mut req_tools,
            };
            if let Some(note) = crate::revert_note::pending(&ctx.session_state) {
                edit.append_tail_context(&note);
                added.tail_from(crate::sent::Source::RevertNote, &note);
            }
            self.capabilities
                .before_request(ctx, &mut edit, &mut added)
                .await;
        }
        // The run's own system prompt, as the hooks left it, before their
        // blocks are folded into it.
        let base = first_system_text(&req_messages);
        if !system_suffix.is_empty() {
            fold_system_suffix(&mut req_messages, &system_suffix);
        }
        // A streak of gathering calls with nothing new, once it reaches the
        // stop, takes the read/search tools off the request: a weak model is
        // not offered what it may no longer use.
        // Applied after the capabilities' edits, so none can restore them.
        // `bash` stays: it also runs builds and tests, and its inspection
        // calls are refused at dispatch.
        if gathering_stopped {
            req_tools.retain(|tool| {
                !ToolIdentity::parse(tool.name.as_str()).is_some_and(ToolIdentity::is_gathering)
            });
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
                let _ = tx.send(RunEvent::Error(err)).await;
                return Err(RequestBuildAbort {
                    history_event: Some((history::HistoryKind::TurnErrored, summary)),
                    compact_first: false,
                });
            }
        }

        // A limit learned from a refusal for memory at or under the smallest
        // this request could become would refuse it, and every one after it,
        // before it is sent, so no larger one could succeed and forget it: it
        // goes, and the request is sent for the server to answer.
        let floor = counted(request_floor_tokens(&req_messages, &req_tools));
        if let Some(limit) =
            binding_memory_limit(window_plan, &self.model.limits()).filter(|limit| *limit <= floor)
        {
            tracing::warn!(
                limit,
                floor,
                "the learned memory limit is under the smallest request; forgetting it"
            );
            self.model.memory_limit(None);
            window_plan = capabilities_core::budget::effective_plan(self.model.as_ref());
        }

        // Close to the shed or the refusal threshold, the engine's own count
        // of the request as assembled decides; it rebases the counter, so
        // every check below uses it.
        let estimate = post_hook_request_tokens(&req_messages, &req_tools);
        let size = counted(estimate);
        if window_plan.near(size, window_plan.soft_input)
            || window_plan.near(size, window_plan.hard_input)
        {
            super::exact_count::exact_count(
                self.model.as_ref(),
                request_count,
                req_messages.clone(),
                req_tools.clone(),
                req_reasoning.clone(),
                estimate,
                session_state,
            )
            .await;
        }
        let needed = {
            // The working copy holds the carried conversation too, whose
            // failures and superseded reads go first here as well.
            let mut keep = PROACTIVE_KEEP_RECENT;
            loop {
                let size = counted(post_hook_request_tokens(&req_messages, &req_tools));
                if size <= window_plan.soft_input {
                    shed_report.after(size, &req_messages, &mut memory.shed_said, &label);
                    break;
                }
                shed_report.before(size, &req_messages);
                if super::poison::shed_poisoned(&mut req_messages, &resolve) {
                    continue;
                }
                let shed = capabilities_core::budget::shed_stale_tool_results(
                    capabilities_core::budget::ToolResultShedTarget::RequestWorkingCopy(
                        &mut req_messages,
                    ),
                    keep,
                    // The model no longer has what these returned: the guards
                    // forget the calls (once each).
                    &mut |shed| memory.on_shed(shed),
                );
                if shed.is_empty() {
                    shed_report.after(size, &req_messages, &mut memory.shed_said, &label);
                    break;
                }
                // The ledger this request carries stops listing them.
                let now = memory.ledger.render();
                if let Some(old) = ledger.as_deref().filter(|old| Some(*old) != now.as_deref()) {
                    swap_transient_user_context(
                        &mut req_messages,
                        &work_done(old),
                        now.as_deref().map(work_done).as_deref(),
                    );
                }
                ledger = now;
                keep = keep.saturating_sub(1);
            }
            let needed = counted(post_hook_request_tokens(&req_messages, &req_tools));
            if needed > window_plan.hard_input {
                if compact_first(history) {
                    return Err(RequestBuildAbort {
                        history_event: None,
                        compact_first: true,
                    });
                }
                let message = context_full(
                    needed,
                    window_plan,
                    &self.model.limits(),
                    in_turn_pass.refusal_words(),
                );
                let _ = tx.send(RunEvent::Error(AgentError::Budget(message))).await;
                return Err(RequestBuildAbort {
                    compact_first: false,
                    history_event: Some((
                        history::HistoryKind::TurnErrored,
                        "context full after request assembly".to_string(),
                    )),
                });
            }
            needed
        };
        // The request is final: what it was shed of is said, once (a build
        // refused or aborted for a compaction says nothing).
        if let Some(shed) = shed_report.event(iteration_n) {
            let _ = tx.send(shed).await;
        }

        added.ledger(ledger.as_deref());
        let unscrubbed = Unscrubbed::of(&req_messages);
        let redaction_hits = if let Some(context) = &request_context {
            redaction::scrub_messages_for_session(&mut req_messages, &context.session_state)
        } else {
            redaction::scrub_messages(&mut req_messages)
        };
        if redaction_hits > 0 {
            tracing::debug!(
                pattern_kinds = redaction_hits,
                "redacted secrets from outgoing request"
            );
        }

        let reasoning = req_reasoning.as_ref().is_some_and(model::Reasoning::is_on);
        // What the window has room for: the whole reply, or less near its
        // end (`WindowPlan::max_tokens_for`).
        let max_tokens = window_plan.max_tokens_for(needed, reasoning);
        // A thinking cap is held under it.
        let req_reasoning =
            self.reasoning_for(&window_plan, reasoning_state, ceiling, Some(max_tokens));
        let parts = Parts::of(&base, added, &unscrubbed, &req_messages);
        let request = CompletionRequest {
            messages: req_messages,
            tools: req_tools,
            reasoning: req_reasoning,
            max_tokens: Some(max_tokens),
            // `Required` for one request after an empty terminal turn, else
            // `Auto`. `take` resets to `Auto` so the force never persists.
            // Never forced once gathering is stopped: the tools
            // left are writes, and the answer is the step the model owes.
            tool_choice: match std::mem::take(next_tool_choice) {
                ToolChoice::Required if gathering_stopped => ToolChoice::Auto,
                choice => choice,
            },
        };
        Ok((request, parts))
    }
}

/// The text of a request's leading system message: empty when it has none.
fn first_system_text(messages: &[model::Message]) -> std::sync::Arc<str> {
    messages
        .first()
        .filter(|first| first.role == Role::System)
        .and_then(|first| {
            first.parts.iter().find_map(|part| match part {
                Part::Text { content } => Some(content.clone()),
                _ => None,
            })
        })
        .unwrap_or_else(|| std::sync::Arc::from(""))
}

/// Why a request is refused for size, and what makes room: the person can
/// shrink the conversation or give the model a bigger window. A limit
/// learned from the server running out of memory is named when it is what
/// binds: raising the window would not help, setting it drops that limit.
/// After an in-turn compaction ran, the refusal says what became of it
/// (`pass`, from `InTurnPass::refusal_words`) and leads with the other ways
/// out.
fn context_full(
    needed: usize,
    plan: capabilities_core::budget::WindowPlan,
    limits: &model::ModelLimits,
    pass: Option<&str>,
) -> String {
    let (tried, run) = pass_words(pass);
    if let Some(learned) = binding_memory_limit(plan, limits) {
        return format!(
            "context full: this request needs ~{needed} tokens, over the ~{learned} lulu keeps \
             requests under since the server ran out of memory.{tried} {run}, or set \
             context_window from /model settings, which drops that limit."
        );
    }
    format!(
        "context full: this request needs ~{needed} tokens, which leaves too little of the \
         {window}-token window for an answer.{tried} {run}, or raise context_window from \
         /model settings.",
        window = plan.window
    )
}

/// The input limit learned from the server running out of memory, where it
/// is what bounds the request rather than the window.
fn binding_memory_limit(
    plan: capabilities_core::budget::WindowPlan,
    limits: &model::ModelLimits,
) -> Option<usize> {
    limits
        .input
        .filter(|input| {
            input.source == model::LimitSource::Memory && plan.hard_input >= input.tokens
        })
        .map(|input| input.tokens)
}

/// What a refusal adds once a pass ran, and how its way out starts: after a
/// pass, a new conversation comes first, since compacting is what was just
/// tried.
fn pass_words(pass: Option<&str>) -> (String, &'static str) {
    match pass {
        Some(words) => (
            format!(" {words}"),
            "Run /clear for a new conversation, run /compact",
        ),
        None => (String::new(), "Run /compact"),
    }
}

/// The turn's end when the server refuses a request as too large after the
/// in-turn compaction ran (`pass`, from `InTurnPass::refusal_words`): the
/// words of [`context_full`], for a request whose size the server did not
/// say.
pub(super) fn overflow_after_pass(pass: &str) -> String {
    let (tried, run) = pass_words(Some(pass));
    format!(
        "context full: the server refused this request as too large for its context \
         window.{tried} {run}, or raise context_window from /model settings."
    )
}

#[cfg(test)]
mod tests {
    use model::{Limit, LimitSource, ModelLimits};

    use super::*;

    fn plan(limits: &ModelLimits) -> capabilities_core::budget::WindowPlan {
        capabilities_core::budget::WindowPlan::compute(limits, &model::EngineProfile::UNKNOWN)
    }

    /// Both refusals carry what became of a pass that ran, and lead with the
    /// other ways out; with no pass they read as before.
    #[test]
    fn a_refusal_names_the_pass_that_ran() {
        let tried = crate::present::COMPACTION_TRIED;
        let window = ModelLimits {
            window: Some(Limit::new(16_384, LimitSource::Configured)),
            ..ModelLimits::default()
        };
        let plain = context_full(20_000, plan(&window), &window, None);
        assert!(plain.contains("Run /compact, or raise"), "{plain}");
        assert!(!plain.contains("/clear"), "{plain}");

        let after = context_full(20_000, plan(&window), &window, Some(tried));
        assert!(after.contains(tried), "{after}");
        assert!(
            after.contains("Run /clear for a new conversation, run /compact"),
            "{after}"
        );

        // A limit learned from the server running out of memory binds.
        let learned = ModelLimits {
            input: Some(Limit::new(1_000, LimitSource::Memory)),
            ..window
        };
        let after = context_full(20_000, plan(&learned), &learned, Some(tried));
        assert!(after.contains("ran out of memory"), "{after}");
        assert!(after.contains(tried), "{after}");
        assert!(after.contains("drops that limit"), "{after}");

        let overflow = overflow_after_pass(tried);
        assert!(
            overflow.contains(tried) && overflow.contains("context full"),
            "{overflow}"
        );
    }
}
