//! The guards a tool call meets before dispatch, in order (gathering, edit
//! retry, poll and repeat), and what the guards of the batch say to the model.

use capabilities_core::ToolIdentity;

use super::gathering::Call;
use crate::run::open::open_run::OpenRun;
use crate::run::tools::tool_batch::CallRefusal;
use crate::run::tools::tool_calls::CallFacts;
use crate::run::tools::tool_dispatch::{error_result, PreparedCall};
use crate::run::{Deps, REPEATED_TOOL_CALL_LIMIT};
use crate::Held;

/// The refusal of the first guard that refuses `call`, if one does. The
/// guards are asked in order, and a guard is asked, and does its own
/// bookkeeping, only when every guard before it let the call through.
pub(in crate::run) fn refusal_before_dispatch<D: Deps>(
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
    if !facts.gathers || facts.awaited || run.state.seen_calls.gate_is_waiting() {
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
                .seen_calls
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
    if run.state.seen_calls.count(&facts.sig) < REPEATED_TOOL_CALL_LIMIT || facts.awaited {
        return None;
    }
    let err_result = error_result(repeat_refusal(
        call.name,
        run.state.seen_calls.summary_of(&facts.sig),
    ));
    Some(CallRefusal::held(err_result, Held::Repeated))
}

/// What the model reads when it repeats a call that has not changed, and
/// what the earlier call returned when that is known (`summary`, one line).
/// The call was not run again.
pub(super) fn repeat_refusal(name: &str, summary: Option<&str>) -> String {
    let said = format!(
        "repeated call: you already made this exact `{name}` call and nothing has changed \
         since, so it was not run again."
    );
    match summary {
        Some(summary) => {
            format!("{said} Its result was: {summary}. Use that, or make a different call.")
        }
        None => format!("{said} Use its result, or make a different call."),
    }
}

/// What the model reads in place of a result that is byte for byte the one
/// the same call returned last time (the call ran). For a `bash` line it says
/// what to do about a job that is still running: `wait` for it, instead of
/// looking in a loop.
pub(in crate::run) fn unchanged_result(name: &str, identity: Option<ToolIdentity>) -> String {
    let wait = if identity == Some(ToolIdentity::Bash) {
        " If this checks a job that is still running, call `wait` for it instead of checking \
         again."
    } else {
        ""
    };
    format!(
        "unchanged result: this `{name}` call returned exactly what it returned last time, so \
         it is not shown again; nothing it looks at has changed.{wait} Use what you have, or \
         take a different step."
    )
}

/// What the model reads when it reads the same file of a running job again:
/// the call was not run.
pub(super) fn poll_refusal(path: &str, job: u32) -> String {
    format!(
        "you keep reading `{path}` while job {job} runs, so this was not run. Call `wait`: it \
         returns when the job ends, with its output. Or `stop` the job."
    )
}

/// What the model reads when a gathering call that would only return what it
/// has comes after `made` calls in a row that found nothing new. The call was
/// not run.
pub(super) fn no_progress_refusal(made: u32) -> String {
    format!(
        "you already have this, so it was not run: your last {made} read and search calls \
         found nothing new. Read something you have not seen yet, or answer with what you have."
    )
}

/// What the model reads when `made` calls in a row found nothing new and
/// gathering is over for now (the tools are no longer offered).
pub(super) fn gathering_stopped_refusal(made: u32) -> String {
    format!(
        "read and search calls are off for now: your last {made} found nothing new. Answer \
         with what you have, or make a change."
    )
}

/// What the model reads at [`crate::run::NO_PROGRESS_NOTICE_AT`] calls in a row
/// that found nothing new: `made` of them, and `left` more like them that
/// will run.
pub(in crate::run) fn no_progress_notice(made: u32, left: u32) -> String {
    format!(
        "Your last {made} read and search calls gave you nothing new; {left} more like them \
         will run. Read something you have not seen yet, or answer with what you have."
    )
}

/// What the model reads when shedding starts to drop what it read this turn.
pub(in crate::run) const READS_SHED_NOTICE: &str =
    "What you read earlier no longer fits the context window, so part of it was left out of \
     this request. Answer with what you have, or make your change; do not read it all again.";

#[cfg(test)]
mod tests {
    use super::*;

    /// What the model reads when it repeats a call: the call's name, that it
    /// was not run, and what it returned when that is known.
    #[test]
    fn a_repeat_is_refused_with_the_earlier_result_when_it_is_known() {
        assert_eq!(
            repeat_refusal("bash", Some("exit=0: 3 passed")),
            "repeated call: you already made this exact `bash` call and nothing has changed \
             since, so it was not run again. Its result was: exit=0: 3 passed. Use that, or \
             make a different call."
        );
        assert_eq!(
            repeat_refusal("read", None),
            "repeated call: you already made this exact `read` call and nothing has changed \
             since, so it was not run again. Use its result, or make a different call."
        );
    }

    #[test]
    fn the_gathering_texts_count_what_was_made() {
        assert_eq!(
            no_progress_refusal(8),
            "you already have this, so it was not run: your last 8 read and search calls found \
             nothing new. Read something you have not seen yet, or answer with what you have."
        );
        assert_eq!(
            gathering_stopped_refusal(16),
            "read and search calls are off for now: your last 16 found nothing new. Answer with \
             what you have, or make a change."
        );
        assert_eq!(
            no_progress_notice(5, 3),
            "Your last 5 read and search calls gave you nothing new; 3 more like them will run. \
             Read something you have not seen yet, or answer with what you have."
        );
        // Said to a model that may be mid-change: it is not pushed to answer.
        assert_eq!(
            READS_SHED_NOTICE,
            "What you read earlier no longer fits the context window, so part of it was left \
             out of this request. Answer with what you have, or make your change; do not read it \
             all again."
        );
    }
}
