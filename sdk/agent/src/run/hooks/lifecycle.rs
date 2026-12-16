use std::sync::Arc;

use capabilities_core::{history, Capability, CapabilityContext};

use super::hook_guard::{self, panic_message};
use crate::run::{CapabilitySet, ShutdownBoundary};

/// The longest job command the journal's cancelled line keeps.
const JOB_COMMAND_CHARS: usize = 200;

/// `command` as the journal's cancelled line keeps it.
pub(crate) fn truncate_job_command(command: &str) -> String {
    truncate_for_history(command, JOB_COMMAND_CHARS)
}

/// Runs every capability's
/// [`TurnHooks::after_turn`](capabilities_core::TurnHooks::after_turn) exactly
/// once, on whatever path the turn ends. Normal exits call
/// [`AfterTurnGuard::run`] (awaited, so teardown completes deterministically
/// before the turn returns); if the run loop's task is dropped mid-await
/// (cancellation), `Drop` registers the async teardown with the run-scoped
/// cleanup tracker. The agent awaits that tracker before its next boundary or
/// capability shutdown. Disarmed (empty) when no typed capability adapter was
/// installed, so generic test agents incur nothing.
pub(in crate::run) struct AfterTurnGuard {
    /// Boxed: the context is large, and the guard travels inside the
    /// turn-start result by value.
    state: Option<Box<(CapabilitySet, CapabilityContext)>>,
}

impl AfterTurnGuard {
    pub(in crate::run) fn new(capabilities: CapabilitySet, ctx: CapabilityContext) -> Self {
        let state = (!capabilities.is_empty()).then(|| Box::new((capabilities, ctx)));
        Self { state }
    }

    pub(in crate::run) fn disarmed() -> Self {
        Self { state: None }
    }

    /// Fire `after_turn` for every capability (reverse registration order, see
    /// [`CapabilitySet`]) and disarm, so a later `Drop` does nothing. A no-op
    /// if already run or disarmed. A panicking teardown is isolated (logged) so
    /// one bad capability can't unwind the run-loop task.
    pub(in crate::run) async fn run(&mut self) {
        if let Some(state) = self.state.take() {
            let (capabilities, ctx) = *state;
            let tracker = ctx.cleanup_tracker();
            tracker.spawn(async move {
                capabilities.after_turn(&ctx, "after_turn").await;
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
            let (capabilities, ctx) = *state;
            // Stop means stop: the job this run started, or one a run of the
            // unfinished turn it resumes started (they are one user turn),
            // is killed now, with its whole process group, before the event
            // is built, so the journal can name it.
            // Not while a panic unwinds: that turn failed, it was not stopped,
            // and a failed turn keeps its job for the next message.
            let ended = if std::thread::panicking() {
                Vec::new()
            } else {
                crate::bundle::session_states::end_run_jobs(&ctx.session.state, &ctx.run.id)
            };
            let mut event = history::HistoryEvent::new(
                &ctx.session.id,
                &ctx.run.id,
                ctx.run.iteration,
                history::HistoryKind::TurnCancelled,
            );
            event.summary = Some("turn cancelled before completion".to_string());
            if let Some(job) = ended.first() {
                event.command = Some(truncate_job_command(&job.command));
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
                capabilities.after_turn(&ctx, "after_turn (cancel)").await;
            });
        }
    }
}

/// Append `event` to the session's events journal, where the session-memory
/// resource lays it out. Skipped without a session, a memory resource, or a
/// workspace.
pub(in crate::run) async fn append_history_event(
    ctx: &CapabilityContext,
    event: history::HistoryEvent,
) {
    let Some(layout) = ctx.session_layout() else {
        return;
    };
    let Some(workspace) = ctx.session.workspace_dirs.first().cloned() else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) = history::append_event_nofollow(&workspace, &layout, &event) {
            tracing::warn!(error = %error, "failed to append session history event");
        }
    })
    .await;
}

pub(in crate::run) fn truncate_for_history(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

/// Concurrent, bounded, panic-isolated
/// [`Lifecycle::shutdown`](capabilities_core::Lifecycle::shutdown) over `capabilities`.
/// The one implementation of the shutdown policy; every shutdown entry point
/// on [`CapabilitySet`] funnels here.
pub(super) async fn shutdown_all(
    capabilities: impl Iterator<Item = Arc<dyn Capability>>,
    boundary: ShutdownBoundary,
    timeout: std::time::Duration,
) {
    let reason = boundary.reason();
    let boundary = boundary.as_str();
    futures::future::join_all(capabilities.map(|capability| async move {
        let name = capability.name();
        let shutdown =
            crate::panics::catch_async(hook_guard::shutdown(capability.as_ref(), reason));
        match tokio::time::timeout(timeout, shutdown).await {
            Err(_) => tracing::warn!(
                capability = name,
                lifecycle.boundary = boundary,
                timeout_seconds = timeout.as_secs(),
                "capability shutdown timed out"
            ),
            Ok(Err(payload)) => tracing::warn!(
                capability = name,
                lifecycle.boundary = boundary,
                panic = %panic_message(payload.as_ref()),
                "capability shutdown panicked"
            ),
            Ok(Ok(())) => {}
        }
    }))
    .await;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use capabilities_core::jobs::{JobBoard, JobOrigin, ShellProcess};
    use capabilities_core::process::{own_process_group, process_group_id};
    use capabilities_core::Capability;

    use super::*;

    struct Quiet;

    impl Capability for Quiet {
        fn name(&self) -> &'static str {
            "quiet"
        }
    }

    /// A context whose run started a job that runs until it is killed.
    fn with_job(run_id: &str) -> (CapabilityContext, ShellProcess) {
        let mut command = tokio::process::Command::new("sh");
        command
            .arg("-c")
            .arg("sleep 300")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        own_process_group(&mut command);
        let child = command.spawn().expect("sh starts");
        let group = process_group_id(&child);
        let run = ShellProcess::spawn(child, group, None);
        let mut ctx = CapabilityContext::detached();
        ctx.run.id = Arc::from(run_id);
        JobBoard::of(&ctx.session.state)
            .register(&run, "sleep 300", JobOrigin::Explicit, run_id)
            .expect("no job yet");
        (ctx, run)
    }

    fn guard(ctx: &CapabilityContext) -> AfterTurnGuard {
        AfterTurnGuard::new(
            CapabilitySet::from(vec![Arc::new(Quiet) as Arc<dyn Capability>]),
            ctx.clone(),
        )
    }

    /// A turn the user stops ends its job; a turn that panics fails, and a
    /// failed turn keeps its job for the next message.
    #[tokio::test]
    async fn a_dropped_guard_ends_its_runs_job_unless_it_is_unwinding() {
        let (ctx, run) = with_job("run-1");
        let board = JobBoard::of(&ctx.session.state);
        let held = guard(&ctx);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _held = held;
            panic!("the turn panicked");
        }));
        assert!(unwound.is_err());
        ctx.cleanup_tracker().wait().await;
        assert!(
            board.running().is_some() && !run.is_done(),
            "a panic is a failure: the job stays"
        );

        // A drop with no panic is the stop (the task was aborted).
        drop(guard(&ctx));
        ctx.cleanup_tracker().wait().await;
        assert!(board.running().is_none(), "a stop ends the job");
        run.finished(std::time::Duration::from_secs(20)).await;
        assert!(run.is_done());
    }
}
