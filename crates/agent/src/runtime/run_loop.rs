use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::history;
use model::{Message, Part, Role};

use super::finish::{ReturnAction, TerminalAction};
use super::iteration::IterationOutcome;
use super::lifecycle::append_history_event;
use super::request::build_assistant_message;
use super::run_state::RunState;
use super::stream::StreamOutcome;
use super::tool_recovery::recover_tool_call;
use super::turn_start::TurnStart;
use super::{
    Agent, AgentError, AgentEvent, CONVERGENCE_NUDGE_THRESHOLD, RECOVERED_CALL_LIMIT,
    REFUSED_CALL_STREAK_LIMIT,
};

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    pub(super) async fn run_loop(
        &self,
        deps: D,
        user_prompt: &str,
        user_images: Vec<Part>,
        history: Vec<Message>,
        tx: mpsc::Sender<AgentEvent<O>>,
    ) -> Result<Vec<Message>, AgentError> {
        // Structured runs advertise a synthetic finish tool and receive a
        // bounded schema-repair budget. This decision is fixed for the run.
        let use_structured = std::any::TypeId::of::<O>() != std::any::TypeId::of::<String>();
        let valid_tool_names = self
            .tools
            .iter()
            .map(|tool| tool.def.name.clone())
            .collect();
        let mut state = RunState::new(valid_tool_names, use_structured, self.max_repair_attempts);
        let (mut history, mut after_turn_guard) = match self
            .start_turn(&deps, user_prompt, user_images, history, &state.run_id, &tx)
            .await
        {
            TurnStart::Started {
                history,
                after_turn_guard,
            } => (history, after_turn_guard),
            TurnStart::Aborted(messages) => return Ok(messages),
        };

        let tool_defs = self.all_tool_defs(use_structured);
        // Fixed for the whole run, so compute once: the proactive budget
        // check below re-estimates the request on every loop iteration (and
        // potentially several times per iteration while shedding), and
        // re-serializing every tool's JSON schema each time was the dominant
        // cost of that check.
        let tool_defs_tokens = model::estimate::tooldefs_tokens(&tool_defs);
        // The structured-output finish tool's name (`_return_output`). Used for
        // terminal detection, the repair messages, and the work-ledger skip
        // below.
        let finish_tool = self.finish_tool_name;
        // The finish tool's JSON schema (same one advertised to the model), used
        // to coerce a weak model's loose finish-call args — e.g. a JSON-encoded
        // STRING `"[{...}]"` for a declared array field — to the declared types
        // before the strict decode, instead of forcing a wasted repair. Only
        // meaningful for a structured run.
        let finish_schema: Option<serde_json::Value> = use_structured
            .then(|| serde_json::to_value(schemars::schema_for!(O)).ok())
            .flatten();
        loop {
            let iteration_n = state.begin_iteration();

            // Hard ceiling: a model that keeps calling a failing tool would
            // otherwise loop forever (C5). End the turn with an error event
            // so the caller/UI sees why it stopped.
            if iteration_n > self.max_iterations {
                let _ = tx
                    .send(AgentEvent::Error(AgentError::IterationCap {
                        max_iterations: self.max_iterations,
                    }))
                    .await;
                state.terminal_history_event = Some((
                    history::HistoryKind::TurnErrored,
                    format!(
                        "exceeded {} iterations without completing",
                        self.max_iterations
                    ),
                ));
                break;
            }

            let (iter_span, stream) = match self
                .process_iteration(
                    &deps,
                    &mut state,
                    &mut history,
                    &tool_defs,
                    tool_defs_tokens,
                    &tx,
                )
                .await
            {
                IterationOutcome::Aborted(history_event) => {
                    state.terminal_history_event = history_event;
                    break;
                }
                IterationOutcome::Completed { span, stream } => (span, *stream),
            };

            // Phase 1 — consume the model-completion stream into its
            // accumulated buffers + usage/stop bookkeeping (see
            // [`consume_stream`]).
            let StreamOutcome {
                result: stream_result,
                text_buf,
                think_blocks,
                mut tc_starts,
                mut tc_args,
                mut tc_order,
                saw_done: _saw_done,
                last_stream_usage: _last_stream_usage,
                last_stop,
                usage_delta: _usage_delta,
            } = stream;

            // Reactive overflow recovery: the server rejected the request for
            // length (our window estimate was too high, or proactive shedding
            // didn't fire). Shed every stale tool-result body and retry this
            // iteration. If there's nothing left to shed, the overflow is
            // irreducible — propagate it rather than spin.
            if matches!(
                &stream_result,
                Err(AgentError::Model(model::ModelError::ContextOverflow))
            ) && history.shed_tail_tool_results(0)
            {
                tracing::warn!(
                    "subagent context overflow; shed stale tool results and retrying iteration"
                );
                continue;
            }

            // Await teardown before propagating: a plain `?` here would return
            // before `after_turn_guard.run()` runs, leaving cleanup to the
            // unawaited `Drop` path (best-effort, detached, cancellation-only
            // by design) for what is usually a routine HTTP/rate-limit/stream
            // error rather than a cancellation. Matches the awaited-guard
            // pattern used at every other exit point in this loop.
            if let Err(e) = stream_result {
                if let Some(ctx) =
                    self.hook_ctx(&deps, iteration_n, &state.total_usage, &state.run_id)
                {
                    let mut event = history::HistoryEvent::new(
                        &ctx.session_id,
                        &ctx.run_id,
                        ctx.step,
                        history::HistoryKind::TurnErrored,
                    );
                    event.summary = Some(e.to_string());
                    append_history_event(&ctx, event).await;
                }
                after_turn_guard.run().await;
                return Err(e);
            }

            // Tolerant text-tool-call recovery: a weak model sometimes emits a
            // tool call as TEXT (`<tool_call>{…}</tool_call>` or a fenced `json`
            // block) instead of via the tool-call API, which would otherwise
            // dead-end the turn. If this terminal turn has no real tool calls but
            // its text carries a call to a KNOWN tool, synthesize it into the
            // stream state so `build_assistant_message` records a proper ToolCall
            // part (kept paired with its result) and the normal dispatch path
            // runs. Bounded by RECOVERED_CALL_LIMIT.
            if tc_order.is_empty() && state.recovered_calls < RECOVERED_CALL_LIMIT {
                if let Some((name, args)) = recover_tool_call(&text_buf, &state.valid_tool_names) {
                    state.recovered_calls += 1;
                    let id = format!("recovered-{}", state.recovered_calls);
                    tc_starts.insert(id.clone(), name);
                    tc_args.insert(id.clone(), args);
                    tc_order.push(id);
                }
            }

            // Assemble the assistant message for this completed turn from
            // the accumulated thinking/text/tool-call stream state (see
            // [`build_assistant_message`]).
            history.push(build_assistant_message(
                think_blocks,
                text_buf,
                &tc_order,
                &tc_starts,
                &tc_args,
            ));

            // No tool calls → end turn. Phase 2 — the four free-text
            // terminal-end policies, collapsed onto a returned action enum
            // (see [`handle_terminal_text`]).
            if tc_order.is_empty() {
                match self
                    .handle_terminal_text(
                        &deps,
                        iteration_n,
                        &state.total_usage,
                        last_stop.clone(),
                        &mut history,
                        &tx,
                        use_structured,
                        finish_tool,
                        &mut state.repair_left,
                        &mut state.malformed_tool_retries,
                        &mut state.empty_turn_nudges,
                        &mut state.finish_retries,
                        &mut state.next_tool_choice,
                        &state.run_id,
                    )
                    .await
                {
                    TerminalAction::Continue => continue,
                    TerminalAction::Finish => {
                        state.terminal_history_event = Some((
                            history::HistoryKind::TurnCompleted,
                            "turn completed".to_string(),
                        ));
                        break;
                    }
                    TerminalAction::Abort(err) => {
                        state.terminal_history_event =
                            Some((history::HistoryKind::TurnErrored, err.to_string()));
                        break;
                    }
                }
            }

            // `_return_output` is terminal: when the model calls it (possibly
            // alongside real tools in the same assistant turn), the structured
            // output supersedes everything else this turn. Detect it up front
            // so we (a) honor it as terminal on success and (b) keep the
            // transcript valid on the repair path — every just-pushed ToolCall
            // must get a matching ToolResult before any `continue`, or the
            // assistant turn carries orphaned tool_use parts and the next
            // request 400s. Sibling real-tool calls are not executed; they're
            // marked superseded so their pairing is satisfied without running
            // side effects we'd then have to reconcile with the final output.
            if let Some(ret_id) = tc_order
                .iter()
                .find(|id| tc_starts[*id] == finish_tool)
                .cloned()
            {
                match self
                    .handle_return_output(
                        &deps,
                        iteration_n,
                        &state.total_usage,
                        last_stop.clone(),
                        &mut history,
                        &tx,
                        finish_tool,
                        finish_schema.as_ref(),
                        &ret_id,
                        &tc_order,
                        &tc_args,
                        &mut state.repair_left,
                        &mut state.finish_retries,
                        &state.run_id,
                    )
                    .await
                {
                    ReturnAction::Continue => continue,
                    ReturnAction::Finish => {
                        if let Some(ctx) =
                            self.hook_ctx(&deps, iteration_n, &state.total_usage, &state.run_id)
                        {
                            let mut event = history::HistoryEvent::new(
                                &ctx.session_id,
                                &ctx.run_id,
                                ctx.step,
                                history::HistoryKind::TurnCompleted,
                            );
                            event.summary = Some("structured output accepted".to_string());
                            append_history_event(&ctx, event).await;
                        }
                        after_turn_guard.run().await;
                        return Ok(history.to_vec());
                    }
                    ReturnAction::Abort(e) => {
                        if let Some(ctx) =
                            self.hook_ctx(&deps, iteration_n, &state.total_usage, &state.run_id)
                        {
                            let mut event = history::HistoryEvent::new(
                                &ctx.session_id,
                                &ctx.run_id,
                                ctx.step,
                                history::HistoryKind::TurnErrored,
                            );
                            event.summary = Some(e.to_string());
                            append_history_event(&ctx, event).await;
                        }
                        after_turn_guard.run().await;
                        return Err(e);
                    }
                }
            }

            // Phase 4 — dispatch this turn's tool calls (the two dedup guards,
            // the work-ledger record, and the convergence-nudge accounting all
            // live in [`run_tool_calls`]).
            let batch = self
                .run_tool_calls(
                    &deps,
                    iteration_n,
                    &state.total_usage,
                    &iter_span,
                    &tx,
                    &tc_order,
                    &tc_starts,
                    &tc_args,
                    &mut state.call_counts,
                    &mut state.result_seen,
                    &mut state.work_ledger,
                    &mut state.gathering_calls,
                    &state.run_id,
                )
                .await;

            // A whole iteration of refused repeats, several times over, is a
            // greedy model stuck in the guard's feedback loop; end the turn
            // now rather than at the iteration cap.
            if batch.refused > 0 && batch.refused == batch.results.len() {
                state.refused_streak += 1;
            } else {
                state.refused_streak = 0;
            }
            let refused_out = state.refused_streak >= REFUSED_CALL_STREAK_LIMIT;

            // Append tool results as user message
            let tool_results = batch.results;
            if !tool_results.is_empty() {
                let parts: Vec<Part> = tool_results
                    .into_iter()
                    .map(|(call_id, content)| Part::ToolResult {
                        call_id,
                        content: content.into(),
                    })
                    .collect();
                history.push(Message {
                    role: Role::User,
                    parts,
                });
            }

            if refused_out {
                let streak = state.refused_streak;
                let _ = tx
                    .send(AgentEvent::Error(AgentError::RepeatLoop { streak }))
                    .await;
                state.terminal_history_event = Some((
                    history::HistoryKind::TurnErrored,
                    format!(
                        "the model re-issued the same refused tool call {streak} turns in a row"
                    ),
                ));
                break;
            }

            // CONVERGENCE NUDGE (once per run, Fix B). A weak local model can
            // loop on redundant gathering — re-reading the same files /
            // re-running the same search under cosmetically varied args, which
            // the signature-keyed repeat guard never dedupes. Once it has
            // gathered enough, push a single reminder to synthesize and return.
            // Injected here, after this iteration's tool-results user message is
            // pushed, so every ToolCall is already paired with a ToolResult.
            // It lands as a trailing user message; providers that disallow two
            // consecutive user turns merge it into the tool-results turn, which
            // is fine — the reminder text still reaches the model. The wording
            // is output-mechanism-neutral ("finish your task", not "write your
            // answer") so the agent that must finish via `_return_output` isn't
            // pushed into a prose-only turn.
            if !state.convergence_nudged && state.gathering_calls >= CONVERGENCE_NUDGE_THRESHOLD {
                state.convergence_nudged = true;
                history.push(Message::user(
                    "You have already gathered a lot of context with read/search \
                     tools. Stop gathering now: synthesize what you have and \
                     finish your task. Only run another tool if it is strictly \
                     required — do not re-read or re-search what you have already \
                     seen.",
                ));
            }
        }

        // Normal end of turn (every `break` above falls through to here): run
        // teardown before returning so it completes deterministically.
        if let (Some(ctx), Some((kind, summary))) = (
            self.hook_ctx(&deps, state.iteration, &state.total_usage, &state.run_id),
            state.terminal_history_event,
        ) {
            let mut event =
                history::HistoryEvent::new(&ctx.session_id, &ctx.run_id, ctx.step, kind);
            event.summary = Some(summary);
            append_history_event(&ctx, event).await;
        }
        after_turn_guard.run().await;
        Ok(history.to_vec())
    }
}
