//! The column's navigators (`docs/design/app.md` §7, §16): the turn rail at
//! the conversation's right edge on a session of several turns, under the
//! pointer with its caption, and as a window of a long session, where it is,
//! what a press and a drag do, what it keeps clear of and what its dots say;
//! and the timeline across the Trace view's top, which takes the rail's
//! place there, its window and what a press and a drag on it do.
use std::path::Path;

use agent::turn::trace::Lanes;
use agent::AgentEvent;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Bounds, Entity, HeadlessAppContext, Pixels, WindowHandle};
use lulu_app::views::{CentreColumn, SessionView, Tab};

use super::boards::{capture, done, open, play, repo, run, text, wait, Beat};
use super::trace::{
    answered, asks_to_run, bounds_of, called, calls_turn, click, draft, has, label_of, render,
    request, running_turn, short_turn, value_of,
};

#[path = "rail/navigator_boards.rs"]
mod navigator_boards;
#[path = "rail/timeline.rs"]
mod timeline;
pub(crate) use navigator_boards::*;
pub(crate) use timeline::*;

/// A turn that failed: its request wrote a line, then the model's server
/// went away.
fn failed_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(500),
        Beat::Events(vec![text("Reading the card first.")]),
        wait(700),
        Beat::Events(vec![
            AgentEvent::Error {
                message: "the model's server went away".to_string(),
                source: agent::AgentErrorSource::Run,
            },
            AgentEvent::TurnIdle,
        ]),
    ]
}

/// The five prompts of [`session`], in order.
const PROMPTS: [&str; 5] = [
    "explain the turn reducer",
    "run the shell card tests",
    "tidy the shell card's words everywhere they are said",
    "explain it again, shorter",
    "and run the tests once more, with the fixture",
];

/// A window `width` wide on a held clock with five turns: two that ended, one
/// that failed, one that ended, and one that runs, on the conversation.
fn session(cx: &mut HeadlessAppContext, width: f32) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open(cx, width, repo(), &mut session_view);
    let session_view = session_view.unwrap();
    let turns = [
        short_turn(),
        calls_turn(),
        failed_turn(),
        short_turn(),
        running_turn(),
    ];
    for (prompt, beats) in PROMPTS.into_iter().zip(turns) {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        play(cx, handle, &session_view, beats);
    }
    render(cx, handle);
    (handle, session_view)
}

fn view(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    on: CentreColumn,
) {
    cx.update(|cx| session_view.update(cx, |session_view, cx| session_view.set_view(on, cx)));
    render(cx, handle);
}

/// The turn the rail marks as current.
fn current(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> usize {
    cx.update(|cx| {
        session_view
            .read(cx)
            .rail_state()
            .seen()
            .expect("drawn")
            .current
    })
}

/// The colour `colour` is, as the bytes a picture holds.
fn rgb(colour: lulu_app::theme::Colour) -> [u8; 3] {
    let channels = colour.to_rgb();
    [channels.r, channels.g, channels.b].map(|channel| (channel * 255.).round() as u8)
}

/// A dot's colour is `want`, within what the anti-aliased circle's middle and
/// the rounding move.
fn assert_within(got: [u8; 3], want: [u8; 3], what: &str) {
    let off = got
        .iter()
        .zip(want)
        .map(|(left, right)| left.abs_diff(right))
        .max();
    assert!(off <= Some(3), "{what}: drawn {got:?}, want {want:?}");
}

/// How many turns the long board's session has.
const LONG: usize = 140;

/// A window on `LONG` short turns that ended, on the conversation.
fn long_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open(cx, 1440., repo(), &mut session_view);
    let session_view = session_view.unwrap();
    for turn in 0..LONG {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.begin_turn(&format!("question {}", turn + 1), cx);
                let mut events = vec![request(1), text("An answer."), answered(1, 900, 20, 0, 100)];
                events.extend(done(900, 20));
                session_view.apply_events(events, cx);
            });
        });
    }
    render(cx, handle);
    (handle, session_view)
}

/// What the pointer does at `at`: a move (with the left button held or
/// not), a press, a release.
#[derive(Clone, Copy)]
enum Pointer {
    Move(bool),
    Down,
    Up,
}

/// Send the pointer's `act` at `at` (window pixels) and draw a frame.
fn pointer(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    act: Pointer,
    at: gpui_kit::Point<Pixels>,
) {
    use gpui_kit::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    cx.update_window(handle.into(), |_, window, cx| {
        let input = match act {
            Pointer::Move(held) => MouseMoveEvent {
                position: at,
                pressed_button: held.then_some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            Pointer::Down => MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            Pointer::Up => MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
        };
        window.dispatch_event(input, cx);
        window.render_frame(cx);
    })
    .unwrap();
}
