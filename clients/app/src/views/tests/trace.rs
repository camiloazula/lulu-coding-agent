//! Pins of the Trace view on the session: the switch between the views,
//! what is chosen, and the plane following the turn until it is moved.

use gpui::TestAppContext;

use super::{session_of, Time};
use crate::views::CentreColumn;
use agent::turn::trace::NodeId;

#[gpui::test]
fn the_trace_switches_chooses_and_follows_until_it_is_moved(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let following = |cx: &mut TestAppContext| {
        session.read(cx, |session_view, _| {
            session_view.trace_state().is_following()
        })
    };
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("first", cx);
    });
    assert_eq!(
        session.read(cx, |session_view, _| session_view.view()),
        CentreColumn::Chat
    );
    session.update(cx, |session_view, _, cx| session_view.toggle_view(cx));
    assert_eq!(
        session.read(cx, |session_view, _| session_view.view()),
        CentreColumn::Trace
    );
    assert!(following(cx));
    // A pan: the reader moved it.
    session.update(cx, |session_view, _, cx| {
        session_view.pan_trace(0., -120., cx);
    });
    assert!(!following(cx));
    // A message sent follows again; so does the `Follow` chip.
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("second", cx);
    });
    assert!(following(cx));
    session.update(cx, |session_view, _, cx| {
        session_view.pan_trace(10., 10., cx);
    });
    assert!(!following(cx));
    session.update(cx, |session_view, _, cx| session_view.follow_trace_now(cx));
    assert!(following(cx));
    // A choice, and none.
    let chosen = session.update(cx, |session_view, _, _| {
        session_view.trace.choose(Some(NodeId(3)));
        let chosen = session_view.trace_state().chosen();
        session_view.trace.choose(None);
        (chosen, session_view.trace_state().chosen())
    });
    assert_eq!(chosen, (Some(NodeId(3)), None));
    // Back on the chat and to the trace: it opens again, following.
    session.update(cx, |session_view, _, cx| {
        session_view.pan_trace(10., 10., cx);
    });
    session.update(cx, |session_view, _, cx| {
        session_view.set_view(CentreColumn::Chat, cx);
    });
    assert_eq!(
        session.read(cx, |session_view, _| session_view.view()),
        CentreColumn::Chat
    );
    session.update(cx, |session_view, _, cx| {
        session_view.set_view(CentreColumn::Trace, cx);
    });
    assert!(following(cx));
}
