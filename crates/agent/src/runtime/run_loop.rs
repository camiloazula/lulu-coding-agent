use opentelemetry::trace::Status;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::history;
use model::{Message, Part, Role, ToolChoice, Usage};

use super::finish::{ReturnAction, TerminalAction};
use super::lifecycle::append_history_event;
use super::request::build_assistant_message;
use super::stream::StreamOutcome;
use super::tool_recovery::recover_tool_call;
use super::turn_start::TurnStart;
use super::work_ledger::WorkLedger;
use super::{Agent, AgentError, AgentEvent, CONVERGENCE_NUDGE_THRESHOLD, RECOVERED_CALL_LIMIT};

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
        let run_id = crate::tool_offload::new_run_id();
        let (mut history, mut after_turn_guard) = match self
            .start_turn(&deps, user_prompt, user_images, history, &run_id, &tx)
            .await
        {
            TurnStart::Started {
                history,
                after_turn_guard,
            } => (history, after_turn_guard),
            TurnStart::Aborted(messages) => return Ok(messages),
        };

        // How many times before_finish may bounce the final answer back for a
        // retry before the loop accepts it anyway (anti-runaway bound, mirrors
        // the structured-output repair budget).
        let mut finish_retries: u32 = 0;

        // Determine if O is String (no structured output tool needed). This is
        // the single source of truth for "this run emits free text, not a typed
        // `_return_output`": it gates both the `_return_output` tool schema and
        // (below) the repair budget. `TypeId` is exact and stable, unlike the
        // private `type_name` path string. `O: 'static` holds (see impl bound).
        let use_structured = std::any::TypeId::of::<O>() != std::any::TypeId::of::<String>();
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
        let mut total_usage = Usage::default();

        let mut iteration_n: u32 = 0;
        let terminal_history_event: Option<(history::HistoryKind, String)>;

        // Identical tool call (name + args) → how many times it's been
        // dispatched. A weak model can get stuck re-issuing the same call
        // (same args ⇒ same result) and burn the whole iteration budget
        // making no progress. After REPEATED_TOOL_CALL_LIMIT identical
        // calls we stop re-executing and feed back an error so it adapts.
        let mut call_counts: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();

        // Identical tool *result body* → (first tool name that produced it,
        // how many times we've delivered it). Complements `call_counts`: that
        // guard keys on the call signature, which a weak model defeats by
        // varying args while the result stays identical. Once the same result
        // recurs REDUNDANT_RESULT_LIMIT times we stop re-injecting the full
        // body and hand back a pointer + nudge instead (saves context and tells
        // the model to use what it already has).
        let mut result_seen: std::collections::HashMap<u64, (String, u32)> =
            std::collections::HashMap::new();

        // A weak model sometimes ends its turn with no tool calls and no text
        // — giving up mid-task. For a workflow node that empty result surfaces
        // downstream as the opaque "node produced no output" and aborts the
        // whole workflow. We nudge once for a real answer before accepting the
        // emptiness; this counter caps the nudge so a model that stays silent
        // can't loop forever.
        let mut empty_turn_nudges: u32 = 0;

        // Tool-choice for the NEXT request. Normally `Auto`; flipped to
        // `Required` for exactly one request after an empty/no-op terminal turn,
        // to force a stalled weak model to act instead of emitting nothing again.
        // Consumed (and reset to `Auto`) where the request is built.
        let mut next_tool_choice = ToolChoice::Auto;

        // How many text-embedded tool calls we've recovered this run (bounded by
        // RECOVERED_CALL_LIMIT). Tool names the model may legitimately reference.
        let mut recovered_calls: u32 = 0;
        let valid_tool_names: std::collections::HashSet<String> =
            self.tools.iter().map(|t| t.def.name.clone()).collect();

        // How many times we've bounced a terminal answer that LOOKS like a tool
        // call but couldn't be recovered (bounded by MALFORMED_TOOL_RETRY_LIMIT).
        let mut malformed_tool_retries: u32 = 0;

        // Structured-output repair budget for THIS run. A weak model often
        // emits a final `_return_output` whose args don't match the schema, or
        // ends the turn without calling `_return_output` at all. With a budget
        // we feed the exact failure back and let it retry instead of aborting.
        // `0` (the default) means no retries → byte-for-byte legacy behavior.
        // The `_return_output` repair ladder only exists for structured runs;
        // a free-text (`O = String`) run has no schema to repair against, so its
        // budget is forced to 0 here from the single `use_structured` source.
        // The bundle layer therefore no longer needs to zero it out of band.
        let mut repair_left = if use_structured {
            self.max_repair_attempts
        } else {
            0
        };

        // CONVERGENCE NUDGE bookkeeping for THIS run. `gathering_calls` counts
        // every read/search-type tool call that ACTUALLY executes (not the ones
        // short-circuited as repeated). Once it reaches
        // CONVERGENCE_NUDGE_THRESHOLD we inject a single reminder to stop
        // gathering and synthesize; `convergence_nudged` latches so the nudge
        // fires at most once and can't itself become a loop.
        let mut gathering_calls: u32 = 0;
        let mut convergence_nudged = false;

        // Per-run work ledger: a bounded log of actions already taken this run
        // (tool + arg-digest + result summary). Surfaced in every request's
        // transient tail context so a weak model can see that re-gathering the
        // same file/search is pointless (Fix D). Lives only for this run; never
        // stored in `history`.
        let mut work_ledger = WorkLedger::default();

        loop {
            iteration_n += 1;

            // Hard ceiling: a model that keeps calling a failing tool would
            // otherwise loop forever (C5). End the turn with an error event
            // so the caller/UI sees why it stopped.
            if iteration_n > self.max_iterations {
                let _ = tx
                    .send(AgentEvent::Error(AgentError::IterationCap {
                        max_iterations: self.max_iterations,
                    }))
                    .await;
                terminal_history_event = Some((
                    history::HistoryKind::TurnErrored,
                    format!(
                        "exceeded {} iterations without completing",
                        self.max_iterations
                    ),
                ));
                break;
            }

            // Per-iteration root span. The inner `gen_ai.call` and any
            // `tool.call` sub-spans below attach here via tokio task
            // context propagation.
            let iter_span = tracing::info_span!(
                "agent.iteration",
                iteration.n = iteration_n,
                history.messages = history.len(),
                mlflow.spanType = "AGENT",
            );

            let req = match self
                .build_iteration_request(
                    &deps,
                    iteration_n,
                    &total_usage,
                    &run_id,
                    &mut history,
                    &tool_defs,
                    tool_defs_tokens,
                    &work_ledger,
                    &mut next_tool_choice,
                    &tx,
                )
                .await
            {
                Ok(req) => req,
                Err(abort) => {
                    terminal_history_event = abort.history_event;
                    break;
                }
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
                usage_delta,
            } = self.consume_stream(req, &iter_span, &tx).await;
            // Fold this iteration's tokens into the run total (the
            // no-terminal-`Done` fallback is already applied inside
            // `consume_stream`).
            total_usage.input_tokens += usage_delta.input_tokens;
            total_usage.output_tokens += usage_delta.output_tokens;

            // A failed model call (HTTP error, stream error, …) must
            // show as an error on the iteration span. The underlying
            // gen_ai.call span is owned by the InstrumentedModel
            // decorator, which records its own error status from the
            // stream's Err variant.
            if let Err(ref e) = stream_result {
                iter_span.set_status(Status::error(e.to_string()));
            }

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
                if let Some(ctx) = self.hook_ctx(&deps, iteration_n, &total_usage, &run_id) {
                    let mut event = history::HistoryEvent::new(
                        &ctx.session_id,
                        &ctx.run_id,
                        ctx.step,
                        history::HistoryKind::TurnErrored,
                    );
                    event.summary = Some(e.to_string());
                    append_history_event(event).await;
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
            if tc_order.is_empty() && recovered_calls < RECOVERED_CALL_LIMIT {
                if let Some((name, args)) = recover_tool_call(&text_buf, &valid_tool_names) {
                    recovered_calls += 1;
                    let id = format!("recovered-{recovered_calls}");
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
                        &total_usage,
                        last_stop.clone(),
                        &mut history,
                        &tx,
                        use_structured,
                        finish_tool,
                        &mut repair_left,
                        &mut malformed_tool_retries,
                        &mut empty_turn_nudges,
                        &mut finish_retries,
                        &mut next_tool_choice,
                        &run_id,
                    )
                    .await
                {
                    TerminalAction::Continue => continue,
                    TerminalAction::Finish => {
                        terminal_history_event = Some((
                            history::HistoryKind::TurnCompleted,
                            "turn completed".to_string(),
                        ));
                        break;
                    }
                    TerminalAction::Abort(err) => {
                        terminal_history_event =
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
                        &total_usage,
                        last_stop.clone(),
                        &mut history,
                        &tx,
                        finish_tool,
                        finish_schema.as_ref(),
                        &ret_id,
                        &tc_order,
                        &tc_args,
                        &mut repair_left,
                        &mut finish_retries,
                        &run_id,
                    )
                    .await
                {
                    ReturnAction::Continue => continue,
                    ReturnAction::Finish => {
                        if let Some(ctx) = self.hook_ctx(&deps, iteration_n, &total_usage, &run_id)
                        {
                            let mut event = history::HistoryEvent::new(
                                &ctx.session_id,
                                &ctx.run_id,
                                ctx.step,
                                history::HistoryKind::TurnCompleted,
                            );
                            event.summary = Some("structured output accepted".to_string());
                            append_history_event(event).await;
                        }
                        after_turn_guard.run().await;
                        return Ok(history.to_vec());
                    }
                    ReturnAction::Abort(e) => {
                        if let Some(ctx) = self.hook_ctx(&deps, iteration_n, &total_usage, &run_id)
                        {
                            let mut event = history::HistoryEvent::new(
                                &ctx.session_id,
                                &ctx.run_id,
                                ctx.step,
                                history::HistoryKind::TurnErrored,
                            );
                            event.summary = Some(e.to_string());
                            append_history_event(event).await;
                        }
                        after_turn_guard.run().await;
                        return Err(e);
                    }
                }
            }

            // Phase 4 — dispatch this turn's tool calls (the two dedup guards,
            // the work-ledger record, and the convergence-nudge accounting all
            // live in [`run_tool_calls`]).
            let tool_results = self
                .run_tool_calls(
                    &deps,
                    iteration_n,
                    &total_usage,
                    &iter_span,
                    &tx,
                    &tc_order,
                    &tc_starts,
                    &tc_args,
                    &mut call_counts,
                    &mut result_seen,
                    &mut work_ledger,
                    &mut gathering_calls,
                    &run_id,
                )
                .await;

            // Append tool results as user message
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
            if !convergence_nudged && gathering_calls >= CONVERGENCE_NUDGE_THRESHOLD {
                convergence_nudged = true;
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
            self.hook_ctx(&deps, iteration_n, &total_usage, &run_id),
            terminal_history_event,
        ) {
            let mut event =
                history::HistoryEvent::new(&ctx.session_id, &ctx.run_id, ctx.step, kind);
            event.summary = Some(summary);
            append_history_event(event).await;
        }
        after_turn_guard.run().await;
        Ok(history.to_vec())
    }
}
