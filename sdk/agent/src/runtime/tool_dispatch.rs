use opentelemetry::trace::Status;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use tokio::sync::mpsc;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::{job_label, ToolIdentity, ToolProgress};
use model::{Decision, ToolLabel, ToolTarget, Usage};

use super::capability_set::{panic_message, GateOutcome};
use super::run_state::Advertised;
use super::tool_recovery::tool_alias;
use super::{RunEvent, Runner};

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Find and run a tool by name. Returns `Ok(result_string)` or `Err(error_string)`.
    ///
    /// The handler runs inside `catch_unwind`: a panic in one tool would
    /// otherwise unwind out of the spawned run-loop task, drop the event
    /// `tx`, and the agent would read the closed channel as a *clean* end
    /// of turn — no error surfaced (C6). Catching it turns the panic into
    /// an ordinary tool-error result the model (and UI) can see.
    /// What a person sees of a call of `name` (design spec §9.6): the label
    /// its definition declares, a canonical tool's own, else its name made
    /// readable (a hallucinated tool). Every frontend shows this.
    pub(crate) fn tool_label(&self, name: &str, args: &serde_json::Value) -> ToolLabel {
        self.tools
            .iter()
            .find(|tool| tool.def.name == name)
            .map_or_else(
                || capabilities_core::tool_label(name, args),
                |tool| tool.def.label(args),
            )
    }

    /// What a call shows when it starts: its [`Self::tool_label`], and for a
    /// `wait` or a `stop` the command of the job it is about, which no
    /// argument says (`capabilities_core::job_label`). The board is asked as
    /// the call starts, so the row names the job from its first frame; a run
    /// with no job on its board shows the static label.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn start_label(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        name: &str,
        args: &serde_json::Value,
    ) -> ToolLabel {
        let label = self.tool_label(name, args);
        let identity = ToolIdentity::parse(name)
            .filter(|identity| matches!(identity, ToolIdentity::Wait | ToolIdentity::Stop));
        let Some(identity) = identity else {
            return label;
        };
        self.job_board(deps, iteration_n, total_usage, run_id)
            .and_then(|board| board.subject())
            .map_or(label, |(_, command)| job_label(identity, &command))
    }

    /// The verb a call of `name` shows while its arguments stream: the one
    /// its tool declares (design spec §9.6), after the same alias resolution
    /// dispatch applies. `None` for a name that is not one of the run's own
    /// tools, and for an MCP tool, whose label needs its arguments: what is
    /// not known is not guessed.
    pub(super) fn calling_verb(&self, name: &str) -> Option<String> {
        let name = self.resolve_tool_name(name);
        let display = self
            .tools
            .iter()
            .find(|tool| tool.def.name == name)?
            .def
            .display
            .as_ref()?;
        match display.target {
            ToolTarget::Remote(_) | ToolTarget::RemoteCall => None,
            _ => Some(display.verb.to_string()),
        }
    }

    /// Map a (possibly hallucinated) tool name to a real one. An exact match is
    /// returned unchanged; otherwise a curated alias (e.g. `str_replace_editor`
    /// → `edit`) is used ONLY if that target tool actually exists. Unknown names
    /// pass through so the unknown-tool error still fires.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn resolve_tool_name<'a>(&self, name: &'a str) -> &'a str {
        if self.tools.iter().any(|t| t.def.name == name) {
            return name;
        }
        match tool_alias(name) {
            Some(canon) if self.tools.iter().any(|t| t.def.name == canon.as_str()) => {
                canon.as_str()
            }
            _ => name,
        }
    }

    /// The dependencies a tool HANDLER runs with. Built from the same
    /// run-enriched context the lifecycle hooks get — run id, step, usage, the
    /// live model handle, the context window — and then named with this call's
    /// id and the caller's decision for it, so a handler that makes its own
    /// model call (`describe_image`) or runs its own approval (`use_skill`'s
    /// trust prompt) sees exactly what a gate would. Handing the handler the
    /// caller's bare `deps` instead is the
    /// bug this replaces: `describe_image` reached production with a context
    /// whose `model` was `None` and reported "no live model" on every call,
    /// while its unit tests — which set the field by hand — passed.
    ///
    /// Only a capability-enabled `CapabilityContext` agent installs the typed
    /// adapter; without one the handler gets a plain clone, as before.
    #[expect(
        clippy::too_many_arguments,
        reason = "per-call run-loop state threaded explicitly; dispatch_tool_call is the sole caller"
    )]
    fn handler_deps(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        run_id: &str,
        id: &str,
        decision: Option<&Decision>,
        progress: ToolProgress,
    ) -> D {
        let Some(adapter) = self.capability_adapter.as_ref() else {
            return deps.clone();
        };
        let enriched = self
            .hook_ctx(deps, iteration_n, total_usage, run_id)
            .map_or_else(|| deps.clone(), adapter.handler_context);
        (adapter.with_tool_call)(enriched, id, decision, progress)
    }

    async fn call_tool(
        &self,
        deps: D,
        name: &str,
        args: &serde_json::Value,
        advertised: &Advertised,
    ) -> Result<String, String> {
        // Resolve a hallucinated tool name to a real one (a weak model often
        // emits a name from its training priors — `str_replace_editor` instead of
        // `edit`, `grep` instead of `text_search`). Only remaps to a tool that
        // actually exists; exact matches are untouched.
        let name = self.resolve_tool_name(name);
        for tool in &self.tools {
            if tool.def.name == name {
                let fut = (tool.handler)(deps, args.clone());
                return match crate::panics::catch_async(fut).await {
                    Ok(result) => result,
                    Err(payload) => Err(format!(
                        "tool '{name}' panicked: {}",
                        panic_message(&*payload)
                    )),
                };
            }
        }
        // List the tools the model can call now, so a weak model that
        // hallucinated a tool can correct itself instead of getting a bare,
        // unactionable error. The list is what the request it is answering
        // advertised, not every registered tool: it is told to call only
        // what it can see.
        Err(advertised.unknown_tool(name))
    }

    /// Dispatch one tool call end-to-end and return the body that enters
    /// history paired with the hash of the RAW (pre-offload,
    /// whitespace-normalized) result used by the result-equality guard, or
    /// [`Dispatch::Deferred`] when a gate deferred the call: nothing ran and
    /// no `ToolEnd` is emitted, because the run ends listing the call (with
    /// `args` as the gates left them) for the caller to decide.
    ///
    /// `decision` is the caller's answer for this call in a resumed run; it
    /// reaches the gates on the context (see [`Self::authorize_tool_call`]).
    ///
    /// Steps, in order: phased capability gates (pure gates first and may
    /// rewrite `args`; then interactive approval; then egress checks only after
    /// read-only or approved writable calls; the first Deny or Defer wins,
    /// else any Allow authorizes, else a read-only tool runs and a writable one is denied —
    /// fail-safe), panic-isolated execution, `after_tool` transforms, UI emit
    /// (`ToolStart` fires first so its scrollback line is up during any
    /// interactive approval), and oversized-result offload. Telemetry is
    /// recorded on whatever `tool.call` span the caller instruments this
    /// call with (see the `tool_span` at the call site).
    #[expect(
        clippy::too_many_arguments,
        reason = "per-call run-loop state threaded explicitly; run_loop is the sole caller"
    )]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) async fn dispatch_tool_call(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        id: &str,
        name: &str,
        args: &mut serde_json::Value,
        tx: &mpsc::Sender<RunEvent<O>>,
        advertised: &Advertised,
        run_id: &str,
        decision: Option<&Decision>,
    ) -> Dispatch {
        // The gates, the label and the handler all see the canonical name: a
        // gate keyed on `write` must also catch `create_file`.
        let name = self.resolve_tool_name(name);
        // Show the tool call immediately, so its scrollback line is
        // present while any interactive approval prompt is up.
        let _ = tx
            .send(RunEvent::ToolStart {
                name: name.to_string(),
                label: self.start_label(deps, iteration_n, total_usage, run_id, name, args),
                args: args.clone(),
                call_id: id.to_string(),
            })
            .await;

        // Capability gate: every capability adjudicates the call in explicit
        // phases. Pure gates run before any prompt/network side effect and may
        // rewrite `args`; interactive gates run only after pure gates pass;
        // egress gates run only once the call is otherwise allowed (read-only
        // or approved writable). Verdicts combine as: the first Deny or Defer
        // wins; else any explicit Allow authorizes; else (all abstain) read-only
        // tools run and writable tools are denied for lack of an authorizing
        // gate — fail-safe, never fail-open. The owning permission capability
        // (a mandatory `Slot("approval")`) is the authority; the all-abstain
        // branch only bites if it is somehow absent.
        let read_only = self
            .tools
            .iter()
            .find(|t| t.def.name.as_str() == name)
            .is_some_and(|t| t.read_only);
        let gate = self
            .authorize_tool_call(
                deps,
                iteration_n,
                total_usage,
                id,
                name,
                read_only,
                args,
                run_id,
                decision,
                tx,
            )
            .await;

        // How the call ends and what it answers, one arm per outcome.
        // Exhaustive on purpose: an outcome that is not `Allowed` must never
        // reach the execute arm (fail-safe, never fail-open). A deferred call
        // leaves here, listed for the caller: it has no end and no result.
        // `found` is what a guard found in a call the gate refused: the
        // call's journal line carries it. `held` is the guard of lulu's own
        // that refused it, when one did.
        let (end, result, freshness_basis, found, held) = match gate {
            GateOutcome::Deferred(risks) => return Dispatch::Deferred(risks),
            GateOutcome::Denied(reason, risks, held) => (
                if matches!(held, Some(crate::Held::GuideFirst(_))) {
                    CallEnd::GuideHeld
                } else {
                    CallEnd::Denied
                },
                error_result(format!("denied: {reason}")),
                capabilities_core::spill::FreshnessBasis::Historical,
                risks,
                held,
            ),
            // The call cannot run and nobody was asked: the tool's own
            // decode error, as the model got it when the handler decoded
            // after the approval.
            GateOutcome::Undecodable(why) => (
                CallEnd::Undecodable,
                error_result(why),
                capabilities_core::spill::FreshnessBasis::Historical,
                Vec::new(),
                None,
            ),
            GateOutcome::Allowed => {
                let workspace_dirs = self
                    .hook_ctx(deps, iteration_n, total_usage, run_id)
                    .map_or_else(Vec::new, |context| context.workspace_dirs.to_vec());
                let freshness_basis =
                    crate::tool_offload::capture_tool_basis_in(&workspace_dirs, name, args).await;
                let (progress, mut chunks) = ToolProgress::channel();
                let handler_deps = self.handler_deps(
                    deps,
                    iteration_n,
                    total_usage,
                    run_id,
                    id,
                    decision,
                    progress,
                );
                // What the tool reports while it runs goes out as it comes, in
                // order and before the call's end, after the passes its
                // result gets.
                let mut scrub = super::progress_scrub::ProgressScrub::default();
                let call = self.call_tool(handler_deps, name, &*args, advertised);
                tokio::pin!(call);
                let outcome = loop {
                    tokio::select! {
                        outcome = &mut call => break outcome,
                        Some(chunk) = chunks.recv() => {
                            send_progress(tx, id, &mut scrub, chunk).await;
                        }
                    }
                };
                while let Ok(chunk) = chunks.try_recv() {
                    send_progress(tx, id, &mut scrub, chunk).await;
                }
                let result = match outcome {
                    Ok(r) => r,
                    Err(e) => {
                        // A tool that failed — mark the span errored
                        // so the trace shows it, then feed the error
                        // back to the model as JSON so it can adapt.
                        tracing::Span::current().set_status(Status::error(e.clone()));
                        error_result(e)
                    }
                };
                (CallEnd::Ran, result, freshness_basis, Vec::new(), None)
            }
        };

        let (body, hash) = self
            .finalize_tool_result(
                deps,
                iteration_n,
                total_usage,
                id,
                name,
                args,
                result,
                tx,
                run_id,
                freshness_basis,
                found,
                held,
            )
            .await;
        Dispatch::Settled { body, hash, end }
    }

    /// Emit a synthetic tool-result error for a call that never reached
    /// dispatch (malformed args, or a repeated/no-op call short-circuited
    /// before approval). Mirrors the `ToolStart`/`ToolEnd` event shape
    /// [`dispatch_tool_call`] uses so the UI still shows the call and its
    /// (error) result, then records the pairing in `tool_results`.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    pub(super) async fn emit_synthetic_error(
        &self,
        tx: &mpsc::Sender<RunEvent<O>>,
        tool_results: &mut Vec<(String, String)>,
        id: &str,
        name: &str,
        args: serde_json::Value,
        refusal: Refusal,
    ) {
        let Refusal {
            result: err_result,
            held,
        } = refusal;
        let _ = tx
            .send(RunEvent::ToolStart {
                name: name.to_string(),
                label: self.tool_label(name, &args),
                args,
                call_id: id.to_string(),
            })
            .await;
        let _ = tx
            .send(RunEvent::ToolEnd {
                call_id: id.to_string(),
                result: err_result.clone(),
                held,
            })
            .await;
        tool_results.push((id.to_string(), err_result));
    }
}

/// Send what a running call reported, scrubbed; nothing when it says nothing.
async fn send_progress<O>(
    tx: &mpsc::Sender<RunEvent<O>>,
    call_id: &str,
    scrub: &mut super::progress_scrub::ProgressScrub,
    chunk: capabilities_core::ProgressChunk,
) {
    let text = scrub.push(&chunk.text);
    if text.is_empty() && !chunk.spent {
        return;
    }
    let _ = tx
        .send(RunEvent::ToolProgress {
            call_id: call_id.to_string(),
            chunk: text,
            spent: chunk.spent,
        })
        .await;
}

/// How a settled call ended, which the guards that follow it key on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CallEnd {
    /// The tool ran (and may have failed).
    Ran,
    /// A gate refused the call, so the tool did not run. A call another call
    /// can follow and forgive: what the gate wanted may have happened since.
    Denied,
    /// The guide guard held the call until the model reads the guide files
    /// that cover it ([`crate::Held::GuideFirst`]). A denial that waits for the
    /// model to read, like any other, but one the retry guard does not take for
    /// a failed edit and the repeat guard does not count: the model was told
    /// what to read first, not that its call was wrong.
    GuideHeld,
    /// The call's arguments do not decode into the tool's argument type, so
    /// it could not run, and no gate refused it. It is neither a call that
    /// ran (it forgives no denial and is no result to guard) nor a denial (it
    /// leaves a denial's mark alone); the model's next call faces the same
    /// gates it faced before.
    Undecodable,
}

/// How one dispatched tool call ended.
pub(super) enum Dispatch {
    /// The call settled (ran, failed, or was denied): the body that enters
    /// history and the hash of the raw result for the result-equality guard.
    Settled {
        body: String,
        hash: u64,
        /// How the call ended: it ran, a gate refused it, or it could not
        /// run at all.
        end: CallEnd,
    },
    /// A gate deferred the call; it did not run. Carries what made the gate
    /// ask, for the deferred list.
    Deferred(Vec<model::RiskFinding>),
}

/// What a call that never reached dispatch ends with: the result the model
/// reads and, when one of the run's own guards refused the call, which: the
/// frontends show that, not the failure the model reads.
pub(super) struct Refusal {
    pub(super) result: String,
    pub(super) held: Option<crate::Held>,
}

impl Refusal {
    /// A call that failed before it ran (its arguments could not be read, a
    /// deferred call's denial): the model's failure, not a guard's.
    pub(super) const fn failure(result: String) -> Self {
        Self { result, held: None }
    }

    /// A call a guard of the run held back.
    pub(super) const fn held(result: String, held: crate::Held) -> Self {
        Self {
            result,
            held: Some(held),
        }
    }
}

/// The result the model receives in place of one when a call did not run or
/// failed outside its tool: the envelope every tool answers with
/// ([`capabilities_core::error_envelope`]), so a refusal reads as a failure
/// it can adapt to.
pub(super) fn error_result(msg: impl Into<String>) -> String {
    capabilities_core::error_envelope(&msg.into())
}
