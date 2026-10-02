//! Compaction inside a turn (`ROADMAP.md`, PR 1): when a request would be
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

use std::sync::Arc;

use capabilities_core::{
    CapabilityContext, HistoryMaintenanceContext, HistoryMaintenanceOutcome,
    HistoryMaintenanceTrigger,
};
use model::Model;

use super::turn_history::{without_runs, TurnHistory};

/// Whether `ctx` can compact the saved conversation: a session with a
/// memory store and a history maintainer.
pub(super) fn available(ctx: &CapabilityContext) -> bool {
    !ctx.session_id.is_empty() && ctx.session_memory.is_some() && ctx.history_maintainer.is_some()
}

/// Compact the conversation saved under `ctx`'s session and carry it in
/// `history` instead. `Some((before, after))`, the messages before and after,
/// when the maintainer rewrote it; `None` when it could not or would not, or
/// when the run does not carry the saved conversation as it is (a resumed or
/// retried turn carries a view of it), so there is nothing to swap safely.
pub(super) async fn compact(
    ctx: &CapabilityContext,
    model: Arc<dyn Model>,
    history: &mut TurnHistory,
) -> Option<(usize, usize)> {
    let memory = ctx.session_memory.clone()?;
    let maintainer = ctx.history_maintainer.clone()?;
    let saved = memory.load_transcript(&ctx.session_id).await.ok()?;
    let Some(left_out) = history.left_out_of(&saved) else {
        tracing::debug!("the turn carries its own conversation; no in-turn compaction");
        return None;
    };
    let cwd = ctx
        .workspace_dirs
        .first()
        .map_or_else(|| ".".to_string(), |dir| dir.to_string_lossy().to_string());
    let pass = HistoryMaintenanceContext {
        trigger: HistoryMaintenanceTrigger::InTurn,
        session_id: Arc::clone(&ctx.session_id),
        memory: Arc::clone(&memory),
        model_label: Arc::clone(&ctx.transcript_label),
        cwd: Arc::from(cwd),
        model,
        context_window: ctx.context_window,
        // The in-turn trigger has no threshold to measure against.
        used_tokens: 0,
    };
    let (before, after) = match maintainer.maintain(&pass).await {
        HistoryMaintenanceOutcome::Replaced { before, after } => (before, after),
        // A broken compactor must not read as a plain "context full".
        HistoryMaintenanceOutcome::Failed(reason) => {
            tracing::warn!(session.id = %ctx.session_id, %reason, "in-turn compaction failed");
            return None;
        }
        HistoryMaintenanceOutcome::Unchanged | HistoryMaintenanceOutcome::Unavailable => {
            return None
        }
    };
    let compacted = memory.load_transcript(&ctx.session_id).await.ok()?;
    history.replace_carried(without_runs(&compacted, &left_out));
    Some((before, after))
}
