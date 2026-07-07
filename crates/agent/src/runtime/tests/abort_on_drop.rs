use super::*;

/// H10: dropping the `AbortOnDrop` guard must abort the task it wraps.
/// A bare `JoinHandle` would detach and keep running — for a subagent
/// that wraps `Agent::run` in `tokio::time::timeout`, that meant the
/// background turn kept making model calls (and billing) after the
/// timeout fired. The canary's `Drop` only runs when the task's future
/// is dropped, which is exactly what `abort()` forces.
#[tokio::test]
async fn abort_on_drop_cancels_spawned_task() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Canary(Arc<AtomicBool>);
    impl Drop for Canary {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let aborted = Arc::new(AtomicBool::new(false));
    let flag = aborted.clone();
    let handle = tokio::spawn(async move {
        let _canary = Canary(flag);
        // Park forever — only an abort ends this task.
        std::future::pending::<()>().await;
    });

    let guard = AbortOnDrop::new(handle);
    // Let the spawned task start and park on `pending`.
    tokio::task::yield_now().await;
    assert!(
        !aborted.load(Ordering::SeqCst),
        "task should still be running before the guard drops"
    );

    // Dropping the guard aborts the task; the runtime then drops its
    // future (running the canary's destructor). Yield until that lands
    // — no wall-clock wait, so the test stays deterministic.
    drop(guard);
    for _ in 0..100 {
        if aborted.load(Ordering::SeqCst) {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(
        aborted.load(Ordering::SeqCst),
        "dropping AbortOnDrop must abort the spawned task (H10)"
    );
}
