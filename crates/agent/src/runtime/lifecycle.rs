use capabilities_core::{history, CapabilityContext};

use super::CapabilitySet;

/// Runs every capability's [`Capability::after_turn`] exactly once, on whatever
/// path the turn ends. Normal exits call [`AfterTurnGuard::run`] (awaited, so
/// teardown completes deterministically before the turn returns); if the run
/// loop's task is dropped mid-await (cancellation), `Drop` registers the async
/// teardown with the run-scoped cleanup tracker. The engine awaits that tracker
/// before its next boundary or capability shutdown. Disarmed (empty) when no
/// typed capability adapter was installed, so generic test agents incur
/// nothing.
pub(super) struct AfterTurnGuard {
    state: Option<(CapabilitySet, CapabilityContext)>,
}

impl AfterTurnGuard {
    pub(super) fn new(caps: CapabilitySet, ctx: CapabilityContext) -> Self {
        let state = (!caps.is_empty()).then_some((caps, ctx));
        Self { state }
    }

    pub(super) fn disarmed() -> Self {
        Self { state: None }
    }

    /// Fire `after_turn` for every capability and disarm, so a later `Drop`
    /// does nothing. A no-op if already run or disarmed. A panicking teardown is
    /// isolated (logged) so one bad capability can't unwind the run-loop task.
    pub(super) async fn run(&mut self) {
        if let Some((caps, ctx)) = self.state.take() {
            let tracker = ctx.cleanup_tracker();
            tracker.spawn(async move {
                for cap in caps.iter() {
                    catch_hook(cap.after_turn(&ctx), cap.name(), "after_turn").await;
                }
            });
            // Register before awaiting, so cancellation of this method leaves
            // an engine-visible completion rather than dropping the remaining
            // after_turn hooks.
            tracker.wait().await;
        }
    }
}

impl Drop for AfterTurnGuard {
    fn drop(&mut self) {
        // Only reached on the cancellation path (normal paths call `run` first,
        // which disarms). `Drop` can't await, so register the future with the
        // tracker the engine retains across task cancellation.
        if let Some((caps, ctx)) = self.state.take() {
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                history::HistoryKind::TurnCancelled,
            );
            event.summary = Some("turn cancelled before completion".to_string());
            let tracker = ctx.cleanup_tracker();
            // Each capability's teardown is panic-isolated so one bad cap can't
            // skip the others' cleanup; `catch_hook` also warn-logs the panic.
            tracker.spawn(async move {
                append_history_event(&ctx, event).await;
                for cap in caps.iter() {
                    catch_hook(cap.after_turn(&ctx), cap.name(), "after_turn (cancel)").await;
                }
            });
        }
    }
}

pub(super) async fn append_history_event(ctx: &CapabilityContext, event: history::HistoryEvent) {
    if event.session_id.is_empty() {
        return;
    }
    let Some(workspace) = ctx.workspace_dirs.first().cloned() else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) = history::append_event_nofollow(&workspace, &event) {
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

/// Run a capability lifecycle-hook future, isolating a panic. The hooks run
/// outside [`Agent::call_tool`]'s `catch_unwind`, so without this a panicking
/// hook would unwind the run-loop task, drop the event channel, and surface as
/// a *clean* end-of-turn with no error (the C6 hazard `call_tool` already
/// guards against). Here a panic is warn-logged and the hook treated as a
/// no-op: `Some(output)` on success, `None` on panic. Callers pick a fail-safe
/// default for `None` (a gate abstains → the writable-tool backstop denies; a
/// validator accepts; a `before_turn` aborts the turn).
pub(super) async fn catch_hook<T>(
    fut: impl std::future::Future<Output = T>,
    cap_name: &str,
    hook: &str,
) -> Option<T> {
    use futures::FutureExt;
    match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
        Ok(v) => Some(v),
        Err(p) => {
            tracing::warn!(
                capability = cap_name,
                hook,
                panic = %panic_message(&*p),
                "capability lifecycle hook panicked; treating as no-op"
            );
            None
        }
    }
}

/// Best-effort extraction of a human-readable message from a caught panic
/// payload. `panic!("…")` and `assert!`/`unwrap` produce either `&str` or
/// `String`; anything else we can't render, so report the type opaquely.
pub(super) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    }
}
