//! The tokio ↔ GPUI bridge.
//!
//! The agent runs on a multi-threaded tokio runtime of its own threads. Every
//! call into it is a tokio future, so the UI never awaits one directly: it
//! hands the future to [`Bridge::run`], which spawns it on the runtime and
//! returns a future backed by a [`channel`] that GPUI's executor can await.
//! Events flow the other way: [`Bridge::forward`] moves what arrives on a
//! tokio channel (the agent's `AgentEvent`s), turned on the runtime into what
//! the UI applies, onto a [`channel`] the UI polls on the foreground executor.
//! Nothing here touches an `Entity`.
//!
//! What crosses from another thread to the window crosses in a [`channel`],
//! never in a `futures` one (clippy refuses those in this workspace): its
//! sender wakes the window's task on the window's own thread whenever the
//! window runs on GPUI's test scheduler. That scheduler is deterministic only
//! while every wake comes from the thread it runs on. A wake from one of the
//! runtime's threads is reported as "not deterministic" when the test ends,
//! and can deadlock it: GPUI's `TestScheduler` takes its two locks in one
//! order to queue a task (`schedule_local`) and in the other to block with a
//! limit (`block_until`, as an app's quit does). So under that scheduler a
//! sender on another thread leaves the wake in [`deliver`]'s mailbox for the
//! window's thread to ring, and a test runs the window with [`settle`] in
//! place of its context's `run_until_parked`. In the app the window's waker
//! is GPUI's dispatcher, made to be woken from any thread, and is woken
//! where the value is sent.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread::ThreadId;
use std::time::Duration;

use futures::StreamExt as _;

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

    /// Enter the runtime: what starts a task of its own (a connection test)
    /// needs a running tokio runtime, and this gives the calling thread one.
    pub fn enter(&self) -> tokio::runtime::EnterGuard<'_> {
        self.runtime.enter()
    }

    /// Run `fut` on the tokio runtime; the returned future resolves on
    /// whichever executor awaits it. A panic in `fut` is caught, logged and
    /// handed back as [`Failed::Panicked`] with its message.
    pub fn run<F>(&self, fut: F) -> impl Future<Output = Result<F::Output, Failed>> + Send + 'static
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let (tx, mut rx) = channel();
        self.runtime.spawn(async move {
            let _ = tx.send(caught(fut).await);
        });
        async move { rx.next().await.unwrap_or(Err(Failed::Stopped)) }
    }

    /// Run `fut` on the runtime and wait for it on this thread, for at most
    /// `limit`. For the few calls that must finish before the app goes on or
    /// goes away (the boot, the shutdown).
    pub fn block_on_for<F>(&self, limit: Duration, fut: F) -> Result<F::Output, Failed>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = self.runtime.spawn(caught(fut));
        match self
            .runtime
            .block_on(async { tokio::time::timeout(limit, handle).await })
        {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => Err(Failed::Stopped),
            Err(_) => Err(Failed::TimedOut),
        }
    }

    /// Forward everything `source` receives, as `map` turns it, into a
    /// channel the UI can poll. `map` runs on the runtime, so turning a large
    /// event never holds up a frame. Stops when `source` closes or the
    /// receiver goes away.
    pub fn forward<S: Send + 'static, T: Send + 'static>(
        &self,
        mut source: tokio::sync::mpsc::Receiver<S>,
        map: impl Fn(S) -> T + Send + 'static,
    ) -> Receiver<T> {
        let (tx, rx) = channel();
        self.runtime.spawn(async move {
            while let Some(item) = source.recv().await {
                if tx.send(map(item)).is_err() {
                    break;
                }
            }
        });
        rx
    }
}

/// An unbounded channel whose sender may be on any thread and whose receiver
/// is awaited by the window: the one way a value reaches the window from
/// another thread (the module's comment says why).
pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let shared = Arc::new(Mutex::new(Inbox {
        queue: VecDeque::new(),
        senders: 1,
        receiving: true,
        waiting: None,
    }));
    (Sender(Arc::clone(&shared)), Receiver(shared))
}

/// What a [`channel`] holds between its two ends.
struct Inbox<T> {
    queue: VecDeque<T>,
    /// How many [`Sender`]s are left; none closes the channel.
    senders: usize,
    /// Whether the [`Receiver`] is still there.
    receiving: bool,
    /// The receiver's waker while it waits, and the thread it waits on.
    waiting: Option<(Waker, ThreadId)>,
}

type Shared<T> = Arc<Mutex<Inbox<T>>>;

fn open<T>(shared: &Shared<T>) -> std::sync::MutexGuard<'_, Inbox<T>> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The sending end of a [`channel`]. Cheap to clone; the channel closes when
/// the last one goes.
pub struct Sender<T>(Shared<T>);

impl<T> Sender<T> {
    /// Queue `value` for the receiver and wake it; `value` back when the
    /// receiver has gone.
    pub fn send(&self, value: T) -> Result<(), T> {
        let mut inbox = open(&self.0);
        if !inbox.receiving {
            return Err(value);
        }
        inbox.queue.push_back(value);
        let waiting = inbox.waiting.take();
        drop(inbox);
        ring(waiting);
        Ok(())
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        open(&self.0).senders += 1;
        Self(Arc::clone(&self.0))
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        let mut inbox = open(&self.0);
        inbox.senders -= 1;
        let waiting = if inbox.senders == 0 {
            inbox.waiting.take()
        } else {
            None
        };
        drop(inbox);
        ring(waiting);
    }
}

/// The receiving end of a [`channel`], a stream of what was sent that ends
/// when every sender has gone.
pub struct Receiver<T>(Shared<T>);

impl<T> Receiver<T> {
    /// The next value already sent, without waiting.
    pub fn try_next(&mut self) -> Option<T> {
        open(&self.0).queue.pop_front()
    }
}

impl<T> futures::Stream for Receiver<T> {
    type Item = T;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        let mut inbox = open(&self.0);
        if let Some(value) = inbox.queue.pop_front() {
            return Poll::Ready(Some(value));
        }
        if inbox.senders == 0 {
            return Poll::Ready(None);
        }
        inbox.waiting = Some((cx.waker().clone(), std::thread::current().id()));
        Poll::Pending
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        let mut inbox = open(&self.0);
        inbox.receiving = false;
        // What was never read, and the waker, go on this thread.
        let queue = std::mem::take(&mut inbox.queue);
        let waiting = inbox.waiting.take();
        drop(inbox);
        drop((queue, waiting));
    }
}

/// The wakes left for a thread that runs GPUI's test scheduler, by the
/// thread, until [`deliver`] rings them there.
static MAILBOX: Mutex<Vec<(ThreadId, Waker)>> = Mutex::new(Vec::new());

/// Wake a receiver that waits: here when this is its thread or no test
/// scheduler runs in this process, else through its thread's mailbox. Once a
/// test scheduler has been made in a process, every receiver there that waits
/// on a thread other than the sender's is woken only by a [`deliver`] on its
/// own thread: one awaited where nothing settles (a `block_on` on a thread of
/// its own) waits for ever, so a test process awaits them on the window only.
fn ring(waiting: Option<(Waker, ThreadId)>) {
    let Some((waker, thread)) = waiting else {
        return;
    };
    if thread == std::thread::current().id() || !gpui_scheduler::test_scheduler_created() {
        waker.wake();
    } else {
        MAILBOX
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((thread, waker));
    }
}

/// Ring, on this thread, the wakes other threads left for it; how many.
pub fn deliver() -> usize {
    let here = std::thread::current().id();
    let mine: Vec<Waker> = {
        let mut mailbox = MAILBOX.lock().unwrap_or_else(PoisonError::into_inner);
        let (mine, others) = std::mem::take(&mut *mailbox)
            .into_iter()
            .partition(|(thread, _)| *thread == here);
        *mailbox = others;
        mine.into_iter().map(|(_, waker)| waker).collect()
    };
    let count = mine.len();
    for waker in mine {
        waker.wake();
    }
    count
}

/// Run the window until it has nothing left to do, what the runtime sent it
/// meanwhile included: `run_until_parked` (a GPUI test context's), then
/// [`deliver`], again until nothing was delivered. A test calls it wherever it
/// would call `run_until_parked`. It returns once the runtime stops sending:
/// a runtime that sends for ever (a ticker) never lets it.
pub fn settle(mut run_until_parked: impl FnMut()) {
    loop {
        run_until_parked();
        if deliver() == 0 {
            return;
        }
    }
}

/// Why a bridged call gave back no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// It panicked; the panic's message.
    Panicked(String),
    /// The runtime stopped before it finished.
    Stopped,
    /// It did not finish within its limit.
    TimedOut,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Panicked(message) => write!(f, "it panicked: {message}"),
            Self::Stopped => f.write_str("the agent's runtime stopped"),
            Self::TimedOut => f.write_str("it did not finish in time"),
        }
    }
}

/// `fut` with its panic caught (marked as handled, `agent::panics`) and
/// logged, so a window started from Finder, which has no stderr, still
/// keeps the message.
async fn caught<F: Future>(fut: F) -> Result<F::Output, Failed> {
    agent::panics::catch_async(fut).await.map_err(|payload| {
        let message = panic_message(payload.as_ref());
        tracing::error!(panic = %message, "a task on the agent's runtime panicked");
        Failed::Panicked(message)
    })
}

/// The text a panic carried, when it carried text.
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_string())
        })
        .unwrap_or_else(|| "a panic with no message".to_string())
}

/// `first` and every message already queued behind it, in order, without
/// waiting for more. A receiver that wakes on a burst of streamed text
/// applies all of it in one frame.
pub fn drain_ready<T>(first: T, rx: &mut Receiver<T>) -> Vec<T> {
    let mut batch = vec![first];
    // Stops on an empty queue and on a closed one alike.
    while let Some(next) = rx.try_next() {
        batch.push(next);
    }
    batch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_is_drained_in_one_batch() {
        let (tx, mut rx) = channel();
        for i in 1..=50 {
            tx.send(i).unwrap();
        }
        let batch = drain_ready(0, &mut rx);
        assert_eq!(batch, (0..=50).collect::<Vec<_>>(), "all 51, in order");
        assert_eq!(drain_ready(7, &mut rx), [7], "nothing else was queued");
        tx.send(8).unwrap();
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
        assert_eq!(value, Ok(42));
    }

    #[test]
    fn a_panic_comes_back_as_one_with_its_message() {
        let bridge = Bridge::new().unwrap();
        let panicked: Result<(), Failed> =
            futures::executor::block_on(bridge.run(async { panic!("the store blew up") }));
        assert_eq!(
            panicked,
            Err(Failed::Panicked("the store blew up".to_string()))
        );
        let blocked: Result<(), Failed> =
            bridge.block_on_for(Duration::from_secs(5), async { panic!("boot") });
        assert_eq!(blocked, Err(Failed::Panicked("boot".to_string())));
        assert_eq!(
            Failed::Panicked("boot".to_string()).to_string(),
            "it panicked: boot"
        );
    }

    #[test]
    fn block_on_for_gives_up_at_its_limit() {
        let bridge = Bridge::new().unwrap();
        assert_eq!(
            bridge.block_on_for(Duration::from_secs(5), async { "ok" }),
            Ok("ok")
        );
        let never = bridge.block_on_for(Duration::from_millis(20), async {
            tokio::time::sleep(Duration::from_mins(1)).await;
        });
        assert_eq!(never, Err(Failed::TimedOut));
    }

    #[test]
    fn a_channel_ends_with_its_last_sender_and_refuses_once_unread() {
        use futures::StreamExt as _;
        let (tx, mut rx) = channel();
        let second = tx.clone();
        tx.send(1).unwrap();
        drop(tx);
        second.send(2).unwrap();
        assert_eq!(futures::executor::block_on(rx.next()), Some(1));
        assert_eq!(rx.try_next(), Some(2));
        assert_eq!(rx.try_next(), None, "empty, and a sender is left");
        let waiter = std::thread::spawn(move || futures::executor::block_on(rx.next()));
        std::thread::sleep(Duration::from_millis(20));
        drop(second);
        assert_eq!(
            waiter.join().unwrap(),
            None,
            "the last sender's drop wakes it"
        );

        let (tx, rx) = channel();
        drop(rx);
        assert_eq!(tx.send("late"), Err("late"), "nobody reads it");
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
