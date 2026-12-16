//! Pins of what a notify (`cx.notify()`) draws again. The shell mounts the
//! session in front and the running line from their caches under the
//! window's root, so a notify to one draws that one, as
//! `tests/screenshots/run_line.rs` and `sidebar.rs` count it on macOS. The
//! test platform draws a window at the end of each update that notified
//! something in it.

use std::time::Duration;

use gpui::TestAppContext;

use super::{settle, window_of, Opened};
use crate::clock::Clock;

/// How many times the shell, the session in front and the running line
/// have been drawn.
fn counts(opened: &Opened, cx: &mut TestAppContext) -> (u64, u64, u64) {
    opened.read(cx, |shell, cx| {
        (
            shell.renders(),
            opened.sessions[0].read(cx).renders(),
            shell.views().run_line().read(cx).renders(),
        )
    })
}

/// Let a tick (80 ms) pass on the test platform's clock.
fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(80));
    settle(cx);
}

/// Start a turn in the session `at` on a clock that moves, so it ticks.
fn run_turn(opened: &Opened, cx: &mut TestAppContext, at: usize) {
    cx.update(|cx| {
        opened.sessions[at].update(cx, |session_view, cx| {
            session_view.ticker.set_clock(Clock::Wall);
            session_view.conversation.set_clock(Clock::Wall);
            session_view.begin_turn("first", cx);
        });
    });
    settle(cx);
}

#[gpui::test]
fn a_notify_to_the_shell_draws_the_shell_and_not_the_session(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &[(0, None)]);
    let (shell, session, line) = counts(&opened, cx);
    opened.update(cx, |_, _, cx| cx.notify());
    assert_eq!(counts(&opened, cx), (shell + 1, session, line));
    opened.update(cx, |_, _, cx| cx.notify());
    assert_eq!(counts(&opened, cx), (shell + 2, session, line));
}

/// The shell is on the way from the window's root to the session, so it is
/// drawn with it; the running line follows the session, and is too.
#[gpui::test]
fn a_notify_to_the_session_draws_it_once(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &[(0, None)]);
    let (shell, session, line) = counts(&opened, cx);
    cx.update(|cx| opened.sessions[0].update(cx, |_, cx| cx.notify()));
    settle(cx);
    assert_eq!(counts(&opened, cx), (shell + 1, session + 1, line + 1));
    settle(cx);
    assert_eq!(counts(&opened, cx), (shell + 1, session + 1, line + 1));
}

/// The session in front is drawn once at each tick of its turn, with the
/// shell and the line over it. A session behind ticks and draws neither it
/// nor the one in front: the shell, for its row's light, at most once a
/// tick.
#[gpui::test]
fn a_tick_draws_the_session_in_front_once_and_one_behind_not_at_all(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &[(0, None)]);
    run_turn(&opened, cx, 0);
    for _ in 0..3 {
        let (shell, session, line) = counts(&opened, cx);
        tick(cx);
        assert_eq!(counts(&opened, cx), (shell + 1, session + 1, line + 1));
    }
    let opened = window_of(cx, &[&[]], &[(0, None), (0, None)]);
    run_turn(&opened, cx, 0);
    let front =
        |cx: &mut TestAppContext| opened.read(cx, |_, cx| opened.sessions[1].read(cx).renders());
    let behind =
        |cx: &mut TestAppContext| opened.read(cx, |_, cx| opened.sessions[0].read(cx).renders());
    let (shell, in_front, back) = (counts(&opened, cx).0, front(cx), behind(cx));
    let ticks = opened.read(cx, |_, cx| opened.sessions[0].read(cx).ticker().tick());
    for _ in 0..3 {
        tick(cx);
    }
    assert_eq!(
        opened.read(cx, |_, cx| opened.sessions[0].read(cx).ticker().tick()),
        ticks + 3
    );
    assert_eq!((front(cx), behind(cx)), (in_front, back));
    assert!(counts(&opened, cx).0 <= shell + 3);
}
