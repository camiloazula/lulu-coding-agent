//! The bridge under GPUI's test scheduler, which is deterministic only while
//! every wake of the window's tasks comes from the thread it runs on: a value
//! the agent's runtime sends while the window waits for it reaches the window
//! through `bridge::settle`, never as a wake from a `lulu-agent` thread. Each
//! test makes the window wait first and the runtime send after, so a bridge
//! that woke the window from the runtime fails here every run (the scheduler
//! reports "Your test is not deterministic" as the test ends), not now and then
//! in a board.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test fails by panicking"
)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::TestAppContext;
use lulu_app::bridge::{self, Bridge};

/// `run_until_parked` with what the runtime sent delivered.
#[allow(
    clippy::disallowed_methods,
    reason = "the one call, with the runtime's wakes delivered"
)]
fn settle(cx: &TestAppContext) {
    bridge::settle(|| cx.run_until_parked());
}

/// Settle until `done`, for at most five seconds: the runtime's threads run on
/// the real clock.
fn settle_until(cx: &TestAppContext, what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    loop {
        settle(cx);
        if done() {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn a_value_sent_on_the_runtime_waits_for_the_windows_thread(cx: &mut TestAppContext) {
    let bridge = Bridge::new().unwrap();
    let (tx, mut rx) = bridge::channel::<u32>();
    let got = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&got);
    cx.spawn(async move |_| {
        while let Some(value) = rx.next().await {
            seen.borrow_mut().push(Some(value));
        }
        seen.borrow_mut().push(None);
    })
    .detach();
    settle(cx);
    assert!(got.borrow().is_empty(), "the window waits");

    // Sent, then closed, on a `lulu-agent` thread; this thread waits for it on
    // the runtime, not on GPUI's scheduler.
    bridge
        .block_on_for(Duration::from_secs(5), async move {
            tx.send(7).unwrap();
            drop(tx);
        })
        .unwrap();
    assert!(
        got.borrow().is_empty(),
        "nothing ran off the window's thread"
    );
    settle(cx);
    assert_eq!(*got.borrow(), [Some(7), None]);
}

#[gpui::test]
fn a_bridged_call_and_a_forwarded_stream_land_on_the_windows_thread(cx: &mut TestAppContext) {
    let bridge = Bridge::new().unwrap();
    let (open, gate) = tokio::sync::oneshot::channel::<()>();
    let answer = bridge.run(async move {
        let _ = gate.await;
        40 + 2
    });
    let (source_tx, source) = tokio::sync::mpsc::channel(4);
    let mut events = bridge.forward(source, |n: u32| n * 10);

    let got = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&got);
    cx.spawn(async move |_| {
        let answer = answer.await.unwrap();
        seen.borrow_mut().push(answer);
        while let Some(event) = events.next().await {
            seen.borrow_mut().push(event);
        }
    })
    .detach();
    settle(cx);
    assert!(got.borrow().is_empty(), "the window waits for the call");

    open.send(()).unwrap();
    settle_until(cx, "the call to land", || got.borrow().len() == 1);
    source_tx.blocking_send(1).unwrap();
    source_tx.blocking_send(2).unwrap();
    settle_until(cx, "the events to land", || got.borrow().len() == 3);
    assert_eq!(*got.borrow(), [42, 10, 20]);
}
