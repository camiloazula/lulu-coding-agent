//! Pins of the session's tick and the sidebar's light on its title.

use std::time::Duration;

use agent::AgentEvent;
use gpui::TestAppContext;

use super::{session_of, Session, Time};

/// The tick's period, as the window's.
const TICK: Duration = Duration::from_millis(80);

#[gpui::test]
fn the_light_starts_over_with_each_turn(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Moving, false);
    let tick = |cx: &mut TestAppContext| {
        session.read(cx, |session_view, _| {
            (session_view.ticker().tick(), session_view.ticker().light())
        })
    };
    assert_eq!(tick(cx), (0, Some(0)), "no turn, no tick");
    Session::wait(cx, TICK * 3);
    assert_eq!(tick(cx), (0, Some(0)), "the clock runs, nothing ticks");
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("first", cx);
    });
    Session::wait(cx, TICK);
    assert_eq!(tick(cx), (1, Some(1)));
    Session::wait(cx, TICK * 2);
    assert_eq!(tick(cx), (3, Some(3)));
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    Session::wait(cx, TICK * 3);
    assert_eq!(
        tick(cx),
        (3, Some(3)),
        "the next tick sees the end, and stops"
    );
    // The next turn's light starts at the title's first letter again.
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("second", cx);
    });
    assert_eq!(tick(cx), (3, Some(0)));
    Session::wait(cx, TICK * 2);
    assert_eq!(tick(cx), (5, Some(2)));
}

#[gpui::test]
fn a_held_clock_never_ticks(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("first", cx);
    });
    Session::wait(cx, TICK * 5);
    assert_eq!(
        session.read(cx, |session_view, _| (
            session_view.ticker().tick(),
            session_view.ticker().light()
        )),
        (0, None)
    );
    // A scripted window holds the light where a board wants it.
    session.update(cx, |session_view, _, _| session_view.hold_light(7));
    assert_eq!(
        session.read(cx, |session_view, _| session_view.ticker().light()),
        Some(7)
    );
}
