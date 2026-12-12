use opentelemetry::trace::Status;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::{job_label, ToolIdentity, ToolProgress};
use model::{Decision, ToolLabel, ToolTarget};

use super::capability_set::GateOutcome;
use super::event_sink::Events;
use super::hook_guard::panic_message;
use super::open_run::OpenRun;
use super::run_state::Advertised;
use super::tool_gate::authorize_tool_call;
use super::tool_recovery::tool_alias;
use super::tool_result::finalize_tool_result;
use super::{Deps, RunEvent, RunnerCore};

/// One tool call as dispatch takes it, once the batch's guards let it
/// through: its id, the tool's name, the arguments it runs with (a gate
/// may rewrite them, and the batch reads what it left), and the caller's
/// decision for it in a resumed run.
pub(super) struct PreparedCall<'c> {
    pub(super) id: &'c str,
    pub(super) name: &'c str,
    pub(super) args: &'c mut serde_json::Value,
    pub(super) decision: Option<&'c Decision>,
}

/// What a person sees of a call of `name` (design spec §9.6): the label
/// its definition declares, a canonical tool's own, else its name made
/// readable (a hallucinated tool). Every frontend shows this.
pub(super) fn tool_label<D: Deps>(
    runner: &RunnerCore<D>,
    name: &str,
    args: &serde_json::Value,
) -> ToolLabel {
    runner
        .tools
        .iter()
        .find(|tool| tool.def.name == name)
        .map_or_else(
            || capabilities_core::tool_label(name, args),
            |tool| tool.def.label(args),
        )
}

/// What a call shows when it starts: its [`tool_label`], and for a
/// `wait` or a `stop` the command of the job it is about, which no
/// argument says (`capabilities_core::job_label`). The board is asked as
/// the call starts, so the row names the job from its first frame; a run
/// with no job on its board shows the static label.
fn start_label<D: Deps>(run: &OpenRun<'_, D>, name: &str, args: &serde_json::Value) -> ToolLabel {
    let label = tool_label(run.runner, name, args);
    let identity = ToolIdentity::parse(name)
        .filter(|identity| matches!(identity, ToolIdentity::Wait | ToolIdentity::Stop));
    let Some(identity) = identity else {
        return label;
    };
    run.job_board()
        .and_then(|board| board.subject())
        .map_or(label, |(_, command)| job_label(identity, &command))
}

/// The verb a call of `name` shows while its arguments stream: the one
/// its tool declares (design spec §9.6), after the same alias resolution
/// dispatch applies. `None` for a name that is not one of the run's own
/// tools, and for an MCP tool, whose label needs its arguments: what is
/// not known is not guessed.
pub(super) fn calling_verb<D: Deps>(runner: &RunnerCore<D>, name: &str) -> Option<String> {
    let name = resolve_tool_name(runner, name);
    let display = runner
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
pub(super) fn resolve_tool_name<'a, D: Deps>(runner: &RunnerCore<D>, name: &'a str) -> &'a str {
    if runner.tools.iter().any(|t| t.def.name == name) {
        return name;
    }
    match tool_alias(name) {
        Some(canon) if runner.tools.iter().any(|t| t.def.name == canon.as_str()) => canon.as_str(),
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
fn handler_deps<D: Deps>(
    run: &OpenRun<'_, D>,
    id: &str,
    decision: Option<&Decision>,
    progress: ToolProgress,
) -> D {
    let Some(adapter) = run.runner.capability_adapter.as_ref() else {
        return run.deps.clone();
    };
    let enriched = run
        .hook_ctx()
        .map_or_else(|| run.deps.clone(), adapter.handler_context);
    (adapter.with_tool_call)(enriched, id, decision, progress)
}

/// Find and run a tool by name. Returns `Ok(result_string)` or `Err(error_string)`.
///
/// The handler runs inside `catch_unwind`: a panic in one tool would
/// otherwise unwind out of the spawned run-loop task, drop the run's
/// event channel, and the agent would read it closed as a *clean* end
/// of turn — no error surfaced (C6). Catching it turns the panic into
/// an ordinary tool-error result the model (and UI) can see.
async fn call_tool<D: Deps>(
    runner: &RunnerCore<D>,
    deps: D,
    name: &str,
    args: &serde_json::Value,
    advertised: &Advertised,
) -> Result<String, String> {
    // Resolve a hallucinated tool name to a real one (a weak model often
    // emits a name from its training priors — `str_replace_editor` instead of
    // `edit`, `grep` instead of `text_search`). Only remaps to a tool that
    // actually exists; exact matches are untouched.
    let name = resolve_tool_name(runner, name);
    for tool in &runner.tools {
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

/// Dispatch one tool call end-to-end and return what became of it: how it
/// ended, with the body that enters history and the hash of the RAW
/// (pre-offload, whitespace-normalized) result used by the result-equality
/// guard, or [`CallOutcome::Deferred`] when a gate deferred the call:
/// nothing ran and no `ToolEnd` is emitted, because the run ends listing
/// the call (with `args` as the gates left them) for the caller to decide.
///
/// `decision` is the caller's answer for this call in a resumed run; it
/// reaches the gates on the context (see [`authorize_tool_call`]).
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) async fn dispatch_tool_call<D: Deps>(
    run: &OpenRun<'_, D>,
    mut call: PreparedCall<'_>,
) -> CallOutcome {
    // The gates, the label and the handler all see the canonical name: a
    // gate keyed on `write` must also catch `create_file`.
    call.name = resolve_tool_name(run.runner, call.name);
    // Show the tool call immediately, so its scrollback line is
    // present while any interactive approval prompt is up.
    run.events
        .send(RunEvent::ToolStart {
            name: call.name.to_string(),
            label: start_label(run, call.name, call.args),
            args: call.args.clone(),
            call_id: call.id.to_string(),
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
    let read_only = run
        .runner
        .tools
        .iter()
        .find(|t| t.def.name.as_str() == call.name)
        .is_some_and(|t| t.read_only);
    let gate = authorize_tool_call(run, &mut call, read_only).await;

    // How the call ends and what it answers, one arm per outcome.
    // Exhaustive on purpose: an outcome that is not `Allowed` must never
    // reach the execute arm (fail-safe, never fail-open). A deferred call
    // leaves here, listed for the caller: it has no end and no result.
    // `kind` is the outcome the call ends as, made of its body and hash once
    // the result is final. `found` is what a guard found in a call the gate
    // refused: the call's journal line carries it. `held` is the guard of
    // lulu's own that refused it, when one did.
    let (kind, result, freshness_basis, found, held) = match gate {
        GateOutcome::Deferred(risks) => return CallOutcome::Deferred(risks),
        GateOutcome::Denied {
            reason,
            risks,
            held,
        } => (
            if matches!(held, Some(crate::Held::GuideFirst(_))) {
                OutcomeKind::GuideHeld
            } else {
                OutcomeKind::Denied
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
            OutcomeKind::Undecodable,
            error_result(why),
            capabilities_core::spill::FreshnessBasis::Historical,
            Vec::new(),
            None,
        ),
        GateOutcome::Allowed => {
            let workspace_dirs = run
                .hook_ctx()
                .map_or_else(Vec::new, |context| context.workspace_dirs.to_vec());
            let freshness_basis =
                crate::tool_offload::capture_tool_basis_in(&workspace_dirs, call.name, call.args)
                    .await;
            let (progress, mut chunks) = ToolProgress::channel();
            let handler_deps = handler_deps(run, call.id, call.decision, progress);
            // What the tool reports while it runs goes out as it comes, in
            // order and before the call's end, after the passes its
            // result gets.
            let mut scrub = super::progress_scrub::ProgressScrub::default();
            let running = call_tool(
                run.runner,
                handler_deps,
                call.name,
                &*call.args,
                &run.state.advertised,
            );
            tokio::pin!(running);
            let outcome = loop {
                tokio::select! {
                    outcome = &mut running => break outcome,
                    Some(chunk) = chunks.recv() => {
                        send_progress(&run.events, call.id, &mut scrub, chunk).await;
                    }
                }
            };
            while let Ok(chunk) = chunks.try_recv() {
                send_progress(&run.events, call.id, &mut scrub, chunk).await;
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
            (OutcomeKind::Ran, result, freshness_basis, Vec::new(), None)
        }
    };

    let (body, hash) = finalize_tool_result(run, &call, result, freshness_basis, found, held).await;
    kind.outcome(body, hash)
}

/// Emit a synthetic tool-result error for a call that never reached
/// dispatch (malformed args, or a repeated/no-op call short-circuited
/// before approval). Mirrors the `ToolStart`/`ToolEnd` event shape
/// [`dispatch_tool_call`] uses so the UI still shows the call and its
/// (error) result, then records the pairing in `tool_results`.
pub(super) async fn emit_synthetic_error<D: Deps>(
    run: &OpenRun<'_, D>,
    tool_results: &mut Vec<(String, String)>,
    id: &str,
    name: &str,
    args: serde_json::Value,
    refusal: CallRefusal,
) {
    let CallRefusal {
        result: err_result,
        held,
    } = refusal;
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
    tool_results.push((id.to_string(), err_result));
}

/// Send what a running call reported, scrubbed; nothing when it says nothing.
async fn send_progress(
    events: &Events,
    call_id: &str,
    scrub: &mut super::progress_scrub::ProgressScrub,
    chunk: capabilities_core::ProgressChunk,
) {
    let text = scrub.push(&chunk.text);
    if text.is_empty() && !chunk.spent {
        return;
    }
    events
        .send(RunEvent::ToolProgress {
            call_id: call_id.to_string(),
            chunk: text,
            spent: chunk.spent,
        })
        .await;
}

/// What became of one dispatched call, which the guards that follow it key
/// on. A settled call carries the body that enters history; every kind but
/// `Undecodable` also carries the hash of its raw result, for the
/// result-equality guard.
pub(super) enum CallOutcome {
    /// The tool ran (and may have failed).
    Ran { body: String, hash: u64 },
    /// A gate refused the call, so the tool did not run. A call another call
    /// can follow and forgive: what the gate wanted may have happened since.
    Denied { body: String, hash: u64 },
    /// The guide guard held the call until the model reads the guide files
    /// that cover it ([`crate::Held::GuideFirst`]). A denial that waits for the
    /// model to read, like any other, but one the retry guard does not take for
    /// a failed edit and the repeat guard does not count: the model was told
    /// what to read first, not that its call was wrong.
    GuideHeld { body: String, hash: u64 },
    /// The call's arguments do not decode into the tool's argument type, so
    /// it could not run, and no gate refused it. It is neither a call that
    /// ran (it forgives no denial and is no result to guard) nor a denial (it
    /// leaves a denial's mark alone); the model's next call faces the same
    /// gates it faced before.
    Undecodable { body: String },
    /// A gate deferred the call; it did not run. Carries what made the gate
    /// ask, for the deferred list.
    Deferred(Vec<model::RiskFinding>),
}

/// Which [`CallOutcome`] a call that has a result ends as, before its body
/// and the hash of its raw result are final.
#[derive(Clone, Copy)]
enum OutcomeKind {
    Ran,
    Denied,
    GuideHeld,
    Undecodable,
}

impl OutcomeKind {
    /// The outcome of this kind, of the call's final body and hash.
    fn outcome(self, body: String, hash: u64) -> CallOutcome {
        match self {
            Self::Ran => CallOutcome::Ran { body, hash },
            Self::Denied => CallOutcome::Denied { body, hash },
            Self::GuideHeld => CallOutcome::GuideHeld { body, hash },
            Self::Undecodable => CallOutcome::Undecodable { body },
        }
    }
}

/// What a call that never reached dispatch ends with: the result the model
/// reads and, when one of the run's own guards refused the call, which: the
/// frontends show that, not the failure the model reads.
pub(super) struct CallRefusal {
    pub(super) result: String,
    pub(super) held: Option<crate::Held>,
}

impl CallRefusal {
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
