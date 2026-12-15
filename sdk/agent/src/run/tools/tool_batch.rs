//! A batch of tool calls: [`ToolBatch`], the refusal of a call before dispatch,
//! and [`settle_batch`], which records the batch and decides whether the run
//! goes on.

use std::ops::ControlFlow;

use capabilities_core::ToolIdentity;
use model::{DeferredCall, Message, Part, Role};

use super::tool_dispatch::{resolve_tool_name, tool_label};
use crate::run::close::{Ending, LoopNext};
use crate::run::finish::final_report::{begin_report, ReportFor};
use crate::run::guards::call_guards::{no_progress_notice, READS_SHED_NOTICE};
use crate::run::open::open_run::OpenRun;
use crate::run::{Deps, RunEvent, REFUSED_CALL_STREAK_LIMIT};

/// One iteration's dispatched tool calls: the `(call_id, result_body)` pairs
/// the loop appends as the tool-results user message, how many of them were
/// refused by a guard of the run rather than run (they feed the refused-call
/// streak), how many ran (a gate allowed them, whatever they returned), and
/// the calls left unanswered (non-empty means the run must end deferred: the
/// first one a gate deferred, then every later call without a result; none of
/// them ran).
pub(in crate::run) struct ToolBatch {
    pub(super) results: Vec<(String, String)>,
    pub(super) refused: usize,
    pub(super) ran: usize,
    pub(super) deferred: Vec<DeferredCall>,
}

impl ToolBatch {
    /// Answer a call that never reached dispatch (malformed args, a
    /// deferred call's denial, or a call a guard of the run refused) with
    /// `refusal`'s result, and count it as refused when the refusal says so.
    /// Mirrors the `ToolStart`/`ToolEnd` event shape dispatch uses, so the
    /// UI still shows the call and its (error) result, then records the
    /// pairing in the batch's results.
    pub(super) async fn refuse<D: Deps>(
        &mut self,
        run: &OpenRun<'_, D>,
        id: &str,
        name: &str,
        args: serde_json::Value,
        refusal: CallRefusal,
    ) {
        let CallRefusal {
            result: err_result,
            held,
            counts,
        } = refusal;
        self.refused += usize::from(counts);
        run.events
            .send(RunEvent::ToolStart {
                name: name.to_string(),
                label: tool_label(run.runner, name, &args),
                args,
                call_id: id.to_string(),
            })
            .await;
        run.events
            .send(RunEvent::ToolEnd {
                call_id: id.to_string(),
                result: err_result.clone(),
                held,
            })
            .await;
        self.results.push((id.to_string(), err_result));
    }
}

/// What a call that never reached dispatch ends with: the result the model
/// reads and, when one of the run's own guards refused the call, which: the
/// frontends show that, not the failure the model reads. `counts` says
/// whether it is a refused call for the batch's count, which feeds the
/// refused-call streak (`settle_batch`).
pub(in crate::run) struct CallRefusal {
    pub(in crate::run) result: String,
    pub(in crate::run) held: Option<crate::Held>,
    pub(in crate::run) counts: bool,
}

impl CallRefusal {
    /// A call that failed before it ran (its arguments could not be read, a
    /// deferred call's denial): the model's failure, not a guard's, and not
    /// a refused call.
    pub(super) const fn failure(result: String) -> Self {
        Self {
            result,
            held: None,
            counts: false,
        }
    }

    /// A call a guard of the run held back: a refused call.
    pub(in crate::run) const fn held(result: String, held: crate::Held) -> Self {
        Self {
            result,
            held: Some(held),
            counts: true,
        }
    }
}

/// Record a dispatched batch and decide whether the run goes on: append
/// the tool-results user message, then end the run deferred if a gate
/// deferred a call, end it on a stuck repeat loop, or give the gathering
/// notice. `Break` ends the run on its ending.
pub(in crate::run) async fn settle_batch<D: Deps>(
    run: &mut OpenRun<'_, D>,
    batch: ToolBatch,
) -> ControlFlow<LoopNext> {
    let batch_ran = batch.ran;
    // A whole iteration of refused repeats, several times over, is a
    // greedy model stuck in the guard's feedback loop; end the turn
    // now rather than at the iteration cap.
    if batch.refused > 0 && batch.refused == batch.results.len() && batch.deferred.is_empty() {
        run.state.refused_streak += 1;
    } else {
        run.state.refused_streak = 0;
    }
    let refused_out = run.state.refused_streak >= REFUSED_CALL_STREAK_LIMIT;

    // Append tool results as user message. Only calls that ran (or were
    // refused or denied) have one; the deferred calls stay unanswered,
    // which is exactly what a resume looks for.
    if !batch.results.is_empty() {
        let parts: Vec<Part> = batch
            .results
            .into_iter()
            .map(|(call_id, content)| Part::ToolResult {
                call_id,
                content: content.into(),
            })
            .collect();
        run.history.push(Message::new(Role::User, parts));
        // At once, not when the window fills: a read this batch's change
        // superseded, and a failure the model has now answered, mislead
        // on the very next request.
        let runner = run.runner;
        run.history
            .settle_results(&|name: &str| ToolIdentity::parse(resolve_tool_name(runner, name)));
    }

    if !batch.deferred.is_empty() {
        return ControlFlow::Break(LoopNext::End(Ending::Deferred(batch.deferred)));
    }

    if refused_out {
        // Not the end of the turn yet: the model is asked, with its tools
        // withdrawn, for a report of what it did (`final_report`).
        let streak = run.state.refused_streak;
        begin_report(run, ReportFor::RepeatLoop { streak }).await;
        return ControlFlow::Continue(());
    }

    // Calls ran: the stall guard counts them (see `STALL_PROGRESS_CALLS`).
    run.state.budgets.ran_since_stall_nudge += u32::try_from(batch_ran).unwrap_or(u32::MAX);

    // GATHERING NOTICE (once per streak). A weak local model can loop on
    // redundant gathering: re-reading the same files, re-running the
    // same search under cosmetically varied arguments, which the
    // signature-keyed repeat guard never dedupes. What ends that is that
    // a call known to bring nothing is refused once a streak of such
    // calls reaches the limit, and the model is told how long its streak
    // is and how many more like it will run once it is two thirds of the
    // way: not before, since a few misses while finding a file are
    // nothing to remark on. Injected here,
    // after this iteration's tool-results user message is pushed, so
    // every ToolCall is already paired with a ToolResult. It lands as a
    // trailing user message; providers that disallow two consecutive
    // user turns merge it into the tool-results turn, which is fine —
    // the text still reaches the model. The wording is
    // output-mechanism-neutral ("answer") so the agent that must finish
    // via `_return_output` isn't pushed into a prose-only turn.
    if let Some((made, left)) = run.state.gathering.notice() {
        crate::run::finish::nudge(
            run,
            crate::NudgeKind::Gathering,
            no_progress_notice(made, left),
        )
        .await;
    }
    // No limit on how much is read, so what ends a review of new files
    // is the window: the model is told once, when shedding starts to
    // drop what it read this turn, to answer with what it has.
    if run.state.seen_calls.take_reads_shed() {
        crate::run::finish::nudge(
            run,
            crate::NudgeKind::ReadsShed,
            READS_SHED_NOTICE.to_string(),
        )
        .await;
    }
    // A job ended whose end no `wait` gave the model: what it wrote goes
    // in the next request, since nothing else will bring it.
    if let Some(board) = run.job_board() {
        let news = board.take_news(&run.state.own_runs);
        if !news.other.is_empty() {
            // An earlier run's job: noted, never said to the model.
            crate::run::finish::note(
                run,
                crate::NudgeKind::JobEndedEarlier,
                super::job_news::ended_text(&news.other),
                &super::job_news::ended_log(&news.other),
            )
            .await;
        }
        if !news.own.is_empty() {
            crate::run::finish::nudge(
                run,
                crate::NudgeKind::JobEnded,
                super::job_news::ended_text(&news.own),
            )
            .await;
        }
    }
    ControlFlow::Continue(())
}
