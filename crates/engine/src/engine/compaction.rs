use std::sync::Arc;

use capabilities_core::Compactor;
use tokio::sync::mpsc;
use tracing::warn;

use crate::{events::EngineEvent, ops::EngineOp};

use super::{
    support::{BusyResult, CompactOutcome},
    Engine,
};

impl Engine {
    /// The compaction strategy contributed by a loaded capability (the first
    /// one to return `Some`), or `None` if no compaction capability is active.
    /// The model is supplied per call, so this needs no rebuild on a model
    /// swap. Returns a fresh handle each call (cheap — the strategy is
    /// stateless); only the rare `/compact` op reads it.
    fn compactor(&self) -> Option<Arc<dyn Compactor>> {
        self.bundle
            .capabilities()
            .iter()
            .find_map(|c| c.compactor())
    }

    /// Whether the recorded conversation has grown past the auto-compaction
    /// trigger fraction of the context window. Sized off the same next-turn
    /// request shape as the `/context` gauge, so the gauge's "Autocompact
    /// buffer" reserve line is exactly the boundary this crosses.
    pub(super) async fn should_auto_compact(&self) -> bool {
        let ladder = capabilities_core::budget::BudgetLadder::new(self.context_window());
        if !ladder.is_bounded() {
            return false;
        }
        let used = self.breakdown().await.used_tokens;
        used > ladder.compact_trigger
    }

    /// Run one compaction: snapshot the history, drive the capability's
    /// [`Compactor`] (multiplexed against `op_rx` so `Cancel` / `Shutdown` /
    /// `ContextReport` stay live during the multi-second summary), and on success
    /// replace `self.messages` + emit [`EngineEvent::Compacted`]. Shared by the
    /// manual `/compact` op and the proactive auto-compaction trigger. The
    /// history is only mutated if the summary actually lands, so a cancel /
    /// shutdown leaves it exactly as it was.
    pub(super) async fn run_compaction(
        &mut self,
        op_rx: &mut mpsc::Receiver<EngineOp>,
        event_tx: &mpsc::Sender<EngineEvent>,
    ) -> CompactOutcome {
        let before = self.messages.len();
        let before_tokens = model::estimate::history_tokens(&self.messages);

        // The compaction strategy is contributed by a capability; if none is
        // loaded, compaction is unavailable (per-turn overflow protection is
        // independent — it lives in the agent loop).
        let Some(compactor) = self.compactor() else {
            return CompactOutcome::Unavailable;
        };

        // Clone (not `mem::take`) so `self.messages` stays intact for a
        // read-only ContextReport and for a clean cancel/shutdown — nothing is
        // mutated until the summary lands. `compactor`/`model`/`snapshot` are
        // owned locals; `compact_fut` borrows them, not `self`, so `self` is
        // free for the busy-op arm. The model is passed per call, so the engine
        // never rebuilds the strategy on a model swap.
        let model = self.bundle.agent.model().clone();
        let snapshot = self.messages.clone();
        let compact_fut = compactor.compact(snapshot, model);

        const BUSY: &str = "engine busy: finish or cancel the current compaction first";
        let new_messages = match self.multiplex_busy(op_rx, compact_fut, BUSY).await {
            BusyResult::Completed(msgs) => msgs,
            BusyResult::Cancelled => return CompactOutcome::Cancelled,
            BusyResult::Shutdown => return CompactOutcome::Shutdown,
        };

        let after_tokens = model::estimate::history_tokens(&new_messages);
        if new_messages.is_empty() || after_tokens >= before_tokens {
            return CompactOutcome::Failed {
                reason: format!(
                    "compactor did not shrink estimated history tokens \
                     ({before_tokens} in, {after_tokens} out; {before} messages in, \
                     {} out); history left unchanged",
                    new_messages.len(),
                ),
            };
        }

        self.messages = new_messages;
        let after = self.messages.len();
        let _ = event_tx
            .send(EngineEvent::Compacted { before, after })
            .await;
        self.emit_context_usage(event_tx).await;
        // Compaction changes the durable session just as much as a settled
        // chat turn. Persist it immediately so a restart cannot resurrect the
        // pre-compaction transcript. This also covers manual `/compact`.
        if let Some(session_id) = self.session_id.as_deref() {
            let cwd = capabilities_core::workspace_dirs()
                .into_iter()
                .next()
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            if let Err(error) = sessions::save_session(
                &self.messages,
                &self.bundle.model_name,
                &cwd.to_string_lossy(),
                Some(session_id),
            )
            .await
            {
                warn!(session.id = %session_id, %error, "failed to persist compacted session");
            }
        }
        CompactOutcome::Applied { before, after }
    }
}
