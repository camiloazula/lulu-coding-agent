//! Pins of what a frame of the Trace view and of the transcript writes:
//! the plane laid out and placed, its keyboard and search field made, the
//! strip's lanes read, a span marked cleared when a node outside it is
//! chosen, and the rows measured at the size in force. A second frame with
//! nothing changed writes nothing.

use agent::turn::trace::NodeId;
use gpui::TestAppContext;

use super::pane_frames::two_steps;
use super::{session_of, Session, Time};
use crate::theme::TextSize;
use crate::views::trace::geometry::Pan;
use crate::views::trace::timeline::{Point, Range};
use crate::views::CentreColumn;

/// What a frame of the Trace view may write, as the view holds it after
/// the frame: the plane laid out (by its address), where it is, whether
/// its keyboard and its search were made, the strip's lanes (by their
/// addresses), the span marked, and how many frames have been drawn.
#[derive(Debug, PartialEq)]
struct TraceWrites {
    plane: Option<usize>,
    pan: Option<Pan>,
    handles: [bool; 2],
    lanes: Vec<usize>,
    marked: Option<Range>,
    renders: u64,
}

fn written(session: &Session, cx: &mut TestAppContext) -> TraceWrites {
    session.read(cx, |session_view, _| {
        let trace = session_view.trace_state();
        TraceWrites {
            plane: trace
                .plane()
                .map(|plane| std::rc::Rc::as_ptr(&plane).addr()),
            pan: trace.pan(),
            handles: trace.handles_made(),
            lanes: trace.strip_lanes(),
            marked: trace.marked(),
            renders: session_view.renders(),
        }
    })
}

/// Draw one frame with nothing changed, and what it wrote.
fn frame(session: &Session, cx: &mut TestAppContext) -> TraceWrites {
    session.update(cx, |_, _, cx| cx.notify());
    written(session, cx)
}

/// One frame more than `before`, and the rest the same.
fn once_more(before: &TraceWrites) -> TraceWrites {
    TraceWrites {
        lanes: before.lanes.clone(),
        renders: before.renders + 1,
        ..*before
    }
}

/// Two turns that ended, on the Trace view.
fn two_turns_traced(cx: &mut TestAppContext) -> Session {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    two_steps(&session, cx);
    session.update(cx, |session_view, _, cx| {
        session_view.set_view(CentreColumn::Trace, cx);
    });
    session
}

/// The first node of turn `turn`, as the plane last read it.
fn node_of(session: &Session, cx: &mut TestAppContext, turn: usize) -> NodeId {
    session.read(cx, |session_view, _| {
        session_view.trace_state().turns()[turn].nodes[0].id
    })
}

#[gpui::test]
fn the_planes_frame_writes_once(cx: &mut TestAppContext) {
    let session = two_turns_traced(cx);
    let first = written(&session, cx);
    assert!(first.plane.is_some(), "the plane is laid out");
    assert!(first.pan.is_some(), "and placed");
    assert_eq!(first.handles, [true, true], "its keys and its search");
    assert_eq!(first.marked, None);
    // The strip reads its lanes once the plane's view has been measured,
    // which the first frame does as it draws, asking for no frame.
    assert_eq!(first.lanes.len(), 0, "no view measured yet");
    let second = frame(&session, cx);
    assert_eq!(second.plane, first.plane, "the layout is kept");
    assert_eq!(second.lanes.len(), 2, "a turn's lanes each");
    let third = frame(&session, cx);
    assert_eq!(third, once_more(&second));
    assert_eq!(frame(&session, cx), once_more(&third));
}

#[gpui::test]
fn a_node_chosen_outside_the_span_clears_it_at_the_next_frame(cx: &mut TestAppContext) {
    let session = two_turns_traced(cx);
    let (first, second) = (node_of(&session, cx, 0), node_of(&session, cx, 1));
    // The first turn, whole, marked with its first node chosen.
    let span = |session: &Session, cx: &mut TestAppContext| {
        session.update(cx, |session_view, _, cx| {
            session_view.trace.choose(Some(first));
            session_view.trace.mark_span(
                Point { turn: 0, share: 0. },
                Point { turn: 0, share: 1. },
                Some(first),
            );
            cx.notify();
        });
    };
    span(&session, cx);
    let marked = written(&session, cx);
    assert!(marked.marked.is_some());
    assert_eq!(frame(&session, cx), once_more(&marked));
    // Another node of the same turn ran in it: the span stays.
    session.update(cx, |session_view, _, cx| {
        let inside = session_view.trace_state().turns()[0].nodes[1].id;
        session_view.trace.choose(Some(inside));
        cx.notify();
    });
    assert!(written(&session, cx).marked.is_some(), "a node inside");
    // A node of the second turn did not: the frame that draws the choice
    // clears it, and no frame after writes it again.
    span(&session, cx);
    session.update(cx, |session_view, _, cx| {
        session_view.trace.choose(Some(second));
        cx.notify();
    });
    let cleared = written(&session, cx);
    assert_eq!(cleared.marked, None, "a node outside");
    assert_eq!(frame(&session, cx), once_more(&cleared));
}

/// The text size the transcript's rows were last measured at, and the
/// frames drawn.
fn measured(session: &Session, cx: &mut TestAppContext) -> (Option<TextSize>, u64) {
    session.read(cx, |session_view, _| {
        (
            session_view.transcript.measured_size(),
            session_view.renders(),
        )
    })
}

#[gpui::test]
fn the_transcript_measures_at_the_size_in_force_once(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    session.update(cx, |_, _, cx| cx.notify());
    let (size, renders) = measured(&session, cx);
    assert_eq!(size, Some(TextSize::DEFAULT));
    session.update(cx, |_, _, cx| cx.notify());
    assert_eq!(measured(&session, cx), (size, renders + 1));
    // A new size: taken by the next frame, and kept.
    let larger = TextSize::clamped(TextSize::DEFAULT.px() + 2);
    cx.update(|cx| {
        let look = crate::theme::look(cx).clone().with_size(larger);
        crate::theme::apply(look, None, cx);
    });
    session.update(cx, |_, _, cx| cx.notify());
    let (now, at) = measured(&session, cx);
    assert_eq!(now, Some(larger));
    session.update(cx, |_, _, cx| cx.notify());
    assert_eq!(measured(&session, cx), (now, at + 1));
}
