//! The end of a reply with no tool calls: [`finish_text`] and its policies, in
//! order, from the structured run's repair to the accepted answer.

use std::convert::Infallible;
use std::ops::ControlFlow;

use model::{Message, StopReason, ToolChoice};

use super::bounce;
use super::incomplete::{promised_action, IncompleteReason, TurnIncomplete};
use super::Reply;
use crate::run::api::context::{run_after_finish, run_before_finish, run_finish_notes};
use crate::run::api::output_spec::output_parse;
use crate::run::close::{AnsweredBy, Ending, FailedAt, LoopNext};
use crate::run::finish::{
    log_incomplete, note, nudge, record_finish_veto, record_stall, warn_finish_budget_spent,
    EMPTY_REPLY_NUDGE, MAX_TOKENS_ANSWER_NUDGE, MAX_TOKENS_CONTINUE_NUDGE,
};
use crate::run::hooks::FinishVeto;
use crate::run::open::open_run::OpenRun;
use crate::run::run_history::backfill_placeholder;
use crate::run::tools::tool_recovery::{announces_action, looks_like_tool_call, StallSignal};
use crate::run::{
    Deps, RunError, RunEvent, FINISH_RETRY_LIMIT, MALFORMED_TOOL_RETRY_LIMIT,
    MAX_TOKENS_CONTINUE_LIMIT, RUN_LOOP_NAME, STALL_NUDGE_LIMIT, STALL_PROGRESS_CALLS,
};

/// Handle a terminal turn that ended with NO tool calls — the free-text
/// terminal-end policies, in order, one function each:
/// structured-no-call repair, length-limit continuation, malformed-tool
/// retry, stall nudge, empty-turn nudge, the job hold, the sent-back
/// rewrite, `before_finish` veto, then the final decode. Each spends its own
/// counter in `state.budgets`. A retry path pushes its nudge (after a
/// placeholder where the reply may be empty) and goes round
/// [`LoopNext::Again`]; the accept and error paths end the run on its output
/// or its error, and a cut-off reply or a stall whose one retry is spent
/// ends it incomplete.
pub(in crate::run) async fn finish_text<D: Deps>(
    run: &mut OpenRun<'_, D>,
    reply: Reply,
) -> LoopNext {
    // `Continue` carries `Infallible`, which has no value: this always matches.
    let ControlFlow::Break(next) = text_policies(run, reply.last_stop).await;
    next
}

/// The policies of [`finish_text`] in order; the first that ends the
/// iteration says what comes next, and the last always does (so it cannot continue).
async fn text_policies<D: Deps>(
    run: &mut OpenRun<'_, D>,
    last_stop: Option<StopReason>,
) -> ControlFlow<LoopNext, Infallible> {
    require_finish_call(run).await?;
    // O = String: wrap accumulated text as a JSON string value. After a
    // length-limit continuation, the answer is the cut-off text followed
    // by this reply.
    let reply_text = run
        .history
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    continue_after_max_tokens(run, last_stop.clone(), &reply_text).await?;
    // The cut-off prefix belongs to this reply only: taking it leaves every
    // later retry (a veto's rewrite, a nudge's answer) starting clean.
    let text = format!(
        "{}{reply_text}",
        std::mem::take(&mut run.state.carried.continued_text)
    );
    retry_malformed_call(run, &text).await?;
    nudge_stall(run, last_stop.clone(), &text).await?;
    nudge_empty_reply(run, &text).await?;
    hold_for_job(run).await?;
    let left_out = bounce_sent_back(run, &text).await?;
    ask_before_finish(run, last_stop, &text).await?;
    ControlFlow::Break(accept_text(run, text, left_out).await)
}

/// A structured run wants its output by the finish call, not as text:
/// with repair budget left the model is nudged to call it, else the run
/// fails.
async fn require_finish_call<D: Deps>(run: &mut OpenRun<'_, D>) -> ControlFlow<LoopNext> {
    let finish_tool = run.runner.finish_tool_name;
    if run.tools.output.finish.is_some() {
        let budgets = &mut run.state.budgets;
        // Structured output expected but the model didn't call
        // `_return_output`. With repair budget left, nudge it to
        // call the tool and retry; otherwise keep legacy behavior
        // (surface the error and end the turn).
        if budgets.repair_left > 0 {
            budgets.repair_left -= 1;
            // An empty assistant turn breaks role alternation on
            // some providers (400). Give the just-pushed message a
            // placeholder so the transcript replays cleanly.
            backfill_placeholder(&mut run.history);
            nudge(
                run,
                crate::NudgeKind::StructuredRepair,
                format!(
                    "You must call the `{finish_tool}` tool with your final \
                     structured output."
                ),
            )
            .await;
            return ControlFlow::Break(LoopNext::Again);
        }
        return ControlFlow::Break(LoopNext::End(Ending::failed(
            RunError::NoFinishCall {
                finish_tool: finish_tool.to_string(),
            },
            FailedAt::TextReply,
        )));
    }
    ControlFlow::Continue(())
}

/// A reply cut at the length limit is no answer yet: asked once to go on,
/// or ended incomplete when cut again.
async fn continue_after_max_tokens<D: Deps>(
    run: &mut OpenRun<'_, D>,
    last_stop: Option<StopReason>,
    reply_text: &str,
) -> ControlFlow<LoopNext> {
    let iteration_n = run.state.iteration;
    let run_id = run.state.run_id.clone();
    let run_id = run_id.as_str();
    // The reply stopped at the length limit: it is not an answer yet. Ask
    // once for the rest, keeping what it wrote; cut off again, the turn
    // ends incomplete.
    if last_stop == Some(StopReason::MaxTokens) {
        if run.state.budgets.max_tokens_continues >= MAX_TOKENS_CONTINUE_LIMIT {
            let ending = TurnIncomplete {
                reason: IncompleteReason::MaxTokens,
                promised: String::new(),
                recovery_spent: run.state.recovering,
            };
            return ControlFlow::Break(LoopNext::End(Ending::Incomplete(log_incomplete(
                run, ending,
            ))));
        }
        run.state.budgets.max_tokens_continues += 1;
        // Only reasoning was written: nothing to continue, and the same
        // effort would spend the same budget the same way.
        let reasoning_only = reply_text.trim().is_empty();
        run.state.request.once_ceiling = if reasoning_only {
            crate::bundle::effort::Ceiling::Off
        } else {
            crate::bundle::effort::Ceiling::Unlowered
        };
        run.state.carried.continued_text.push_str(reply_text);
        tracing::info!(
            run_id,
            step = iteration_n,
            reply_chars = reply_text.chars().count(),
            "reply cut off at the length limit; asking the model to continue"
        );
        backfill_placeholder(&mut run.history);
        let (kind, text) = if reasoning_only {
            (crate::NudgeKind::LengthAnswer, MAX_TOKENS_ANSWER_NUDGE)
        } else {
            (crate::NudgeKind::LengthContinue, MAX_TOKENS_CONTINUE_NUDGE)
        };
        nudge(run, kind, text.to_string()).await;
        return ControlFlow::Break(LoopNext::Again);
    }
    ControlFlow::Continue(())
}

/// Text that looks like a tool call nothing ran is sent back to be made
/// as a real call.
async fn retry_malformed_call<D: Deps>(
    run: &mut OpenRun<'_, D>,
    text: &str,
) -> ControlFlow<LoopNext> {
    // The text LOOKS like a tool call but recovery couldn't turn it
    // into one (a dialect we don't parse, or an unknown/typo'd tool
    // name): tell the model its call was malformed and have it
    // re-issue a real one — rather than accepting the markup as the
    // answer. The format-agnostic backstop behind `recover_tool_call`;
    // bounded, and forces a tool call on the retry.
    // Not when the text holds a call the server delivered and the run
    // put back (`quoted_call`): that is a quote the server took for a
    // call, which is how the answer reads whole.
    if run.state.budgets.malformed_tool_retries < MALFORMED_TOOL_RETRY_LIMIT
        && !run.state.carried.call_text_restored
        && looks_like_tool_call(text)
    {
        run.state.budgets.malformed_tool_retries += 1;
        run.state.request.tool_choice = ToolChoice::Required;
        // The tools the request it answers advertised: it is told to call
        // only what it can see, not every tool the run has registered.
        let available = run.state.advertised.list();
        // The reply may have nothing of its own (a repeat cut dropped a
        // continuation whole): an assistant turn with no parts is
        // rejected by some providers.
        backfill_placeholder(&mut run.history);
        nudge(
            run,
            crate::NudgeKind::MalformedCall,
            format!(
                "Your last message looks like a tool call written as text, so nothing ran. \
                 Make it as a real tool call, with one of these tools: {available}."
            ),
        )
        .await;
        return ControlFlow::Break(LoopNext::Again);
    }
    ControlFlow::Continue(())
}

/// A reply that announced an action and made no call is nudged, or ends
/// the turn incomplete.
async fn nudge_stall<D: Deps>(
    run: &mut OpenRun<'_, D>,
    last_stop: Option<StopReason>,
    text: &str,
) -> ControlFlow<LoopNext> {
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
        announces_action(text)
    };
    if let Some(signal) = signal {
        let no_progress = run.state.budgets.stall_nudges > 0
            && run.state.budgets.ran_since_stall_nudge < STALL_PROGRESS_CALLS;
        if run.state.budgets.stall_nudges >= STALL_NUDGE_LIMIT || no_progress {
            let ending = TurnIncomplete {
                reason: IncompleteReason::Stalled,
                promised: promised_action(text),
                recovery_spent: run.state.recovering,
            };
            return ControlFlow::Break(LoopNext::End(Ending::Incomplete(log_incomplete(
                run, ending,
            ))));
        }
        run.state.budgets.stall_nudges += 1;
        run.state.budgets.ran_since_stall_nudge = 0;
        run.state.request.tool_choice = ToolChoice::Required;
        record_stall(run, signal, text).await;
        // A `ToolUse` stop can carry no text at all.
        backfill_placeholder(&mut run.history);
        nudge(run, signal.nudge_kind(), signal.nudge().to_string()).await;
        return ControlFlow::Break(LoopNext::Again);
    }
    ControlFlow::Continue(())
}

/// An empty reply is nudged once.
async fn nudge_empty_reply<D: Deps>(run: &mut OpenRun<'_, D>, text: &str) -> ControlFlow<LoopNext> {
    // Terminal turn with nothing in it: nudge once for a tool call or a
    // real answer rather than accepting an empty output that would abort
    // the workflow node downstream. The retry is not forced to call a
    // tool: the nudge offers the answer too, and a request that requires
    // a call contradicts it.
    if text.trim().is_empty() && run.state.budgets.empty_turn_nudges < 1 {
        run.state.budgets.empty_turn_nudges += 1;
        // The assistant turn we just pushed has empty parts, which
        // some providers reject (breaks role alternation / 400).
        // Give it a placeholder so the transcript stays valid.
        backfill_placeholder(&mut run.history);
        nudge(
            run,
            crate::NudgeKind::EmptyReply,
            EMPTY_REPLY_NUDGE.to_string(),
        )
        .await;
        return ControlFlow::Break(LoopNext::Again);
    }
    ControlFlow::Continue(())
}

/// An answer given while a job of the run's ended or runs unheeded goes
/// back once, with the news.
async fn hold_for_job<D: Deps>(run: &mut OpenRun<'_, D>) -> ControlFlow<LoopNext> {
    // A job ended whose end no `wait` gave the model, or still runs and
    // it never waited on it: the answer goes back once, with what it needs
    // to know. The news is said once; the running job is held for once.
    if let Some(board) = run.job_board() {
        let news = board.take_news(&run.state.own_runs);
        // A job an earlier run started is that run's news: this run is
        // not told, and is not reopened for it.
        if !news.other.is_empty() {
            note(
                run,
                crate::NudgeKind::JobEndedEarlier,
                crate::run::tools::job_news::ended_text(&news.other),
                &crate::run::tools::job_news::ended_log(&news.other),
            )
            .await;
        }
        if !news.own.is_empty() {
            backfill_placeholder(&mut run.history);
            nudge(
                run,
                crate::NudgeKind::JobEnded,
                crate::run::tools::job_news::ended_text(&news.own),
            )
            .await;
            return ControlFlow::Break(LoopNext::Again);
        }
        if !run.state.job_answer_held {
            if let Some(job) = board
                .running()
                .filter(|job| !job.waited && job.concerns(&run.state.own_runs))
            {
                run.state.job_answer_held = true;
                backfill_placeholder(&mut run.history);
                nudge(
                    run,
                    crate::NudgeKind::JobRunning,
                    crate::run::tools::job_news::running_text(&job),
                )
                .await;
                return ControlFlow::Break(LoopNext::Again);
            }
        }
    }
    ControlFlow::Continue(())
}

/// The rewrite of an answer a check sent back goes back once more when it
/// answers the note or leaves the answer out; goes on with whether it left
/// the answer out.
async fn bounce_sent_back<D: Deps>(
    run: &mut OpenRun<'_, D>,
    text: &str,
) -> ControlFlow<LoopNext, bool> {
    // The rewrite of an answer a check sent back: one that answers the
    // note, or straight after it leaves most of the answer out, goes
    // back once more (`bounce`). Once a run, and none of the finish
    // retries: the checks still judge every answer they judged before.
    // One that still answers the note after that is accepted with a line
    // saying so.
    let shortfall = run.state.sent_back.judge(text);
    if let Some(shortfall) = &shortfall {
        if run.state.sent_back.may_ask_again() {
            run.state.sent_back.asked_again();
            let veto = FinishVeto {
                capability: RUN_LOOP_NAME.to_string(),
                feedback: shortfall.feedback(),
            };
            record_finish_veto(run, &veto, None, "text").await;
            backfill_placeholder(&mut run.history);
            bounce::BounceForm::Text.send_back(&veto, &mut run.history);
            return ControlFlow::Break(LoopNext::Again);
        }
    }
    let left_out = matches!(shortfall, Some(bounce::Shortfall::RepliesToNote { .. }));
    ControlFlow::Continue(left_out)
}

/// A capability's `before_finish` may send the answer back, within
/// [`FINISH_RETRY_LIMIT`].
async fn ask_before_finish<D: Deps>(
    run: &mut OpenRun<'_, D>,
    last_stop: Option<StopReason>,
    text: &str,
) -> ControlFlow<LoopNext> {
    let iteration_n = run.state.iteration;
    let run_id = run.state.run_id.clone();
    let run_id = run_id.as_str();
    // Capability before_finish: let a capability veto the final
    // answer and send the model back for another pass. Bounded by
    // FINISH_RETRY_LIMIT so a validator can't loop the turn forever.
    if run.state.budgets.finish_retries < FINISH_RETRY_LIMIT {
        if let Some(veto) = run_before_finish(run, last_stop, text).await {
            run.state.budgets.finish_retries += 1;
            run.state.sent_back.record(text);
            record_finish_veto(run, &veto, Some(run.state.budgets.finish_retries), "text").await;
            // Same guard as the empty-turn-nudge and structured
            // repair paths: on a 2nd+ empty terminal turn the
            // just-pushed assistant message has empty parts, and an
            // empty-parts assistant immediately followed by a user
            // message breaks role alternation on some providers
            // (400). Backfill a placeholder before the nudge. (A
            // normal terminal turn carries answer text, so this is a
            // no-op there.)
            backfill_placeholder(&mut run.history);
            bounce::BounceForm::Text.send_back(&veto, &mut run.history);
            return ControlFlow::Break(LoopNext::Again);
        }
    } else {
        warn_finish_budget_spent(run_id, iteration_n, "text");
    }
    ControlFlow::Continue(())
}

/// The answer is accepted: tidied, its notes added, and checked as the
/// run's output.
async fn accept_text<D: Deps>(run: &mut OpenRun<'_, D>, text: String, left_out: bool) -> LoopNext {
    // Accepted. Only now may a capability tidy it: every check above
    // judged the raw reply, which the run's messages (and the provider's
    // raw capture) keep as the model wrote it.
    let mut text = text;
    run_after_finish(run, &mut text).await;
    // What a capability adds under the answer, in its own words, after
    // the tidy pass so that nothing can rewrite it. It is answer text: it
    // streams as the end of the answer, and the output holds the same.
    // The run's own line about a rewrite that left the answer out comes
    // first: it is about the answer itself.
    let mut notes = Vec::new();
    if left_out {
        notes.push(bounce::LEFT_OUT_NOTE.to_string());
    }
    notes.extend(run_finish_notes(run, &text).await);
    for note in notes {
        let note = format!("\n\n{note}");
        text.push_str(&note);
        run.events.send(RunEvent::TextDelta(note)).await;
    }

    let output = serde_json::Value::String(text);
    match run.tools.output.check(&output) {
        Ok(()) => LoopNext::End(Ending::Answered {
            output,
            by: AnsweredBy::Text,
        }),
        Err(error) => LoopNext::End(Ending::failed(output_parse(&error), FailedAt::TextReply)),
    }
}
