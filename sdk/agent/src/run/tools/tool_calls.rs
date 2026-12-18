use tracing::Instrument;

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::PathBuf;

use capabilities_core::ToolIdentity;
use model::{DeferredCall, ResumeDecision};

use super::job_news::jobs_ended;
use super::seen_calls::Settling;
use super::settle::{settle_call, CallResult, WorkspaceChange};
use super::shell_read::{gathers, read_tool, shell_read, workspace_place};
use super::tool_batch::{settle_batch, CallRefusal, ToolBatch};
use super::tool_dispatch::{
    dispatch_tool_call, error_result, resolve_tool_name, CallOutcome, PreparedCall,
};
use super::work_ledger::canonical_json;
use crate::run::close::{Ending, LoopNext};
use crate::run::finish::log_incomplete;
use crate::run::guards::call_guards::refusal_before_dispatch;
use crate::run::open::open_run::OpenRun;
use crate::run::reply::Reply;
use crate::run::stream::cut_reply::CutEnding;
use crate::run::stream::StreamedCall;
use crate::run::Deps;

/// The value a `tool.call` span records for a payload field
/// (`tool.arguments` / `tool.result`): `None` unless telemetry payload
/// capture is on, and then the text after the mandatory redaction pass, so
/// neither the JSON log file nor an OTLP sink ever receives a raw secret.
/// Sizes are recorded separately and unconditionally.
pub(in crate::run) fn span_payload(text: &str) -> Option<String> {
    if !providers::trace_payloads_enabled() {
        return None;
    }
    let mut scrubbed = text.to_string();
    redaction::scrub_text(&mut scrubbed);
    Some(scrubbed)
}

/// Dispatch every tool call in a non-terminal assistant turn, returning the
/// `(call_id, result_body)` pairs the loop appends as the tool-results user
/// message. Each call is prepared ([`prepare_call`]), put to the guards
/// before dispatch ([`refusal_before_dispatch`]), dispatched under a
/// `tool.call` span parented at `iter_span` ([`dispatch`]) and settled
/// ([`settle_call`]: the redundant-result guard, the work-ledger record and
/// the gathering accounting). A call with malformed arguments, or one a
/// guard refuses, gets a synthetic error and skips dispatch.
///
/// `decisions` are the caller's answers in a resumed run, keyed by call
/// id (empty otherwise). An `ApproveWith` replaces the model's arguments
/// before any gate sees the call, so every phase checks what will run.
///
/// The first call a gate defers stops execution: calls before it keep
/// their results, and no later call runs or is gated. Each later call is
/// either answered now or listed with the deferred one, so the deferred
/// list is always exactly the calls the history leaves unanswered, which
/// is what the resume must answer:
/// - malformed arguments get their parse error, since the transcript
///   cannot carry those arguments to a resume;
/// - a caller's `Deny` gets the refusal a denied gate gives
///   (`denied: {reason}`), since no gate can overturn it;
/// - every other call is listed, with the arguments that would run (the
///   caller's edit for an `ApproveWith`). An approval does not run it out
///   of order past the deferred call; the caller repeats the decision on
///   the resume. A call a gate would allow or deny is listed too: the
///   resume gates it, under the mode then in force.
///
/// Not gating the later calls keeps every gate side effect (an interactive
/// prompt, an egress check, an Auto-mode classifier request) to calls that
/// may run in this round. The listed arguments of a later call are
/// therefore the ones before any pure-gate rewrite.
pub(in crate::run) async fn run_tool_calls<D: Deps>(
    run: &mut OpenRun<'_, D>,
    calls: &[StreamedCall],
    decisions: &HashMap<String, ResumeDecision>,
    iter_span: &tracing::Span,
) -> ToolBatch {
    let mut batch = ToolBatch {
        results: Vec::new(),
        refused: 0,
        ran: 0,
        deferred: Vec::new(),
    };
    let mut world_changed = false;
    // A `bash` line that only printed ran: not a change of the workspace.
    let mut printed = false;
    // Results shed from a request since the last batch are no longer what
    // the model has: the turn has not seen what they returned.
    for owner in run.state.seen_calls.take_forgotten() {
        run.state.gathering.forget(owner);
    }
    // A job that ended since the last batch is a change in the world:
    // what a call looked at while it ran may have changed.
    if jobs_ended(run) {
        run.state.gathering.restart();
        run.state.seen_calls.clear();
    }

    for streamed in calls {
        let decision = decisions.get(&streamed.id);
        let mut call = match prepare_call(run, streamed, decision).await {
            Ok(call) => call,
            Err(refusal) => {
                // Malformed arguments for a real tool. Surface the
                // parse error to the model (and the UI) and move on
                // without dispatching.
                let name = resolve_tool_name(run.runner, &streamed.name);
                let no_args = serde_json::Value::Object(serde_json::Map::new());
                batch
                    .refuse(run, &streamed.id, name, no_args, refusal)
                    .await;
                continue;
            }
        };
        let (id, name) = (call.id, call.name);

        // Behind a deferred call nothing runs and no gate is asked. A
        // caller's deny is final, so it is answered now, exactly as a
        // denied gate answers; every other call waits for the resume.
        if !batch.deferred.is_empty() {
            if let Some(ResumeDecision::Deny { reason }) = call.decision {
                let err_result = error_result(format!("denied: {reason}"));
                // A caller's deny is a permission answer, not a guard.
                batch
                    .refuse(run, id, name, call.args, CallRefusal::failure(err_result))
                    .await;
            } else {
                batch.deferred.push(DeferredCall {
                    call_id: id.to_string(),
                    tool_name: name.to_string(),
                    args: call.args,
                    risks: Vec::new(),
                });
            }
            continue;
        }

        let facts = call_facts(run, &call);
        if let Some(refusal) = refusal_before_dispatch(run, &call, &facts) {
            batch.refuse(run, id, name, call.args, refusal).await;
            continue;
        }
        let outcome = dispatch(run, &mut call, iter_span).await;
        match settle_call(run, &mut batch, call, &facts, outcome) {
            WorkspaceChange::Changed => world_changed = true,
            WorkspaceChange::Printed => printed = true,
            WorkspaceChange::Unchanged => {}
        }
    }

    // A job that ended in this batch (a `wait` that saw it end) changed
    // the world as much as a command that wrote a file.
    world_changed |= jobs_ended(run);
    if world_changed {
        run.state.gathering.restart();
        run.state.seen_calls.clear();
    } else if printed {
        // Nothing was undone, so the ledger of what was done stands; the
        // guards forget the calls so that a poll is not a repeat.
        run.state.seen_calls.clear_guards();
    }

    batch
}

/// Dispatch `call` ([`dispatch_tool_call`]) under its `tool.call` span,
/// parented at `iter_span`.
async fn dispatch<D: Deps>(
    run: &OpenRun<'_, D>,
    call: &mut PreparedCall<'_>,
    iter_span: &tracing::Span,
) -> CallOutcome {
    let (id, name) = (call.id, call.name);
    // Only the name and sizes are always recorded: the span closes
    // into the JSON log at `info` and into any OTLP sink, so the
    // payloads themselves are opt-in and redacted (`span_payload`).
    let tool_span = tracing::info_span!(
        parent: iter_span,
        "tool.call",
        tool.name = %name,
        tool.call_id = %id,
        tool.arg_size_bytes = call.args_text.len(),
        tool.arguments = tracing::field::Empty,
        tool.result_size_bytes = tracing::field::Empty,
        tool.result = tracing::field::Empty,
        approval.decision = tracing::field::Empty,
        approval.rules = tracing::field::Empty,
        approval.findings = tracing::field::Empty,
        mlflow.spanType = "TOOL",
    );
    if let Some(arguments) = span_payload(&call.args_text) {
        tool_span.record("tool.arguments", arguments.as_str());
    }
    dispatch_tool_call(run, call).instrument(tool_span).await
}

/// Record what became of a dispatched call by its kind: the seen calls,
/// the edit streak and the batch's count of calls that ran. A call that
/// could not run is answered, and one a gate deferred is listed, here: for
/// those it gives `None`. For any other it gives what the call returned
/// ([`CallResult`]).
pub(super) fn record_outcome<D: Deps>(
    run: &mut OpenRun<'_, D>,
    batch: &mut ToolBatch,
    call: &mut PreparedCall<'_>,
    facts: &CallFacts,
    outcome: CallOutcome,
) -> Option<CallResult> {
    let (id, name) = (call.id, call.name);
    let (call_sig, identity) = (&facts.sig, facts.identity);
    let (result, hash, ran) = match outcome {
        CallOutcome::Denied { body, hash } => {
            run.state
                .edit_streaks
                .record(identity, &call.args, &body, true);
            run.state.seen_calls.mark_denied(call_sig);
            let settling = Settling::not_run(id, call_sig, name, &call.args_text, &body);
            run.state.seen_calls.settle(&settling);
            (body, hash, false)
        }
        // A guide hold waits like a denial (the next call that
        // runs forgives it, and gathering stays open for the
        // read it asks for), but it is no failed edit: it
        // does not feed the edit streak. It still counts as
        // a call, so a model that resends it unchanged
        // without reading is stopped as a repeat.
        CallOutcome::GuideHeld { body, hash } => {
            run.state.seen_calls.mark_denied(call_sig);
            let settling = Settling::not_run(id, call_sig, name, &call.args_text, &body);
            run.state.seen_calls.settle(&settling);
            (body, hash, false)
        }
        CallOutcome::Ran { body, hash } => {
            run.state
                .edit_streaks
                .record(identity, &call.args, &body, false);
            run.state.seen_calls.forgive_denied();
            batch.ran += 1;
            (body, hash, true)
        }
        // The call could not run, and no gate refused it: it
        // changed nothing and answered nothing. It forgives
        // no denial (no call ran), marks none, is no failed
        // edit and lifts no edit guard (no read happened),
        // finds nothing for the ledger or the redundant-result
        // guard, and is no gathering (nothing was gathered).
        // Its repeats are still counted (`repeat_guard`, in
        // `call_guards.rs`), and it does not count as a refused
        // call for the streak.
        CallOutcome::Undecodable { body } => {
            let settling = Settling::not_run(id, call_sig, name, &call.args_text, &body);
            run.state.seen_calls.settle(&settling);
            batch.results.push((id.to_string(), body));
            return None;
        }
        CallOutcome::Deferred(risks) => {
            batch.deferred.push(DeferredCall {
                call_id: id.to_string(),
                tool_name: name.to_string(),
                // The call ends here: the list takes its arguments.
                args: std::mem::take(&mut call.args),
                risks,
            });
            return None;
        }
    };
    Some(CallResult { result, hash, ran })
}

/// Make the reply's call `streamed` ready for the guards and dispatch: the
/// tool that runs it (the canonical name for a borrowed one), its
/// arguments parsed, the caller's edit in their place, and a `bash` line
/// that only reads one file rerouted to `read`. `Err` is the refusal of a
/// call whose arguments are not JSON. `decision` is the caller's answer for
/// the call in a resumed run.
async fn prepare_call<'c, D: Deps>(
    run: &OpenRun<'c, D>,
    streamed: &'c StreamedCall,
    decision: Option<&'c ResumeDecision>,
) -> Result<PreparedCall<'c>, CallRefusal> {
    // The guards before dispatch ([`refusal_before_dispatch`]) key on
    // the tool that runs, not on the name the model borrowed for it:
    // `cat` is a `read`, and must be counted, repeated and counted in
    // the streak like one.
    let name = resolve_tool_name(run.runner, &streamed.name);
    let args_str = &streamed.args;
    // Empty/whitespace args are a legitimate no-arg call → `{}`.
    // Malformed non-empty JSON is handled per-tool below: the
    // model gets an error result and can retry, rather than us
    // silently coercing to `{}` and dispatching a tool with
    // missing arguments.
    let trimmed = args_str.trim();
    let parsed: Result<serde_json::Value, serde_json::Error> = if trimmed.is_empty() {
        Ok(serde_json::Value::Object(serde_json::Map::new()))
    } else {
        serde_json::from_str(trimmed)
    };

    let mut args = match parsed {
        Ok(value) => value,
        // Malformed arguments for a real tool: not dispatched.
        Err(error) => {
            return Err(CallRefusal::failure(error_result(format!(
                "invalid tool arguments: {error}"
            ))))
        }
    };

    // The caller's edited arguments replace the model's, before any
    // guard or gate looks at the call.
    let edited_args = match decision {
        Some(ResumeDecision::ApproveWith { args: edited }) => {
            args = edited.clone();
            Some(edited.to_string())
        }
        _ => None,
    };

    // A `bash` line that only reads one file is the `read` of it,
    // before any guard or gate looks at the call: the gate judges a
    // read of the path, the journal and the grounding ledger record
    // the lines read, and the guards count a read. Like `cat` borrowed
    // as a tool name, it is call normalisation: the model's own call
    // stays in its history as it made it. It is judged on the
    // arguments the call runs with: a call the caller was shown as a
    // `read` (a deferred call lists the rerouted one) comes back
    // edited as a `read`, with a `path` and no `command`, and runs as
    // one; one edited as a `bash` line runs as `bash`: edits only
    // arrive on resume, where no request offered `read`, so
    // `shell_read` finds none to reroute to.
    let mut served_by_read = false;
    let mut rerouted_args_str = None;
    let name = if edited_args.is_some()
        && ToolIdentity::parse(name) == Some(ToolIdentity::Bash)
        && args.get("path").is_some()
        && args.get("command").is_none()
    {
        match read_tool(run.runner, &run.state.advertised) {
            Some(read) => {
                served_by_read = true;
                read
            }
            None => name,
        }
    } else {
        match shell_read(run, name, &args).await {
            Some(read) => {
                served_by_read = true;
                rerouted_args_str = Some(read.args.to_string());
                args = read.args;
                read.tool
            }
            None => name,
        }
    };
    let args_text = rerouted_args_str
        .or(edited_args)
        .unwrap_or_else(|| args_str.clone());
    Ok(PreparedCall {
        id: &streamed.id,
        name,
        args,
        args_text,
        served_by_read,
        decision,
    })
}

/// What the guards before dispatch and the batch's bookkeeping after it
/// key a call on. Worked out only for a call that is up for dispatch (none
/// behind a deferred call): asking the job board whether a job runs retires
/// one that ended.
pub(in crate::run) struct CallFacts {
    /// The call's signature for the repeat guard and the seen calls: its
    /// tool and its canonical arguments.
    pub(in crate::run) sig: String,
    pub(in crate::run) identity: Option<ToolIdentity>,
    /// Whether the call gathers ([`gathers`]).
    pub(in crate::run) gathers: bool,
    /// Whether the call is one the run waits on (a `wait` while a job runs
    /// or its result waits, the read the retry guard asks for): no repeat
    /// and no redundant result.
    pub(in crate::run) awaited: bool,
    /// The workspace's roots and the shell's folder, for a gathering `read`
    /// or `bash` call (empty for any other).
    pub(in crate::run) roots: Vec<PathBuf>,
    pub(in crate::run) cwd: Option<PathBuf>,
}

/// The [`CallFacts`] of `call`.
fn call_facts<D: Deps>(run: &OpenRun<'_, D>, call: &PreparedCall<'_>) -> CallFacts {
    let name = call.name;
    // The repeat guard's key ([`crate::run::guards::call_guards`]).
    // Keyed on the PARSED arguments re-serialized, not on the raw
    // text: `{"command": "ls"}` and `{"command":"ls"}` are the same
    // call, and a weak model varies whitespace freely between them.
    // The order of an object's keys is no part of the call.
    let call_sig = format!("{name}\u{0}{}", canonical_json(&call.args));
    // Decided here, while `args` is still whole (dispatch takes it
    // `&mut` and may edit it), and applied after the dispatch.
    let gathers = gathers(run, name, &call.args);
    let identity = ToolIdentity::parse(name);
    // The read the retry guard asks for runs whatever the guards
    // ([`refusal_before_dispatch`], [`redundant_result_guard`]) would say of
    // it: the same read as before, a body like the last, a stopped
    // gathering. Its lines are what the model lacks.
    // Only a read that can run: one whose arguments do not decode
    // (`read {"path": "a.rs", "start_line": "x"}`) gives the model no
    // lines, and sent every turn it would run to the iteration cap
    // unless the repeat guard stopped it.
    let decodes = run
        .runner
        .tools
        .iter()
        .find(|tool| tool.def.name == name)
        .is_none_or(|tool| tool.check_args(&call.args).is_ok());
    // `wait` is the call a running job asks for again and again, and
    // each time it may return the same "still running": it is neither
    // a repeat nor a redundant result. Nor is it once the job ended, its
    // result not yet given, though an earlier call of the batch ended it
    // and the guards remember the `wait` before. With no job running and
    // no result to give it blocks on nothing, and a model that keeps
    // calling it is repeating.
    let awaited = (decodes && run.state.edit_streaks.awaits_read(identity, &call.args))
        || (identity == Some(ToolIdentity::Wait)
            && run
                .job_board()
                .is_some_and(|board| board.subject().is_some()));

    let (roots, cwd) =
        if gathers && matches!(identity, Some(ToolIdentity::Read | ToolIdentity::Bash)) {
            workspace_place(run)
        } else {
            (Vec::new(), None)
        };
    CallFacts {
        sig: call_sig,
        identity,
        gathers,
        awaited,
        roots,
        cwd,
    }
}

/// Run the reply's calls and settle the batch: dispatch this turn's tool
/// calls ([`run_tool_calls`]: the guards, the work-ledger record and the
/// gathering streak). The calls that arrived
/// whole of a cut reply have then run and their results are in: now the
/// model is told what was cut, or, for the second cut in a row, the turn
/// ends incomplete with those results kept.
pub(in crate::run) async fn run_calls<D: Deps>(run: &mut OpenRun<'_, D>, reply: Reply) -> LoopNext {
    let Reply {
        span: iter_span,
        calls,
        cut_ending,
        ..
    } = reply;
    let batch = run_tool_calls(run, &calls, &HashMap::new(), &iter_span).await;

    if let Some(last) = calls.last() {
        run.state.last_tool = resolve_tool_name(run.runner, &last.name).to_string();
    }

    if let ControlFlow::Break(next) = settle_batch(run, batch).await {
        return next;
    }

    if let Some(CutEnding {
        ending,
        note,
        spent,
    }) = cut_ending
    {
        if spent {
            return LoopNext::End(Ending::Incomplete(log_incomplete(run, ending)));
        }
        if run.state.report.reporting.is_none() {
            crate::run::finish::nudge(run, crate::NudgeKind::CallCut, note).await;
        }
    }
    LoopNext::Again
}
