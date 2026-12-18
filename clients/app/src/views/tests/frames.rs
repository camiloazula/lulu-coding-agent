//! Pins of what a frame of the session writes: the composer's style and
//! placeholder, the rail's turns, layout and pointer, and the welcome's: a
//! second frame with nothing changed writes nothing and asks for no frame
//! after it, and one change moves what it should at the next frame. The
//! shell's and the session's draw counts under the window's root are
//! `views/shell/tests/redraw.rs`'s.

use agent::AgentEvent;
use gpui::{AppContext as _, TestAppContext};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{InputEvent as _, MouseMoveEvent};

use super::{session_of, Session, Time};
use crate::starters::{Starter, Starters};
use crate::views::test_support::{question, settle};

/// What a frame may write, as the view holds it after the frame: the
/// composer's mode and placeholder, the rail's turns, whether it is drawn,
/// its first dot's top, whether the pointer is on it and the turn under it,
/// whether the welcome shows, and how many frames have been drawn.
#[derive(Debug, PartialEq)]
struct Written {
    dark: bool,
    placeholder: String,
    turns: usize,
    rail: Option<(usize, i64)>,
    hovered: bool,
    pointer: Option<usize>,
    welcome: bool,
    renders: u64,
}

fn written(session: &Session, cx: &mut TestAppContext) -> Written {
    session.read(cx, |session_view, cx| Written {
        dark: session_view.composer.styled_dark(),
        placeholder: session_view
            .composer
            .editor
            .read(cx)
            .presentation()
            .placeholder()
            .to_string(),
        turns: session_view.rail.summaries().len(),
        rail: session_view
            .rail
            .layout()
            .map(|layout| (layout.count, (layout.top * 100.) as i64)),
        hovered: session_view.rail.is_hovered(),
        pointer: session_view.rail.pointer(),
        welcome: crate::views::empty::applies(session_view),
        renders: session_view.renders(),
    })
}

/// Draw one frame with nothing changed, and what it wrote.
fn frame(session: &Session, cx: &mut TestAppContext) -> Written {
    session.update(cx, |_, _, cx| cx.notify());
    written(session, cx)
}

/// One frame more than `before`, and the rest the same.
fn once_more(before: &Written) -> Written {
    Written {
        renders: before.renders + 1,
        placeholder: before.placeholder.clone(),
        rail: before.rail,
        ..*before
    }
}

/// A turn of `prompt` that ends.
fn finish_turn(session: &Session, cx: &mut TestAppContext, prompt: &str) {
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn(prompt, cx);
    });
    session.apply(
        cx,
        vec![
            AgentEvent::TextDelta {
                data: "Done.".to_string(),
            },
            AgentEvent::Done {
                input_tokens: 100,
                output_tokens: 10,
            },
            AgentEvent::TurnIdle,
        ],
    );
}

#[gpui::test]
fn the_welcomes_frame_writes_once(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let first = frame(&session, cx);
    assert!(first.welcome);
    assert_eq!(first.placeholder, "Ask Lulu anything, or drop files here");
    assert_eq!((first.turns, first.rail, first.hovered), (0, None, false));
    let second = frame(&session, cx);
    assert_eq!(second, once_more(&first));
    assert_eq!(frame(&session, cx), once_more(&second));
}

#[gpui::test]
fn a_theme_switch_restyles_the_composer_at_the_next_frame(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let before = frame(&session, cx);
    cx.update(|cx| crate::theme::set_dark(!before.dark, None, cx));
    let after = frame(&session, cx);
    assert_eq!(after.dark, !before.dark);
    let settled = frame(&session, cx);
    assert_eq!(settled, once_more(&after));
}

#[gpui::test]
fn a_question_changes_the_placeholder_once(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    session.apply(cx, vec![question(3, "rm -r target")]);
    let asked = frame(&session, cx);
    assert!(!asked.welcome);
    assert_eq!(asked.placeholder, "Answer the question above to continue");
    assert_eq!(frame(&session, cx), once_more(&asked));
}

#[gpui::test]
fn the_rails_frame_writes_once_and_a_turn_moves_it(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    finish_turn(&session, cx, "one");
    finish_turn(&session, cx, "two");
    let two = frame(&session, cx);
    assert_eq!(two.turns, 2);
    assert_eq!(two.rail.map(|(count, _)| count), Some(2));
    assert!(!two.welcome && !two.hovered);
    assert_eq!(frame(&session, cx), once_more(&two));
    finish_turn(&session, cx, "three");
    let three = frame(&session, cx);
    assert_eq!(three.turns, 3);
    assert_eq!(three.rail.map(|(count, _)| count), Some(3));
    assert_ne!(three.rail, two.rail, "the dots are laid out again");
    assert_eq!(frame(&session, cx), once_more(&three));
}

/// Move the pointer to `at` in the window, as a mouse does: no frame but
/// the ones the move asks for.
fn move_pointer(session: &Session, cx: &mut TestAppContext, at: gpui::Point<gpui::Pixels>) {
    cx.update_window(session.window.into(), |_, window, cx| {
        let moved = MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: gpui::Modifiers::default(),
        };
        window.dispatch_event(moved.to_platform_input(), cx);
    })
    .unwrap();
    settle(cx);
}

/// The middle of the rail, as last drawn.
fn rail_middle(session: &Session, cx: &mut TestAppContext) -> gpui::Point<gpui::Pixels> {
    cx.update_window(session.window.into(), |_, window, _| {
        window.find("turn-rail").bounds().center()
    })
    .unwrap()
}

#[gpui::test]
fn the_pointer_on_the_rail_asks_for_one_frame_and_the_dots_hold_still(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    finish_turn(&session, cx, "one");
    finish_turn(&session, cx, "two");
    let resting = frame(&session, cx);
    assert_eq!((resting.hovered, resting.pointer), (false, None));
    // The move writes the hover and the turn under the pointer, and asks
    // for the frame that draws them; that frame moves no dot.
    let middle = rail_middle(&session, cx);
    move_pointer(&session, cx, middle);
    let pointed = written(&session, cx);
    assert_eq!((pointed.hovered, pointed.pointer), (true, Some(1)));
    assert_eq!(pointed.renders, resting.renders + 1, "one frame asked for");
    assert_eq!(pointed.rail, resting.rail, "the dots hold still");
    // A frame with nothing changed writes nothing.
    let held = frame(&session, cx);
    assert_eq!(held, once_more(&pointed));
    let again = frame(&session, cx);
    assert_eq!(again, once_more(&held));
    // The same move again changes nothing, and asks for no frame.
    move_pointer(&session, cx, middle);
    assert_eq!(written(&session, cx), again);
    // Off the rail: the hover and the pointer are forgotten, in one frame.
    move_pointer(&session, cx, gpui::point(gpui::px(1.), gpui::px(1.)));
    let left = written(&session, cx);
    assert_eq!((left.hovered, left.pointer), (false, None));
    assert_eq!(left.renders, again.renders + 1, "one frame asked for");
    assert_eq!(left.rail, resting.rail);
    assert_eq!(frame(&session, cx), once_more(&left));
}

#[gpui::test]
fn a_starter_chosen_leaves_the_welcome_at_the_next_frame(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let prompt = "Review what the last session changed: src/a.rs.";
    session.update(cx, |session_view, _, cx| {
        session_view.set_starters(
            Starters {
                chips: vec![Starter {
                    text: "Review the file the last session changed".to_string(),
                    prompt: prompt.to_string(),
                }],
            },
            cx,
        );
    });
    let offered = frame(&session, cx);
    assert!(offered.welcome);
    assert_eq!(frame(&session, cx), once_more(&offered));
    // `tab` takes the keyboard to the chip, `enter` sends its message.
    session.update(cx, |session_view, window, cx| {
        session_view.enter_starters(window, cx);
    });
    cx.update_window(session.window.into(), |_, window, cx| {
        window.press("enter", cx);
    })
    .unwrap();
    settle(cx);
    let chosen = written(&session, cx);
    assert!(!chosen.welcome, "the welcome goes with the first message");
    assert_eq!(
        chosen.placeholder, offered.placeholder,
        "the placeholder stays"
    );
    assert_eq!(
        session.read(cx, |session_view, _| (
            session_view
                .conversation
                .first_message()
                .map(str::to_string),
            session_view.conversation.running()
        )),
        (Some(prompt.to_string()), true)
    );
    assert_eq!(frame(&session, cx), once_more(&chosen));
}

/// Whether the reasoning's fact and the profile's have a place a menu may
/// hang from, as the frames so far left the tray's facts.
fn hung(session: &Session, cx: &mut TestAppContext) -> (bool, bool) {
    session.read(cx, |session_view, _| {
        let drawn = session_view.composer.fact_bounds.borrow();
        (
            drawn.contains_key("fact-reasoning"),
            drawn.contains_key("fact-profile"),
        )
    })
}

/// A place for each of `ids` to hang from, as a frame that drew the fact
/// leaves it.
fn plant(session: &Session, cx: &mut TestAppContext, ids: &[&'static str]) {
    session.update(cx, |session_view, _, _| {
        let mut drawn = session_view.composer.fact_bounds.borrow_mut();
        for id in ids {
            drawn.insert(id, gpui::Bounds::default());
        }
    });
}

#[gpui::test]
fn a_fact_the_tray_does_not_draw_has_no_place_to_hang_from(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    frame(&session, cx);
    assert_eq!(
        hung(&session, cx),
        (false, true),
        "no reasoning levels; the profile is drawn in a wide column"
    );
    // A model with reasoning levels drew its fact at an earlier frame.
    plant(&session, cx, &["fact-reasoning"]);
    frame(&session, cx);
    assert_eq!(hung(&session, cx), (false, true), "taken out at the frame");
    // A narrow column draws no profile, and takes its place out.
    cx.simulate_window_resize(
        session.window.into(),
        gpui::size(gpui::px(700.), gpui::px(800.)),
    );
    settle(cx);
    frame(&session, cx);
    assert_eq!(hung(&session, cx), (false, false));
    // Words in the facts' place: the facts' row is not drawn, and nothing
    // is taken out. The facts are back where they were when the words go,
    // so a menu opened meanwhile hangs where its fact was and will be.
    plant(&session, cx, &["fact-reasoning", "fact-profile"]);
    session.update(cx, |session_view, _, _| {
        session_view.composer.esc_armed = Some(std::time::Instant::now());
    });
    frame(&session, cx);
    assert_eq!(hung(&session, cx), (true, true));
    // The words gone, the next frame takes both out.
    session.update(cx, |session_view, _, _| {
        session_view.composer.esc_armed = None;
    });
    frame(&session, cx);
    assert_eq!(hung(&session, cx), (false, false));
}

/// The `/` list's focused row, and the row it was last scrolled to.
fn slash_scroll(session: &Session, cx: &mut TestAppContext) -> (Option<usize>, Option<usize>) {
    session.read(cx, |session_view, _| {
        (
            session_view.slash_rows().map(|(_, focus)| focus),
            session_view.slash_scrolled_to(),
        )
    })
}

#[gpui::test]
fn the_list_over_the_composer_scrolls_to_its_focus_at_the_frame_once(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    frame(&session, cx);
    cx.update_window(session.window.into(), |_, window, cx| {
        window.input("/", cx);
    })
    .unwrap();
    settle(cx);
    assert_eq!(slash_scroll(&session, cx), (Some(0), Some(0)));
    cx.update_window(session.window.into(), |_, window, cx| {
        window.press("down", cx);
    })
    .unwrap();
    settle(cx);
    let moved = slash_scroll(&session, cx);
    assert_eq!(
        moved,
        (Some(1), Some(1)),
        "scrolled to the row at the frame"
    );
    frame(&session, cx);
    assert_eq!(
        slash_scroll(&session, cx),
        moved,
        "a second frame scrolls nothing"
    );
}
