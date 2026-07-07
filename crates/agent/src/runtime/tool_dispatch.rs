use opentelemetry::trace::Status;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::{history, ToolGate};
use model::Usage;

use super::lifecycle::{append_history_event, catch_hook, panic_message};
use super::tool_recovery::tool_alias;
use super::{Agent, AgentEvent};

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Find and run a tool by name. Returns `Ok(result_string)` or `Err(error_string)`.
    ///
    /// The handler runs inside `catch_unwind`: a panic in one tool would
    /// otherwise unwind out of the spawned run-loop task, drop the event
    /// `tx`, and the engine would read the closed channel as a *clean* end
    /// of turn — no error surfaced (C6). Catching it turns the panic into
    /// an ordinary tool-error result the model (and UI) can see.
    /// Map a (possibly hallucinated) tool name to a real one. An exact match is
    /// returned unchanged; otherwise a curated alias (e.g. `str_replace_editor`
    /// → `edit`) is used ONLY if that target tool actually exists. Unknown names
    /// pass through so the unknown-tool error still fires.
    fn resolve_tool_name<'a>(&self, name: &'a str) -> &'a str {
        if self.tools.iter().any(|t| t.def.name == name) {
            return name;
        }
        match tool_alias(name) {
            Some(canon) if self.tools.iter().any(|t| t.def.name == canon) => canon,
            _ => name,
        }
    }

    async fn call_tool(
        &self,
        deps: &D,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<String, String> {
        use futures::FutureExt;
        // Resolve a hallucinated tool name to a real one (a weak model often
        // emits a name from its training priors — `str_replace_editor` instead of
        // `edit`, `grep` instead of `text_search`). Only remaps to a tool that
        // actually exists; exact matches are untouched.
        let name = self.resolve_tool_name(name);
        for tool in &self.tools {
            if tool.def.name == name {
                let fut = (tool.handler)(deps.clone(), args.clone());
                return match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
                    Ok(result) => result,
                    Err(payload) => Err(format!(
                        "tool '{name}' panicked: {}",
                        panic_message(&*payload)
                    )),
                };
            }
        }
        // List the real tool names so a weak model that hallucinated a tool can
        // correct itself instead of getting a bare, unactionable error.
        let available = self
            .tools
            .iter()
            .map(|t| t.def.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Err(format!(
            "unknown tool: {name}. Available tools: {available}. \
             Call one of these exactly, or stop and answer if you already have enough."
        ))
    }

    /// Dispatch one tool call end-to-end and return the body that enters
    /// history paired with the hash of the RAW (pre-offload,
    /// whitespace-normalized) result used by the result-equality guard.
    ///
    /// Steps, in order: phased capability gates (pure gates first and may
    /// rewrite `args`; then interactive approval; then egress checks only after
    /// read-only or approved writable calls; any Deny wins, else any Allow
    /// authorizes, else a read-only tool runs and a writable one is denied —
    /// fail-safe), panic-isolated execution, `after_tool` transforms, UI emit
    /// (`ToolStart` fires first so its scrollback line is up during any
    /// interactive approval), and oversized-result offload. Telemetry is
    /// recorded on whatever `tool.call` span the caller instruments this
    /// call with (see the `tool_span` at the call site).
    #[allow(
        clippy::too_many_arguments,
        reason = "per-call run-loop state threaded explicitly; run_loop is the sole caller"
    )]
    pub(super) async fn dispatch_tool_call(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        id: &str,
        name: &str,
        args: &mut serde_json::Value,
        tx: &mpsc::Sender<AgentEvent<O>>,
        run_id: &str,
    ) -> (String, u64) {
        // Show the tool call immediately, so its scrollback line is
        // present while any interactive approval prompt is up.
        let _ = tx
            .send(AgentEvent::ToolStart {
                name: name.to_string(),
                args: args.clone(),
                call_id: id.to_string(),
            })
            .await;

        // Capability gate: every capability adjudicates the call in explicit
        // phases. Pure gates run before any prompt/network side effect and may
        // rewrite `args`; interactive gates run only after pure gates pass;
        // egress gates run only once the call is otherwise allowed (read-only
        // or approved writable). Verdicts combine as: any Deny wins (first);
        // else any explicit Allow authorizes; else (all abstain) read-only
        // tools run and writable tools are denied for lack of an authorizing
        // gate — fail-safe, never fail-open. The owning permission capability
        // (a mandatory `Slot("approval")`) is the authority; the all-abstain
        // branch only bites if it is somehow absent.
        let read_only = self
            .tools
            .iter()
            .find(|t| t.def.name.as_str() == name)
            .is_some_and(|t| t.read_only);
        let mut gate_ran = false;
        let mut verdict: Option<bool> = None; // Some(true)=allow, Some(false)=deny
        let mut deny_reason = String::new();
        if let Some(ctx) = self.hook_ctx(deps, iteration_n, total_usage, run_id) {
            gate_ran = true;
            for cap in self.capabilities.iter() {
                let gate = catch_hook(
                    cap.before_tool(&ctx, name, read_only, args),
                    cap.name(),
                    "before_tool",
                )
                .await
                .unwrap_or(ToolGate::Proceed);
                match gate {
                    ToolGate::Deny(reason) => {
                        verdict = Some(false);
                        deny_reason = reason;
                        break;
                    }
                    ToolGate::Allow => verdict = Some(true),
                    ToolGate::Proceed => {}
                }
            }
            if verdict != Some(false) {
                for cap in self.capabilities.iter() {
                    // A panicking gate abstains (Proceed): it grants no
                    // authorization, so a writable tool falls to the
                    // fail-safe backstop below (deny) rather than running.
                    let gate = catch_hook(
                        cap.before_tool_interactive(&ctx, name, read_only, args),
                        cap.name(),
                        "before_tool_interactive",
                    )
                    .await
                    .unwrap_or(ToolGate::Proceed);
                    match gate {
                        ToolGate::Deny(reason) => {
                            verdict = Some(false);
                            deny_reason = reason;
                            break;
                        }
                        ToolGate::Allow => verdict = Some(true),
                        ToolGate::Proceed => {}
                    }
                }
            }
            if verdict != Some(false) && (read_only || verdict == Some(true)) {
                for cap in self.capabilities.iter() {
                    let gate = catch_hook(
                        cap.before_tool_egress(&ctx, name, read_only, args),
                        cap.name(),
                        "before_tool_egress",
                    )
                    .await
                    .unwrap_or(ToolGate::Proceed);
                    match gate {
                        ToolGate::Deny(reason) => {
                            verdict = Some(false);
                            deny_reason = reason;
                            break;
                        }
                        ToolGate::Allow => verdict = Some(true),
                        ToolGate::Proceed => {}
                    }
                }
            }
        }
        let denial: Option<String> = match verdict {
            Some(false) => {
                tracing::Span::current().record("approval.decision", "deny");
                Some(deny_reason)
            }
            Some(true) => {
                tracing::Span::current().record("approval.decision", "allow");
                None
            }
            None if read_only => {
                tracing::Span::current().record("approval.decision", "allow");
                None
            }
            // All capabilities abstained.
            None if !gate_ran => {
                tracing::Span::current().record("approval.decision", "deny");
                Some(
                    "no capability context available to authorize this writable tool \
                     (fail-safe deny)"
                        .to_string(),
                )
            }
            None => {
                tracing::Span::current().record("approval.decision", "deny");
                Some("no approval gate authorized this writable tool (fail-safe deny)".to_string())
            }
        };

        let mut result = if let Some(reason) = denial {
            error_result(format!("denied: {reason}"))
        } else {
            match self.call_tool(deps, name, &*args).await {
                Ok(r) => r,
                Err(e) => {
                    // A tool that failed — mark the span errored
                    // so the trace shows it, then feed the error
                    // back to the model as JSON so it can adapt.
                    tracing::Span::current().set_status(Status::error(e.clone()));
                    error_result(e)
                }
            }
        };

        // Capability after_tool: transform/observe the result before
        // it is shown, recorded, offloaded, or enters history.
        if let Some(ctx) = self.hook_ctx(deps, iteration_n, total_usage, run_id) {
            for cap in self.capabilities.iter() {
                catch_hook(
                    cap.after_tool(&ctx, name, &*args, &mut result),
                    cap.name(),
                    "after_tool",
                )
                .await;
            }
            let event = history::tool_event_from_result(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                name,
                args,
                &result,
            );
            append_history_event(event).await;
        }

        tracing::Span::current().record("tool.result_size_bytes", result.len());
        tracing::Span::current().record("tool.result", result.as_str());

        // The UI sees the envelope's display fields — `code`,
        // `summary`, `error` — plus `data`, which the CLI's rich
        // renderers (the diff frame for `edit`/`write`) read. The
        // raw `result` still goes to the model's next turn and the
        // telemetry span above. Building this clean object beats
        // truncating the *raw* JSON (the previous approach), which
        // often sliced mid-string and left the UI with un-parseable
        // JSON — the "raw JSON in scrollback" symptom.
        let ui_result = display_envelope(&result);

        let _ = tx
            .send(AgentEvent::ToolEnd {
                call_id: id.to_string(),
                result: ui_result,
            })
            .await;

        // Offload oversized tool results to disk before
        // they enter the message history. Within-turn
        // relief — keeps each subsequent iteration's
        // prompt bounded even when this turn does many
        // tool calls. The model can re-read the spill
        // file via the `read` tool if it needs the
        // omitted middle. Full result has already been
        // recorded in the tool span above (telemetry sees
        // the un-truncated bytes).
        // `read` is exempt: it already self-bounds (1 MB guard,
        // head/tail for long files, a char cap) and offloading it
        // would spill a file we just read into another cache file
        // for the model to re-read — the loop that made recovering
        // an offloaded result impossible (read spill → re-offload).
        // Hash the RAW result (pre-offload) for the result-equality
        // guard. Offload below rewrites a large result into a
        // spill-pointer that embeds this call's id, so hashing the
        // post-offload string would make two identical underlying
        // results (offloaded under different ids) look different.
        // Normalize whitespace so cosmetic reflow doesn't dodge the
        // guard.
        let result_hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            result
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .hash(&mut h);
            h.finish()
        };

        let body = if name == "read" {
            result
        } else {
            // Use the same window the budget shedder uses — the
            // model's `context_window_tokens()` (which already folds
            // in the per-model `context_window` config) — so
            // offloading and shedding agree on one window source.
            let window = capabilities_core::budget::effective_window(self.model.as_ref());
            let threshold = crate::tool_offload::offload_budget(window);
            crate::tool_offload::offload_if_large(
                id,
                name,
                result,
                threshold,
                self.session_id(deps),
                run_id,
            )
            .await
        };
        (body, result_hash)
    }

    /// Emit a synthetic tool-result error for a call that never reached
    /// dispatch (malformed args, or a repeated/no-op call short-circuited
    /// before approval). Mirrors the `ToolStart`/`ToolEnd` event shape
    /// [`dispatch_tool_call`] uses so the UI still shows the call and its
    /// (error) result, then records the pairing in `tool_results`.
    pub(super) async fn emit_synthetic_error(
        &self,
        tx: &mpsc::Sender<AgentEvent<O>>,
        tool_results: &mut Vec<(String, String)>,
        id: &str,
        name: &str,
        args: serde_json::Value,
        err_result: String,
    ) {
        let _ = tx
            .send(AgentEvent::ToolStart {
                name: name.to_string(),
                args,
                call_id: id.to_string(),
            })
            .await;
        let _ = tx
            .send(AgentEvent::ToolEnd {
                call_id: id.to_string(),
                result: err_result.clone(),
            })
            .await;
        tool_results.push((id.to_string(), err_result));
    }
}

/// Serialize an error message as the `{"error": "<msg>"}` JSON envelope the
/// model receives in place of a tool result, so a failure/refusal feeds back
/// as structured data it can adapt to.
pub(super) fn error_result(msg: impl Into<String>) -> String {
    serde_json::json!({ "error": msg.into() }).to_string()
}

/// Reduce a tool-result envelope to the fields the UI renders — `code`,
/// `summary`, `error`, plus `data` (the CLI's rich renderers, e.g. the diff
/// frame for `edit`/`write`, read the structured payload) — and re-serialize
/// as JSON.
///
/// Tool handlers return a JSON envelope of the shape
/// `{"code": ..., "summary": ..., "data": {…}, "error": "…"?}`. Re-building a
/// clean object — rather than truncating the *raw* JSON (the previous
/// approach, which often sliced mid-string into un-parseable JSON) — keeps the
/// `AgentEvent::ToolEnd` payload always parseable on the UI side. Falls back to
/// the raw string (lossy truncated) when the envelope isn't well-formed JSON —
/// e.g. an external tool that returns plain text.
pub(super) fn display_envelope(result: &str) -> String {
    use serde_json::{json, Value};
    let Ok(v) = serde_json::from_str::<Value>(result) else {
        return result.chars().take(500).collect();
    };
    let mut out = serde_json::Map::new();
    if let Some(code) = v.get("code").cloned() {
        out.insert("code".into(), code);
    }
    if let Some(summary) = v.get("summary").cloned() {
        out.insert("summary".into(), summary);
    }
    if let Some(error) = v.get("error").cloned() {
        out.insert("error".into(), error);
    }
    // Pass through `data` too — the CLI's rich renderers (currently the
    // diff frame for `edit`/`write`) need the structured payload, not
    // just the summary line. Other tools' summary rendering only reads
    // `summary`/`error`, so they're unaffected. The `data` payload can
    // be large (a few hundred KiB for big edits) but the event channel
    // handles that fine — the previous "ChannelEvents shouldn't carry
    // that much weight" guard was over-cautious and broke any UI
    // feature that needed to look beyond the summary line.
    if let Some(data) = v.get("data").cloned() {
        out.insert("data".into(), data);
    }
    if out.is_empty() {
        // Envelope didn't carry any of our display fields — pass the
        // original through (still truncated, like before) so the UI
        // can fall back to its raw-text path.
        return result.chars().take(500).collect();
    }
    serde_json::to_string(&Value::Object(out)).unwrap_or_else(|_| json!({}).to_string())
}
