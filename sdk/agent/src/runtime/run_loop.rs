use std::ops::ControlFlow;

use super::cut_reply::{settle_cut, CutEnding};
use super::ending::{close, Ending, LoopStep};
use super::final_report::{check_iteration_budget, take_report};
use super::finish::{end_incomplete, handle_return_output, handle_terminal_text};
use super::in_turn_compaction::recover_overflow;
use super::iteration::request_reply;
use super::open_run::{open, OpenRun, Opened, RunStart};
use super::reply::Reply;
use super::request::build_assistant_message;
use super::resume::run_resumed_calls;
use super::stream::StreamedCall;
use super::thinking_stop::recover_thinking;
use super::tool_calls::{run_tool_calls, settle_batch};
use super::tool_dispatch::resolve_tool_name;
use super::tool_recovery::recover_tool_call;
use super::truncated::{settle_error, settle_truncated};
use super::turn_history::RunMessages;
use super::{AgentError, Deps, RunnerCore, RECOVERED_CALL_LIMIT};

/// Drive one run from its start to its end: open it, go round the loop
/// (a resumed run's deferred calls first, then one iteration a pass) until
/// a pass ends it, and close it on that ending.
pub(super) async fn drive<D: Deps>(
    runner: &RunnerCore<D>,
    start: RunStart<D>,
) -> Result<RunMessages, AgentError> {
    let (mut run, mut resumed) = match open(runner, start).await? {
        Opened::Started(run, resumed) => (*run, resumed),
        // A capability refused to start the turn: `close` already ran.
        Opened::Ended(result) => return result,
    };
    let ending = loop {
        // A resumed run's first pass runs the deferred calls; the model
        // loop then continues exactly as after any tool batch.
        let step = match resumed.take() {
            Some(plan) => run_resumed_calls(&mut run, &plan).await,
            None => iterate(&mut run).await,
        };
        if let LoopStep::End(ending) = step {
            break ending;
        }
    };
    // Every way out of the loop ends here.
    close(run, ending).await
}

/// One iteration of the loop: a request, its reply, and what the reply
/// leads to. Goes round [`LoopStep::Again`] or ends the run. The one place a
/// stage's [`ControlFlow`] becomes a [`LoopStep`].
async fn iterate<D: Deps>(run: &mut OpenRun<'_, D>) -> LoopStep {
    match iteration_stages(run).await {
        ControlFlow::Break(step) => step,
        ControlFlow::Continue(()) => LoopStep::Again,
    }
}

/// The stages of an iteration, in order. Each goes on to the next or breaks
/// with the loop's next step.
async fn iteration_stages<D: Deps>(run: &mut OpenRun<'_, D>) -> ControlFlow<LoopStep> {
    let runner = run.runner;
    // The structured-output finish tool's name (`_return_output`). Used for
    // terminal detection, the repair messages, and the work-ledger skip
    // below.
    let finish_tool = runner.finish_tool_name;
    check_iteration_budget(run).await?;
    // Phase 1 — the request and its reply, read off the stream (see
    // [`request_reply`]).
    let reply = request_reply(run).await?;
    let reply = recover_thinking(run, reply).await?;
    let reply = recover_overflow(run, reply).await?;
    if let Some(why) = run.state.reporting {
        return ControlFlow::Break(take_report(run, why, reply).await);
    }
    let reply = settle_cut(run, reply).await?;
    let reply = settle_truncated(run, reply).await?;
    let Reply {
        span: iter_span,
        text: text_buf,
        thinking: think_blocks,
        mut calls,
        last_stop,
        cut_ending,
        ..
    } = settle_error(run, reply)?;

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
    if calls.is_empty()
        && !run.state.call_text_restored
        && run.state.recovered_calls < RECOVERED_CALL_LIMIT
    {
        if let Some((name, args)) = recover_tool_call(&text_buf, &run.state.valid_tool_names) {
            run.state.recovered_calls += 1;
            let id = format!("recovered-{}", run.state.recovered_calls);
            calls.push(StreamedCall::whole(id, name, args));
        }
    }

    // Assemble the assistant message for this completed turn from
    // the accumulated thinking/text/tool-call stream state (see
    // [`build_assistant_message`]).
    run.history
        .push(build_assistant_message(think_blocks, text_buf, &calls));

    // No tool calls → end turn. Phase 2 — the four free-text
    // terminal-end policies, each going round again or ending the run
    // (see [`handle_terminal_text`]).
    if calls.is_empty() {
        return ControlFlow::Break(handle_terminal_text(run, last_stop.clone()).await);
    }
    // The model moved on to a tool call: text cut off at the length
    // limit before it is no longer the start of an answer, and an
    // answer it gives next comes after more work than a sent-back
    // one's rewrite (`bounce`).
    run.state.continued_text.clear();
    run.state.sent_back.moved_on();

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
    if let Some(ret) = calls.iter().position(|call| call.name == finish_tool) {
        return ControlFlow::Break(handle_return_output(run, last_stop.clone(), &calls, ret).await);
    }

    // Phase 4 — dispatch this turn's tool calls (the two dedup guards,
    // the work-ledger record, and the gathering streak all live in
    // [`run_tool_calls`]).
    let batch = run_tool_calls(run, &calls, &std::collections::HashMap::new(), &iter_span).await;

    if let Some(last) = calls.last() {
        run.state.last_tool = resolve_tool_name(runner, &last.name).to_string();
    }

    settle_batch(run, batch).await?;

    // The calls that arrived whole have run and their results are in:
    // now the model is told what was cut, or, for the second cut in a
    // row, the turn ends incomplete with those results kept.
    if let Some(CutEnding {
        ending,
        note,
        spent,
    }) = cut_ending
    {
        if spent {
            return ControlFlow::Break(LoopStep::End(Ending::Incomplete(
                end_incomplete(run, ending).await,
            )));
        }
        if run.state.reporting.is_none() {
            super::finish::nudge(run, crate::NudgeKind::CallCut, note).await;
        }
    }
    ControlFlow::Break(LoopStep::Again)
}
