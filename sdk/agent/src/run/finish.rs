//! The model's answer passing the finish hooks: an answer accepted, sent
//! back for another pass, or, when the run is out of iterations, the final
//! report asked for.

use capabilities_core::history;

use super::api::context::run_before_finish;
use super::api::output_spec::output_parse;
use super::close::{AnsweredBy, Ending, FailedAt, LoopNext};
use super::hooks::lifecycle::{append_history_event, truncate_for_history};
use super::hooks::FinishVeto;
use super::open::open_run::OpenRun;
use super::reply::bounce;
use super::reply::incomplete::{first_line, TurnIncomplete};
use super::reply::Reply;
use super::run_history::pair_superseded;
use super::tools::tool_recovery::StallSignal;
use super::{Deps, RunEvent, FINISH_RETRY_LIMIT};

pub(super) mod final_report;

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
pub(super) async fn nudge<D: Deps>(run: &mut OpenRun<'_, D>, kind: crate::NudgeKind, text: String) {
    let mut shown = text.clone();
    redaction::scrub_text(&mut shown);
    run.history.push_notice(kind.id(), &text);
    run.events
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
pub(super) async fn note<D: Deps>(
    run: &OpenRun<'_, D>,
    kind: crate::NudgeKind,
    text: String,
    logged: &str,
) {
    let mut shown = text;
    redaction::scrub_text(&mut shown);
    let mut logged = logged.to_string();
    redaction::scrub_text(&mut logged);
    tracing::info!(kind = ?kind, "{logged}");
    run.events
        .send(RunEvent::Nudged {
            kind,
            text: Some(shown),
            calls: Vec::new(),
        })
        .await;
}

/// Handle an assistant turn that called the terminal `_return_output` tool
/// (possibly alongside real tools): the decode + repair ladder. Coerces the
/// finish args to the schema, decodes to `O`, fires the shared
/// `before_finish` veto, and on success ends the run on the output. On an
/// invalid output (or a veto) with repair budget left, it pairs EVERY
/// just-pushed `ToolCall` (the finish call carries the reason; siblings are
/// superseded) so the transcript stays valid, pushes the retry nudge, and
/// goes round [`LoopNext::Again`]. `return_at` is where the
/// `_return_output` call the caller located is in the reply's calls.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) async fn finish_structured<D: Deps>(
    run: &mut OpenRun<'_, D>,
    reply: Reply,
    return_at: usize,
) -> LoopNext {
    let last_stop = reply.last_stop;
    let calls = reply.calls.as_slice();
    let finish_tool = run.runner.finish_tool_name;
    let ret_id = calls[return_at].id.as_str();
    let args_str = &calls[return_at].args;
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
    if let Some(schema) = run
        .tools
        .output
        .finish
        .as_ref()
        .and_then(|finish| finish.schema.as_ref())
    {
        value = model::coerce_loose_args(value, schema);
    }
    // A string view of the (coerced) structured output for the
    // finish-time validators.
    let value_str = value.to_string();
    match run.tools.output.check(&value) {
        Ok(()) => {
            // before_finish gates the structured terminal path too
            // (the free-text path fires it above), so a grounding /
            // abstention validator's verdict applies whatever the
            // output type. Bounded by the same FINISH_RETRY_LIMIT.
            // Pair EVERY just-pushed ToolCall before the retry or the
            // assistant turn carries orphaned tool_use parts (400) —
            // mirroring the schema-repair branch below.
            if run.state.budgets.finish_retries < FINISH_RETRY_LIMIT {
                if let Some(veto) = run_before_finish(run, last_stop, &value_str).await {
                    run.state.budgets.finish_retries += 1;
                    record_finish_veto(
                        run,
                        &veto,
                        Some(run.state.budgets.finish_retries),
                        "structured",
                    )
                    .await;
                    run.history.push(pair_superseded(
                        calls,
                        ret_id,
                        &format!("output rejected: {}", veto.feedback),
                        finish_tool,
                    ));
                    veto.send_back(&mut run.history, bounce::BounceForm::Call(finish_tool));
                    return LoopNext::Again;
                }
            } else {
                warn_finish_budget_spent(&run.state.run_id, run.state.iteration, "structured");
            }
            // SUCCESS is terminal — we return and end the run, so
            // sibling tool_use parts left unpaired are harmless.
            LoopNext::End(Ending::Answered {
                output: value,
                by: AnsweredBy::FinishCall,
            })
        }
        Err(e) => {
            // Invalid final output. With repair budget left, feed
            // the exact serde error back and let the model retry.
            if run.state.budgets.repair_left > 0 {
                run.state.budgets.repair_left -= 1;
                // Pair EVERY ToolCall in the just-pushed assistant
                // turn so the transcript stays valid for the retry:
                // the `_return_output` call carries the serde error;
                // siblings are short-circuited as superseded.
                run.history.push(pair_superseded(
                    calls,
                    ret_id,
                    &format!("invalid structured output: {e}"),
                    finish_tool,
                ));
                nudge(
                    run,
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
                return LoopNext::Again;
            }
            // No budget → legacy behavior: surface the parse error
            // and abort with OutputParse, no retry.
            LoopNext::End(Ending::failed(output_parse(&e), FailedAt::FinishCall))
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
pub(super) async fn record_finish_veto<D: Deps>(
    run: &OpenRun<'_, D>,
    veto: &FinishVeto,
    retry: Option<u32>,
    path: &'static str,
) {
    let reason = first_line(&veto.feedback);
    if let Some(retry) = retry {
        tracing::info!(
            capability = %veto.capability,
            run_id = run.state.run_id.as_str(),
            step = run.state.iteration,
            retry,
            limit = FINISH_RETRY_LIMIT,
            path,
            reason = %reason,
            "before_finish rejected the final answer; retrying"
        );
    } else {
        tracing::info!(
            capability = %veto.capability,
            run_id = run.state.run_id.as_str(),
            step = run.state.iteration,
            path,
            reason = %reason,
            "the rewrite of a rejected answer left that answer out; sending it back once"
        );
    }
    run.events
        .send(RunEvent::FinishRejected {
            capability: veto.capability.clone(),
            reason: veto.feedback.clone(),
            draft_bytes: None,
        })
        .await;
    if let Some(ctx) = run.hook_ctx() {
        let mut event = history::HistoryEvent::new(
            &ctx.session.id,
            &ctx.run.id,
            ctx.run.iteration,
            history::HistoryKind::FinishRejected,
        );
        event.summary = Some(truncate_for_history(
            &format!("{}: {reason}", veto.capability),
            260,
        ));
        append_history_event(&ctx, event).await;
    }
}

/// Log that the turn ends incomplete, and give `incomplete` back for the run
/// to end on (`close` sends [`RunEvent::TurnIncomplete`] and `Done`, and
/// journals it as [`history::HistoryKind::TurnIncomplete`]).
pub(super) fn log_incomplete<D: Deps>(
    run: &OpenRun<'_, D>,
    incomplete: TurnIncomplete,
) -> TurnIncomplete {
    tracing::warn!(
        run_id = run.state.run_id.as_str(),
        reason = incomplete.reason.as_str(),
        promised = %incomplete.promised,
        "the turn ended before the model finished; marking it incomplete"
    );
    incomplete
}

/// Make a stall nudge visible: log which signal fired, and journal it as
/// [`history::HistoryKind::StallNudged`] with the signal and the first
/// line of the reply.
pub(super) async fn record_stall<D: Deps>(run: &OpenRun<'_, D>, signal: StallSignal, text: &str) {
    let opening = first_line(text);
    tracing::info!(
        run_id = run.state.run_id.as_str(),
        step = run.state.iteration,
        signal = signal.as_str(),
        reply = %truncate_for_history(opening, 160),
        "reply stalled without a tool call; nudging once with a tool call required"
    );
    if let Some(ctx) = run.hook_ctx() {
        let mut event = history::HistoryEvent::new(
            &ctx.session.id,
            &ctx.run.id,
            ctx.run.iteration,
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

/// The retry budget is spent, so this answer is accepted without asking
/// `before_finish`. Only rejections spend the budget, so reaching it means a
/// capability vetoed [`FINISH_RETRY_LIMIT`] times and is being overruled.
pub(super) fn warn_finish_budget_spent(run_id: &str, step: u32, path: &'static str) {
    tracing::warn!(
        run_id,
        step,
        limit = FINISH_RETRY_LIMIT,
        path,
        "before_finish retry budget spent; accepting the final answer unchecked"
    );
}
