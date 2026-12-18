//! Pins of the Trace view's keys, pointer and search: the arrows walk the
//! cards, `enter` opens the one chosen, `esc` walks the plane's ladder; a
//! press on a card, on a turn's frame and on the ground; the wheel pans and
//! zooms with `⌘`; `+`, `-` and Fit; the search's hits in order and its
//! place words. Each read from the view's state, as the screenshot tests
//! read it.

use agent::turn::trace::NodeId;
use gpui::{
    AppContext as _, KeyDownEvent, Keystroke, Modifiers, ScrollDelta, ScrollWheelEvent,
    TestAppContext, TouchPhase,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::InputEvent as _;

use super::pane_frames::two_steps;
use super::{session_of, Session, Time};
use crate::views::test_support::settle;
use crate::views::trace::geometry::Zoom;
use crate::views::{CentreColumn, StepKey};

/// Two turns that ended, on the Trace view, drawn until its strip is laid.
fn traced(cx: &mut TestAppContext) -> Session {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    two_steps(&session, cx);
    session.update(cx, |session_view, _, cx| {
        session_view.set_view(CentreColumn::Trace, cx);
    });
    session.update(cx, |_, _, cx| cx.notify());
    session
}

/// Press `key` on the plane, as its keys reach it.
fn key(session: &Session, cx: &mut TestAppContext, key: &str) {
    let event = KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    session.update(cx, |session_view, window, cx| {
        session_view.trace_key(&event, window, cx);
    });
}

fn chosen(session: &Session, cx: &mut TestAppContext) -> Option<NodeId> {
    session.read(cx, |session_view, _| session_view.trace_state().chosen())
}

/// Every node of turn `turn`, in the trace's order.
fn nodes_of(session: &Session, cx: &mut TestAppContext, turn: usize) -> Vec<NodeId> {
    session.read(cx, |session_view, _| {
        session_view.trace_state().turns()[turn]
            .nodes
            .iter()
            .map(|node| node.id)
            .collect()
    })
}

/// The pane: open, and the step or page it shows.
fn pane(session: &Session, cx: &mut TestAppContext) -> (bool, Option<StepKey>) {
    session.read(cx, |session_view, _| {
        (session_view.pane_open(), session_view.pane_shown())
    })
}

#[gpui::test]
fn the_arrows_walk_the_cards_and_enter_opens_the_one_chosen(cx: &mut TestAppContext) {
    let session = traced(cx);
    assert_eq!(chosen(&session, cx), None);
    // Nothing chosen: an arrow chooses the card nearest the view's middle.
    key(&session, cx, "down");
    let first = chosen(&session, cx).expect("a card is chosen");
    let mut walked = vec![first];
    for arrow in ["down", "down", "up", "right", "left", "up"] {
        key(&session, cx, arrow);
        walked.push(chosen(&session, cx).expect("still a card"));
    }
    let (turn_one, turn_two) = (nodes_of(&session, cx, 0), nodes_of(&session, cx, 1));
    let place = |id: &NodeId| {
        turn_one
            .iter()
            .position(|node| node == id)
            .map(|at| (0, at))
            .or_else(|| {
                turn_two
                    .iter()
                    .position(|node| node == id)
                    .map(|at| (1, at))
            })
    };
    let places: Vec<_> = walked.iter().map(place).collect();
    assert_walked(&places);
    // The pane closed, `enter` opens the stop chosen in it.
    assert!(!pane(&session, cx).0);
    key(&session, cx, "enter");
    let (open, shown) = pane(&session, cx);
    assert!(open);
    let stop = session.read(cx, |session_view, _| {
        session_view
            .trace_state()
            .stop_of(walked[walked.len() - 1])
            .map(|stop| StepKey::of_stop(&stop))
    });
    assert_eq!(shown, stop);
}

/// The walk the arrows took, by turn and place in it.
fn assert_walked(places: &[Option<(usize, usize)>]) {
    assert!(places.iter().all(Option::is_some), "{places:?}");
    assert_eq!(
        places, WALKED,
        "the cards the arrows went to, by turn and place"
    );
}

/// Where the arrows go from the card nearest the middle: down, down, up,
/// right, left, up.
const WALKED: &[Option<(usize, usize)>] = &[
    Some((1, 0)),
    Some((1, 1)),
    Some((1, 3)),
    Some((1, 1)),
    Some((1, 2)),
    Some((1, 1)),
    Some((1, 0)),
];

#[gpui::test]
fn esc_closes_the_pane_then_the_choice_then_leaves_for_the_chat(cx: &mut TestAppContext) {
    let session = traced(cx);
    let node = nodes_of(&session, cx, 0)[1];
    session.update(cx, |session_view, window, cx| {
        session_view.press_node(node, 1, window, cx);
    });
    assert!(pane(&session, cx).0, "a press opens the pane beside");
    assert_eq!(chosen(&session, cx), Some(node));
    key(&session, cx, "escape");
    assert!(!pane(&session, cx).0, "the pane first");
    assert_eq!(chosen(&session, cx), Some(node));
    key(&session, cx, "escape");
    assert_eq!(chosen(&session, cx), None, "then the choice");
    assert_eq!(
        session.read(cx, |session_view, _| session_view.view()),
        CentreColumn::Trace
    );
    key(&session, cx, "escape");
    assert_eq!(
        session.read(cx, |session_view, _| session_view.view()),
        CentreColumn::Chat,
        "then the chat"
    );
}

#[gpui::test]
fn a_press_on_a_frame_chooses_its_end_and_a_click_on_the_ground_clears(cx: &mut TestAppContext) {
    let session = traced(cx);
    session.update(cx, |session_view, _, cx| session_view.press_frame(0, 1, cx));
    let (open, shown) = pane(&session, cx);
    assert!(open, "beside the plane, the turn's facts");
    assert_eq!(shown, Some(StepKey::Turn(0)));
    let end = chosen(&session, cx);
    assert!(end.is_some(), "the turn's end is the stop chosen");
    // A double click fits the turn.
    session.update(cx, |session_view, _, cx| session_view.press_frame(0, 2, cx));
    assert!(!session.read(cx, |session_view, _| session_view
        .trace_state()
        .is_following()));
    // A press on the ground that does not move is a click: the choice goes.
    let corner = cx
        .update_window(session.window.into(), |_, window, _| {
            let bounds = window.find("trace-plane").bounds();
            bounds.origin + gpui::point(gpui::px(8.), bounds.size.height - gpui::px(8.))
        })
        .unwrap();
    let modifiers = Modifiers::default();
    cx.update_window(session.window.into(), |_, window, cx| {
        let down = gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: corner,
            modifiers,
            click_count: 1,
            first_mouse: false,
        };
        window.dispatch_event(down.to_platform_input(), cx);
        let up = gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: corner,
            modifiers,
            click_count: 1,
        };
        window.dispatch_event(up.to_platform_input(), cx);
    })
    .unwrap();
    settle(cx);
    assert_eq!(chosen(&session, cx), None);
}

/// Turn the wheel on the plane by `dy` pixels, with `modifiers` held: a
/// throw of its own.
fn wheel(session: &Session, cx: &mut TestAppContext, dy: f32, modifiers: Modifiers) {
    cx.update_window(session.window.into(), |_, window, cx| {
        let at = window.find("trace-plane").bounds().center();
        let event = ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(dy))),
            modifiers,
            touch_phase: TouchPhase::Started,
        };
        window.dispatch_event(event.to_platform_input(), cx);
    })
    .unwrap();
    settle(cx);
}

fn zoom(session: &Session, cx: &mut TestAppContext) -> Zoom {
    session.read(cx, |session_view, _| session_view.trace_state().zoom())
}

#[gpui::test]
fn the_wheel_pans_and_with_cmd_zooms(cx: &mut TestAppContext) {
    let session = traced(cx);
    let before = session.read(cx, |session_view, _| session_view.trace_state().pan());
    wheel(&session, cx, -40., Modifiers::default());
    let after = session.read(cx, |session_view, _| session_view.trace_state().pan());
    let (before, after) = (before.unwrap(), after.unwrap());
    assert!((after.x - before.x).abs() < 0.01);
    assert!(
        (after.y - before.y + 40.).abs() < 0.01,
        "{before:?} {after:?}"
    );
    assert!(!session.read(cx, |session_view, _| session_view
        .trace_state()
        .is_following()));
    let near = zoom(&session, cx);
    let command = Modifiers {
        platform: true,
        ..Modifiers::default()
    };
    wheel(&session, cx, 400., command);
    assert_eq!(zoom(&session, cx), near, "none nearer than Near");
    wheel(&session, cx, -400., command);
    let one = zoom(&session, cx);
    assert_eq!(
        (near, one),
        (Zoom::Near, Zoom::Mid),
        "a throw far enough is a step"
    );
    wheel(&session, cx, -4., command);
    assert_eq!(zoom(&session, cx), one, "a small one is not yet");
}

#[gpui::test]
fn plus_minus_and_fit_step_the_zoom(cx: &mut TestAppContext) {
    let session = traced(cx);
    let start = zoom(&session, cx);
    key(&session, cx, "-");
    let farther = zoom(&session, cx);
    key(&session, cx, "=");
    assert_eq!(zoom(&session, cx), start, "a step back");
    key(&session, cx, "=");
    let nearer = zoom(&session, cx);
    assert_eq!(
        [start, farther, nearer],
        [Zoom::Near, Zoom::Mid, Zoom::Near],
        "no step nearer than Near"
    );
    key(&session, cx, "-");
    key(&session, cx, "-");
    assert_eq!(zoom(&session, cx), Zoom::Far);
    key(&session, cx, "-");
    assert_eq!(zoom(&session, cx), Zoom::Far, "none farther than Far");
    key(&session, cx, "0");
    assert!(!session.read(cx, |session_view, _| session_view
        .trace_state()
        .is_following()));
}

/// The search's place words, as its field shows them.
fn place_words(session: &Session, cx: &mut TestAppContext) -> Option<String> {
    cx.update_window(session.window.into(), |_, window, _| {
        window
            .try_find("trace-find-place")
            .and_then(|found| found.value().map(ToString::to_string))
    })
    .unwrap()
}

#[gpui::test]
fn the_search_goes_through_its_hits_in_order_and_says_where_it_is(cx: &mut TestAppContext) {
    let session = traced(cx);
    session.update(cx, |session_view, window, cx| {
        session_view.search_trace_for("cargo test", window, cx);
    });
    let runs: Vec<NodeId> = session.read(cx, |session_view, _| {
        session_view
            .trace_state()
            .turns()
            .iter()
            .flat_map(|turn| turn.find("cargo test"))
            .collect()
    });
    assert_eq!(runs.len(), 2, "a run in each turn");
    assert_eq!(chosen(&session, cx), Some(runs[0]));
    assert_eq!(place_words(&session, cx).as_deref(), Some("1 of 2"));
    session.update(cx, |session_view, _, cx| session_view.next_trace_hit(cx));
    assert_eq!(chosen(&session, cx), Some(runs[1]));
    assert_eq!(place_words(&session, cx).as_deref(), Some("2 of 2"));
    session.update(cx, |session_view, _, cx| session_view.next_trace_hit(cx));
    assert_eq!(
        chosen(&session, cx),
        Some(runs[0]),
        "the last round to the first"
    );
    session.update(cx, |session_view, window, cx| {
        session_view.search_trace_for("nothing like it", window, cx);
    });
    assert_eq!(place_words(&session, cx).as_deref(), Some("no matches"));
}
