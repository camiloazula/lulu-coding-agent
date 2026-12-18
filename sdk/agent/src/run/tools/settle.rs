//! A call settled: what it returned, what it did to the workspace and what it
//! gathered, the body its history gets after the redundant-result guard, and
//! what the report, the ledger and the seen calls keep of it.

use capabilities_core::{with_note, ShellScope, ToolIdentity};

use super::seen_calls::{SameBody, SeenCalls, Settling};
use super::shell_read::workspace_place;
use super::tool_batch::ToolBatch;
use super::tool_calls::{record_outcome, CallFacts};
use super::tool_dispatch::{error_result, CallOutcome, PreparedCall};
use crate::run::guards::call_guards::unchanged_result;
use crate::run::guards::gathering::Call;
use crate::run::open::open_run::OpenRun;
use crate::run::{Deps, REDUNDANT_RESULT_LIMIT, REDUNDANT_RESULT_MIN_BYTES};

/// What a result that came back byte for byte the same after the workspace
/// changed says of itself.
const SAME_AFTER_CHANGE: &str = "same output as before your last change";

/// What a plain file read sent to `bash` is told when `read` served it.
const SERVED_BY_READ: &str = "served by `read`, not run in the shell: this line only reads a \
     file. Next time call `read` with `path` (and `start_line`/`end_line`).";

/// Whether a `bash` result is about a job that still runs: it started one, or
/// it is the status of one (`data.job` set, and no `exit` yet). That starts
/// nothing the files could show yet; the job's end is the change
/// ([`jobs_ended`](super::job_news::jobs_ended)). A command that ended and left a process behind
/// has its `exit` and a `job` too: it ran, and changed what it changed.
fn is_job_status(result: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(result)
        .ok()
        .and_then(|envelope| {
            let data = envelope.get("data")?;
            let job = data.get("job")?.is_u64();
            let ended = data.get("exit").is_some_and(|exit| !exit.is_null());
            Some(job && !ended)
        })
        .unwrap_or(false)
}

/// What a settled call returned: its result, the hash of its raw result,
/// and whether the tool ran, whatever it returned (`false` for a call a
/// gate refused or held).
pub(super) struct CallResult {
    pub(super) result: String,
    pub(super) hash: u64,
    pub(super) ran: bool,
}

/// What a call that settled with `result` did to the workspace.
fn workspace_change<D: Deps>(
    run: &OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
    result: &str,
) -> WorkspaceChange {
    let (name, identity, gathers) = (call.name, facts.identity, facts.gathers);
    // A writable tool that succeeded changed the world: the same
    // `cargo test`, the same `read`, can legitimately return something
    // new now. The guards assume a static world, so they are reset
    // once this batch is done (at the end of [`run_tool_calls`]). A
    // `bash` line that gathers (`is_gathering_call`: `Reads`, or
    // `Unknown`, which starts as a read and may in fact change files)
    // is writable by its tool but is treated as changing nothing;
    // counting it would let a model re-run the same `cat` forever.
    // Nor does a `write` of what the file already held: the io tool
    // answers `ok` and touches nothing, and a model writing the same
    // file again is told it is a repeat. A `bash` line that writes a
    // file outside the scratch folders (`WritesFile`) or starts with
    // a program that is no inspection is a change here, like `sed -i`,
    // `cp` and `mv`.
    let read_only = run
        .runner
        .tools
        .iter()
        .find(|tool| tool.def.name.as_str() == name)
        .is_some_and(|tool| tool.read_only);
    let unchanged =
        identity == Some(ToolIdentity::Write) && capabilities_core::is_unchanged_result(result);
    if !read_only
        && !gathers
        && !unchanged
        && super::work_ledger::envelope_summary(result).is_some()
    {
        // A line of `echo`s, a `sleep` and a read of a log only
        // prints. It still ends the repeat guard's memory (the log it
        // reads is not the one it read), but it undoes nothing the
        // work ledger lists.
        let only_prints = identity == Some(ToolIdentity::Bash) && {
            let (roots, cwd) = workspace_place(run);
            call.args
                .get("command")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|command| {
                    super::print_only::only_prints(
                        command,
                        ShellScope {
                            roots: &roots,
                            cwd: cwd.as_deref(),
                        },
                    )
                })
        };
        if only_prints || (identity == Some(ToolIdentity::Bash) && is_job_status(result)) {
            return WorkspaceChange::Printed;
        }
        return WorkspaceChange::Changed;
    }
    WorkspaceChange::Unchanged
}

/// What a call did to the workspace, for what the guards remember after the
/// batch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkspaceChange {
    /// Nothing: it read, gathered, was refused, or wrote what was there.
    Unchanged,
    /// It ran and only printed (a line of `echo`s, a `sleep`, a read of a
    /// log, a job's status): the guards forget the calls, the ledger stands.
    Printed,
    /// It changed the workspace: the guards and the gathering start over.
    Changed,
}

/// Settle a dispatched call: record its outcome, what it did to the
/// workspace and what it gathered, choose the body its history gets, and
/// keep what the report, the ledger and the seen calls need of it.
pub(super) fn settle_call<D: Deps>(
    run: &mut OpenRun<'_, D>,
    batch: &mut ToolBatch,
    mut call: PreparedCall<'_>,
    facts: &CallFacts,
    outcome: CallOutcome,
) -> WorkspaceChange {
    let Some(result) = record_outcome(run, batch, &mut call, facts, outcome) else {
        return WorkspaceChange::Unchanged;
    };
    // A writable tool that succeeded changed the world: see
    // [`workspace_change`].
    let change = workspace_change(run, &call, facts, &result.result);
    if matches!(
        facts.identity,
        Some(ToolIdentity::Wait | ToolIdentity::Stop)
    ) {
        run.state.seen_calls.polls.clear();
    }
    let body = if result.ran {
        settle_ran(run, &call, facts, result, change)
    } else {
        settle_refused(run, &call, facts, result)
    };
    batch.results.push((call.id.to_string(), body));
    change
}

/// A call that ran: what it gathered, the body the guards give its history,
/// its line in the report, the ledger and the seen calls.
fn settle_ran<D: Deps>(
    run: &mut OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
    result: CallResult,
    change: WorkspaceChange,
) -> String {
    let (id, name, call_sig) = (call.id, call.name, &facts.sig);
    let result_hash = result.hash;
    // What the call brought, from the result as the tool gave it
    // ([`redundant_result_guard`] may replace it).
    let gathered = facts.gathers.then(|| {
        let gather = Call {
            tool: facts.identity,
            args: &call.args,
            roots: &facts.roots,
            cwd: facts.cwd.as_deref(),
        };
        run.state.gathering.observe(gather, &result.result)
    });
    // What a repeat of this call is told it returned (from the result
    // as the tool gave it, which [`redundant_result_guard`] may replace).
    let ran_summary = SeenCalls::summarise(&result.result);
    // How the call ended, from the result as the tool gave it:
    // [`redundant_result_guard`] may replace the body, and the report says
    // what the call did, not what the model was told in its place.
    let failed = capabilities_core::is_error_result(&result.result);

    // The exact call returned the very body it did last time, however
    // much ran in between: nothing it looks at has changed.
    let same_body = run.state.seen_calls.same_body(call_sig, result_hash);
    let body = redundant_result_guard(run, call, facts, result, same_body);

    // Said once the guards have chosen the body: a call that was run
    // in the read's place tells the model so, whatever the guards did
    // to what it returned.
    let body = if call.served_by_read {
        with_note(body, SERVED_BY_READ)
    } else {
        body
    };

    // What the turn did, kept whatever changes, for the report the run
    // writes if the model gives none (`final_report`).
    let how = ran_summary.clone().unwrap_or_default();
    let outcome = if failed { "failed" } else { "ok" };
    let digest = super::work_ledger::normalize_arg_digest(&call.args_text);
    let done = if digest.is_empty() {
        name.to_string()
    } else {
        format!("{name}({digest})")
    };
    run.state.seen_calls.note_done(
        call_sig,
        format!("{done}: {outcome}, {how}")
            .trim_end_matches([',', ' '])
            .to_string(),
        failed || change == WorkspaceChange::Changed,
    );

    // Log this completed action so later iterations can see it was
    // already done. Records from the real result on the
    // first occurrence; a deduped occurrence's `body` is an error
    // envelope, which `record` skips. Skips errors / `_return_output`
    // / dups internally.
    run.state
        .seen_calls
        .ledger
        .record(name, &call.args_text, &body);

    // And what to forget of the call if its result is shed: the
    // result as it entered the history names it.
    run.state.seen_calls.settle(&Settling {
        id,
        signature: call_sig,
        name,
        args: &call.args_text,
        result_hash: Some(result_hash),
        gathered,
        body: &body,
        summary: ran_summary,
    });
    body
}

/// A call a gate refused or held: the result-equality guard's count of
/// its body, and the ledger. It gathered nothing, and the seen calls have
/// it already ([`record_outcome`](super::tool_calls::record_outcome)).
fn settle_refused<D: Deps>(
    run: &mut OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
    result: CallResult,
) -> String {
    let body = redundant_result_guard(run, call, facts, result, SameBody::NONE);
    run.state
        .seen_calls
        .ledger
        .record(call.name, &call.args_text, &body);
    body
}

/// The body a settled call's history gets: `result`, or the
/// result-equality guard's word in its place. `same_body` is how it
/// compares with the last the same call returned.
fn redundant_result_guard<D: Deps>(
    run: &mut OpenRun<'_, D>,
    call: &PreparedCall<'_>,
    facts: &CallFacts,
    result: CallResult,
    same_body: SameBody,
) -> String {
    let (name, identity, awaited) = (call.name, facts.identity, facts.awaited);
    let (result, result_hash) = (result.result, result.hash);
    // Result-equality guard. The signature guard
    // (`repeat_guard`, in `call_guards.rs`) keys on (name, args); a
    // weak model can vary args while the body is byte-identical,
    // which this catches by keying on the body:
    // once the same body recurs REDUNDANT_RESULT_LIMIT times, stop
    // re-injecting it and hand back a nudge instead — shedding
    // context and telling the model to use what it already has. The
    // real ToolStart/ToolEnd already fired inside the dispatch
    // block, so the UI still shows the genuine result; only the body
    // the model sees on its next turn changes.
    //
    // Gated on size: a small body — notably a zero-hit text_search /
    // ast_search envelope, which encodes its scope but NOT its query
    // — is byte-identical across DISTINCT searches for different
    // patterns, so deduping it would turn a real "absence" fact into
    // a false "you already have this". Small results are cheap to
    // re-inject anyway, so the guard only applies above the floor.
    if result.len() >= REDUNDANT_RESULT_MIN_BYTES && !awaited {
        let entry = run
            .state
            .seen_calls
            .result_seen
            .entry(result_hash)
            .or_insert_with(|| (name.to_string(), 0));
        entry.1 += 1;
        if same_body.count >= REDUNDANT_RESULT_LIMIT && !same_body.after_change {
            error_result(unchanged_result(name, identity))
        } else if entry.1 >= REDUNDANT_RESULT_LIMIT {
            let first = entry.0.clone();
            error_result(format!(
                "redundant result: this `{name}` result is identical to your \
                 earlier `{first}` result — you already have this information. \
                 Stop re-gathering it; use what you have or take a different step."
            ))
        } else if same_body.count >= REDUNDANT_RESULT_LIMIT {
            // The same output after a change: the result stands, with
            // its code, and says so. Replacing it would tell the
            // model nothing changed after it changed something.
            with_note(result, SAME_AFTER_CHANGE)
        } else {
            result
        }
    } else {
        result
    }
}
