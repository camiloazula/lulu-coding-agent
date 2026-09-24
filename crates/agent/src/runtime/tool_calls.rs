use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing::Instrument;

use model::Usage;

use super::tool_dispatch::error_result;
use super::work_ledger::WorkLedger;
use super::{
    is_gathering_call, Agent, AgentEvent, REDUNDANT_RESULT_LIMIT, REDUNDANT_RESULT_MIN_BYTES,
    REPEATED_TOOL_CALL_LIMIT,
};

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
    capability_redaction::scrub_text(&mut scrubbed);
    Some(scrubbed)
}

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Dispatch every tool call in a non-terminal assistant turn, returning the
    /// `(call_id, result_body)` pairs the loop appends as the tool-results user
    /// message. Owns the two dedup guards (the repeated-call signature guard and
    /// the redundant-result body guard), the work-ledger record, and the
    /// convergence-nudge accounting. The malformed-args and repeated-call paths
    /// emit a synthetic error and skip dispatch; everything else runs through
    /// [`dispatch_tool_call`] under a `tool.call` span parented at `iter_span`.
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
        tx: &mpsc::Sender<AgentEvent<O>>,
        tc_order: &[String],
        tc_starts: &std::collections::HashMap<String, String>,
        tc_args: &std::collections::HashMap<String, String>,
        call_counts: &mut std::collections::HashMap<String, u32>,
        result_seen: &mut std::collections::HashMap<u64, (String, u32)>,
        work_ledger: &mut WorkLedger,
        gathering_calls: &mut u32,
        run_id: &str,
    ) -> ToolBatch {
        let mut tool_results: Vec<(String, String)> = Vec::new(); // (call_id, result)
        let mut refused = 0usize;
        let mut world_changed = false;

        for id in tc_order {
            let name = &tc_starts[id];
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
            let gathering = is_gathering_call(name, &args);
            let seen = call_counts.entry(call_sig).or_insert(0);
            *seen += 1;
            if *seen >= REPEATED_TOOL_CALL_LIMIT {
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

            let (result, result_hash) = self
                .dispatch_tool_call(
                    deps,
                    iteration_n,
                    total_usage,
                    id,
                    name,
                    &mut args,
                    tx,
                    run_id,
                )
                .instrument(tool_span)
                .await;

            // A writable tool that succeeded changed the world: the same
            // `cargo test`, the same `read`, can legitimately return something
            // new now. Every guard below assumes a static world, so they are
            // reset once this batch is done (see the end of the loop).
            let read_only = self
                .tools
                .iter()
                .find(|t| t.def.name.as_str() == name)
                .is_some_and(|t| t.read_only);
            if !read_only && super::work_ledger::envelope_summary(&result).is_some() {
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
            let body = if result.len() >= REDUNDANT_RESULT_MIN_BYTES {
                let entry = result_seen
                    .entry(result_hash)
                    .or_insert_with(|| (name.clone(), 0));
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

            // Count gathering work for the convergence nudge (Fix B). Only
            // reached for a call that was actually dispatched (the
            // malformed-args and repeated-call short-circuits `continue`
            // before here), so this reflects real read/search volume.
            if gathering {
                *gathering_calls += 1;
            }
        }

        if world_changed {
            call_counts.clear();
            result_seen.clear();
            work_ledger.clear();
        }

        ToolBatch {
            results: tool_results,
            refused,
        }
    }
}

/// One iteration's dispatched tool calls: the `(call_id, result_body)` pairs
/// the loop appends as the tool-results user message, and how many of them
/// were refused by the repeat guard rather than run.
pub(super) struct ToolBatch {
    pub(super) results: Vec<(String, String)>,
    pub(super) refused: usize,
}
