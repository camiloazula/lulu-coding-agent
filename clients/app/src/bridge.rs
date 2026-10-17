//! The tokio ↔ GPUI bridge.
//!
//! The agent runs on a multi-threaded tokio runtime of its own threads. Every
//! call into it is a tokio future, so the UI never awaits one directly: it
//! hands the future to [`Bridge::run`], which spawns it on the runtime and
//! returns a future backed by a oneshot channel that GPUI's executor can
//! await. Events flow the other way: [`Bridge::forward`] moves what arrives
//! on a tokio channel (the agent's `AgentEvent`s), turned on the runtime into
//! what the UI applies, onto an unbounded `futures` channel the UI polls on
//! the foreground executor. Nothing here touches an `Entity`.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::channel::{mpsc, oneshot};

/// Handle to the background runtime. Cheap to clone.
#[derive(Clone)]
pub struct Bridge {
    runtime: Arc<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for Bridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bridge")
    }
}

impl Bridge {
    /// Start the runtime.
    pub fn new() -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("lulu-agent")
            .build()?;
        Ok(Self {
            runtime: Arc::new(runtime),
        })
    }

    /// Run `fut` on the tokio runtime; the returned future resolves on
    /// whichever executor awaits it. Resolves to `None` if the task panicked.
    pub fn run<F>(&self, fut: F) -> impl Future<Output = Option<F::Output>> + Send + 'static
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(fut.await);
        });
        async move { rx.await.ok() }
    }

    /// Run `fut` on the runtime and wait for it on this thread, for at most
    /// `limit`. For the few calls that must finish before the app goes on or
    /// goes away (the boot, the shutdown); `None` past the limit or when the
    /// task panicked.
    pub fn block_on_for<F>(&self, limit: Duration, fut: F) -> Option<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = self.runtime.spawn(fut);
        self.runtime
            .block_on(async { tokio::time::timeout(limit, handle).await })
            .ok()?
            .ok()
    }

    /// Forward everything `source` receives, as `map` turns it, into a
    /// channel the UI can poll. `map` runs on the runtime, so turning a large
    /// event never holds up a frame. Stops when `source` closes or the
    /// receiver goes away.
    pub fn forward<S: Send + 'static, T: Send + 'static>(
        &self,
        mut source: tokio::sync::mpsc::Receiver<S>,
        map: impl Fn(S) -> T + Send + 'static,
    ) -> mpsc::UnboundedReceiver<T> {
        let (tx, rx) = mpsc::unbounded();
        self.runtime.spawn(async move {
            while let Some(item) = source.recv().await {
                if tx.unbounded_send(map(item)).is_err() {
                    break;
                }
            }
        });
        rx
    }
}

/// `first` and every message already queued behind it, in order, without
/// waiting for more. A receiver that wakes on a burst of streamed text
/// applies all of it in one frame.
pub fn drain_ready<T>(first: T, rx: &mut mpsc::UnboundedReceiver<T>) -> Vec<T> {
    let mut batch = vec![first];
    // Stops on an empty queue and on a closed one alike.
    while let Ok(next) = rx.try_recv() {
        batch.push(next);
    }
    batch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_is_drained_in_one_batch() {
        let (tx, mut rx) = mpsc::unbounded();
        for i in 1..=50 {
            tx.unbounded_send(i).unwrap();
        }
        let batch = drain_ready(0, &mut rx);
        assert_eq!(batch, (0..=50).collect::<Vec<_>>(), "all 51, in order");
        assert_eq!(drain_ready(7, &mut rx), [7], "nothing else was queued");
        tx.unbounded_send(8).unwrap();
        drop(tx);
        assert_eq!(drain_ready(7, &mut rx), [7, 8], "a closed channel ends it");
        assert_eq!(drain_ready(9, &mut rx), [9]);
    }

    #[test]
    fn run_returns_the_value_on_another_executor() {
        let bridge = Bridge::new().unwrap();
        // The future needs the tokio runtime (a tokio timer), and is awaited
        // on an executor that is not tokio's, as GPUI's is not.
        let value = futures::executor::block_on(bridge.run(async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            40 + 2
        }));
        assert_eq!(value, Some(42));
    }

    #[test]
    fn block_on_for_gives_up_at_its_limit() {
        let bridge = Bridge::new().unwrap();
        assert_eq!(
            bridge.block_on_for(Duration::from_secs(5), async { "ok" }),
            Some("ok")
        );
        let never = bridge.block_on_for(Duration::from_millis(20), async {
            tokio::time::sleep(Duration::from_mins(1)).await;
        });
        assert_eq!(never, None);
    }

    #[test]
    fn what_the_source_receives_is_forwarded_as_map_made_it() {
        use futures::StreamExt as _;
        let bridge = Bridge::new().unwrap();
        let (tx, source) = tokio::sync::mpsc::channel(4);
        let mut rx = bridge.forward(source, |n: u32| n.to_string());
        tx.blocking_send(7).unwrap();
        assert_eq!(futures::executor::block_on(rx.next()).as_deref(), Some("7"));
        drop(tx);
        assert_eq!(futures::executor::block_on(rx.next()), None, "closed");
    }
}
