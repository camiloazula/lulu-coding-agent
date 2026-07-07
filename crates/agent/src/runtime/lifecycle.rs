use capabilities_core::{history, CapabilityContext};

use super::CapabilitySet;

/// A [`JoinHandle`](tokio::task::JoinHandle) wrapper that aborts its task on
/// drop. A bare `JoinHandle` detaches on drop and keeps running, so a caller
/// that abandons [`Agent::run`] leaves the background `run_loop` task making
/// model calls (and billing) long after the caller gave up. Aborting a task
/// that already finished is a no-op, so the happy path needs no explicit
/// disarm: just await via [`AbortOnDrop::join`] and let the guard drop (H10).
pub(super) struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> AbortOnDrop<T> {
    pub(super) fn new(handle: tokio::task::JoinHandle<T>) -> Self {
        Self(handle)
    }

    /// Await the guarded task to completion.
    pub(super) async fn join(&mut self) -> Result<T, tokio::task::JoinError> {
        (&mut self.0).await
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs every capability's [`Capability::after_turn`] exactly once, on whatever
/// path the turn ends. Normal exits call [`AfterTurnGuard::run`] (awaited, so
/// teardown completes deterministically before the turn returns); if the run
/// loop's task is dropped mid-await (cancellation via [`AbortOnDrop`]), `Drop`
/// spawns the teardown detached — best-effort, hence the trait's
/// idempotent/abort-safe contract. Disarmed (empty) when the run's deps are not
/// [`CapabilityContext`], so test agents incur nothing.
///
/// CANCEL-PATH ORDERING CAVEAT: on cancellation the detached teardown is NOT
/// awaited by the engine before it dequeues the next turn, so `after_turn(N)`
/// may still be running when `before_turn(N+1)` starts. A capability that opens
/// per-turn resources must therefore tolerate that overlap (scope resources by
/// turn/session id, or don't share mutable state across the bracket) rather than
/// assume strict teardown-before-next-open. This is acceptable while no shipped
/// capability uses the bracket; a stateful sandbox/network cap that needs strict
/// ordering should drive an awaited teardown from the engine's cancel branch.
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
            for cap in caps.iter() {
                catch_hook(cap.after_turn(&ctx), cap.name(), "after_turn").await;
            }
        }
    }
}

impl Drop for AfterTurnGuard {
    fn drop(&mut self) {
        // Only reached on the cancellation path (normal paths call `run` first,
        // which disarms). `Drop` can't await, so spawn the teardown detached.
        if let Some((caps, ctx)) = self.state.take() {
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                history::HistoryKind::TurnCancelled,
            );
            event.summary = Some("turn cancelled before completion".to_string());
            spawn_history_append(event);
            // Each capability's teardown is panic-isolated so one bad cap can't
            // skip the others' cleanup; `catch_hook` also warn-logs the panic.
            tokio::spawn(async move {
                for cap in caps.iter() {
                    catch_hook(cap.after_turn(&ctx), cap.name(), "after_turn (cancel)").await;
                }
            });
        }
    }
}

pub(super) async fn append_history_event(event: history::HistoryEvent) {
    if event.session_id.is_empty() {
        return;
    }
    let Some(workspace) = capabilities_core::workspace_dirs().into_iter().next() else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) = history::append_event_nofollow(&workspace, &event) {
            tracing::warn!(error = %error, "failed to append session history event");
        }
    })
    .await;
}

pub(super) fn spawn_history_append(event: history::HistoryEvent) {
    if event.session_id.is_empty() {
        return;
    }
    let Some(workspace) = capabilities_core::workspace_dirs().into_iter().next() else {
        return;
    };
    tokio::spawn(async move {
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(error) = history::append_event_nofollow(&workspace, &event) {
                tracing::warn!(error = %error, "failed to append cancelled history event");
            }
        })
        .await;
    });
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
