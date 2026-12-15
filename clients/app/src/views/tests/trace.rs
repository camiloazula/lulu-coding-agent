//! Pins of the Trace view on the session: the switch between the views,
//! what is chosen, and the plane following the turn until it is moved.

use gpui::TestAppContext;

use super::{session_of, Time};
use crate::views::CentreColumn;
use agent::turn::trace::NodeId;

#[gpui::test]
fn the_trace_switches_chooses_and_follows_until_it_is_moved(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let following =
        |cx: &mut TestAppContext| session.read(cx, |ws, _| ws.trace_state().is_following());
    session.update(cx, |ws, _, cx| ws.begin_turn("first", cx));
    assert_eq!(session.read(cx, |ws, _| ws.view()), CentreColumn::Chat);
    session.update(cx, |ws, _, cx| ws.toggle_view(cx));
    assert_eq!(session.read(cx, |ws, _| ws.view()), CentreColumn::Trace);
    assert!(following(cx));
    // A pan: the reader moved it.
    session.update(cx, |ws, _, cx| ws.pan_trace(0., -120., cx));
    assert!(!following(cx));
    // A message sent follows again; so does the `Follow` chip.
    session.update(cx, |ws, _, cx| ws.begin_turn("second", cx));
    assert!(following(cx));
    session.update(cx, |ws, _, cx| ws.pan_trace(10., 10., cx));
    assert!(!following(cx));
    session.update(cx, |ws, _, cx| ws.follow_trace_now(cx));
    assert!(following(cx));
    // A choice, and none.
    let chosen = session.update(cx, |ws, _, _| {
        ws.trace.choose(Some(NodeId(3)));
        let chosen = ws.trace_state().chosen();
        ws.trace.choose(None);
        (chosen, ws.trace_state().chosen())
    });
    assert_eq!(chosen, (Some(NodeId(3)), None));
    // Back on the chat and to the trace: it opens again, following.
    session.update(cx, |ws, _, cx| ws.pan_trace(10., 10., cx));
    session.update(cx, |ws, _, cx| ws.set_view(CentreColumn::Chat, cx));
    assert_eq!(session.read(cx, |ws, _| ws.view()), CentreColumn::Chat);
    session.update(cx, |ws, _, cx| ws.set_view(CentreColumn::Trace, cx));
    assert!(following(cx));
}
