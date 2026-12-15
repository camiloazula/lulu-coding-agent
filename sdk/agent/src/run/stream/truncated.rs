//! A reply whose stream broke in the middle of a tool call, or ended in an
//! error: sent again once, or the end of the run.

use std::ops::ControlFlow;

use crate::run::close::{Ending, FailedAt, LoopStep};
use crate::run::finish::log_incomplete;
use crate::run::open::open_run::OpenRun;
use crate::run::reply::incomplete::{IncompleteReason, TurnIncomplete};
use crate::run::reply::Reply;
use crate::run::request::build_assistant_message;
use crate::run::turn_history::backfill_placeholder;
use crate::run::{AgentError, Deps, RunEvent, RUN_LOOP_NAME, TRUNCATED_RESEND_LIMIT};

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

/// The stream broke in the middle of a tool call, so the call's
/// arguments never arrived whole, or the server said the model's
/// call did not parse and kept it back. Send the same request once
/// more; broken again, the turn ends incomplete instead of in an error.
/// The broken reply is never recorded: its call has no result.
pub(in crate::run) async fn settle_truncated<D: Deps>(
    run: &mut OpenRun<'_, D>,
    reply: Reply,
) -> ControlFlow<LoopStep, Reply> {
    if is_truncated(&reply.result) {
        let calling = reply
            .calls
            .iter()
            .map(|call| call.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if run.state.budgets.truncated_resends < TRUNCATED_RESEND_LIMIT {
            run.state.budgets.truncated_resends += 1;
            run.state.request.tool_choice = run.state.request.last_tool_choice;
            run.state.request.once_ceiling = run.state.request.last_once_ceiling;
            tracing::warn!(
                run_id = %run.state.run_id,
                step = run.state.iteration,
                tools = %calling,
                "the stream broke during a tool call; sending the request again"
            );
            // The text streamed before the call is streamed again by
            // the retry: mark this copy a draft.
            if !reply.text.trim().is_empty() {
                run.events
                    .send(RunEvent::FinishRejected {
                        capability: RUN_LOOP_NAME.to_string(),
                        reason: "the stream broke during a tool call; sending the request again"
                            .to_string(),
                        // This stream's text only, as a thinking
                        // cut's is.
                        draft_bytes: Some(reply.text.len()),
                    })
                    .await;
            }
            // The same request goes again, nothing added: the calls
            // it was writing are discarded, and the trace says so.
            run.events
                .send(RunEvent::Nudged {
                    kind: crate::NudgeKind::Resent,
                    text: None,
                    calls: reply.calls.iter().map(|call| call.name.clone()).collect(),
                })
                .await;
            return ControlFlow::Break(LoopStep::Again);
        }
        // Keep what it wrote, without the broken call, so the history
        // it returns stays valid.
        run.history
            .push(build_assistant_message(reply.thinking, reply.text, &[]));
        backfill_placeholder(&mut run.history);
        let ending = TurnIncomplete {
            reason: IncompleteReason::Truncated,
            promised: calling,
            recovery_spent: run.state.recovering,
        };
        return ControlFlow::Break(LoopStep::End(Ending::Incomplete(log_incomplete(
            run, ending,
        ))));
    }
    ControlFlow::Continue(reply)
}

/// The run ends on the stream's error through `close`, which awaits
/// the teardown before it returns the error: a plain `?` here would
/// leave cleanup to the unawaited `Drop` path (best-effort, detached,
/// cancellation-only by design) for what is usually a routine
/// HTTP/rate-limit/stream error rather than a cancellation.
pub(in crate::run) fn settle_error<D: Deps>(
    run: &OpenRun<'_, D>,
    reply: Reply,
) -> ControlFlow<LoopStep, Reply> {
    if let Err(error) = reply.result {
        // An overflow that ends the turn after a pass ran says what
        // became of the pass, as a refusal before sending does.
        let error = match (&error, run.state.in_turn_pass.refusal_words()) {
            (AgentError::Model(model::ModelError::ContextOverflow { .. }), Some(pass)) => {
                AgentError::Budget(crate::run::request::request_cycle::overflow_after_pass(
                    pass,
                ))
            }
            _ => error,
        };
        return ControlFlow::Break(LoopStep::End(Ending::failed(error, FailedAt::Stream)));
    }
    ControlFlow::Continue(reply)
}
