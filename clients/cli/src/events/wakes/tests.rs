//! How long the loop sleeps: `next_tick` read at stated instants.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::next_tick;
use crate::app::App;
use crate::tui::FRAME_MS;

fn app() -> App {
    App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        vec![],
    )
}

#[test]
fn the_tick_is_slow_idle_fast_streaming_and_shrinks_to_a_due_reflow() {
    let ms = Duration::from_millis;
    let now = Instant::now();
    let mut app = app();
    assert_eq!(next_tick(&app, now), ms(500), "idle");

    app.conversation.reflow.schedule(Some(100));
    let deadline = app.conversation.reflow.pending_until().unwrap();
    let before = |by: Duration| deadline.checked_sub(by).unwrap();
    let rows = [
        (
            before(ms(1_000)),
            ms(500),
            "a reflow further off than the tick",
        ),
        (before(ms(25)), ms(25), "a reflow sooner than the tick"),
        (
            before(Duration::from_micros(10)),
            ms(1),
            "never under a millisecond",
        ),
        (deadline, ms(0), "a reflow due"),
        (
            deadline.checked_add(ms(5)).unwrap(),
            ms(0),
            "a reflow past due",
        ),
    ];
    for (at, tick, case) in rows {
        assert_eq!(next_tick(&app, at), tick, "{case}");
    }

    app.start_turn("hello".to_string(), None);
    let frame = ms(FRAME_MS);
    assert_eq!(next_tick(&app, before(ms(1_000))), frame, "streaming");
    assert_eq!(
        next_tick(&app, before(ms(25))),
        ms(25),
        "streaming, a reflow sooner"
    );
    app.conversation.reflow.clear_pending();
    assert_eq!(next_tick(&app, now), frame, "streaming, no reflow");
}
