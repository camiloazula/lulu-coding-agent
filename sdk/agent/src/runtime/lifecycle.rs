use capabilities_core::{history, CapabilityContext};

use super::CapabilitySet;

/// The longest job command the journal's cancelled line keeps.
const JOB_COMMAND_CHARS: usize = 200;

/// Runs every capability's [`Capability::after_turn`] exactly once, on whatever
/// path the turn ends. Normal exits call [`AfterTurnGuard::run`] (awaited, so
/// teardown completes deterministically before the turn returns); if the run
/// loop's task is dropped mid-await (cancellation), `Drop` registers the async
/// teardown with the run-scoped cleanup tracker. The agent awaits that tracker
/// before its next boundary or capability shutdown. Disarmed (empty) when no
/// typed capability adapter was installed, so generic test agents incur
/// nothing.
pub(super) struct AfterTurnGuard {
    /// Boxed: the context is large, and the guard travels inside the
    /// turn-start result by value.
    state: Option<Box<(CapabilitySet, CapabilityContext)>>,
}

impl AfterTurnGuard {
    pub(super) fn new(caps: CapabilitySet, ctx: CapabilityContext) -> Self {
        let state = (!caps.is_empty()).then(|| Box::new((caps, ctx)));
        Self { state }
    }

    pub(super) fn disarmed() -> Self {
        Self { state: None }
    }

    /// Fire `after_turn` for every capability (reverse registration order, see
    /// [`CapabilitySet`]) and disarm, so a later `Drop` does nothing. A no-op
    /// if already run or disarmed. A panicking teardown is isolated (logged) so
    /// one bad capability can't unwind the run-loop task.
    pub(super) async fn run(&mut self) {
        if let Some(state) = self.state.take() {
            let (caps, ctx) = *state;
            let tracker = ctx.cleanup_tracker();
            tracker.spawn(async move {
                caps.after_turn(&ctx, "after_turn").await;
            });
            // Register before awaiting, so cancellation of this method leaves
            // an agent-visible completion rather than dropping the remaining
            // after_turn hooks.
            tracker.wait().await;
        }
    }
}

impl Drop for AfterTurnGuard {
    fn drop(&mut self) {
        // Only reached on the cancellation path (normal paths call `run` first,
        // which disarms). `Drop` can't await, so register the future with the
        // tracker the agent retains across task cancellation.
        if let Some(state) = self.state.take() {
            let (caps, ctx) = *state;
            // Stop means stop: the job this run started is killed now, with
            // its whole process group, before the event is built, so the
            // journal can name it.
            let ended = crate::session_states::end_run_jobs(&ctx.session_state, &ctx.run_id);
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                history::HistoryKind::TurnCancelled,
            );
            event.summary = Some("turn cancelled before completion".to_string());
            if let Some(job) = ended.first() {
                event.command = Some(truncate_for_history(&job.command, JOB_COMMAND_CHARS));
                event.status = Some(history::JOB_STOPPED.to_string());
            }
            let tracker = ctx.cleanup_tracker();
            // Each capability's teardown is panic-isolated by the dispatcher so
            // one bad cap can't skip the others' cleanup.
            tracker.spawn(async move {
                // "Cancelled" reaches the user after the group is dead.
                for job in &ended {
                    job.gone().await;
                }
                append_history_event(&ctx, event).await;
                caps.after_turn(&ctx, "after_turn (cancel)").await;
            });
        }
    }
}

/// Append `event` to the session's events journal, where the session-memory
/// resource lays it out. Skipped without a session, a memory resource, or a
/// workspace.
pub(super) async fn append_history_event(ctx: &CapabilityContext, event: history::HistoryEvent) {
    let Some(layout) = ctx.session_layout() else {
        return;
    };
    let Some(workspace) = ctx.workspace_dirs.first().cloned() else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) = history::append_event_nofollow(&workspace, &layout, &event) {
            tracing::warn!(error = %error, "failed to append session history event");
        }
    })
    .await;
}

pub(super) fn truncate_for_history(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(3)).collect();
    out.push_str("...");
    out
}
