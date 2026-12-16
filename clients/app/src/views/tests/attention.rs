//! Pins of what the session asks of your attention: a turn that ends while
//! you are not looking is done until you look.

use agent::AgentEvent;
use gpui::TestAppContext;

use super::{session_of, Time};
use crate::directory::SessionActivity;
use crate::views::test_support::question;

#[gpui::test]
fn a_turn_that_ends_unseen_is_done_until_looked_at(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let state = |cx: &mut TestAppContext| {
        session.read(cx, |session_view, _| {
            (session_view.state(), session_view.attention().unseen())
        })
    };
    assert!(
        session.read(cx, |session_view, _| session_view.attention().is_looking()),
        "a view starts looked at"
    );
    assert_eq!(state(cx), (SessionActivity::Idle, 0));
    // Looked at, a turn that ends is idle.
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("first", cx);
    });
    assert_eq!(state(cx), (SessionActivity::Running, 0));
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    assert_eq!(state(cx), (SessionActivity::Idle, 0));
    // Not looked at: a question waits, and each turn that ends counts.
    session.update(cx, |session_view, _, cx| {
        session_view.set_looking(false, cx);
    });
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("second", cx);
    });
    assert!(session.read(cx, |session_view, _| session_view
        .attention()
        .active_at()
        .is_some()));
    session.apply(cx, vec![question(1, "cargo test")]);
    assert_eq!(state(cx), (SessionActivity::Waiting, 0));
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    assert_eq!(state(cx), (SessionActivity::Done, 1));
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("third", cx);
    });
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    assert_eq!(state(cx), (SessionActivity::Done, 2));
    // Looking clears it.
    session.update(cx, |session_view, _, cx| session_view.set_looking(true, cx));
    assert_eq!(state(cx), (SessionActivity::Idle, 0));
}
