use capabilities_core::history;
use model::{Message, StopReason, ToolChoice, Usage};

use super::bounce;
use super::capability_set::FinishVeto;
use super::event_sink::Events;
use super::incomplete::{first_line, promised_action, IncompleteReason, TurnIncomplete};
use super::lifecycle::{append_history_event, truncate_for_history};
use super::output_spec::OutputSpec;
use super::run_state::{RetryBudgets, RunState};
use super::stream::StreamedCall;
use super::tool_recovery::{announces_action, looks_like_tool_call, StallSignal};
use super::turn_history::{backfill_placeholder, pair_superseded, TurnHistory};
use super::{
    AgentError, Deps, RunEvent, Runner, TypedOutput, FINISH_RETRY_LIMIT,
    MALFORMED_TOOL_RETRY_LIMIT, MAX_TOKENS_CONTINUE_LIMIT, RUN_LOOP_NAME, STALL_NUDGE_LIMIT,
    STALL_PROGRESS_CALLS,
};

/// What the model is told when its reply stopped at the length limit.
pub(super) const MAX_TOKENS_CONTINUE_NUDGE: &str = "Your last reply was cut off at the length \
     limit. Continue exactly where it stopped, without repeating what you already wrote.";

/// What the model is told when its reply stopped at the length limit with
/// nothing but reasoning in it: there is no answer text to continue, and the
/// retry asks without reasoning.
pub(super) const MAX_TOKENS_ANSWER_NUDGE: &str = "Your last reply was cut off at the length \
     limit while you were still reasoning, before any answer. Do not reason further: answer \
     now, briefly, from what you have already learned, or call the tool you need.";

/// What the model is told when its reply was empty: no text, no tool call.
pub(super) const EMPTY_REPLY_NUDGE: &str =
    "Your last reply was empty. Make the tool call you need, or give your final answer now.";

/// Add lulu's own message `text` to the conversation, to make the model go
/// on, and say so ([`RunEvent::Nudged`]): the trace shows it, as the model is
/// sent it (redacted). What is added, and when, is the guard's; this only
/// tells.
pub(super) async fn nudge<O>(
    events: &Events<O>,
    history: &mut TurnHistory,
    kind: crate::NudgeKind,
    text: String,
) {
    let mut shown = text.clone();
    redaction::scrub_text(&mut shown);
    history.push_notice(kind.id(), &text);
    events
        .send(RunEvent::Nudged {
            kind,
            text: Some(shown),
            calls: Vec::new(),
        })
        .await;
}

/// Say, in the trace and the log only, that lulu knows something it does
/// not tell the model: no message is added to the conversation, and the
/// next request is the one it would have been ([`RunEvent::Nudged`]). `text`
/// goes to the trace, which keeps payloads only where they are asked for; the
/// log gets `logged`, which names the jobs and holds no output of theirs.
pub(super) async fn note<O>(
    events: &Events<O>,
    kind: crate::NudgeKind,
    text: String,
    logged: &str,
) {
    let mut shown = text;
    redaction::scrub_text(&mut shown);
    let mut logged = logged.to_string();
    redaction::scrub_text(&mut logged);
    tracing::info!(kind = ?kind, "{logged}");
    events
        .send(RunEvent::Nudged {
            kind,
            text: Some(shown),
            calls: Vec::new(),
        })
        .await;
}

/// What [`Runner::handle_terminal_text`] decided for a turn that ended with no
/// tool calls. The loop dispatches on this small enum: `Continue` re-enters the
/// loop (a repair/nudge/veto already pushed its messages), `Finish` breaks out
/// after a final answer, and `Abort` breaks out after surfacing an error.
pub(super) enum TerminalAction {
    /// Re-enter the loop: a repair message / nudge / veto was pushed.
    Continue,
    /// End the turn successfully: `FinalOutput` + `Done` were already sent.
    Finish,
    /// End the turn with an error event already sent.
    Abort(AgentError),
    /// End the turn without an answer: `TurnIncomplete` + `Done` were
    /// already sent.
    Incomplete(TurnIncomplete),
}

/// What [`Runner::handle_return_output`] decided for an assistant turn that
/// called the terminal `_return_output` tool. The loop dispatches on it:
/// `Continue` re-enters the loop (a repair/veto pairing was pushed), `Finish`
/// ends the run successfully (the `FinalOutput`/`Done` events were already
/// sent), `Abort` ends it with an `OutputParse` error (the `Error` event was
/// already sent). Both terminal arms still need the loop to run the `after_turn`
/// teardown guard before returning.
pub(super) enum ReturnAction {
    /// Re-enter the loop: a repair/veto message pair was pushed.
    Continue,
    /// Success terminal: `FinalOutput` + `Done` already sent; return `Ok`.
    Finish,
    /// Error terminal: `Error` already sent; return `Err` with this error.
    Abort(AgentError),
}

impl<D: Deps, O: TypedOutput> Runner<D, O> {
    /// Handle a terminal turn that ended with NO tool calls — the free-text
    /// terminal-end policies, in order, collapsed onto a small returned enum:
    /// structured-no-call repair, length-limit continuation, malformed-tool
    /// retry, stall nudge, empty-turn nudge, `before_finish` veto, then the
    /// final decode. Each spends its own counter in `state.budgets`. A retry
    /// path pushes its nudge (after a placeholder where the reply may be
    /// empty) and signals [`TerminalAction::Continue`]; the accept/error paths
    /// emit their events and return [`TerminalAction::Finish`] or
    /// [`TerminalAction::Abort`]; a cut-off reply or a stall whose one retry
    /// is spent ends [`TerminalAction::Incomplete`].
    #[expect(
        clippy::too_many_arguments,
        reason = "terminal-turn state threaded explicitly; run_loop is the sole caller"
    )]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) async fn handle_terminal_text(
        &self,
        deps: &D,
        state: &mut RunState,
        last_stop: Option<StopReason>,
        history: &mut TurnHistory,
        events: &Events<O>,
        output: &OutputSpec<O>,
        finish_tool: &str,
    ) -> TerminalAction {
        let iteration_n = state.iteration;
        let total_usage = state.total_usage.clone();
        let total_usage = &total_usage;
        let run_id = state.run_id.clone();
        let run_id = run_id.as_str();
        if output.finish.is_some() {
            let budgets = &mut state.budgets;
            // Structured output expected but the model didn't call
            // `_return_output`. With repair budget left, nudge it to
            // call the tool and retry; otherwise keep legacy behavior
            // (surface the error and end the turn).
            if budgets.repair_left > 0 {
                budgets.repair_left -= 1;
                // An empty assistant turn breaks role alternation on
                // some providers (400). Give the just-pushed message a
                // placeholder so the transcript replays cleanly.
                backfill_placeholder(history);
                nudge(
                    events,
                    history,
                    crate::NudgeKind::StructuredRepair,
                    format!(
                        "You must call the `{finish_tool}` tool with your final \
                         structured output."
                    ),
                )
                .await;
                return TerminalAction::Continue;
            }
            let err = AgentError::OutputParse(format!("model did not call {finish_tool}"));
            events.send(RunEvent::Error(err)).await;
            return TerminalAction::Abort(AgentError::OutputParse(format!(
                "model did not call {finish_tool}"
            )));
        }
        // O = String: wrap accumulated text as a JSON string value. After a
        // length-limit continuation, the answer is the cut-off text followed
        // by this reply.
        let reply = history
            .last()
            .map(Message::text_content)
            .unwrap_or_default();

        // The reply stopped at the length limit: it is not an answer yet. Ask
        // once for the rest, keeping what it wrote; cut off again, the turn
        // ends incomplete.
        if last_stop == Some(StopReason::MaxTokens) {
            if state.budgets.max_tokens_continues >= MAX_TOKENS_CONTINUE_LIMIT {
                let ending = TurnIncomplete {
                    reason: IncompleteReason::MaxTokens,
                    promised: String::new(),
                    recovery_spent: state.recovering,
                };
                return self
                    .end_incomplete(events, total_usage, run_id, ending)
                    .await;
            }
            state.budgets.max_tokens_continues += 1;
            // Only reasoning was written: nothing to continue, and the same
            // effort would spend the same budget the same way.
            let reasoning_only = reply.trim().is_empty();
            state.once_ceiling = if reasoning_only {
                crate::effort::Ceiling::Off
            } else {
                crate::effort::Ceiling::Unlowered
            };
            state.continued_text.push_str(&reply);
            tracing::info!(
                run_id,
                step = iteration_n,
                reply_chars = reply.chars().count(),
                "reply cut off at the length limit; asking the model to continue"
            );
            backfill_placeholder(history);
            let (kind, text) = if reasoning_only {
                (crate::NudgeKind::LengthAnswer, MAX_TOKENS_ANSWER_NUDGE)
            } else {
                (crate::NudgeKind::LengthContinue, MAX_TOKENS_CONTINUE_NUDGE)
            };
            nudge(events, history, kind, text.to_string()).await;
            return TerminalAction::Continue;
        }
        // The cut-off prefix belongs to this reply only: taking it leaves every
        // later retry (a veto's rewrite, a nudge's answer) starting clean.
        let text = format!("{}{reply}", std::mem::take(&mut state.continued_text));
        let budgets = &mut state.budgets;
        let next_tool_choice = &mut state.next_tool_choice;

        // The text LOOKS like a tool call but recovery couldn't turn it
        // into one (a dialect we don't parse, or an unknown/typo'd tool
        // name): tell the model its call was malformed and have it
        // re-issue a real one — rather than accepting the markup as the
        // answer. The format-agnostic backstop behind `recover_tool_call`;
        // bounded, and forces a tool call on the retry.
        // Not when the text holds a call the server delivered and the run
        // put back (`quoted_call`): that is a quote the server took for a
        // call, which is how the answer reads whole.
        if budgets.malformed_tool_retries < MALFORMED_TOOL_RETRY_LIMIT
            && !state.call_text_restored
            && looks_like_tool_call(&text)
        {
            budgets.malformed_tool_retries += 1;
            *next_tool_choice = ToolChoice::Required;
            // The tools the request it answers advertised: it is told to call
            // only what it can see, not every tool the run has registered.
            let available = state.advertised.list();
            // The reply may have nothing of its own (a repeat cut dropped a
            // continuation whole): an assistant turn with no parts is
            // rejected by some providers.
            backfill_placeholder(history);
            nudge(
                events,
                history,
                crate::NudgeKind::MalformedCall,
                format!(
                    "Your last message looks like a tool call written as text, so nothing ran. \
                     Make it as a real tool call, with one of these tools: {available}."
                ),
            )
            .await;
            return TerminalAction::Continue;
        }

        // The reply announced an action ("Let me read …:") but made no tool
        // call, or the server said it stopped to call a tool and none
        // arrived: keep the text, nudge, and require a call on the retry. A
        // stall is nudged again only after a tool call ran since the last
        // nudge (the call its retry forces and one more: the model recovered,
        // and stalled anew), at most
        // `STALL_NUDGE_LIMIT` times; a stall with no call in between, or the
        // last one, ends the turn incomplete rather than passing the
        // announcement off as the answer.
        let signal = if last_stop == Some(StopReason::ToolUse) {
            Some(StallSignal::ToolUseWithoutCall)
        } else {
            announces_action(&text)
        };
        if let Some(signal) = signal {
            let no_progress =
                budgets.stall_nudges > 0 && budgets.ran_since_stall_nudge < STALL_PROGRESS_CALLS;
            if budgets.stall_nudges >= STALL_NUDGE_LIMIT || no_progress {
                let ending = TurnIncomplete {
                    reason: IncompleteReason::Stalled,
                    promised: promised_action(&text),
                    recovery_spent: state.recovering,
                };
                return self
                    .end_incomplete(events, total_usage, run_id, ending)
                    .await;
            }
            budgets.stall_nudges += 1;
            budgets.ran_since_stall_nudge = 0;
            *next_tool_choice = ToolChoice::Required;
            self.record_stall(deps, iteration_n, total_usage, run_id, signal, &text)
                .await;
            // A `ToolUse` stop can carry no text at all.
            backfill_placeholder(history);
            nudge(
                events,
                history,
                signal.nudge_kind(),
                signal.nudge().to_string(),
            )
            .await;
            return TerminalAction::Continue;
        }

        // Terminal turn with nothing in it: nudge once for a tool call or a
        // real answer rather than accepting an empty output that would abort
        // the workflow node downstream. The retry is not forced to call a
        // tool: the nudge offers the answer too, and a request that requires
        // a call contradicts it.
        if text.trim().is_empty() && budgets.empty_turn_nudges < 1 {
            budgets.empty_turn_nudges += 1;
            // The assistant turn we just pushed has empty parts, which
            // some providers reject (breaks role alternation / 400).
            // Give it a placeholder so the transcript stays valid.
            backfill_placeholder(history);
            nudge(
                events,
                history,
                crate::NudgeKind::EmptyReply,
                EMPTY_REPLY_NUDGE.to_string(),
            )
            .await;
            return TerminalAction::Continue;
        }

        // A job ended that the model never waited on, or still runs and it
        // never waited on it: the answer goes back once, with what it needs
        // to know. The news is said once; the running job is held for once.
        if let Some(board) = self.job_board(deps, iteration_n, total_usage, run_id) {
            let news = board.take_news(&state.own_runs);
            // A job an earlier run started is that run's news: this run is
            // not told, and is not reopened for it.
            if !news.other.is_empty() {
                note(
                    events,
                    crate::NudgeKind::JobEndedEarlier,
                    super::job_news::ended_text(&news.other),
                    &super::job_news::ended_log(&news.other),
                )
                .await;
            }
            if !news.own.is_empty() {
                backfill_placeholder(history);
                nudge(
                    events,
                    history,
                    crate::NudgeKind::JobEnded,
                    super::job_news::ended_text(&news.own),
                )
                .await;
                return TerminalAction::Continue;
            }
            if !state.job_answer_held {
                if let Some(job) = board
                    .running()
                    .filter(|job| !job.waited && job.concerns(&state.own_runs))
                {
                    state.job_answer_held = true;
                    backfill_placeholder(history);
                    nudge(
                        events,
                        history,
                        crate::NudgeKind::JobRunning,
                        super::job_news::running_text(&job),
                    )
                    .await;
                    return TerminalAction::Continue;
                }
            }
        }

        // The rewrite of an answer a check sent back: one that answers the
        // note, or straight after it leaves most of the answer out, goes
        // back once more (`bounce`). Once a run, and none of the finish
        // retries: the checks still judge every answer they judged before.
        // One that still answers the note after that is accepted with a line
        // saying so.
        let shortfall = state.sent_back.judge(&text);
        if let Some(shortfall) = &shortfall {
            if state.sent_back.may_ask_again() {
                state.sent_back.asked_again();
                let veto = FinishVeto {
                    capability: RUN_LOOP_NAME.to_string(),
                    feedback: shortfall.feedback(),
                };
                self.record_finish_veto(
                    deps,
                    iteration_n,
                    total_usage,
                    run_id,
                    events,
                    &veto,
                    None,
                    "text",
                )
                .await;
                backfill_placeholder(history);
                veto.send_back(history, bounce::Rewrite::Text);
                return TerminalAction::Continue;
            }
        }
        let left_out = matches!(shortfall, Some(bounce::Shortfall::RepliesToNote { .. }));

        // Capability before_finish: let a capability veto the final
        // answer and send the model back for another pass. Bounded by
        // FINISH_RETRY_LIMIT so a validator can't loop the turn forever.
        if budgets.finish_retries < FINISH_RETRY_LIMIT {
            if let Some(veto) = self
                .run_before_finish(deps, iteration_n, total_usage, last_stop, &text, run_id)
                .await
            {
                budgets.finish_retries += 1;
                state.sent_back.record(&text);
                self.record_finish_veto(
                    deps,
                    iteration_n,
                    total_usage,
                    run_id,
                    events,
                    &veto,
                    Some(budgets.finish_retries),
                    "text",
                )
                .await;
                // Same guard as the empty-turn-nudge and structured
                // repair paths: on a 2nd+ empty terminal turn the
                // just-pushed assistant message has empty parts, and an
                // empty-parts assistant immediately followed by a user
                // message breaks role alternation on some providers
                // (400). Backfill a placeholder before the nudge. (A
                // normal terminal turn carries answer text, so this is a
                // no-op there.)
                backfill_placeholder(history);
                veto.send_back(history, bounce::Rewrite::Text);
                return TerminalAction::Continue;
            }
        } else {
            warn_finish_budget_spent(run_id, iteration_n, "text");
        }

        // Accepted. Only now may a capability tidy it: every check above
        // judged the raw reply, which the run's messages (and the provider's
        // raw capture) keep as the model wrote it.
        let mut text = text;
        self.run_after_finish(deps, iteration_n, total_usage, &mut text, run_id)
            .await;
        // What a capability adds under the answer, in its own words, after
        // the tidy pass so that nothing can rewrite it. It is answer text: it
        // streams as the end of the answer, and the output holds the same.
        // The run's own line about a rewrite that left the answer out comes
        // first: it is about the answer itself.
        let mut notes = Vec::new();
        if left_out {
            notes.push(bounce::LEFT_OUT_NOTE.to_string());
        }
        notes.extend(
            self.run_finish_notes(deps, iteration_n, total_usage, &text, run_id)
                .await,
        );
        for note in notes {
            let note = format!("\n\n{note}");
            text.push_str(&note);
            events.send(RunEvent::TextDelta(note)).await;
        }

        match output.decode(serde_json::Value::String(text)) {
            Ok(output) => {
                events.send(RunEvent::FinalOutput(output)).await;
                events
                    .send(RunEvent::Done {
                        usage: total_usage.clone(),
                    })
                    .await;
                TerminalAction::Finish
            }
            Err(e) => {
                let err = AgentError::OutputParse(format!("output parse: {e}"));
                events
                    .send(RunEvent::Error(AgentError::OutputParse(format!(
                        "output parse: {e}"
                    ))))
                    .await;
                TerminalAction::Abort(err)
            }
        }
    }

    /// Handle an assistant turn that called the terminal `_return_output` tool
    /// (possibly alongside real tools): the decode + repair ladder. Coerces the
    /// finish args to the schema, decodes to `O`, fires the shared
    /// `before_finish` veto, and on success emits `FinalOutput`/`Done`. On an
    /// invalid output (or a veto) with repair budget left, it pairs EVERY
    /// just-pushed `ToolCall` (the finish call carries the reason; siblings are
    /// superseded) so the transcript stays valid, pushes the retry nudge, and
    /// returns [`ReturnAction::Continue`]. `ret` is where the
    /// `_return_output` call the caller located is in `calls`.
    #[expect(
        clippy::too_many_arguments,
        reason = "terminal _return_output state threaded explicitly; run_loop is the sole caller"
    )]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) async fn handle_return_output(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        last_stop: Option<StopReason>,
        history: &mut TurnHistory,
        events: &Events<O>,
        finish_tool: &str,
        output: &OutputSpec<O>,
        calls: &[StreamedCall],
        ret: usize,
        budgets: &mut RetryBudgets,
        run_id: &str,
    ) -> ReturnAction {
        let ret_id = calls[ret].id.as_str();
        let args_str = &calls[ret].args;
        let trimmed = args_str.trim();
        let mut value = if trimmed.is_empty() {
            serde_json::Value::Object(serde_json::Map::new())
        } else {
            // Malformed args collapse to an empty object so the schema
            // mismatch surfaces through the same parse path below.
            serde_json::from_str(trimmed)
                .unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::new()))
        };
        // Coerce weak-model-style loose values (a stringified array/
        // object, `"false"`, `"None"`, …) to the schema's declared types
        // before the strict decode, so a model that emits valid content
        // in a loose encoding isn't bounced into a needless repair.
        // The schema is the finish tool's, as the model was offered it.
        if let Some(schema) = output
            .finish
            .as_ref()
            .and_then(|finish| finish.schema.as_ref())
        {
            value = model::coerce_loose_args(value, schema);
        }
        // A string view of the (coerced) structured output for the
        // finish-time validators, captured before `from_value` consumes
        // `value`.
        let value_str = value.to_string();
        match output.decode(value) {
            Ok(output) => {
                // before_finish gates the structured terminal path too
                // (the free-text path fires it above), so a grounding /
                // abstention validator's verdict applies whatever the
                // output type. Bounded by the same FINISH_RETRY_LIMIT.
                // Pair EVERY just-pushed ToolCall before the retry or the
                // assistant turn carries orphaned tool_use parts (400) —
                // mirroring the schema-repair branch below.
                if budgets.finish_retries < FINISH_RETRY_LIMIT {
                    if let Some(veto) = self
                        .run_before_finish(
                            deps,
                            iteration_n,
                            total_usage,
                            last_stop,
                            &value_str,
                            run_id,
                        )
                        .await
                    {
                        budgets.finish_retries += 1;
                        self.record_finish_veto(
                            deps,
                            iteration_n,
                            total_usage,
                            run_id,
                            events,
                            &veto,
                            Some(budgets.finish_retries),
                            "structured",
                        )
                        .await;
                        history.push(pair_superseded(
                            calls,
                            ret_id,
                            &format!("output rejected: {}", veto.feedback),
                            finish_tool,
                        ));
                        veto.send_back(history, bounce::Rewrite::Call(finish_tool));
                        return ReturnAction::Continue;
                    }
                } else {
                    warn_finish_budget_spent(run_id, iteration_n, "structured");
                }
                // SUCCESS is terminal — we return and end the run, so
                // sibling tool_use parts left unpaired are harmless.
                events.send(RunEvent::FinalOutput(output)).await;
                events
                    .send(RunEvent::Done {
                        usage: total_usage.clone(),
                    })
                    .await;
                ReturnAction::Finish
            }
            Err(e) => {
                // Invalid final output. With repair budget left, feed
                // the exact serde error back and let the model retry.
                if budgets.repair_left > 0 {
                    budgets.repair_left -= 1;
                    // Pair EVERY ToolCall in the just-pushed assistant
                    // turn so the transcript stays valid for the retry:
                    // the `_return_output` call carries the serde error;
                    // siblings are short-circuited as superseded.
                    history.push(pair_superseded(
                        calls,
                        ret_id,
                        &format!("invalid structured output: {e}"),
                        finish_tool,
                    ));
                    nudge(
                        events,
                        history,
                        crate::NudgeKind::SchemaRepair,
                        format!(
                            "Your `{finish_tool}` call did not match the required JSON \
                             schema. The exact error was: {e}. Call `{finish_tool}` ONE more \
                             time with ALL fields in a SINGLE call: include every REQUIRED \
                             field, put array/object fields as real JSON \
                             arrays/objects (not strings), and match the `{finish_tool}` JSON \
                             schema exactly."
                        ),
                    )
                    .await;
                    return ReturnAction::Continue;
                }
                // No budget → legacy behavior: surface the parse error
                // and abort with OutputParse, no retry.
                let err = AgentError::OutputParse(format!("output parse: {e}"));
                events
                    .send(RunEvent::Error(AgentError::OutputParse(format!(
                        "output parse: {e}"
                    ))))
                    .await;
                ReturnAction::Abort(err)
            }
        }
    }

    /// Make a rejection of the final answer visible: log which capability
    /// sent the answer back and why, journal it as
    /// [`history::HistoryKind::FinishRejected`], and tell the frontend with
    /// [`RunEvent::FinishRejected`] that the streamed answer was a draft.
    /// `retry` is a `before_finish` rejection's count against
    /// [`FINISH_RETRY_LIMIT`], and `None` for the run's own bounce of a
    /// rewrite (`bounce`), which counts against none; `path` names the
    /// terminal path (`"text"` or `"structured"`).
    #[expect(
        clippy::too_many_arguments,
        reason = "veto context threaded from the two terminal paths, its only callers"
    )]
    async fn record_finish_veto(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        events: &Events<O>,
        veto: &FinishVeto,
        retry: Option<u32>,
        path: &'static str,
    ) {
        let reason = first_line(&veto.feedback);
        if let Some(retry) = retry {
            tracing::info!(
                capability = %veto.capability,
                run_id,
                step = iteration_n,
                retry,
                limit = FINISH_RETRY_LIMIT,
                path,
                reason = %reason,
                "before_finish rejected the final answer; retrying"
            );
        } else {
            tracing::info!(
                capability = %veto.capability,
                run_id,
                step = iteration_n,
                path,
                reason = %reason,
                "the rewrite of a rejected answer left that answer out; sending it back once"
            );
        }
        events
            .send(RunEvent::FinishRejected {
                capability: veto.capability.clone(),
                reason: veto.feedback.clone(),
                draft_bytes: None,
            })
            .await;
        if let Some(ctx) = self.hook_ctx(deps, iteration_n, total_usage, run_id) {
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                history::HistoryKind::FinishRejected,
            );
            event.summary = Some(truncate_for_history(
                &format!("{}: {reason}", veto.capability),
                260,
            ));
            append_history_event(&ctx, event).await;
        }
    }
}

impl<D: Deps, O: TypedOutput> Runner<D, O> {
    /// End the turn incomplete: log why, tell the caller with
    /// [`RunEvent::TurnIncomplete`] and close the output with `Done`. The run
    /// loop journals it as [`history::HistoryKind::TurnIncomplete`] when the
    /// turn ends.
    pub(super) async fn end_incomplete(
        &self,
        events: &Events<O>,
        total_usage: &Usage,
        run_id: &str,
        ending: TurnIncomplete,
    ) -> TerminalAction {
        tracing::warn!(
            run_id,
            reason = ending.reason.as_str(),
            promised = %ending.promised,
            "the turn ended before the model finished; marking it incomplete"
        );
        events.send(RunEvent::TurnIncomplete(ending.clone())).await;
        events
            .send(RunEvent::Done {
                usage: total_usage.clone(),
            })
            .await;
        TerminalAction::Incomplete(ending)
    }

    /// Make a stall nudge visible: log which signal fired, and journal it as
    /// [`history::HistoryKind::StallNudged`] with the signal and the first
    /// line of the reply.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    async fn record_stall(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        signal: StallSignal,
        text: &str,
    ) {
        let opening = first_line(text);
        tracing::info!(
            run_id,
            step = iteration_n,
            signal = signal.as_str(),
            reply = %truncate_for_history(opening, 160),
            "reply stalled without a tool call; nudging once with a tool call required"
        );
        if let Some(ctx) = self.hook_ctx(deps, iteration_n, total_usage, run_id) {
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                history::HistoryKind::StallNudged,
            );
            let summary = if opening.is_empty() {
                signal.as_str().to_string()
            } else {
                format!("{}: {opening}", signal.as_str())
            };
            event.summary = Some(truncate_for_history(&summary, 260));
            append_history_event(&ctx, event).await;
        }
    }
}

/// The retry budget is spent, so this answer is accepted without asking
/// `before_finish`. Only rejections spend the budget, so reaching it means a
/// capability vetoed [`FINISH_RETRY_LIMIT`] times and is being overruled.
fn warn_finish_budget_spent(run_id: &str, step: u32, path: &'static str) {
    tracing::warn!(
        run_id,
        step,
        limit = FINISH_RETRY_LIMIT,
        path,
        "before_finish retry budget spent; accepting the final answer unchecked"
    );
}
