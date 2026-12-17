//! Pins of what a frame of the session writes: the composer's style and
//! placeholder, the rail's turns, layout and pointer, and the welcome's: a
//! second frame with nothing changed writes nothing and asks for no frame
//! after it, and one change moves what it should at the next frame. The
//! shell's and the session's draw counts under the window's root are
//! `views/shell/tests/redraw.rs`'s.

use agent::AgentEvent;
use gpui::TestAppContext;

use super::{session_of, Session, Time};
use crate::views::test_support::question;

/// What a frame may write, as the view holds it after the frame: the
/// composer's mode and placeholder, the rail's turns, whether it is drawn,
/// its first dot's top and whether the pointer is on it, whether the welcome
/// shows, and how many frames have been drawn.
#[derive(Debug, PartialEq)]
struct Written {
    dark: bool,
    placeholder: String,
    turns: usize,
    rail: Option<(usize, i64)>,
    hovered: bool,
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
