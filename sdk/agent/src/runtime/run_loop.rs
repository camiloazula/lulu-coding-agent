use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;

use capabilities_core::history;
use model::{CallDecision, Message, Part};

use super::cut_reply::{CutCall, CutKind};
use super::final_report::{held_results, ReportFor, REPORT_REQUEST_LIMIT};
use super::finish::{ReturnAction, TerminalAction};
use super::incomplete::{IncompleteReason, TurnIncomplete};
use super::iteration::{IterationOutcome, ThinkingRecovery, ThinkingStop};
use super::lifecycle::append_history_event;
use super::request::build_assistant_message;
use super::resume::plan_resume;
use super::run_state::{Advertised, RunState};
use super::stream::StreamOutcome;
use super::tool_recovery::recover_tool_call;
use super::turn_history::{backfill_placeholder, RunMessages};
use super::turn_start::{TurnOpening, TurnStart};
use super::{
    AgentError, RunEvent, Runner, CUT_REPLY_LIMIT, RECOVERED_CALL_LIMIT, RUN_LOOP_NAME,
    TRUNCATED_RESEND_LIMIT,
};

/// Whether a stream ended because it broke in the middle of a tool call: it
/// stopped before the call's arguments were whole, or the server said the
/// call did not parse.
fn is_truncated(result: &Result<(), AgentError>) -> bool {
    matches!(
        result,
        Err(AgentError::Model(model::ModelError::Stream {
            kind: model::StreamErrorKind::Truncated | model::StreamErrorKind::BrokenCall,
            ..
        }))
    )
}

/// How a prompt run resumes the session's unfinished last turn. The
/// conversation layer builds it from the journal; the run puts `preamble`
/// ahead of the user's message, journals
/// [`history::HistoryKind::TurnRecovered`], requires a tool call on its first
/// request when `requires_call` says the message continues the old one, and
/// marks an incomplete ending as the second strike.
#[derive(Debug, Clone)]
pub(crate) struct Recovery {
    /// What the model reads before the user's message: a note on how the
    /// unfinished turn ended, and its question restated.
    pub(crate) preamble: String,
    /// The question it restates, as journaled.
    pub(crate) question: String,
    /// The run it resumes.
    pub(crate) resumes: String,
    /// Every run of the unfinished turn, `resumes` last: what they started
    /// (a job a failed turn left running) is this run's own news.
    pub(crate) runs: Vec<String>,
    /// The question's images, sent again with it.
    pub(crate) images: Vec<Part>,
    /// The new message continues the old one, so the first request requires
    /// a tool call; any other message leaves the choice to the model.
    pub(crate) requires_call: bool,
}

/// What a run is asked to do.
pub(super) enum RunInput {
    /// Answer a new user message, resuming an unfinished turn when
    /// `recovery` says so.
    Prompt {
        text: String,
        images: Vec<Part>,
        recovery: Option<Recovery>,
    },
    /// Resume the deferred tool calls the history ends on, with the caller's
    /// decisions (see [`super::resume`]).
    Resume(Vec<CallDecision>),
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    pub(super) async fn run_loop(
        &self,
        deps: D,
        input: RunInput,
        history: Vec<Message>,
        tx: mpsc::Sender<RunEvent<O>>,
    ) -> Result<RunMessages, AgentError> {
        // A resume is checked against the history before anything starts: an
        // invalid one fires no hook and appends nothing.
        let (opening, resume) = match &input {
            RunInput::Prompt {
                text,
                images,
                recovery,
            } => (
                TurnOpening::Prompt {
                    text,
                    images: images.clone(),
                    recovery: recovery.as_ref(),
                },
                None,
            ),
            RunInput::Resume(decisions) => {
                let plan = plan_resume(&history, decisions.clone())?;
                let summary = format!(
                    "{} decision(s) for {} deferred tool call(s)",
                    plan.decisions.len(),
                    plan.calls.len()
                );
                (TurnOpening::Resume { summary }, Some(plan))
            }
        };
        // Structured runs advertise a synthetic finish tool and receive a
        // bounded schema-repair budget. This decision is fixed for the run.
        let use_structured = std::any::TypeId::of::<O>() != std::any::TypeId::of::<String>();
        let valid_tool_names = self
            .tools
            .iter()
            .map(|tool| tool.def.name.clone())
            .collect();
        let mut state = RunState::new(
            self.caller_run_id(&deps)
                .unwrap_or_else(crate::tool_offload::new_run_id),
            valid_tool_names,
            use_structured,
            self.max_repair_attempts,
        );
        state.request_count = self.request_count_for(&deps);
        state.last_sent = self.last_sent_for(&deps);
        // Jobs that ended before this run began are no change in it.
        if let Some(board) = self.job_board(&deps, 0, &state.total_usage, &state.run_id) {
            state.memory.jobs_ended(board.ended());
        }
        // A resumed turn is the second strike if it stops again. When the
        // message continues the old turn, it owes an action too: its first
        // request requires a call.
        if let RunInput::Prompt {
            recovery: Some(recovery),
            ..
        } = &input
        {
            state.recovering = true;
            state.own_runs.extend(recovery.runs.iter().cloned());
            if recovery.requires_call {
                state.next_tool_choice = model::ToolChoice::Required;
            }
        }
        let (mut history, mut after_turn_guard) = match self
            .start_turn(&deps, opening, history, &state.run_id, &tx)
            .await
        {
            TurnStart::Started {
                history,
                after_turn_guard,
            } => (history, after_turn_guard),
            TurnStart::Aborted(messages) => return Ok(messages),
        };

        let tool_defs = self.all_tool_defs(use_structured);
        // Until a request is built, the tools it will advertise are the ones
        // not deferred (a resumed run runs its calls before the first).
        state.advertised = Advertised::before_the_first_request(&tool_defs);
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
        let mut resume = resume;
        loop {
            // A resumed run's first pass runs the deferred calls; the model
            // loop then continues exactly as after any tool batch.
            if let Some(plan) = resume.take() {
                if self
                    .run_resumed_calls(&deps, &mut state, &mut history, &plan, &tx)
                    .await
                    .is_break()
                {
                    break;
                }
                continue;
            }

            let iteration_n = state.begin_iteration();

            // Hard ceiling: a model that keeps calling a failing tool would
            // otherwise loop forever (C5). The turn does not just end in an
            // error with what it found thrown away: the model is asked, once,
            // for a report, and any call it still makes is held
            // (`final_report`).
            if state.reporting.is_none() && iteration_n > self.max_iterations {
                self.begin_report(
                    &mut state,
                    &mut history,
                    ReportFor::IterationCap {
                        max: self.max_iterations,
                    },
                    &tx,
                )
                .await;
            }
            if let Some(why) = state.reporting {
                if state.report_requests >= REPORT_REQUEST_LIMIT {
                    self.end_with_summary(&mut state, &mut history, why, &tx)
                        .await;
                    break;
                }
                state.report_requests += 1;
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
                result: mut stream_result,
                text_buf,
                think_blocks,
                mut tc_starts,
                mut tc_args,
                mut tc_order,
                tc_text_at: _tc_text_at,
                tc_ended,
                saw_done: _saw_done,
                last_stream_usage: _last_stream_usage,
                usage_reported: _usage_reported,
                last_stop,
                usage_delta: _usage_delta,
                thinking_cut,
                thinking_repeat,
                repeat_cut,
                cut: run_cut,
                first_token: _first_token,
            } = stream;

            // The model thought past its limit, or its thinking began to
            // repeat itself, and the stream was stopped: drop the half-reply
            // (nothing of it is recorded, so the history stays as it was and
            // no tool call is left half-made). Where the engine can turn its
            // thinking off the next request asks again without reasoning; on
            // any other request the same one goes again with a note, and a
            // second stop in a row ends the turn incomplete. The text it
            // streamed first is marked a draft, as a broken stream's is; a
            // call it had begun never ran.
            let thinking_stop = thinking_cut
                .map(|(thought, limit)| ThinkingStop::PastLimit { thought, limit })
                .or_else(|| {
                    thinking_repeat
                        .map(|(thought, looped)| ThinkingStop::Repeated { thought, looped })
                });
            if let Some(stop) = thinking_stop {
                match state.last_thinking_recovery {
                    ThinkingRecovery::ReasoningOff => {
                        self.cut_thinking(&mut state, iteration_n, stop, &text_buf, &tx)
                            .await;
                    }
                    ThinkingRecovery::Told => {
                        if self
                            .tell_thinking_stopped(
                                &mut state,
                                &mut history,
                                iteration_n,
                                stop,
                                &text_buf,
                                &tx,
                            )
                            .await
                        {
                            break;
                        }
                    }
                }
                continue;
            }

            // The reply started repeating itself and the stream was stopped:
            // the text is already cut back to where the loop began, and the
            // reply goes on as a finished one.
            if let Some((dropped, bytes)) = repeat_cut {
                tracing::warn!(
                    run_id = %state.run_id,
                    step = iteration_n,
                    dropped,
                    bytes,
                    "the reply repeated itself; stopped it and dropped the loop"
                );
                let _ = tx.send(RunEvent::RepeatCut { dropped, bytes }).await;
            }

            // Reactive overflow recovery: the server rejected the request for
            // length (our window estimate was too high, or proactive shedding
            // didn't fire). Shed every stale tool-result body and retry this
            // iteration. With nothing left to shed, compact the saved
            // conversation once, as a refusal before sending would, and retry; past
            // that the overflow is irreducible: propagate it rather than spin.
            // The carried conversation is weighed as it was sent: nothing
            // shed it, so a shed copy would call a pass not worth it where
            // the retry is the same request again.
            // Every retry in this loop (this one, the thinking cut, the
            // broken-stream re-send) `continue`s to the top, which begins
            // another iteration: a retry spends one of the turn's
            // `max_iterations`, so the cap bounds the run loop's requests
            // (not a transport's own retries, nor the summary call). Only a
            // request rebuilt before it is sent (the in-turn compaction of a
            // refusal) shares its iteration.
            if matches!(
                &stream_result,
                Err(AgentError::Model(model::ModelError::ContextOverflow { .. }))
            ) {
                // The refused request took its tool choice: the retry asks the
                // same (a recovering turn's `Required`, say).
                state.next_tool_choice = state.last_tool_choice;
                state.answer_without_reasoning = state.last_answer_without_reasoning;
                // The stubs invite a re-run, once: the guards forget each call
                // the first time its result is shed.
                let shed =
                    history.shed_tail_tool_results(0, &mut |shed| state.memory.on_shed(shed));
                if !shed.is_empty() {
                    tracing::warn!(
                        "subagent context overflow; shed stale tool results and retrying iteration"
                    );
                    continue;
                }
                if state.in_turn_pass.is_open()
                    && history.carried_is_larger_unshed()
                    && self
                        .compact_in_turn(&deps, &mut state, &mut history, &tx)
                        .await
                {
                    tracing::warn!(
                        "context overflow with nothing to shed; compacted the saved conversation and retrying iteration"
                    );
                    continue;
                }
            }

            // The report the turn is asked for when it is out of steps
            // (`final_report`): its text is the turn's last message and the
            // turn ends incomplete. A call the model makes anyway is held and
            // answered, and it is asked once more; a request that failed, or a
            // reply that still has no text, ends the turn on the summary the
            // run writes itself.
            // How the reply was cut while a call was being written, if it
            // was (see `cut_reply`). It is read first so the report below
            // never takes a half-written call, or the text of a silenced
            // stream, for what the model meant.
            let cut_kind = CutKind::of(
                &stream_result,
                last_stop.as_ref(),
                run_cut.as_ref(),
                !tc_order.is_empty(),
            );
            if let Some(why) = state.reporting {
                // A cut reply keeps the calls that arrived whole (held, like
                // any call after the report was asked for); the call it was
                // writing is gone, not sent back with arguments it never
                // finished. What it wrote of a report is not the report: a
                // reply cut short has no end (the run writes the summary).
                let cut_reply = stream_result.is_ok() && cut_kind.is_some();
                if let (true, Some(kind)) = (cut_reply, &cut_kind) {
                    let looped = match kind {
                        CutKind::Looped { id } => Some(id.as_str()),
                        _ => None,
                    };
                    let (whole, lost) = self.split_whole_calls(
                        &state,
                        &CutCall {
                            order: &tc_order,
                            starts: &tc_starts,
                            args: &tc_args,
                            ended: &tc_ended,
                        },
                        looped,
                    );
                    tracing::warn!(
                        run_id = %state.run_id,
                        step = iteration_n,
                        kept = whole.len(),
                        dropped = %lost.join(", "),
                        cut = ?kind,
                        "the report was cut while a tool call was being written"
                    );
                    tc_order.retain(|id| whole.contains(id));
                    tc_starts.retain(|id, _| whole.contains(id));
                    tc_args.retain(|id, _| whole.contains(id));
                }
                if stream_result.is_ok()
                    && !cut_reply
                    && tc_order.is_empty()
                    && !text_buf.trim().is_empty()
                {
                    history.push(build_assistant_message(
                        think_blocks,
                        text_buf,
                        &[],
                        &tc_starts,
                        &tc_args,
                    ));
                    let ending = TurnIncomplete {
                        reason: why.reason(),
                        promised: why.promised(),
                        recovery_spent: state.recovering,
                    };
                    state.terminal_history_event =
                        Some((history::HistoryKind::TurnIncomplete, ending.summary()));
                    self.end_incomplete(&tx, &state.total_usage, &state.run_id, ending)
                        .await;
                    break;
                }
                if stream_result.is_ok() && !tc_order.is_empty() {
                    history.push(build_assistant_message(
                        think_blocks,
                        text_buf,
                        &tc_order,
                        &tc_starts,
                        &tc_args,
                    ));
                    history.push(held_results(&tc_order, why));
                    if state.report_requests < REPORT_REQUEST_LIMIT {
                        continue;
                    }
                } else if stream_result.is_ok() {
                    history.push(build_assistant_message(
                        think_blocks,
                        text_buf,
                        &[],
                        &tc_starts,
                        &tc_args,
                    ));
                    backfill_placeholder(&mut history);
                }
                self.end_with_summary(&mut state, &mut history, why, &tx)
                    .await;
                break;
            }

            // The reply was cut while a call was being written (the length
            // limit, a connection that dropped, a silent stream, a call whose
            // arguments looped): the calls that arrived whole are kept and
            // the rest never ran. The same request is never sent again for
            // it, since it would be cut the same way (`cut_reply`).
            let mut cut_ending = None;
            match cut_kind {
                // Only a request that ended uncut starts the count again: a
                // broken-call error or a retry after an overflow is not one.
                None if stream_result.is_ok() => state.budgets.reset_cuts(),
                None => {}
                Some(kind) => {
                    let looped = match &kind {
                        CutKind::Looped { id } => Some(id.clone()),
                        _ => None,
                    };
                    let (whole, lost) = self.split_whole_calls(
                        &state,
                        &CutCall {
                            order: &tc_order,
                            starts: &tc_starts,
                            args: &tc_args,
                            ended: &tc_ended,
                        },
                        looped.as_deref(),
                    );
                    // A connection that dropped with nothing whole to keep is
                    // not the model's doing: the request is sent again, once
                    // (just below).
                    if kind != CutKind::Dropped || !whole.is_empty() {
                        let reason = state.budgets.count_cut(kind.reason());
                        let spent = state.budgets.cuts_in_a_row >= CUT_REPLY_LIMIT;
                        let looped_tool = looped
                            .as_ref()
                            .and_then(|id| tc_starts.get(id))
                            .map(String::as_str);
                        let note = kind.note(whole.len(), &lost, looped_tool);
                        tracing::warn!(
                            run_id = %state.run_id,
                            step = iteration_n,
                            kept = whole.len(),
                            dropped = %lost.join(", "),
                            cut = ?kind,
                            "the reply was cut while a tool call was being written; going on without that call"
                        );
                        tc_order.retain(|id| whole.contains(id));
                        tc_starts.retain(|id, _| whole.contains(id));
                        tc_args.retain(|id, _| whole.contains(id));
                        stream_result = Ok(());
                        let ending = TurnIncomplete {
                            reason,
                            promised: lost.join(", "),
                            recovery_spent: state.recovering,
                        };
                        if tc_order.is_empty() {
                            // Nothing to run: what it wrote stays, with no
                            // call, and it is told.
                            history.push(build_assistant_message(
                                think_blocks,
                                text_buf,
                                &[],
                                &tc_starts,
                                &tc_args,
                            ));
                            backfill_placeholder(&mut history);
                            if spent {
                                state.terminal_history_event =
                                    Some((history::HistoryKind::TurnIncomplete, ending.summary()));
                                self.end_incomplete(&tx, &state.total_usage, &state.run_id, ending)
                                    .await;
                                break;
                            }
                            // The next request is this one's again, told.
                            state.next_tool_choice = state.last_tool_choice;
                            state.answer_without_reasoning = state.last_answer_without_reasoning;
                            super::finish::nudge(
                                &tx,
                                &mut history,
                                crate::NudgeKind::CallCut,
                                note,
                            )
                            .await;
                            continue;
                        }
                        cut_ending = Some((ending, note, spent));
                    }
                }
            }

            // The stream broke in the middle of a tool call, so the call's
            // arguments never arrived whole, or the server said the model's
            // call did not parse and kept it back. Send the same request once
            // more; broken again, the turn ends incomplete instead of in an error.
            // The broken reply is never recorded: its call has no result.
            if is_truncated(&stream_result) {
                let calling = tc_order
                    .iter()
                    .filter_map(|id| tc_starts.get(id).map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(", ");
                if state.budgets.truncated_resends < TRUNCATED_RESEND_LIMIT {
                    state.budgets.truncated_resends += 1;
                    state.next_tool_choice = state.last_tool_choice;
                    state.answer_without_reasoning = state.last_answer_without_reasoning;
                    tracing::warn!(
                        run_id = %state.run_id,
                        step = iteration_n,
                        tools = %calling,
                        "the stream broke during a tool call; sending the request again"
                    );
                    // The text streamed before the call is streamed again by
                    // the retry: mark this copy a draft.
                    if !text_buf.trim().is_empty() {
                        let _ = tx
                            .send(RunEvent::FinishRejected {
                                capability: RUN_LOOP_NAME.to_string(),
                                reason:
                                    "the stream broke during a tool call; sending the request again"
                                        .to_string(),
                                // This stream's text only, as a thinking
                                // cut's is.
                                draft_bytes: Some(text_buf.len()),
                            })
                            .await;
                    }
                    // The same request goes again, nothing added: the calls
                    // it was writing are discarded, and the trace says so.
                    let _ = tx
                        .send(RunEvent::Nudged {
                            kind: crate::NudgeKind::Resent,
                            text: None,
                            calls: tc_order
                                .iter()
                                .filter_map(|id| tc_starts.get(id).cloned())
                                .collect(),
                        })
                        .await;
                    continue;
                }
                // Keep what it wrote, without the broken call, so the history
                // it returns stays valid.
                history.push(build_assistant_message(
                    think_blocks,
                    text_buf,
                    &[],
                    &tc_starts,
                    &tc_args,
                ));
                backfill_placeholder(&mut history);
                let ending = TurnIncomplete {
                    reason: IncompleteReason::Truncated,
                    promised: calling,
                    recovery_spent: state.recovering,
                };
                state.terminal_history_event =
                    Some((history::HistoryKind::TurnIncomplete, ending.summary()));
                self.end_incomplete(&tx, &state.total_usage, &state.run_id, ending)
                    .await;
                break;
            }

            // Await teardown before propagating: a plain `?` here would return
            // before `after_turn_guard.run()` runs, leaving cleanup to the
            // unawaited `Drop` path (best-effort, detached, cancellation-only
            // by design) for what is usually a routine HTTP/rate-limit/stream
            // error rather than a cancellation. Matches the awaited-guard
            // pattern used at every other exit point in this loop.
            if let Err(e) = stream_result {
                // An overflow that ends the turn after a pass ran says what
                // became of the pass, as a refusal before sending does.
                let e = match (&e, state.in_turn_pass.refusal_words()) {
                    (AgentError::Model(model::ModelError::ContextOverflow { .. }), Some(pass)) => {
                        AgentError::Budget(super::request_cycle::overflow_after_pass(pass))
                    }
                    _ => e,
                };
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
            // Not for text with a quoted call put back in it (`quoted_call`):
            // the server took that for a call and it was not one, so it is
            // not recovered into one either.
            if tc_order.is_empty()
                && !state.call_text_restored
                && state.recovered_calls < RECOVERED_CALL_LIMIT
            {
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
                        &mut state,
                        last_stop.clone(),
                        &mut history,
                        &tx,
                        use_structured,
                        finish_tool,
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
                    TerminalAction::Incomplete(ending) => {
                        state.terminal_history_event =
                            Some((history::HistoryKind::TurnIncomplete, ending.summary()));
                        break;
                    }
                }
            }
            // The model moved on to a tool call: text cut off at the length
            // limit before it is no longer the start of an answer, and an
            // answer it gives next comes after more work than a sent-back
            // one's rewrite (`bounce`).
            state.continued_text.clear();
            state.sent_back.moved_on();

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
                        &mut state.budgets,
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
                        return Ok(history.snapshot());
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
            // the work-ledger record, and the gathering streak all live in
            // [`run_tool_calls`]).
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
                    &mut state.memory,
                    &mut state.gathering,
                    &mut state.edit_streaks,
                    &state.advertised,
                    &state.run_id,
                    &std::collections::HashMap::new(),
                )
                .await;

            if let Some(last) = tc_order.last() {
                state.last_tool = self.resolve_tool_name(&tc_starts[last]).to_string();
            }

            if self
                .settle_batch(&deps, &mut state, &mut history, batch, &tx)
                .await
                .is_break()
            {
                break;
            }

            // The calls that arrived whole have run and their results are in:
            // now the model is told what was cut, or, for the second cut in a
            // row, the turn ends incomplete with those results kept.
            if let Some((ending, note, spent)) = cut_ending {
                if spent {
                    state.terminal_history_event =
                        Some((history::HistoryKind::TurnIncomplete, ending.summary()));
                    self.end_incomplete(&tx, &state.total_usage, &state.run_id, ending)
                        .await;
                    break;
                }
                if state.reporting.is_none() {
                    super::finish::nudge(&tx, &mut history, crate::NudgeKind::CallCut, note).await;
                }
            }
        }

        // A one-shot run ends the process with the turn: a job the model did
        // not end is stopped, with a notice.
        self.end_one_shot_job(&deps, &state, &tx).await;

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
        Ok(history.snapshot())
    }
}
