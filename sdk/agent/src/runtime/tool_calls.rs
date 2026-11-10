use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing::Instrument;

use std::collections::HashMap;
use std::ops::ControlFlow;

use capabilities_core::{history, ToolIdentity};
use model::{Decision, DeferredCall, Message, Part, Role, Usage};

use super::poison::EditStreaks;
use super::run_state::{Gathering, RunState};
use super::tool_dispatch::{error_result, CallEnd, Dispatch};
use super::turn_history::TurnHistory;
use super::work_ledger::WorkLedger;
use super::{
    is_gathering_call, AgentError, RunEvent, Runner, CONVERGENCE_NUDGE_THRESHOLD, GATHERING_BUDGET,
    REDUNDANT_RESULT_LIMIT, REDUNDANT_RESULT_MIN_BYTES, REFUSED_CALL_STREAK_LIMIT,
    REPEATED_TOOL_CALL_LIMIT,
};

/// Prefix of a `call_counts` key that marks a call signature a gate denied.
const DENIED_MARK: &str = "\u{1}denied\u{0}";

/// Whether a gate refused a call and no other call has run since. Gathering is
/// then open even when its budget is spent: the refusal may be asking for a
/// read (the project guide), and the model cannot make the change the budget
/// tells it to make without it. The next call that runs forgives the refusal
/// and closes the budget again.
pub(super) fn gate_is_waiting(call_counts: &HashMap<String, u32>) -> bool {
    call_counts.keys().any(|key| key.starts_with(DENIED_MARK))
}

/// A gate refused a call, and then another call ran: what the gate wanted may
/// have happened since (the guide it asked to be read now was), so the denied
/// call is not a repeat if it comes again. With nothing run in between, the
/// same call is still counted, so a model re-sending a refused call is stopped.
fn forgive_denied(call_counts: &mut HashMap<String, u32>) {
    let denied: Vec<String> = call_counts
        .keys()
        .filter_map(|key| key.strip_prefix(DENIED_MARK))
        .map(str::to_string)
        .collect();
    for signature in denied {
        call_counts.remove(&format!("{DENIED_MARK}{signature}"));
        call_counts.remove(&signature);
    }
}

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
    /// gathering accounting (convergence nudge and budget). The malformed-args,
    /// spent-budget, and repeated-call paths emit a synthetic error and skip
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
    #[allow(
        clippy::too_many_arguments,
        reason = "per-turn dispatch state threaded explicitly; run_loop is the sole caller"
    )]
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
        call_counts: &mut HashMap<String, u32>,
        result_seen: &mut HashMap<u64, (String, u32)>,
        work_ledger: &mut WorkLedger,
        gathering: &mut Gathering,
        edit_streaks: &mut EditStreaks,
        run_id: &str,
        decisions: &HashMap<String, Decision>,
    ) -> ToolBatch {
        let mut tool_results: Vec<(String, String)> = Vec::new(); // (call_id, result)
        let mut refused = 0usize;
        let mut world_changed = false;
        let mut deferred: Vec<DeferredCall> = Vec::new();

        for id in tc_order {
            // The guards below key on the tool that runs, not on the name the
            // model borrowed for it: `cat` is a `read`, and must be counted,
            // repeated and budgeted like one.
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
                        err_result,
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
            let args_str = edited_args.as_deref().unwrap_or(args_str);

            // Behind a deferred call nothing runs and no gate is asked. A
            // caller's deny is final, so it is answered now, exactly as a
            // denied gate answers; every other call waits for the resume.
            if !deferred.is_empty() {
                if let Some(Decision::Deny { reason }) = decision {
                    let err_result = error_result(format!("denied: {reason}"));
                    self.emit_synthetic_error(tx, &mut tool_results, id, name, args, err_result)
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
            let call_sig = format!("{name}\u{0}{args}");
            // Decided here, while `args` is still whole (dispatch takes it
            // `&mut` and may edit it), and applied after the dispatch below.
            let gathers = is_gathering_call(name, &args);
            let identity = ToolIdentity::parse(name);
            // The read the retry guard asks for runs whatever the guards
            // below would say of it: the same read as before, a body like
            // the last, a spent budget. Its lines are what the model lacks.
            let awaited = edit_streaks.awaits_read(identity, &args);

            // Gathering budget: past it, no more reading until a write.
            // Not a refusal for the streak below: the model is not stuck on
            // one call, it has simply run out of room to gather.
            if gathers && !awaited && gathering.budget_spent() && !gate_is_waiting(call_counts) {
                let err_result = error_result(format!(
                    "gathering budget spent: {GATHERING_BUDGET} read/search calls have \
                     run since the last change, and no more will run. Answer now with \
                     what you have gathered, or make the change you have been \
                     preparing."
                ));
                self.emit_synthetic_error(
                    tx,
                    &mut tool_results,
                    id,
                    name,
                    args.clone(),
                    err_result,
                )
                .await;
                continue;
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
                    error_result(refusal),
                )
                .await;
                continue;
            }

            let denied_mark = format!("{DENIED_MARK}{call_sig}");
            let seen = call_counts.entry(call_sig.clone()).or_insert(0);
            *seen += 1;
            if *seen >= REPEATED_TOOL_CALL_LIMIT && !awaited {
                refused += 1;
                let err_result = error_result(format!(
                    "repeated tool call: this identical `{name}` call has already \
                     been made {seen} times and the result will not change. Stop \
                     repeating it — use the previous result, try different \
                     arguments, or take a different step."
                ));
                self.emit_synthetic_error(
                    tx,
                    &mut tool_results,
                    id,
                    name,
                    args.clone(),
                    err_result,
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
                mlflow.spanType = "TOOL",
            );
            if let Some(arguments) = span_payload(args_str) {
                tool_span.record("tool.arguments", arguments.as_str());
            }

            let (result, result_hash) = match self
                .dispatch_tool_call(
                    deps,
                    iteration_n,
                    total_usage,
                    id,
                    name,
                    &mut args,
                    tx,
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
                            call_counts.insert(denied_mark, 0);
                        }
                        CallEnd::Ran => {
                            edit_streaks.record(identity, &args, &body, false);
                            forgive_denied(call_counts);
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
                            tool_results.push((id.clone(), body));
                            continue;
                        }
                    }
                    (body, hash)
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
            // `bash` call that only inspects (`cat`, `grep`, `ls`) is writable
            // by its tool but changes nothing; counting it would let a model
            // re-run the same `cat` forever.
            let read_only = self
                .tools
                .iter()
                .find(|t| t.def.name.as_str() == name)
                .is_some_and(|t| t.read_only);
            if !read_only && !gathers && super::work_ledger::envelope_summary(&result).is_some() {
                world_changed = true;
            }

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
            let body = if result.len() >= REDUNDANT_RESULT_MIN_BYTES && !awaited {
                let entry = result_seen
                    .entry(result_hash)
                    .or_insert_with(|| (name.to_string(), 0));
                entry.1 += 1;
                if entry.1 >= REDUNDANT_RESULT_LIMIT {
                    let first = entry.0.clone();
                    error_result(format!(
                        "redundant result: this `{name}` result is identical to your \
                         earlier `{first}` result — you already have this information. \
                         Stop re-gathering it; use what you have or take a different step."
                    ))
                } else {
                    result
                }
            } else {
                result
            };

            // Log this completed action so later iterations can see it was
            // already done (Fix D). Records from the real result on the
            // first occurrence; a deduped occurrence's `body` is an error
            // envelope, which `record` skips. Skips errors / `_return_output`
            // / dups internally.
            work_ledger.record(name, args_str, &body);

            tool_results.push((id.clone(), body));

            // Count gathering work for the convergence nudge (Fix B) and the
            // gathering budget. Only reached for a call that was actually
            // dispatched (the malformed-args, budget, and repeated-call
            // short-circuits `continue` before here), so this reflects real
            // read/search volume.
            if gathers {
                gathering.record();
            }
        }

        if world_changed {
            gathering.since_write = 0;
            call_counts.clear();
            result_seen.clear();
            work_ledger.clear();
        }

        ToolBatch {
            results: tool_results,
            refused,
            deferred,
        }
    }

    /// Record a dispatched batch and decide whether the run goes on: append
    /// the tool-results user message, then end the run deferred if a gate
    /// deferred a call, end it on a stuck repeat loop, or inject the one-time
    /// convergence nudge. `Break` ends the run; the caller falls through to
    /// the normal end of turn, which journals `state.terminal_history_event`.
    pub(super) async fn settle_batch(
        &self,
        state: &mut RunState,
        history: &mut TurnHistory,
        batch: ToolBatch,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> ControlFlow<()> {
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
            let streak = state.refused_streak;
            let _ = tx
                .send(RunEvent::Error(AgentError::RepeatLoop { streak }))
                .await;
            state.terminal_history_event = Some((
                history::HistoryKind::TurnErrored,
                format!("the model re-issued the same refused tool call {streak} turns in a row"),
            ));
            return ControlFlow::Break(());
        }

        // CONVERGENCE NUDGE (once per run, Fix B). A weak local model can
        // loop on redundant gathering — re-reading the same files /
        // re-running the same search under cosmetically varied args, which
        // the signature-keyed repeat guard never dedupes. Once it has
        // gathered enough, push a single reminder to synthesize and return.
        // Injected here, after this iteration's tool-results user message is
        // pushed, so every ToolCall is already paired with a ToolResult.
        // It lands as a trailing user message; providers that disallow two
        // consecutive user turns merge it into the tool-results turn, which
        // is fine — the reminder text still reaches the model. The wording
        // is output-mechanism-neutral ("finish your task", not "write your
        // answer") so the agent that must finish via `_return_output` isn't
        // pushed into a prose-only turn.
        if !state.convergence_nudged && state.gathering.total >= CONVERGENCE_NUDGE_THRESHOLD {
            state.convergence_nudged = true;
            history.push(Message::user(
                "You have already gathered a lot of context with read/search \
                 tools. Stop gathering now: synthesize what you have and \
                 finish your task. Only run another tool if it is strictly \
                 required — do not re-read or re-search what you have already \
                 seen.",
            ));
        }
        ControlFlow::Continue(())
    }
}

/// One iteration's dispatched tool calls: the `(call_id, result_body)` pairs
/// the loop appends as the tool-results user message, how many of them were
/// refused by the repeat guard rather than run, and the calls left unanswered
/// (non-empty means the run must end deferred: the first one a gate deferred,
/// then every later call without a result; none of them ran).
pub(super) struct ToolBatch {
    pub(super) results: Vec<(String, String)>,
    pub(super) refused: usize,
    pub(super) deferred: Vec<DeferredCall>,
}
