//! The grounding capability's turn and request hooks.

use async_trait::async_trait;
use capabilities_core::{CapabilityContext, RequestEdit, RequestHooks, TurnAbort, TurnHooks};

use crate::feedback::render_reads;
use crate::ledger::reads::ReadCandidate;
use crate::limits::MAX_LISTED_READS;
use crate::rules::unread_spill::manifest_entry_keys;
use crate::shown::rebuild as rebuild_shown;

use super::GroundingCapability;

#[async_trait]
impl TurnHooks for GroundingCapability {
    /// Start each turn with a clean ledger. Resetting here (not clearing in
    /// `after_turn`) sidesteps the documented `after_turn`/`before_turn`
    /// cancel-overlap: `before_turn` is the only writer of the reset.
    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        // A session resumed in this process starts its record of what the
        // tools showed from its journal (the unshown-citation rule).
        rebuild_shown(ctx).await;
        // Snapshot stable manifest identities BEFORE resetting, so the
        // unread-spill rule can attribute entries to this turn even if an
        // append prunes old lines. Best-effort: no workspace or unreadable
        // manifest is an empty set.
        let workspace = ctx.session.workspace_dirs.first().cloned();
        let session_layout = ctx.session_layout();
        let baseline = match (workspace.as_ref(), session_layout.as_ref()) {
            (Some(folder), Some(layout)) => manifest_entry_keys(folder, layout).await,
            _ => std::collections::HashSet::new(),
        };
        let mut ledger = self.lock();
        // What the last turn's reads covered stays: a turn that answers a
        // question about them makes no read of its own.
        let previous = std::mem::take(&mut *ledger);
        ledger.reads.carry_over(previous.reads, &ctx.session.state);
        ledger.workspace = workspace.unwrap_or_default();
        ledger.roots = ctx.session.workspace_dirs.to_vec();
        ledger.manifest_baseline = baseline;
        ledger.session_layout = session_layout;
        ledger.run_id = ctx.run.id.to_string();
        Ok(())
    }
}

#[async_trait]
impl RequestHooks for GroundingCapability {
    /// Add the files read this turn and not changed since to every iteration.
    /// A file is listed while no successful `write` or `edit` has changed it
    /// since its last read and the file on disk still has the length and
    /// modification time it had then (so a change made through `bash` takes it
    /// out too); a file that cannot be examined is not listed. At most
    /// `MAX_LISTED_READS` files are examined per request. The list moves with
    /// each `read` and each change, so it goes at the end of the request: a
    /// local engine reuses the evaluated start of the last request, and a
    /// system message that changes after each `read` drops all of it. The
    /// grounding rules themselves are stated once, in
    /// [`Capability::instructions`](capabilities_core::Capability::instructions).
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let candidates = self.lock().reads.read_candidates(MAX_LISTED_READS);
        let reads = ReadCandidate::unchanged_shown(candidates).await;
        if let Some(block) = render_reads(&reads) {
            edit.append_tail_context(&block);
        }
    }
}
