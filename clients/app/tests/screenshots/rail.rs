//! The turn rail's boards and flows (`docs/design/app.md` §7, §15, §16):
//! the rail at the centre column's right edge on a session of several turns,
//! in the Trace view and in the conversation, under the pointer with its
//! caption, and as a window of a long session; where it is, what a press and
//! a drag do, what it keeps clear of and what its ticks say.

use std::path::Path;

use agent::AgentEvent;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Bounds, Entity, HeadlessAppContext, Pixels, WindowHandle};
use lulu_app::views::{Tab, View, Workspace};

use super::boards::{capture, done, open, play, repo, run, text, wait, Beat};
use super::trace::{
    answered, asks_to_run, bounds_of, called, calls_turn, click, draft, has, label_of, render,
    request, running_turn, selected, short_turn, value_of,
};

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
fn session(cx: &mut HeadlessAppContext, width: f32) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open(cx, width, repo(), &mut ws);
    let ws = ws.unwrap();
    let turns = [
        short_turn(),
        calls_turn(),
        failed_turn(),
        short_turn(),
        running_turn(),
    ];
    for (prompt, beats) in PROMPTS.into_iter().zip(turns) {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
        play(cx, handle, &ws, beats);
    }
    render(cx, handle);
    (handle, ws)
}

fn view(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, ws: &Entity<Workspace>, on: View) {
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(on, cx)));
    render(cx, handle);
}

/// The turn the rail marks as current.
fn current(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> usize {
    cx.update(|cx| ws.read(cx).rail_state().seen().expect("drawn").current)
}

fn centre(bounds: Bounds<Pixels>) -> gpui_kit::Point<Pixels> {
    bounds.center()
}

/// Trace: the rail at the plane's right edge on five turns, the last
/// running (`accent`, the current one, longer) and the third failed (`err`).
pub(crate) fn trace_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, 1440.);
    view(&mut cx, handle, &ws, View::Trace);
    assert!(has(&mut cx, handle, "turn-rail"));
    for turn in 0..5usize {
        assert!(has(&mut cx, handle, ("rail-tick", turn)), "{turn}");
    }
    assert_eq!(value_of(&mut cx, handle, ("rail-tick", 2usize)), "failed");
    assert_eq!(value_of(&mut cx, handle, ("rail-tick", 4usize)), "running");
    assert_eq!(
        selected(&mut cx, handle, ("rail-tick", 4usize)),
        Some(true),
        "the plane opens on the last turn"
    );
    let (running, done) = (
        bounds_of(&mut cx, handle, ("rail-tick", 4usize)),
        bounds_of(&mut cx, handle, ("rail-tick", 0usize)),
    );
    assert!(
        running.size.width > done.size.width,
        "the current one longer"
    );
    assert_eq!(running.right(), done.right(), "right ends aligned");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-rail-trace", dark),
    );
}

/// The rail under the pointer: its ground, every tick grown, and the
/// caption of the failed turn beside its tick.
pub(crate) fn caption_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, 1440.);
    view(&mut cx, handle, &ws, View::Trace);
    let before = bounds_of(&mut cx, handle, ("rail-tick", 0usize));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 2usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(cx.update(|cx| ws.read(cx).rail_state().is_hovered()));
    assert!(has(&mut cx, handle, "rail-caption"));
    assert_eq!(
        label_of(&mut cx, handle, "rail-caption"),
        "Turn 3 · 1.2s · failed",
        "the SDK's title (no tokens for a turn that read none) and that it failed"
    );
    assert_eq!(value_of(&mut cx, handle, "rail-caption"), PROMPTS[2]);
    let after = bounds_of(&mut cx, handle, ("rail-tick", 0usize));
    assert!(after.size.width > before.size.width, "every tick grows");
    assert_eq!(after.top(), before.top(), "and stays where it was");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-rail-caption", dark),
    );
}

/// Chat: the same session on the conversation, the rail in the same place.
pub(crate) fn chat_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, 1440.);
    assert!(has(&mut cx, handle, "transcript"));
    assert!(has(&mut cx, handle, "turn-rail"));
    assert_eq!(current(&mut cx, &ws), 4, "the list ends on the last turn");
    assert_eq!(value_of(&mut cx, handle, ("rail-tick", 2usize)), "failed");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-rail-chat", dark),
    );
}

/// How many turns the long board's session has.
const LONG: usize = 140;

/// A window on `LONG` short turns that ended, on the conversation.
fn long_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open(cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    for turn in 0..LONG {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.begin_turn(&format!("question {}", turn + 1), cx);
                let mut events = vec![request(1), text("An answer."), answered(1, 900, 20, 0, 100)];
                events.extend(done(900, 20));
                ws.apply_events(events, cx);
            });
        });
    }
    render(cx, handle);
    (handle, ws)
}

/// Long: a session of many turns on the plane, the rail a window of 41 of
/// them round the turn gone to in the middle of the session, both ends
/// fading.
/// (On the plane: a list scrolled by a press shows its scrollbar for a time
/// the held clock does not hold.)
pub(crate) fn long_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = long_session(&mut cx);
    view(&mut cx, handle, &ws, View::Trace);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.go_to_turn(LONG / 2, cx)));
    render(&mut cx, handle);
    let layout = cx.update(|cx| ws.read(cx).rail_state().layout().expect("drawn"));
    assert_eq!(
        layout.shown.len(),
        lulu_app::views::rail::WINDOW,
        "a window: {:?}",
        layout.shown
    );
    assert!(layout.shown.contains(&(LONG / 2)));
    assert!(
        layout.shown.start > 0 && layout.shown.end < LONG,
        "both ends open"
    );
    assert_eq!(layout.fade(layout.shown.start), Some(0));
    assert_eq!(current(&mut cx, &ws), LONG / 2, "the turn gone to");
    assert!(
        !has(&mut cx, handle, ("rail-tick", 0usize)),
        "out of the window"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-rail-long", dark),
    );
}

/// The rail's boards, in `dark` or light.
pub(crate) fn boards(context: fn() -> HeadlessAppContext, out: &Path, dark: bool) {
    trace_board(context(), out, dark);
    caption_board(context(), out, dark);
    chat_board(context(), out, dark);
    long_board(context(), out, dark);
}

/// One turn has no rail, in either view; a second brings it, in both, in
/// the same place.
pub(crate) fn it_comes_with_a_second_turn_and_stays_put(mut cx: HeadlessAppContext) {
    let mut ws = None;
    let handle = open(&mut cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(PROMPTS[0], cx)));
    play(&mut cx, handle, &ws, short_turn());
    render(&mut cx, handle);
    assert!(!has(&mut cx, handle, "turn-rail"), "one turn, on the chat");
    view(&mut cx, handle, &ws, View::Trace);
    assert!(!has(&mut cx, handle, "turn-rail"), "one turn, on the plane");
    view(&mut cx, handle, &ws, View::Chat);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(PROMPTS[1], cx)));
    play(&mut cx, handle, &ws, short_turn());
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "turn-rail"), "two turns, on the chat");
    let chat = bounds_of(&mut cx, handle, "turn-rail");
    let tick = bounds_of(&mut cx, handle, ("rail-tick", 0usize));
    view(&mut cx, handle, &ws, View::Trace);
    assert!(has(&mut cx, handle, "turn-rail"), "two turns, on the plane");
    assert_eq!(
        bounds_of(&mut cx, handle, "turn-rail"),
        chat,
        "it did not move"
    );
    let on_plane = bounds_of(&mut cx, handle, ("rail-tick", 0usize));
    assert_eq!(
        (on_plane.top(), on_plane.right()),
        (tick.top(), tick.right())
    );
}

/// A press on a tick goes to its turn and stops following, in Trace and on
/// the chat; a drag scrubs; the press pans nothing, chooses nothing and
/// leaves the keyboard where it was.
pub(crate) fn a_press_goes_to_its_turn_and_a_drag_scrubs(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = session(&mut cx, 1440.);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("half a mess", cx);
    })
    .unwrap();
    assert_eq!(
        draft(&mut cx, &ws),
        "half a mess",
        "the composer has the keyboard"
    );

    // Trace: the frame comes into view, its top under the controls.
    view(&mut cx, handle, &ws, View::Trace);
    cx.update(|cx| assert!(ws.read(cx).trace_state().is_following()));
    click(&mut cx, handle, ("rail-tick", 0usize));
    cx.update(|cx| {
        let ws = ws.read(cx);
        let state = ws.trace_state();
        assert!(!state.is_following(), "it stopped following");
        assert!(!state.is_panning());
        assert_eq!(state.chosen(), None, "no node chosen");
        assert_eq!(state.marked_turn(), None);
        assert!(!ws.pane_open());
    });
    let (frame, plane, zoom) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
        bounds_of(&mut cx, handle, "trace-zoom"),
    );
    assert!(
        frame.top() >= zoom.bottom() && frame.top() < plane.top() + px(80.),
        "its top in the safe part: {frame:?} under {zoom:?}"
    );
    assert_eq!(current(&mut cx, &ws), 0);
    assert_eq!(selected(&mut cx, handle, ("rail-tick", 0usize)), Some(true));
    cx.update_window(handle.into(), |_, window, cx| window.input("ge", cx))
        .unwrap();
    assert_eq!(draft(&mut cx, &ws), "half a messge", "the keyboard stayed");

    // A drag along the rail shows each turn under the pointer.
    let (from, to) = (
        centre(bounds_of(&mut cx, handle, ("rail-tick", 0usize))),
        centre(bounds_of(&mut cx, handle, ("rail-tick", 3usize))),
    );
    cx.update_window(handle.into(), |_, window, cx| window.drag(from, to, cx))
        .unwrap();
    render(&mut cx, handle);
    assert_eq!(current(&mut cx, &ws), 3, "scrubbed to the fourth turn");
    let frame = bounds_of(&mut cx, handle, ("trace-frame", 3usize));
    assert!(frame.top() >= zoom.bottom() && frame.top() < plane.bottom());
    cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        assert_eq!(state.chosen(), None);
        assert!(!state.is_panning());
    });
    // Panned by hand, the middle is current again.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.pan_trace(0., -40., cx)));
    render(&mut cx, handle);
    cx.update(|cx| {
        let ws = ws.read(cx);
        let seen = ws.rail_state().seen().unwrap();
        assert!(seen.on_screen.contains(&seen.current));
    });

    // The chat: a press goes to the turn's row, here where all of it is in
    // view; the drag scrubs.
    view(&mut cx, handle, &ws, View::Chat);
    click(&mut cx, handle, ("rail-tick", 1usize));
    assert_eq!(current(&mut cx, &ws), 1);
    let (from, to) = (
        centre(bounds_of(&mut cx, handle, ("rail-tick", 1usize))),
        centre(bounds_of(&mut cx, handle, ("rail-tick", 3usize))),
    );
    cx.update_window(handle.into(), |_, window, cx| window.drag(from, to, cx))
        .unwrap();
    render(&mut cx, handle);
    assert_eq!(current(&mut cx, &ws), 3, "scrubbed on the chat");
    assert_eq!(
        draft(&mut cx, &ws),
        "half a messge",
        "nothing typed or taken"
    );

    // A session longer than the view: the list scrolls to the turn's row
    // and stops following the end; the turn stays current until the reader
    // scrolls.
    let (handle, ws) = long_session(&mut cx);
    let list = cx.update(|cx| ws.read(cx).transcript.list().clone());
    cx.update(|cx| assert!(list.read(cx).is_following_tail()));
    let shown = cx.update(|cx| ws.read(cx).rail_state().layout().unwrap().shown);
    let turn = shown.start + 10;
    click(&mut cx, handle, ("rail-tick", turn));
    cx.update(|cx| assert!(!list.read(cx).is_following_tail(), "it stopped following"));
    assert_eq!(current(&mut cx, &ws), turn);
    let row = bounds_of(&mut cx, handle, "transcript");
    assert!(has(&mut cx, handle, ("rail-tick", turn)));
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "transcript",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-200.))),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    let seen = cx.update(|cx| ws.read(cx).rail_state().seen().unwrap());
    assert!(
        seen.on_screen.contains(&seen.current),
        "{seen:?} in {row:?}"
    );
    assert_ne!(seen.current, turn, "scrolled away: the middle again");
}

/// The rail keeps clear of the pane's resize edge (which still resizes),
/// the list's scrollbar, the zoom control and the `Follow` chip.
pub(crate) fn it_keeps_clear_of_the_edges_and_the_controls(mut cx: HeadlessAppContext) {
    let (handle, ws) = session(&mut cx, 1440.);
    let list = bounds_of(&mut cx, handle, "transcript");
    let rail = bounds_of(&mut cx, handle, "turn-rail");
    let bar = gpui_kit::component::scroll::Scrollbar::width();
    assert!(
        rail.right() <= list.right() - bar,
        "clear of the scrollbar: {rail:?} in {list:?}"
    );
    // The pane beside: the rail stays left of its edge, which resizes.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_pane(Tab::Changes, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    let (rail, edge) = (
        bounds_of(&mut cx, handle, "turn-rail"),
        bounds_of(&mut cx, handle, "pane-edge"),
    );
    assert!(rail.right() < edge.left(), "{rail:?} before {edge:?}");
    let width = cx.update(|cx| ws.read(cx).pane_width());
    super::sidebar::drag_edge(&mut cx, handle, "pane-edge", edge.left().as_f32() - 60., 1);
    let after = cx.update(|cx| ws.read(cx).pane_width());
    assert!(after > width, "the edge still resizes: {width} to {after}");
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.close_pane(window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    // Trace: under the zoom control, over the `Follow` chip.
    view(&mut cx, handle, &ws, View::Trace);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.pan_trace(0., 1_400., cx)));
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "trace-follow"));
    let (rail, zoom, follow) = (
        bounds_of(&mut cx, handle, "turn-rail"),
        bounds_of(&mut cx, handle, "trace-zoom"),
        bounds_of(&mut cx, handle, "trace-follow"),
    );
    assert!(rail.top() > zoom.bottom(), "{rail:?} under {zoom:?}");
    assert!(rail.bottom() < follow.top(), "{rail:?} over {follow:?}");
}

/// The pointer on a tick shows its turn's caption to the rail's left,
/// inside the column; leaving the rail puts it away.
pub(crate) fn hover_shows_the_caption_and_leaving_hides_it(mut cx: HeadlessAppContext) {
    let (handle, ws) = session(&mut cx, 1440.);
    assert!(!has(&mut cx, handle, "rail-caption"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 1usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "rail-caption"));
    let title = cx.update(|cx| ws.read(cx).rail_state().summaries()[1].title.clone());
    assert_eq!(label_of(&mut cx, handle, "rail-caption"), title);
    assert_eq!(value_of(&mut cx, handle, "rail-caption"), PROMPTS[1]);
    let (caption, rail, list) = (
        bounds_of(&mut cx, handle, "rail-caption"),
        bounds_of(&mut cx, handle, "turn-rail"),
        bounds_of(&mut cx, handle, "transcript"),
    );
    assert!(caption.right() < rail.left(), "to its left");
    assert!(caption.left() >= list.left(), "inside the column");
    // Onto another tick: its caption.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 3usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(value_of(&mut cx, handle, "rail-caption"), PROMPTS[3]);
    // Off the rail: no caption, no ground.
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("composer", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(!has(&mut cx, handle, "rail-caption"));
    assert!(!cx.update(|cx| ws.read(cx).rail_state().is_hovered()));
}

/// Each tick says how its turn stands, as its colour shows it: a turn that
/// runs, one that waits on you and one that failed; the others nothing.
pub(crate) fn the_ticks_say_how_each_turn_stands(mut cx: HeadlessAppContext) {
    let (handle, ws) = session(&mut cx, 1440.);
    let words = |cx: &mut HeadlessAppContext| -> Vec<String> {
        (0..5usize)
            .map(|turn| value_of(cx, handle, ("rail-tick", turn)))
            .collect()
    };
    assert_eq!(words(&mut cx), ["", "", "failed", "", "running"]);
    // The running turn's command asks to run: it waits on you.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(
                vec![
                    called(1, 8_200, 120, 6_000, 500),
                    run("q", "cargo test -p lulu --all"),
                    asks_to_run(7, "q", "cargo test -p lulu --all"),
                ],
                cx,
            );
        });
    });
    render(&mut cx, handle);
    assert_eq!(
        value_of(&mut cx, handle, ("rail-tick", 4usize)),
        "waiting on you"
    );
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

fn pan_x(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> f32 {
    cx.update(|cx| ws.read(cx).trace_state().pan().unwrap().x)
}

/// A drag of the plane that crosses the rail pans all the way, with no
/// stall over it, and leaves the rail at rest; a scrub let go over another
/// control ends; the wheel over the rail scrolls the list and pans the
/// plane under it.
pub(crate) fn a_drag_across_it_pans_and_the_wheel_goes_through(mut cx: HeadlessAppContext) {
    let (handle, ws) = session(&mut cx, 1440.);
    view(&mut cx, handle, &ws, View::Trace);
    let zone = bounds_of(&mut cx, handle, "turn-rail");
    let y = zone.center().y;
    let from = gpui_kit::point(zone.left() - px(160.), y);
    let over = gpui_kit::point(zone.center().x, y);
    let past = gpui_kit::point(zone.right() + px(6.), y);
    let before = pan_x(&mut cx, &ws);
    pointer(&mut cx, handle, Pointer::Move(false), from);
    pointer(&mut cx, handle, Pointer::Down, from);
    pointer(&mut cx, handle, Pointer::Move(true), over);
    assert_eq!(
        pan_x(&mut cx, &ws) - before,
        (over.x - from.x).as_f32(),
        "the pan goes on over the rail"
    );
    cx.update(|cx| assert!(!ws.read(cx).rail_state().is_hovered(), "at rest"));
    assert!(!has(&mut cx, handle, "rail-caption"));
    pointer(&mut cx, handle, Pointer::Move(true), past);
    assert_eq!(
        pan_x(&mut cx, &ws) - before,
        (past.x - from.x).as_f32(),
        "and past it"
    );
    pointer(&mut cx, handle, Pointer::Up, past);
    cx.update(|cx| assert!(!ws.read(cx).trace_state().is_panning(), "let go"));

    // A scrub let go over the zoom control ends.
    let tick = bounds_of(&mut cx, handle, ("rail-tick", 1usize)).center();
    let zoom = bounds_of(&mut cx, handle, "trace-zoom-step").center();
    pointer(&mut cx, handle, Pointer::Move(false), tick);
    pointer(&mut cx, handle, Pointer::Down, tick);
    cx.update(|cx| assert!(ws.read(cx).rail_state().is_scrubbing()));
    pointer(&mut cx, handle, Pointer::Move(true), zoom);
    pointer(&mut cx, handle, Pointer::Up, zoom);
    cx.update(|cx| assert!(!ws.read(cx).rail_state().is_scrubbing(), "the scrub ended"));

    // The wheel over the rail pans the plane under it.
    let before = cx.update(|cx| ws.read(cx).trace_state().pan().unwrap().y);
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "turn-rail",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(120.))),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    let after = cx.update(|cx| ws.read(cx).trace_state().pan().unwrap().y);
    assert!(
        (after - before).abs() > 1.,
        "the plane panned: {before} to {after}"
    );

    // And on the chat it scrolls the list.
    let (handle, ws) = long_session(&mut cx);
    let list = cx.update(|cx| ws.read(cx).transcript.list().clone());
    let before = cx.update(|cx| list.read(cx).spot());
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "turn-rail",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(300.))),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    assert_ne!(
        cx.update(|cx| list.read(cx).spot()),
        before,
        "the list scrolled"
    );
}

/// A pointer resting on the rail when the pane takes the column's place
/// (a narrow window) and gone when it closes leaves the rail at rest: no
/// ground, no caption, the window following again.
pub(crate) fn hover_goes_when_the_rail_is_put_away(mut cx: HeadlessAppContext) {
    let (handle, ws) = session(&mut cx, 1100.);
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover(("rail-tick", 1usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "rail-caption"));
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.open_pane(Tab::Changes, window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(
        !has(&mut cx, handle, "turn-rail"),
        "the pane has the column"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("composer", cx);
    })
    .unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.close_pane(window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "turn-rail"));
    assert!(!has(&mut cx, handle, "rail-caption"), "no caption");
    cx.update(|cx| {
        let rail = ws.read(cx).rail_state();
        assert!(!rail.is_hovered() && !rail.is_scrubbing(), "at rest");
    });
}
