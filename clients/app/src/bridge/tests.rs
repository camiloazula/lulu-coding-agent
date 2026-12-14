//! The bridge: a burst in one batch, a run on another executor, panics, limits, channels.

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
