//! The run loop: `drive` takes a run from its start to its end, and
//! `iteration_stages` lists an iteration's stages in order.

use std::ops::ControlFlow;

use super::api::resume::run_resumed_calls;
use super::close::{close, LoopStep, RunOutcome};
use super::finish::final_report::{check_iteration_budget, take_report};
use super::finish::finish_structured;
use super::open::open_run::{open, OpenRun, Opened, RunStart};
use super::reply::quoted_call::recover_text_call;
use super::reply::text_finish::finish_text;
use super::reply::{record_reply, ReplyKind};
use super::request::in_turn_compaction::recover_overflow;
use super::stream::cut_reply::settle_cut;
use super::stream::thinking_stop::recover_thinking;
use super::stream::truncated::{settle_error, settle_truncated};
use super::tools::tool_calls::run_calls;
use super::{AgentError, Deps, RunnerCore};
use iteration::request_reply;

mod iteration;

/// Drive one run from its start to its end: open it, go round the loop
/// (a resumed run's deferred calls first, then one iteration at a time)
/// until one ends it, and close it on that ending.
pub(super) async fn drive<D: Deps>(
    runner: &RunnerCore<D>,
    start: RunStart<D>,
) -> Result<RunOutcome, AgentError> {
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
/// leads to. Goes round [`LoopStep::Again`] or ends the run: the
/// [`ControlFlow`] of its stages becomes a [`LoopStep`] here.
async fn iterate<D: Deps>(run: &mut OpenRun<'_, D>) -> LoopStep {
    match iteration_stages(run).await {
        ControlFlow::Break(step) => step,
        ControlFlow::Continue(()) => LoopStep::Again,
    }
}

/// The stages of an iteration, in order. Each goes on to the next or breaks
/// with the loop's next step.
async fn iteration_stages<D: Deps>(run: &mut OpenRun<'_, D>) -> ControlFlow<LoopStep> {
    check_iteration_budget(run).await?;
    let reply = request_reply(run).await?;
    let reply = recover_thinking(run, reply).await?;
    let reply = recover_overflow(run, reply).await?;
    if let Some(why) = run.state.report.reporting {
        return ControlFlow::Break(take_report(run, why, reply).await);
    }
    let reply = settle_cut(run, reply).await?;
    let reply = settle_truncated(run, reply).await?;
    let reply = settle_error(run, reply)?;
    let mut reply = recover_text_call(run, reply);
    record_reply(run, &mut reply);
    ControlFlow::Break(match reply.kind(run.runner.finish_tool_name) {
        ReplyKind::Text => finish_text(run, reply).await,
        ReplyKind::FinishCall(index) => finish_structured(run, reply, index).await,
        ReplyKind::Calls => run_calls(run, reply).await,
    })
}
