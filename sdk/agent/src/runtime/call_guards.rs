//! The guards a tool call meets before dispatch, in order: gathering, edit retry, poll and repeat.

use capabilities_core::ToolIdentity;

use super::gathering::Call;
use super::open_run::OpenRun;
use super::tool_batch::CallRefusal;
use super::tool_calls::{
    gathering_stopped_refusal, no_progress_refusal, poll_refusal, repeat_refusal, CallFacts,
};
use super::tool_dispatch::{error_result, PreparedCall};
use super::{Deps, REPEATED_TOOL_CALL_LIMIT};
use crate::Held;

/// The refusal of the first guard that refuses `call`, if one does. The
/// guards are asked in order, and a guard is asked, and does its own
/// bookkeeping, only when every guard before it let the call through.
pub(super) fn refusal_before_dispatch<D: Deps>(
    run: &mut OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
) -> Option<CallRefusal> {
    gathering_guard(run, call, facts)
        .or_else(|| edit_retry_guard(run, call, facts))
        .or_else(|| poll_guard(run, call, facts))
        .or_else(|| repeat_guard(run, call, facts))
}

/// Gathering that brings nothing: after a streak of calls with
/// nothing new, a call known beforehand to bring nothing (lines
/// already returned) is not run, and a streak that reaches the
/// stop ends gathering until the workspace changes. A call that
/// goes on past the stop is a refused call for the batch.
fn gathering_guard<D: Deps>(
    run: &mut OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
) -> Option<CallRefusal> {
    if !facts.gathers || facts.awaited || run.state.memory.gate_is_waiting() {
        return None;
    }
    let gather = Call {
        tool: facts.identity,
        args: &call.args,
        roots: &facts.roots,
        cwd: facts.cwd.as_deref(),
    };
    let made = run.state.gathering.streak();
    let refusal = if run.state.gathering.stopped() {
        Some((Held::GatheringStopped, gathering_stopped_refusal(made)))
    } else {
        run.state
            .gathering
            .refuses(gather)
            .then(|| (Held::NoProgress, no_progress_refusal(made)))
    };
    let (held, refusal) = refusal?;
    // A call past the stop is told gathering is off and
    // tools are no longer offered: like a repeat, one the
    // model only re-sends ends the turn before the iteration
    // cap. A call refused short of the stop is not counted,
    // or the third would end the turn before the stop that
    // takes the tools away and leaves the model to answer.
    let counts = run.state.gathering.stopped();
    run.state.gathering.refused();
    Some(CallRefusal {
        counts,
        ..CallRefusal::held(error_result(refusal), held)
    })
}

/// The retry guard: an edit of a path whose last edits failed,
/// with no read of it since, is refused before it runs. Like a
/// repeat, a refusal the model only re-sends ends the turn.
fn edit_retry_guard<D: Deps>(
    run: &OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
) -> Option<CallRefusal> {
    let refusal = run.state.edit_streaks.refusal(facts.identity, &call.args)?;
    Some(CallRefusal::held(error_result(refusal), Held::EditRetry))
}

/// The poll guard: the same log or status read again and again
/// while a job runs, through the shell or `read`, is sent to
/// `wait`.
fn poll_guard<D: Deps>(
    run: &mut OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
) -> Option<CallRefusal> {
    if !matches!(
        facts.identity,
        Some(ToolIdentity::Bash | ToolIdentity::Read)
    ) {
        return None;
    }
    let (job, path) = run
        .job_board()
        .and_then(|board| board.running())
        .and_then(|job| {
            let call = Call {
                tool: facts.identity,
                args: &call.args,
                roots: &facts.roots,
                cwd: facts.cwd.as_deref(),
            };
            run.state
                .memory
                .polls
                .note(job.id, &job.command, call)
                .map(|path| (job, path))
        })?;
    let err_result = error_result(poll_refusal(&path, job.id));
    Some(CallRefusal::held(err_result, Held::PollingJob))
}

/// No-op guard: an identical call (same tool, same args)
/// yields an identical result, so re-running it can't make
/// progress. Once it's been issued too many times, skip the
/// approval + dispatch and feed back an error telling the
/// model to stop repeating and try something else.
///
/// Asking counts the call: it is asked only of a call no guard before it
/// refused, as when the guards were one block.
fn repeat_guard<D: Deps>(
    run: &mut OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
) -> Option<CallRefusal> {
    if run.state.memory.count(&facts.sig) < REPEATED_TOOL_CALL_LIMIT || facts.awaited {
        return None;
    }
    let err_result = error_result(repeat_refusal(
        call.name,
        run.state.memory.summary_of(&facts.sig),
    ));
    Some(CallRefusal::held(err_result, Held::Repeated))
}
