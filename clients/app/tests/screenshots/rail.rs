//! The column's navigators (`docs/design/app.md` §7, §16): the turn rail at
//! the conversation's right edge on a session of several turns, under the
//! pointer with its caption, and as a window of a long session, where it is,
//! what a press and a drag do, what it keeps clear of and what its dots say;
//! and the timeline across the Trace view's top, which takes the rail's
//! place there, its window and what a press and a drag on it do.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::Path;

use agent::AgentEvent;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Bounds, Entity, HeadlessAppContext, Pixels, WindowHandle};
use lulu_app::views::{SessionView, Tab, View};

use super::boards::{capture, done, open, play, repo, run, text, wait, Beat};
use super::trace::{
    answered, asks_to_run, bounds_of, called, calls_turn, click, draft, has, label_of, render,
    request, running_turn, short_turn, value_of,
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
fn session(cx: &mut HeadlessAppContext, width: f32) -> (WindowHandle<Root>, Entity<SessionView>) {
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

fn view(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    on: View,
) {
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(on, cx)));
    render(cx, handle);
}

/// The turn the rail marks as current.
fn current(cx: &mut HeadlessAppContext, ws: &Entity<SessionView>) -> usize {
    cx.update(|cx| ws.read(cx).rail_state().seen().expect("drawn").current)
}

fn centre(bounds: Bounds<Pixels>) -> gpui_kit::Point<Pixels> {
    bounds.center()
}

/// Trace: the timeline over the plane on five turns, no rail; the last
/// turn running (its name in `accent`), the third failed (its bar in `err`),
/// and the window over the last turn, where the plane opens.
pub(crate) fn timeline_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, 1440.);
    view(&mut cx, handle, &ws, View::Trace);
    assert!(
        !has(&mut cx, handle, "turn-rail"),
        "the timeline has its place"
    );
    assert!(has(&mut cx, handle, "timeline"));
    for turn in 0..5usize {
        assert!(has(&mut cx, handle, ("timeline-turn", turn)), "{turn}");
    }
    let (strip, plane) = (
        bounds_of(&mut cx, handle, "timeline"),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(strip.bottom() <= plane.top(), "{strip:?} over {plane:?}");
    let (window, track, last) = (
        bounds_of(&mut cx, handle, "timeline-window"),
        bounds_of(&mut cx, handle, "timeline-track"),
        bounds_of(&mut cx, handle, ("timeline-turn", 4usize)),
    );
    assert!(window.left() >= track.left() && window.right() <= track.right() + px(1.));
    assert!(
        window.right() > last.left(),
        "the window over the last turn: {window:?}, {last:?}"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-timeline", dark),
    );
}

/// Trace: a span marked on the timeline over the first three turns, the
/// plane brought to it, its totals over it, the second turn's first request
/// chosen with its ring, and the pointer's line over the track.
pub(crate) fn span_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, 1440.);
    view(&mut cx, handle, &ws, View::Trace);
    let track = bounds_of(&mut cx, handle, "timeline-track");
    let ends = cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        (state.turns().len(), track.size.width.as_f32())
    });
    assert_eq!(ends.0, 5);
    // From the first turn's start to the third turn's end.
    let third = bounds_of(&mut cx, handle, ("timeline-turn", 2usize));
    let fourth = bounds_of(&mut cx, handle, ("timeline-turn", 3usize));
    let y = track.center().y;
    let (from, to) = (
        gpui_kit::point(track.left() + px(1.), y),
        gpui_kit::point(fourth.left() - px(2.), y),
    );
    assert!(to.x > third.left(), "{third:?} {fourth:?}");
    pointer(&mut cx, handle, Pointer::Move(false), from);
    pointer(&mut cx, handle, Pointer::Down, from);
    pointer(&mut cx, handle, Pointer::Move(true), to);
    pointer(&mut cx, handle, Pointer::Up, to);
    render(&mut cx, handle);
    let range = cx
        .update(|cx| ws.read(cx).trace_state().marked())
        .expect("a span");
    assert_eq!((range.from.turn, range.to.turn), (0, 2), "{range:?}");
    let (id, began) = cx.update(|cx| {
        let turn = ws.read(cx).trace_state().turns()[1].clone();
        let bar = turn
            .lanes()
            .bars
            .into_iter()
            .find(|bar| bar.track == agent::turn::trace::Track::Model)
            .expect("a model bar");
        (bar.node, bar.began_ms)
    });
    click(&mut cx, handle, format!("timeline-bar-{}-{began}", id.0));
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().chosen(), Some(id)));
    assert!(
        cx.update(|cx| ws.read(cx).trace_state().marked()).is_some(),
        "a node in the span keeps it"
    );
    // The pane opened beside the plane: the track is narrower now.
    let track = bounds_of(&mut cx, handle, "timeline-track");
    let over = gpui_kit::point(track.right() - px(120.), y);
    pointer(&mut cx, handle, Pointer::Move(false), over);
    assert!(has(&mut cx, handle, "timeline-hover"));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-span", dark),
    );
}

/// The colour `colour` is, as the bytes a picture holds.
fn rgb(colour: lulu_app::theme::Colour) -> [u8; 3] {
    let c = colour.to_rgb();
    [c.r, c.g, c.b].map(|channel| (channel * 255.).round() as u8)
}

/// A dot's colour is `want`, within what the anti-aliased circle's middle and
/// the rounding move.
fn assert_within(got: [u8; 3], want: [u8; 3], what: &str) {
    let off = got.iter().zip(want).map(|(a, b)| a.abs_diff(b)).max();
    assert!(off <= Some(3), "{what}: drawn {got:?}, want {want:?}");
}

/// The rail under the pointer: no ground behind the dots, no dot grown, the
/// dot under it in `text`, and the caption of the failed turn beside it: its
/// message over `3 of 5` and `failed`.
pub(crate) fn caption_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, 1440.);
    let before = bounds_of(&mut cx, handle, ("rail-tick", 0usize));
    let at_rest = bounds_of(&mut cx, handle, "turn-rail");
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
    assert_eq!(after.size, before.size, "no dot grows");
    assert_eq!(after.size.width, px(6.), "every dot is 6 px");
    assert_eq!(
        after.center(),
        before.center(),
        "and stays where it was, centred"
    );
    let ground = bounds_of(&mut cx, handle, "turn-rail");
    assert!(
        ground.size.width > at_rest.size.width,
        "the hit area is wider under the pointer: {ground:?} from {at_rest:?}"
    );
    // The card is short: two lines of message and a footer, and as wide as
    // a short card.
    let card = bounds_of(&mut cx, handle, "rail-caption");
    assert!(
        card.size.width >= px(260.) && card.size.width <= px(280.),
        "{card:?}"
    );
    assert!(card.size.height <= px(100.), "{card:?}");
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    // The scale of the picture to the window, and the colour it holds at a
    // point of the window.
    let scale = image.width() as f32 / 1440.;
    let colour = |x: f32, y: f32| *image.get_pixel((x * scale) as u32, (y * scale) as u32);
    // Never a ground: between two dots and at the hit area's right edge (the
    // caption's shadow reaches its left), the picture holds what it does just
    // above the rail, over the same column of the list.
    let between = bounds_of(&mut cx, handle, ("rail-tick", 2usize)).center();
    for (x, y) in [
        (between.x.as_f32(), between.y.as_f32() + 6.),
        (ground.right().as_f32() - 5., between.y.as_f32()),
    ] {
        assert_eq!(
            colour(x, y),
            colour(x, ground.top().as_f32() - 12.),
            "nothing behind the dots, hovered: at {x}, {y}"
        );
    }
    // The dot under the pointer keeps the colour of its own: this turn
    // failed, so `err`; the others stay as they were.
    let tokens = cx.update(|cx| *lulu_app::theme::tokens(cx));
    let dot = |turn: usize, cx: &mut HeadlessAppContext| {
        let at = bounds_of(cx, handle, ("rail-tick", turn)).center();
        let [r, g, b, _] = colour(at.x.as_f32(), at.y.as_f32()).0;
        [r, g, b]
    };
    assert_within(
        dot(2, &mut cx),
        rgb(tokens.err),
        "the failed dot under the pointer",
    );
    assert_within(dot(1, &mut cx), rgb(tokens.muted), "another on screen");
    super::golden::record(&image, out, &super::golden::named("app-rail-caption", dark));
}

/// Chat: the same session on the conversation, the rail in the same place.
pub(crate) fn chat_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, 1440.);
    assert!(has(&mut cx, handle, "transcript"));
    assert!(has(&mut cx, handle, "turn-rail"));
    // Earlier turns keep their answers now, so the five no longer fit in
    // the view: the list ends on the last turn, and the current one is
    // whichever holds the view's middle.
    let seen = cx.update(|cx| ws.read(cx).rail_state().seen().expect("drawn"));
    assert_eq!(
        seen.on_screen.end, 5,
        "the list ends on the last turn: {seen:?}"
    );
    // The list shows from the end of the second turn to the last step of the
    // fifth. Its middle falls just under the third turn's problem block, in
    // the gap before the fourth turn's message (see the app-rail-chat
    // reference), so the fourth turn is the current one.
    assert_eq!(
        seen.current, 3,
        "the turn after the failed one holds the middle: {seen:?}"
    );
    assert!(seen.on_screen.contains(&seen.current), "{seen:?}");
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
fn long_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<SessionView>) {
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

/// Long: a session of many turns, the rail a window of 41 of them round the
/// turn gone to in the middle of the session, both ends fading.
pub(crate) fn long_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = long_session(&mut cx);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.go_to_turn(LONG / 2, cx)));
    render(&mut cx, handle);
    // The list's scrollbar shows after a scroll until it has been idle for
    // 2 s by the wall clock, which the held clock does not hold: wait it
    // out, so the board never catches it on its way.
    std::thread::sleep(std::time::Duration::from_millis(2_600));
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

/// The navigators' boards, in `dark` or light.
pub(crate) fn boards(context: fn() -> HeadlessAppContext, out: &Path, dark: bool) {
    timeline_board(context(), out, dark);
    span_board(context(), out, dark);
    caption_board(context(), out, dark);
    chat_board(context(), out, dark);
    long_board(context(), out, dark);
}

/// One turn has no rail, and the timeline on the plane is a ghost with no
/// window; a second brings the rail on the conversation and makes the
/// timeline whole, never the rail on the plane.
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
    assert!(has(&mut cx, handle, "timeline"), "one turn: a ghost");
    assert_eq!(value_of(&mut cx, handle, "timeline"), "ghost");
    assert!(
        !has(&mut cx, handle, "timeline-window"),
        "a ghost has no window"
    );
    view(&mut cx, handle, &ws, View::Chat);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(PROMPTS[1], cx)));
    play(&mut cx, handle, &ws, short_turn());
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "turn-rail"), "two turns, on the chat");
    assert!(
        !has(&mut cx, handle, "timeline"),
        "the timeline is the plane's"
    );
    view(&mut cx, handle, &ws, View::Trace);
    assert!(has(&mut cx, handle, "timeline"), "two turns, on the plane");
    assert_eq!(value_of(&mut cx, handle, "timeline"), "", "whole now");
    assert!(has(&mut cx, handle, "timeline-window"));
    assert!(!has(&mut cx, handle, "turn-rail"), "no rail on the plane");
}

/// A press on a dot goes to its turn and stops following; a drag scrubs;
/// the press chooses nothing and leaves the keyboard where it was.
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

    // A press goes to the turn's row, here where all of it is in view; the
    // drag scrubs.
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
    assert_eq!(draft(&mut cx, &ws), "half a mess", "nothing typed or taken");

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

/// The rail keeps clear of the pane's resize edge (which still resizes) and
/// the list's scrollbar; on the plane there is none, and the timeline is
/// over the plane's controls.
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
    // Trace: no rail; the timeline over the plane, the controls under it.
    view(&mut cx, handle, &ws, View::Trace);
    assert!(!has(&mut cx, handle, "turn-rail"));
    let (strip, zoom) = (
        bounds_of(&mut cx, handle, "timeline"),
        bounds_of(&mut cx, handle, "trace-zoom"),
    );
    assert!(strip.bottom() <= zoom.top(), "{strip:?} over {zoom:?}");
}

/// The pointer on a dot shows its turn's caption to the rail's left,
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
    // The dot under the pointer is `text`, the one beside it `muted`.
    let tokens = cx.update(|cx| *lulu_app::theme::tokens(cx));
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    let scale = image.width() as f32 / 1440.;
    let dot = |cx: &mut HeadlessAppContext, turn: usize| {
        let at = bounds_of(cx, handle, ("rail-tick", turn)).center();
        let [r, g, b, _] = image
            .get_pixel(
                (at.x.as_f32() * scale) as u32,
                (at.y.as_f32() * scale) as u32,
            )
            .0;
        [r, g, b]
    };
    assert_within(
        dot(&mut cx, 1),
        rgb(tokens.text),
        "the dot under the pointer",
    );
    assert_within(dot(&mut cx, 0), rgb(tokens.muted), "its neighbour");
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
    // Onto another dot: its caption.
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

/// Each dot says how its turn stands, as its colour shows it: a turn that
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

/// The timeline moves the plane: a drag of its window pans the plane down
/// and stops following, a press on a turn's name brings its frame's top
/// under the controls and leaves the keyboard where it was, and a press on a
/// bar chooses its node as a press on its card does. The wheel over the
/// rail, on the chat, scrolls the list.
pub(crate) fn the_timeline_moves_the_plane(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = session(&mut cx, 1440.);
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("half a mess", cx);
    })
    .unwrap();
    view(&mut cx, handle, &ws, View::Trace);
    cx.update(|cx| assert!(ws.read(cx).trace_state().is_following()));

    // A press on the first turn's name: its frame comes into view.
    click(&mut cx, handle, ("timeline-turn", 0usize));
    cx.update(|cx| {
        let ws = ws.read(cx);
        let state = ws.trace_state();
        assert!(!state.is_following(), "it stopped following");
        assert_eq!(state.chosen(), None, "no node chosen");
        assert!(!ws.pane_open());
    });
    render(&mut cx, handle);
    let (frame, plane, zoom) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
        bounds_of(&mut cx, handle, "trace-zoom"),
    );
    assert!(
        frame.top() >= zoom.bottom() && frame.top() < plane.top() + px(80.),
        "its top in the safe part: {frame:?} under {zoom:?}"
    );
    cx.update_window(handle.into(), |_, window, cx| window.input("ge", cx))
        .unwrap();
    assert_eq!(draft(&mut cx, &ws), "half a messge", "the keyboard stayed");

    // A drag of the window to the right: the plane goes down the session.
    let pan_y =
        |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).trace_state().pan().unwrap().y);
    let before = pan_y(&mut cx);
    let window = bounds_of(&mut cx, handle, "timeline-window");
    let from = gpui_kit::point(window.left() + px(2.), window.center().y);
    let to = gpui_kit::point(from.x + px(240.), from.y);
    pointer(&mut cx, handle, Pointer::Move(false), from);
    pointer(&mut cx, handle, Pointer::Down, from);
    pointer(&mut cx, handle, Pointer::Move(true), to);
    pointer(&mut cx, handle, Pointer::Up, to);
    let after = pan_y(&mut cx);
    assert!(
        after < before - 50.,
        "the plane went down: {before} to {after}"
    );
    let moved = bounds_of(&mut cx, handle, "timeline-window");
    assert!(moved.left() > window.left(), "{window:?} to {moved:?}");
    cx.update(|cx| assert!(!ws.read(cx).trace_state().is_following()));

    // A press on the failed turn's request chooses it.
    let (id, began) = cx.update(|cx| {
        let turn = ws.read(cx).trace_state().turns()[2].clone();
        let bar = turn
            .lanes()
            .bars
            .into_iter()
            .find(|bar| bar.track == agent::turn::trace::Track::Model)
            .expect("a model bar");
        (bar.node, bar.began_ms)
    });
    click(&mut cx, handle, format!("timeline-bar-{}-{began}", id.0));
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_eq!(ws.trace_state().chosen(), Some(id), "the bar's node chosen");
        assert!(ws.pane_open(), "and opened beside the plane");
    });

    // And on the chat the wheel over the rail scrolls the list.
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

/// The timeline marks a span: a drag along its track away from the window
/// marks it (a band with its totals over it), lets go to bring it into view
/// (the plane stops following and moves), `esc` clears it first, and its
/// `×` does too; a click on the ground clears it and takes the plane there.
/// The pointer over the track draws a line across the lanes, and the node
/// chosen has a ring around its bars.
pub(crate) fn the_timeline_marks_a_span(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = session(&mut cx, 1440.);
    view(&mut cx, handle, &ws, View::Trace);
    let marked = |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).trace_state().marked());
    let pan_y =
        |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).trace_state().pan().unwrap().y);

    // A drag over the first turns, left of the window on the last.
    let (track, window) = (
        bounds_of(&mut cx, handle, "timeline-track"),
        bounds_of(&mut cx, handle, "timeline-window"),
    );
    let y = track.center().y;
    let from = gpui_kit::point(track.left() + px(4.), y);
    let to = gpui_kit::point(window.left() - px(40.), y);
    assert!(
        to.x > from.x + px(40.),
        "room to drag: {track:?} {window:?}"
    );
    let before = pan_y(&mut cx);
    pointer(&mut cx, handle, Pointer::Move(false), from);
    pointer(&mut cx, handle, Pointer::Down, from);
    pointer(&mut cx, handle, Pointer::Move(true), to);
    assert!(marked(&mut cx).is_some(), "the drag marks a span");
    assert_eq!(pan_y(&mut cx), before, "the plane waits for the release");
    pointer(&mut cx, handle, Pointer::Up, to);
    render(&mut cx, handle);
    let range = marked(&mut cx).expect("the span stays");
    assert_eq!(range.from.turn, 0, "{range:?}");
    assert!(range.to.turn < 4, "{range:?}");
    assert!(has(&mut cx, handle, "timeline-range"));
    let words = label_of(&mut cx, handle, "timeline-range-totals");
    assert!(words.contains("Model"), "the totals: {words}");
    assert!(pan_y(&mut cx) > before, "the plane went up the session");
    cx.update(|cx| assert!(!ws.read(cx).trace_state().is_following()));
    let band = bounds_of(&mut cx, handle, "timeline-range");
    let window = bounds_of(&mut cx, handle, "timeline-window");
    assert!(
        window.left() < band.right() && window.right() > band.left(),
        "the window is on the span: {window:?} {band:?}"
    );

    // `esc` clears it, and the plane stays.
    let kept = pan_y(&mut cx);
    super::cards::press(&mut cx, handle, "escape");
    assert!(marked(&mut cx).is_none(), "esc clears the span first");
    assert_eq!(pan_y(&mut cx), kept);
    assert!(!has(&mut cx, handle, "timeline-range"));

    // The window now lies on that span, and a drag in it pans: a span is
    // marked from outside it. One at the right end, dragged leftwards; its
    // `×` clears it.
    let drag = |cx: &mut HeadlessAppContext, a, b| {
        pointer(cx, handle, Pointer::Move(false), a);
        pointer(cx, handle, Pointer::Down, a);
        pointer(cx, handle, Pointer::Move(true), b);
        pointer(cx, handle, Pointer::Up, b);
    };
    let right = gpui_kit::point(track.right() - px(4.), y);
    let window = bounds_of(&mut cx, handle, "timeline-window");
    assert!(window.right() < right.x - px(100.), "{window:?}");
    drag(&mut cx, right, gpui_kit::point(right.x - px(100.), y));
    let range = marked(&mut cx).expect("a span from the right");
    assert_eq!(range.to.turn, 4, "{range:?}");
    click(&mut cx, handle, "timeline-range-clear");
    assert!(marked(&mut cx).is_none(), "the × clears it");

    // Marked again on the left, a click on the ground at the right end (the
    // Waiting lane, empty in this session) clears it and takes the plane
    // there.
    drag(&mut cx, from, to);
    assert!(marked(&mut cx).is_some());
    let ground = gpui_kit::point(right.x, track.bottom() - px(4.));
    let at_span = pan_y(&mut cx);
    pointer(&mut cx, handle, Pointer::Move(false), ground);
    pointer(&mut cx, handle, Pointer::Down, ground);
    pointer(&mut cx, handle, Pointer::Up, ground);
    assert!(marked(&mut cx).is_none(), "a click clears it");
    assert!(
        pan_y(&mut cx) < at_span,
        "and takes the plane down to the last turn"
    );

    // The pointer over the track: a line across the lanes; gone when it
    // leaves.
    pointer(&mut cx, handle, Pointer::Move(false), to);
    assert!(
        has(&mut cx, handle, "timeline-hover"),
        "the line under the pointer"
    );
    let line = bounds_of(&mut cx, handle, "timeline-hover");
    assert!((line.left() - to.x).abs() < px(1.5), "{line:?} at {to:?}");
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    pointer(&mut cx, handle, Pointer::Move(false), plane.center());
    assert!(
        !has(&mut cx, handle, "timeline-hover"),
        "gone off the track"
    );

    // A bar chosen has a ring around it.
    let (id, began) = cx.update(|cx| {
        let turn = ws.read(cx).trace_state().turns()[1].clone();
        let bar = turn
            .lanes()
            .bars
            .into_iter()
            .find(|bar| bar.track == agent::turn::trace::Track::Model)
            .expect("a model bar");
        (bar.node, bar.began_ms)
    });
    let bar = format!("timeline-bar-{}-{began}", id.0);
    click(&mut cx, handle, bar.clone());
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().chosen(), Some(id)));
    assert!(
        has(&mut cx, handle, ("timeline-chosen", 0usize)),
        "the ring"
    );
    let (ring, drawn) = (
        bounds_of(&mut cx, handle, ("timeline-chosen", 0usize)),
        bounds_of(&mut cx, handle, bar),
    );
    assert!(
        ring.left() < drawn.left() && ring.right() > drawn.right(),
        "around the bar: {ring:?} {drawn:?}"
    );
}

/// A pointer resting on the rail when the pane takes the column's place
/// (expanded) and gone when it closes leaves the rail at rest: no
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
        ws.update(cx, |ws, cx| {
            ws.open_pane(Tab::Changes, window, cx);
            ws.set_pane_expanded(true, window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(
        !has(&mut cx, handle, "turn-rail"),
        "the pane has the column"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("pane", cx);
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
