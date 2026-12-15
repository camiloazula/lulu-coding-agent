//! Compaction inside a turn: when a request would be
//! refused "context full" and the conversation saved before the turn is the
//! larger part of it, the session's history maintainer compacts that saved
//! conversation (it is committed; the turn in progress lives in the run and
//! is saved after it, as for any turn), and the run carries the compacted
//! one from then on. At most once a turn.
//!
//! The request is built a second time after the pass, so `before_request`
//! hooks run twice for that iteration. Each pass edits a freshly built
//! request, so the request sent carries one pass's edits; what a hook
//! records outside the request it records twice (tool search's catalog is
//! overwritten, so it ends the same).
//!
//! Esc during the summary cancels the turn, as it does any request: the
//! store holds either conversation whole (the maintainer saves atomically),
//! and the cancelled turn is recorded onto whichever it holds.

use std::ops::ControlFlow;
use std::sync::Arc;

use capabilities_core::{
    CapabilityContext, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger,
};
use model::Model;

use crate::run::close::LoopStep;
use crate::run::open::open_run::OpenRun;
use crate::run::reply::Reply;
use crate::run::run_state::InTurnPass;
use crate::run::turn_history::{without_runs, TurnHistory};
use crate::run::{AgentError, Deps, RunEvent};

/// Whether `ctx` can compact the saved conversation: a session with a
/// memory store and a history maintainer.
pub(super) fn available(ctx: &CapabilityContext) -> bool {
    !ctx.session.id.is_empty()
        && ctx.session.memory.is_some()
        && ctx.session.history_maintainer.is_some()
}

/// A compaction of the saved conversation, ready to run: the maintainer,
/// its pass, and the runs the turn's view leaves out.
pub(super) struct Pass {
    maintainer: Arc<dyn capabilities_core::HistoryMaintainer>,
    memory: Arc<dyn capabilities_core::SessionMemory>,
    context: HistoryMaintenanceContext,
    left_out: Vec<Arc<str>>,
}

/// The compaction of the conversation saved under `ctx`'s session, when it
/// can run: `None` without a maintainer or memory, or when the run carries
/// neither the saved conversation nor the view of it a resumed or retried
/// turn does, so there is nothing to swap safely.
pub(super) async fn prepare(
    ctx: &CapabilityContext,
    model: Arc<dyn Model>,
    history: &TurnHistory,
) -> Option<Pass> {
    let memory = ctx.session.memory.clone()?;
    let maintainer = ctx.session.history_maintainer.clone()?;
    let saved = memory.load_transcript(&ctx.session.id).await.ok()?;
    let Some(left_out) = history.left_out_of(&saved) else {
        tracing::debug!("the turn carries its own conversation; no in-turn compaction");
        return None;
    };
    let cwd = ctx
        .session
        .workspace_dirs
        .first()
        .map_or_else(|| ".".to_string(), |dir| dir.to_string_lossy().to_string());
    let context = HistoryMaintenanceContext {
        trigger: HistoryMaintenanceTrigger::InTurn,
        session_id: Arc::clone(&ctx.session.id),
        memory: Arc::clone(&memory),
        model_label: Arc::clone(&ctx.session.transcript_label),
        cwd: Arc::from(cwd),
        model,
        limits: ctx.model.limits,
        engine_profile: ctx.model.engine_profile,
        // The in-turn trigger has no threshold to measure against.
        used_tokens: 0,
    };
    Some(Pass {
        maintainer,
        memory,
        context,
        left_out,
    })
}

impl Pass {
    /// Compact the saved conversation and carry it in `history` instead.
    /// `Some((before, after, summary))`, the messages before and after and
    /// the model call that wrote the summary, when the maintainer rewrote it; `None` when it could not or would not. A view
    /// stays a view: the runs it left out are left out of the compacted
    /// conversation too.
    pub(super) async fn run(
        self,
        history: &mut TurnHistory,
    ) -> Option<(usize, usize, Option<capabilities_core::SummaryCall>)> {
        let Self {
            maintainer,
            memory,
            context,
            left_out,
        } = self;
        let (before, after, summary) = match maintainer.maintain(&context).await {
            HistoryMaintenanceOutcome::Replaced {
                before,
                after,
                summary,
            } => (before, after, summary),
            // A broken compactor must not read as a plain "context full".
            HistoryMaintenanceOutcome::Failed(reason) => {
                tracing::warn!(session.id = %context.session_id, %reason, "in-turn compaction failed");
                return None;
            }
            HistoryMaintenanceOutcome::Unchanged | HistoryMaintenanceOutcome::Unavailable => {
                return None
            }
        };
        let compacted = memory.load_transcript(&context.session_id).await.ok()?;
        history.replace_carried(without_runs(&compacted, &left_out));
        Some((before, after, summary))
    }
}

/// Compact the saved conversation inside the turn, once a turn (see the
/// module's head): the notice, the pass, and its result. `true` when
/// the conversation was compacted. Spends the turn's one pass
/// whether or not it helped.
pub(in crate::run) async fn compact_in_turn<D: Deps>(run: &mut OpenRun<'_, D>) -> bool {
    run.state.in_turn_pass = InTurnPass::Spent;
    let ctx = run.hook_ctx();
    let pass = match ctx {
        Some(ctx) => prepare(&ctx, run.runner.model.clone(), &run.history).await,
        None => None,
    };
    let Some(pass) = pass else {
        return false;
    };
    // The summary takes a model call: say so before it.
    run.events.send(RunEvent::Compacting).await;
    run.state.in_turn_pass = InTurnPass::Failed;
    let Some((before, after, summary)) = pass.run(&mut run.history).await else {
        return false;
    };
    run.state.in_turn_pass = InTurnPass::Compacted;
    run.events
        .send(RunEvent::Compacted {
            before,
            after,
            summary,
        })
        .await;
    true
}

/// The server refused the request for its length: shed the stale tool
/// results and go again, or compact the saved conversation once and go
/// again. Past that the reply goes on, and its error ends the run.
pub(in crate::run) async fn recover_overflow<D: Deps>(
    run: &mut OpenRun<'_, D>,
    reply: Reply,
) -> ControlFlow<LoopStep, Reply> {
    // Reactive overflow recovery: the server rejected the request for
    // length (our window estimate was too high, or proactive shedding
    // didn't fire). Shed every stale tool-result body and retry this
    // iteration. With nothing left to shed, compact the saved
    // conversation once, as a refusal before sending would, and retry; past
    // that the overflow is irreducible: propagate it rather than spin.
    // The carried conversation is weighed as it was sent: nothing
    // shed it, so a shed copy would call a pass not worth it where
    // the retry is the same request again.
    // Every retry in this loop (this one, the thinking cut, the
    // broken-stream re-send) goes round to the top, which begins
    // another iteration: a retry spends one of the turn's
    // `max_iterations`, so the cap bounds the run loop's requests
    // (not a transport's own retries, nor the summary call). Only a
    // request rebuilt before it is sent (the in-turn compaction of a
    // refusal) shares its iteration.
    if matches!(
        &reply.result,
        Err(AgentError::Model(model::ModelError::ContextOverflow { .. }))
    ) {
        // The refused request took its tool choice: the retry asks the
        // same (a recovering turn's `Required`, say).
        run.state.request.tool_choice = run.state.request.last_tool_choice;
        run.state.request.once_ceiling = run.state.request.last_once_ceiling;
        // The stubs invite a re-run, once: the guards forget each call
        // the first time its result is shed.
        let shed = run
            .history
            .shed_tail_tool_results(0, &mut |shed| run.state.memory.on_shed(shed));
        if !shed.is_empty() {
            tracing::warn!(
                "subagent context overflow; shed stale tool results and retrying iteration"
            );
            return ControlFlow::Break(LoopStep::Again);
        }
        if run.state.in_turn_pass.is_open()
            && run.history.carried_is_larger_unshed()
            && compact_in_turn(run).await
        {
            tracing::warn!(
                "context overflow with nothing to shed; compacted the saved conversation and retrying iteration"
            );
            return ControlFlow::Break(LoopStep::Again);
        }
    }
    ControlFlow::Continue(reply)
}
