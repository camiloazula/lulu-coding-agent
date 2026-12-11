use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing::Instrument;

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use capabilities_core::guard_paths::{canonical, tool_home};
use capabilities_core::sandbox::hides;
use capabilities_core::shell_read::{plain_read, MAX_UNRANGED_READ_BYTES};
use capabilities_core::workspace_fs::{resolve_existing, tool_path, ToolSpelling};
use capabilities_core::{history, with_note, ShellScope, ToolIdentity};
use model::{Decision, DeferredCall, Message, Part, Role, Usage};

use super::call_memory::{CallMemory, SameBody, Settling};
use super::final_report::ReportFor;
use super::gathering::{Call, Gathering};
use super::poison::EditStreaks;
use super::run_state::{Advertised, RunState};
use super::tool_dispatch::{error_result, CallEnd, Dispatch, Refusal};
use super::turn_history::TurnHistory;
use super::work_ledger::canonical_json;
use crate::Held;

use super::{
    is_gathering_call, RunEvent, Runner, REDUNDANT_RESULT_LIMIT, REDUNDANT_RESULT_MIN_BYTES,
    REFUSED_CALL_STREAK_LIMIT, REPEATED_TOOL_CALL_LIMIT,
};

/// What the model reads when it repeats a call that has not changed, and
/// what the earlier call returned when that is known (`summary`, one line).
/// The call was not run again.
fn repeat_refusal(name: &str, summary: Option<&str>) -> String {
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
fn unchanged_result(name: &str, identity: Option<ToolIdentity>) -> String {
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

/// What a result that came back byte for byte the same after the workspace
/// changed says of itself.
const SAME_AFTER_CHANGE: &str = "same output as before your last change";

/// What a plain file read sent to `bash` is told when `read` served it.
const SERVED_BY_READ: &str = "served by `read`, not run in the shell: this line only reads a \
     file. Next time call `read` with `path` (and `start_line`/`end_line`).";

/// Whether `read` may serve a plain read of `place`, a path made absolute
/// against the shell's folder: the real file is a regular file that
/// [`resolve_existing`] places inside a root (given in both spellings, since
/// the shell's folder may be spelled as the disk names it, `/private/var/…`
/// for a root `/var/…`), that the sandbox would not hide from a command (the
/// real path and the path as spelled are both judged, so a folder link in the
/// workspace to `.ssh` or `/proc` is no way round), that `read` returns whole
/// without a range, and that is valid UTF-8, which `read` refuses to return
/// otherwise. Blocking: run off the async runtime.
fn servable_by_read(roots: &[PathBuf], place: &Path) -> bool {
    let mut spelled = roots.to_vec();
    for root in roots {
        let real = canonical(root);
        if !spelled.contains(&real) {
            spelled.push(real);
        }
    }
    let Ok(resolved) = resolve_existing(&spelled, Some(place)) else {
        return false;
    };
    let lulu_home = config::StorageDirs::lulu_home().root().to_path_buf();
    let homes = [lulu_home.clone(), canonical(&lulu_home)];
    let homes: Vec<&Path> = homes.iter().map(PathBuf::as_path).collect();
    let real = canonical(&resolved.path);
    if hides(&resolved.path, &homes) || hides(&real, &homes) {
        return false;
    }
    let Ok(file) = std::fs::metadata(&real) else {
        return false;
    };
    if !file.is_file() || file.len() > MAX_UNRANGED_READ_BYTES {
        return false;
    }
    std::fs::read(&real).is_ok_and(|bytes| std::str::from_utf8(&bytes).is_ok())
}

/// A `bash` call that only reads one file, as the `read` call that serves it.
struct ShellRead<'a> {
    /// The `read` tool's registered name.
    tool: &'a str,
    /// Its arguments.
    args: serde_json::Value,
}

/// What the model reads when it reads the same file of a running job again:
/// the call was not run.
fn poll_refusal(path: &str, job: u32) -> String {
    format!(
        "you keep reading `{path}` while job {job} runs, so this was not run. Call `wait`: it \
         returns when the job ends, with its output. Or `stop` the job."
    )
}

/// Whether a `bash` result is about a job that still runs: it started one, or
/// it is the status of one (`data.job` set, and no `exit` yet). That starts
/// nothing the files could show yet; the job's end is the change
/// ([`Runner::jobs_ended`]). A command that ended and left a process behind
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

/// What the model reads when a gathering call that would only return what it
/// has comes after `made` calls in a row that found nothing new. The call was
/// not run.
fn no_progress_refusal(made: u32) -> String {
    format!(
        "you already have this, so it was not run: your last {made} read and search calls \
         found nothing new. Read something you have not seen yet, or answer with what you have."
    )
}

/// What the model reads when `made` calls in a row found nothing new and
/// gathering is over for now (the tools are no longer offered).
fn gathering_stopped_refusal(made: u32) -> String {
    format!(
        "read and search calls are off for now: your last {made} found nothing new. Answer \
         with what you have, or make a change."
    )
}

/// What the model reads at [`super::NO_PROGRESS_NOTICE_AT`] calls in a row
/// that found nothing new: `made` of them, and `left` more like them that
/// will run.
fn no_progress_notice(made: u32, left: u32) -> String {
    format!(
        "Your last {made} read and search calls gave you nothing new; {left} more like them \
         will run. Read something you have not seen yet, or answer with what you have."
    )
}

/// What the model reads when shedding starts to drop what it read this turn.
pub(super) const READS_SHED_NOTICE: &str =
    "What you read earlier no longer fits the context window, so part of it was left out of \
     this request. Answer with what you have, or make your change; do not read it all again.";

/// The value a `tool.call` span records for a payload field
/// (`tool.arguments` / `tool.result`): `None` unless telemetry payload
/// capture is on, and then the text after the mandatory redaction pass, so
/// neither the JSON log file nor an OTLP sink ever receives a raw secret.
/// Sizes are recorded separately and unconditionally.
pub(super) fn span_payload(text: &str) -> Option<String> {
    if !providers::trace_payloads_enabled() {
        return None;
    }
    let mut scrubbed = text.to_string();
    redaction::scrub_text(&mut scrubbed);
    Some(scrubbed)
}

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Dispatch every tool call in a non-terminal assistant turn, returning the
    /// `(call_id, result_body)` pairs the loop appends as the tool-results user
    /// message. Owns the two dedup guards (the repeated-call signature guard and
    /// the redundant-result body guard), the work-ledger record, and the
    /// gathering accounting (the no-progress streak). The malformed-args,
    /// no-progress, and repeated-call paths emit a synthetic error and skip
    /// dispatch; everything else runs through
    /// [`dispatch_tool_call`] under a `tool.call` span parented at `iter_span`.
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
    #[expect(
        clippy::too_many_arguments,
        reason = "per-turn dispatch state threaded explicitly; run_loop is the sole caller"
    )]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) async fn run_tool_calls(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        iter_span: &tracing::Span,
        tx: &mpsc::Sender<RunEvent<O>>,
        tc_order: &[String],
        tc_starts: &HashMap<String, String>,
        tc_args: &HashMap<String, String>,
        memory: &mut CallMemory,
        gathering: &mut Gathering,
        edit_streaks: &mut EditStreaks,
        advertised: &Advertised,
        run_id: &str,
        decisions: &HashMap<String, Decision>,
    ) -> ToolBatch {
        let mut tool_results: Vec<(String, String)> = Vec::new(); // (call_id, result)
        let mut refused = 0usize;
        let mut ran = 0usize;
        let mut world_changed = false;
        // A `bash` line that only printed ran: not a change of the workspace.
        let mut printed = false;
        let mut deferred: Vec<DeferredCall> = Vec::new();
        // Results shed from a request since the last batch are no longer what
        // the model has: the turn has not seen what they returned.
        for owner in memory.take_forgotten() {
            gathering.forget(owner);
        }
        // A job that ended since the last batch is a change in the world:
        // what a call looked at while it ran may have changed.
        if self.jobs_ended(deps, iteration_n, total_usage, run_id, memory) {
            gathering.restart();
            memory.clear();
        }

        for id in tc_order {
            // The guards below key on the tool that runs, not on the name the
            // model borrowed for it: `cat` is a `read`, and must be counted,
            // repeated and counted in the streak like one.
            let name = self.resolve_tool_name(&tc_starts[id]);
            let args_str = &tc_args[id];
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
                Ok(v) => v,
                Err(e) => {
                    // Malformed arguments for a real tool. Surface the
                    // parse error to the model (and the UI) and move on
                    // without dispatching.
                    let err_result = error_result(format!("invalid tool arguments: {e}"));
                    self.emit_synthetic_error(
                        tx,
                        &mut tool_results,
                        id,
                        name,
                        serde_json::Value::Object(serde_json::Map::new()),
                        Refusal::failure(err_result),
                    )
                    .await;
                    continue;
                }
            };

            // The caller's edited arguments replace the model's, before any
            // guard or gate looks at the call.
            let decision = decisions.get(id);
            let edited_args = match decision {
                Some(Decision::ApproveWith { args: edited }) => {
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
                match self.read_tool(advertised) {
                    Some(read) => {
                        served_by_read = true;
                        read
                    }
                    None => name,
                }
            } else {
                match self
                    .shell_read(
                        deps,
                        iteration_n,
                        total_usage,
                        run_id,
                        advertised,
                        name,
                        &args,
                    )
                    .await
                {
                    Some(read) => {
                        served_by_read = true;
                        rerouted_args_str = Some(read.args.to_string());
                        args = read.args;
                        read.tool
                    }
                    None => name,
                }
            };
            let args_str = rerouted_args_str
                .as_deref()
                .or(edited_args.as_deref())
                .unwrap_or(args_str);

            // Behind a deferred call nothing runs and no gate is asked. A
            // caller's deny is final, so it is answered now, exactly as a
            // denied gate answers; every other call waits for the resume.
            if !deferred.is_empty() {
                if let Some(Decision::Deny { reason }) = decision {
                    let err_result = error_result(format!("denied: {reason}"));
                    // A caller's deny is a permission answer, not a guard.
                    self.emit_synthetic_error(
                        tx,
                        &mut tool_results,
                        id,
                        name,
                        args,
                        Refusal::failure(err_result),
                    )
                    .await;
                } else {
                    deferred.push(DeferredCall {
                        call_id: id.clone(),
                        tool_name: name.to_string(),
                        args,
                        risks: Vec::new(),
                    });
                }
                continue;
            }

            // No-op guard: an identical call (same tool, same args)
            // yields an identical result, so re-running it can't make
            // progress. Once it's been issued too many times, skip the
            // approval + dispatch and feed back an error telling the
            // model to stop repeating and try something else.
            // Keyed on the PARSED arguments re-serialized, not on the raw
            // text: `{"command": "ls"}` and `{"command":"ls"}` are the same
            // call, and a weak model varies whitespace freely between them.
            // The order of an object's keys is no part of the call.
            let call_sig = format!("{name}\u{0}{}", canonical_json(&args));
            // Decided here, while `args` is still whole (dispatch takes it
            // `&mut` and may edit it), and applied after the dispatch below.
            let gathers = self.gathers(deps, iteration_n, total_usage, run_id, name, &args);
            let identity = ToolIdentity::parse(name);
            // The read the retry guard asks for runs whatever the guards
            // below would say of it: the same read as before, a body like
            // the last, a stopped gathering. Its lines are what the model lacks.
            // Only a read that can run: one whose arguments do not decode
            // (`read {"path": "a.rs", "start_line": "x"}`) gives the model no
            // lines, and sent every turn it would run to the iteration cap
            // unless the repeat guard stopped it.
            let decodes = self
                .tools
                .iter()
                .find(|tool| tool.def.name == name)
                .is_none_or(|tool| tool.check_args(&args).is_ok());
            // `wait` is the call a running job asks for again and again, and
            // each time it may return the same "still running": it is neither
            // a repeat nor a redundant result. With no job running it blocks
            // on nothing, and a model that keeps calling it is repeating.
            let awaited = (decodes && edit_streaks.awaits_read(identity, &args))
                || (identity == Some(ToolIdentity::Wait)
                    && self
                        .job_board(deps, iteration_n, total_usage, run_id)
                        .is_some_and(|board| board.running().is_some()));

            // Gathering that brings nothing: after a streak of calls with
            // nothing new, a call known beforehand to bring nothing (lines
            // already returned) is not run, and a streak that reaches the
            // stop ends gathering until the workspace changes. A call that
            // goes on past the stop is a refused call for the loop below.
            let (roots, cwd) =
                if gathers && matches!(identity, Some(ToolIdentity::Read | ToolIdentity::Bash)) {
                    self.workspace_place(deps, iteration_n, total_usage, run_id)
                } else {
                    (Vec::new(), None)
                };
            if gathers && !awaited && !memory.gate_is_waiting() {
                let gather = Call {
                    tool: identity,
                    args: &args,
                    roots: &roots,
                    cwd: cwd.as_deref(),
                };
                let made = gathering.streak();
                let refusal = if gathering.stopped() {
                    Some((Held::GatheringStopped, gathering_stopped_refusal(made)))
                } else {
                    gathering
                        .refuses(gather)
                        .then(|| (Held::NoProgress, no_progress_refusal(made)))
                };
                if let Some((held, refusal)) = refusal {
                    // A call past the stop is told gathering is off and
                    // tools are no longer offered: like a repeat, one the
                    // model only re-sends ends the turn before the iteration
                    // cap. A call refused short of the stop is not counted,
                    // or the third would end the turn before the stop that
                    // takes the tools away and leaves the model to answer.
                    refused += usize::from(gathering.stopped());
                    gathering.refused();
                    let err_result = error_result(refusal);
                    self.emit_synthetic_error(
                        tx,
                        &mut tool_results,
                        id,
                        name,
                        args.clone(),
                        Refusal::held(err_result, held),
                    )
                    .await;
                    continue;
                }
            }

            // The retry guard: an edit of a path whose last edits failed,
            // with no read of it since, is refused before it runs. Like a
            // repeat, a refusal the model only re-sends ends the turn.
            if let Some(refusal) = edit_streaks.refusal(identity, &args) {
                refused += 1;
                self.emit_synthetic_error(
                    tx,
                    &mut tool_results,
                    id,
                    name,
                    args.clone(),
                    Refusal::held(error_result(refusal), Held::EditRetry),
                )
                .await;
                continue;
            }

            // The poll guard: the same log or status read again and again
            // while a job runs, through the shell or `read`, is sent to
            // `wait`.
            if matches!(identity, Some(ToolIdentity::Bash | ToolIdentity::Read)) {
                let polled = self
                    .job_board(deps, iteration_n, total_usage, run_id)
                    .and_then(|board| board.running())
                    .and_then(|job| {
                        let call = Call {
                            tool: identity,
                            args: &args,
                            roots: &roots,
                            cwd: cwd.as_deref(),
                        };
                        memory
                            .polls
                            .note(job.id, &job.command, call)
                            .map(|path| (job, path))
                    });
                if let Some((job, path)) = polled {
                    refused += 1;
                    let err_result = error_result(poll_refusal(&path, job.id));
                    self.emit_synthetic_error(
                        tx,
                        &mut tool_results,
                        id,
                        name,
                        args.clone(),
                        Refusal::held(err_result, Held::PollingJob),
                    )
                    .await;
                    continue;
                }
            }

            if memory.count(&call_sig) >= REPEATED_TOOL_CALL_LIMIT && !awaited {
                refused += 1;
                let err_result = error_result(repeat_refusal(name, memory.summary_of(&call_sig)));
                self.emit_synthetic_error(
                    tx,
                    &mut tool_results,
                    id,
                    name,
                    args.clone(),
                    Refusal::held(err_result, Held::Repeated),
                )
                .await;
                continue;
            }

            // Only the name and sizes are always recorded: the span closes
            // into the JSON log at `info` and into any OTLP sink, so the
            // payloads themselves are opt-in and redacted (`span_payload`).
            let tool_span = tracing::info_span!(
                parent: iter_span,
                "tool.call",
                tool.name = %name,
                tool.call_id = %id,
                tool.arg_size_bytes = args_str.len(),
                tool.arguments = tracing::field::Empty,
                tool.result_size_bytes = tracing::field::Empty,
                tool.result = tracing::field::Empty,
                approval.decision = tracing::field::Empty,
                approval.rules = tracing::field::Empty,
                approval.findings = tracing::field::Empty,
                mlflow.spanType = "TOOL",
            );
            if let Some(arguments) = span_payload(args_str) {
                tool_span.record("tool.arguments", arguments.as_str());
            }

            let (result, result_hash, end) = match self
                .dispatch_tool_call(
                    deps,
                    iteration_n,
                    total_usage,
                    id,
                    name,
                    &mut args,
                    tx,
                    advertised,
                    run_id,
                    decision,
                )
                .instrument(tool_span)
                .await
            {
                Dispatch::Settled { body, hash, end } => {
                    match end {
                        CallEnd::Denied => {
                            edit_streaks.record(identity, &args, &body, true);
                            memory.mark_denied(&call_sig);
                            memory.settle(&Settling {
                                id,
                                signature: &call_sig,
                                name,
                                args: args_str,
                                result_hash: None,
                                gathered: None,
                                body: &body,
                                summary: CallMemory::summarise(&body),
                            });
                        }
                        // A guide hold waits like a denial (the next call that
                        // runs forgives it, and gathering stays open for the
                        // read it asks for), but it is no failed edit: it
                        // does not feed the edit streak. It still counts as
                        // a call, so a model that resends it unchanged
                        // without reading is stopped as a repeat.
                        CallEnd::GuideHeld => {
                            memory.mark_denied(&call_sig);
                            memory.settle(&Settling {
                                id,
                                signature: &call_sig,
                                name,
                                args: args_str,
                                result_hash: None,
                                gathered: None,
                                body: &body,
                                summary: CallMemory::summarise(&body),
                            });
                        }
                        CallEnd::Ran => {
                            edit_streaks.record(identity, &args, &body, false);
                            memory.forgive_denied();
                            ran += 1;
                        }
                        // The call could not run, and no gate refused it: it
                        // changed nothing and answered nothing. It forgives
                        // no denial (no call ran), marks none, is no failed
                        // edit and lifts no edit guard (no read happened),
                        // finds nothing for the ledger or the redundant-result
                        // guard, and is no gathering (nothing was gathered).
                        // Its repeats are still counted above, and it does not
                        // count as a refused call for the streak.
                        CallEnd::Undecodable => {
                            memory.settle(&Settling {
                                id,
                                signature: &call_sig,
                                name,
                                args: args_str,
                                result_hash: None,
                                gathered: None,
                                body: &body,
                                summary: CallMemory::summarise(&body),
                            });
                            tool_results.push((id.clone(), body));
                            continue;
                        }
                    }
                    (body, hash, end)
                }
                Dispatch::Deferred(risks) => {
                    deferred.push(DeferredCall {
                        call_id: id.clone(),
                        tool_name: name.to_string(),
                        args,
                        risks,
                    });
                    continue;
                }
            };

            // A writable tool that succeeded changed the world: the same
            // `cargo test`, the same `read`, can legitimately return something
            // new now. Every guard below assumes a static world, so they are
            // reset once this batch is done (see the end of the loop). A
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
            let read_only = self
                .tools
                .iter()
                .find(|t| t.def.name.as_str() == name)
                .is_some_and(|t| t.read_only);
            let unchanged = identity == Some(ToolIdentity::Write)
                && capabilities_core::is_unchanged_result(&result);
            // This call changed the workspace, for the report's record.
            let mut changed_here = false;
            if !read_only
                && !gathers
                && !unchanged
                && super::work_ledger::envelope_summary(&result).is_some()
            {
                // A line of `echo`s, a `sleep` and a read of a log only
                // prints. It still ends the repeat guard's memory (the log it
                // reads is not the one it read), but it undoes nothing the
                // work ledger lists.
                let only_prints = identity == Some(ToolIdentity::Bash) && {
                    let (roots, cwd) = self.workspace_place(deps, iteration_n, total_usage, run_id);
                    args.get("command")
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
                if only_prints || (identity == Some(ToolIdentity::Bash) && is_job_status(&result)) {
                    printed = true;
                } else {
                    world_changed = true;
                    changed_here = true;
                }
            }
            if matches!(identity, Some(ToolIdentity::Wait | ToolIdentity::Stop)) {
                memory.polls.clear();
            }
            // What the call brought, from the result as the tool gave it
            // (the guard below may replace it): a call a gate denied
            // gathered nothing and is no part of a streak.
            let mut gathered = None;
            if gathers && end == CallEnd::Ran {
                let gather = Call {
                    tool: identity,
                    args: &args,
                    roots: &roots,
                    cwd: cwd.as_deref(),
                };
                gathered = Some(gathering.observe(gather, &result));
            }
            // What a repeat of this call is told it returned (from the result
            // as the tool gave it, which the guard below may replace).
            let ran_summary = (end == CallEnd::Ran)
                .then(|| CallMemory::summarise(&result))
                .flatten();
            // How the call ended, from the result as the tool gave it: the
            // guard below may replace the body, and the report says what the
            // call did, not what the model was told in its place.
            let failed = capabilities_core::is_error_result(&result);

            // Result-equality guard (Fix A). The signature guard above keys
            // on (name, args); a weak model can vary args while the body is
            // byte-identical, which this catches by keying on the body:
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
            // The exact call returned the very body it did last time, however
            // much ran in between: nothing it looks at has changed.
            let same_body = if end == CallEnd::Ran {
                memory.same_body(&call_sig, result_hash)
            } else {
                SameBody {
                    count: 0,
                    after_change: false,
                }
            };
            let body = if result.len() >= REDUNDANT_RESULT_MIN_BYTES && !awaited {
                let entry = memory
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
            };

            // Said once the guards have chosen the body: a call that was run
            // in the read's place tells the model so, whatever the guards did
            // to what it returned.
            let body = if served_by_read && end == CallEnd::Ran {
                with_note(body, SERVED_BY_READ)
            } else {
                body
            };

            // What the turn did, kept whatever changes, for the report the run
            // writes if the model gives none (`final_report`).
            if end == CallEnd::Ran {
                let how = ran_summary.clone().unwrap_or_default();
                let outcome = if failed { "failed" } else { "ok" };
                let digest = super::work_ledger::normalize_arg_digest(args_str);
                let call = if digest.is_empty() {
                    name.to_string()
                } else {
                    format!("{name}({digest})")
                };
                memory.note_done(
                    &call_sig,
                    format!("{call}: {outcome}, {how}")
                        .trim_end_matches([',', ' '])
                        .to_string(),
                    failed || changed_here,
                );
            }

            // Log this completed action so later iterations can see it was
            // already done (Fix D). Records from the real result on the
            // first occurrence; a deduped occurrence's `body` is an error
            // envelope, which `record` skips. Skips errors / `_return_output`
            // / dups internally.
            memory.ledger.record(name, args_str, &body);

            // And what to forget of the call if its result is shed: the
            // result as it entered the history names it.
            if end == CallEnd::Ran {
                memory.settle(&Settling {
                    id,
                    signature: &call_sig,
                    name,
                    args: args_str,
                    result_hash: Some(result_hash),
                    gathered,
                    body: &body,
                    summary: ran_summary,
                });
            }

            tool_results.push((id.clone(), body));
        }

        // A job that ended in this batch (a `wait` that saw it end) changed
        // the world as much as a command that wrote a file.
        world_changed |= self.jobs_ended(deps, iteration_n, total_usage, run_id, memory);
        if world_changed {
            gathering.restart();
            memory.clear();
        } else if printed {
            // Nothing was undone, so the ledger of what was done stands; the
            // guards forget the calls so that a poll is not a repeat.
            memory.clear_guards();
        }

        ToolBatch {
            results: tool_results,
            refused,
            ran,
            deferred,
        }
    }

    /// The registered name of the `read` tool, when the request offered it.
    fn read_tool(&self, advertised: &Advertised) -> Option<&str> {
        self.tools
            .iter()
            .map(|tool| tool.def.name.as_str())
            .find(|name| {
                ToolIdentity::parse(name) == Some(ToolIdentity::Read) && advertised.offers(name)
            })
    }

    /// The `read` that serves a `bash` call that only reads one file
    /// ([`plain_read`]), when it can: the call is a foreground `bash` line,
    /// the request offered `read` (a plugin may drop it), and no plugin hook
    /// that guards `bash` would miss the call as a `read`. The file is a
    /// regular file (no link, no folder) that [`resolve_existing`] places
    /// inside a workspace root, that the sandbox would not hide (`/proc`, a
    /// credential folder), that `read` returns whole, or by range, without
    /// asking for a range, and that is valid UTF-8 (`read` refuses any
    /// other). Any other line, a file outside the workspace, a link, a file
    /// `read` would refuse for its size (it answers with a shell line to run,
    /// which this would send back to `read`) and a file the in-process read
    /// has no business serving keep running in the sandboxed shell.
    #[expect(
        clippy::too_many_arguments,
        reason = "the run's context, the request's tools and the call, threaded explicitly like run_tool_calls"
    )]
    async fn shell_read(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        advertised: &Advertised,
        name: &str,
        args: &serde_json::Value,
    ) -> Option<ShellRead<'_>> {
        if ToolIdentity::parse(name) != Some(ToolIdentity::Bash)
            || args.get("background").and_then(serde_json::Value::as_bool) == Some(true)
        {
            return None;
        }
        let read = plain_read(args.get("command")?.as_str()?)?;
        // A request that did offer `read` (a resumed run has no such request,
        // and a plugin may have dropped the tool from the one the deferred
        // calls were made under).
        let tool = self.tools.iter().find(|tool| {
            ToolIdentity::parse(&tool.def.name) == Some(ToolIdentity::Read)
                && advertised.confirms(&tool.def.name)
        })?;
        // A hook of a plugin on `bash` that `read` does not meet. Asked before
        // anything is looked at on the disk, so a refused reroute reads nothing.
        if self
            .tool_hooks_skip(deps, iteration_n, total_usage, run_id, name, &tool.def.name)
            .await
        {
            return None;
        }
        let (roots, cwd) = self.workspace_place(deps, iteration_n, total_usage, run_id);
        let first = roots.first()?;
        let place = tool_path(
            cwd.as_deref().unwrap_or(first),
            tool_home().as_deref(),
            Path::new(&read.path),
        );
        let mut read_args = serde_json::json!({ "path": ToolSpelling::new(first).of(&place) });
        if let Some(start) = read.start_line {
            read_args["start_line"] = start.into();
        }
        if let Some(end) = read.end_line {
            read_args["end_line"] = end.into();
        }
        tool.check_args(&read_args).ok()?;
        // The file work is blocking I/O, off the run loop's thread.
        let roots = roots.clone();
        tokio::task::spawn_blocking(move || servable_by_read(&roots, &place))
            .await
            .ok()
            .filter(|servable| *servable)?;
        Some(ShellRead {
            tool: tool.def.name.as_str(),
            args: read_args,
        })
    }

    /// Whether the call `name(args)` gathers ([`is_gathering_call`]). For a
    /// `bash` line the answer depends on where the workspace is: a file in it
    /// is never scratch, however the workspace is placed, so the roots and the
    /// shell's folder (the first root before its first command) come from the
    /// run's context.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn gathers(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        name: &str,
        args: &serde_json::Value,
    ) -> bool {
        if ToolIdentity::parse(name) != Some(ToolIdentity::Bash) {
            return is_gathering_call(name, args, ShellScope::NONE);
        }
        let context = self.hook_ctx(deps, iteration_n, total_usage, run_id);
        let roots: Vec<PathBuf> = context
            .as_ref()
            .map(|context| context.workspace_dirs.to_vec())
            .unwrap_or_default();
        let cwd = context
            .as_ref()
            .and_then(capabilities_core::shell_cwd_now)
            .or_else(|| roots.first().cloned());
        is_gathering_call(
            name,
            args,
            ShellScope {
                roots: &roots,
                cwd: cwd.as_deref(),
            },
        )
    }

    /// The workspace's roots, which make an absolute path and a relative one
    /// the same file for the gathering guard, and the folder the shell's next
    /// command runs in, where a relative path of a `bash` line starts.
    fn workspace_place(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
    ) -> (Vec<PathBuf>, Option<PathBuf>) {
        self.hook_ctx(deps, iteration_n, total_usage, run_id)
            .map(|context| {
                (
                    context.workspace_dirs.to_vec(),
                    capabilities_core::shell_cwd_now(&context),
                )
            })
            .unwrap_or_default()
    }

    /// Record a dispatched batch and decide whether the run goes on: append
    /// the tool-results user message, then end the run deferred if a gate
    /// deferred a call, end it on a stuck repeat loop, or give the gathering
    /// notice. `Break` ends the run; the caller falls through to
    /// the normal end of turn, which journals `state.terminal_history_event`.
    pub(super) async fn settle_batch(
        &self,
        deps: &D,
        state: &mut RunState,
        history: &mut TurnHistory,
        batch: ToolBatch,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> ControlFlow<()> {
        let batch_ran = batch.ran;
        // A whole iteration of refused repeats, several times over, is a
        // greedy model stuck in the guard's feedback loop; end the turn
        // now rather than at the iteration cap.
        if batch.refused > 0 && batch.refused == batch.results.len() && batch.deferred.is_empty() {
            state.refused_streak += 1;
        } else {
            state.refused_streak = 0;
        }
        let refused_out = state.refused_streak >= REFUSED_CALL_STREAK_LIMIT;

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
            history.push(Message::new(Role::User, parts));
            // At once, not when the window fills: a read this batch's change
            // superseded, and a failure the model has now answered, mislead
            // on the very next request.
            history.settle_results(&|name: &str| ToolIdentity::parse(self.resolve_tool_name(name)));
        }

        if !batch.deferred.is_empty() {
            let count = batch.deferred.len();
            let names = batch
                .deferred
                .iter()
                .map(|call| call.tool_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            state.terminal_history_event = Some((
                history::HistoryKind::TurnDeferred,
                format!("{count} tool call(s) await a decision: {names}"),
            ));
            let _ = tx.send(RunEvent::Deferred(batch.deferred)).await;
            let _ = tx
                .send(RunEvent::Done {
                    usage: state.total_usage.clone(),
                })
                .await;
            return ControlFlow::Break(());
        }

        if refused_out {
            // Not the end of the turn yet: the model is asked, with its tools
            // withdrawn, for a report of what it did (`final_report`).
            let streak = state.refused_streak;
            self.begin_report(state, history, ReportFor::RepeatLoop { streak }, tx)
                .await;
            return ControlFlow::Continue(());
        }

        // Calls ran: the stall guard counts them (see `STALL_PROGRESS_CALLS`).
        state.budgets.ran_since_stall_nudge += u32::try_from(batch_ran).unwrap_or(u32::MAX);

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
        if let Some((made, left)) = state.gathering.notice() {
            super::finish::nudge(
                tx,
                history,
                crate::NudgeKind::Gathering,
                no_progress_notice(made, left),
            )
            .await;
        }
        // No limit on how much is read, so what ends a review of new files
        // is the window: the model is told once, when shedding starts to
        // drop what it read this turn, to answer with what it has.
        if state.memory.take_reads_shed() {
            super::finish::nudge(
                tx,
                history,
                crate::NudgeKind::ReadsShed,
                READS_SHED_NOTICE.to_string(),
            )
            .await;
        }
        // A job ended that the model never waited on: what it wrote goes in
        // the next request, since nothing else will bring it.
        if let Some(board) =
            self.job_board(deps, state.iteration, &state.total_usage, &state.run_id)
        {
            let news = board.take_news(&state.own_runs);
            if !news.other.is_empty() {
                // An earlier run's job: noted, never said to the model.
                super::finish::note(
                    tx,
                    crate::NudgeKind::JobEndedEarlier,
                    super::job_news::ended_text(&news.other),
                    &super::job_news::ended_log(&news.other),
                )
                .await;
            }
            if !news.own.is_empty() {
                super::finish::nudge(
                    tx,
                    history,
                    crate::NudgeKind::JobEnded,
                    super::job_news::ended_text(&news.own),
                )
                .await;
            }
        }
        ControlFlow::Continue(())
    }
}

/// One iteration's dispatched tool calls: the `(call_id, result_body)` pairs
/// the loop appends as the tool-results user message, how many of them were
/// refused by the repeat guard rather than run, how many ran (a gate allowed
/// them, whatever they returned), and the calls left unanswered (non-empty
/// means the run must end deferred: the first one a gate deferred, then every
/// later call without a result; none of them ran).
pub(super) struct ToolBatch {
    pub(super) results: Vec<(String, String)>,
    pub(super) refused: usize,
    pub(super) ran: usize,
    pub(super) deferred: Vec<DeferredCall>,
}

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
