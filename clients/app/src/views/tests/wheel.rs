//! Pins of the mouse wheel over the transcript and the Trace plane: a
//! notch (whole lines) moves the view over the next frames, by all of it in
//! the end, never at once; a trackpad's pixels move it at once.

use agent::AgentEvent;
use gpui::{AppContext as _, TestAppContext};
use gpui_kit::{point, px, Modifiers, PlatformInput, ScrollDelta, ScrollWheelEvent, TouchPhase};

use super::{session_of, Session, Time};
use crate::views::test_support::settle;
use crate::views::CentreColumn;

/// A turn whose answer is far taller than the window.
fn long_answer(session: &Session, cx: &mut TestAppContext) {
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    let answer = (0..80)
        .map(|at| format!("Paragraph {at}, long enough to stand for a line or two of an answer."))
        .collect::<Vec<_>>()
        .join("\n\n");
    session.apply(
        cx,
        vec![
            AgentEvent::TextDelta { data: answer },
            AgentEvent::Done {
                input_tokens: 100,
                output_tokens: 10,
            },
            AgentEvent::TurnIdle,
        ],
    );
}

/// The wheel turned by `delta` over the window at (`x`, 300).
fn wheel(session: &Session, cx: &mut TestAppContext, x: f32, delta: ScrollDelta) {
    cx.update(|cx| {
        cx.update_window(session.window.into(), |_, window, cx| {
            let event = ScrollWheelEvent {
                position: point(px(x), px(300.)),
                delta,
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
            };
            window.dispatch_event(PlatformInput::ScrollWheel(event), cx);
        })
    })
    .unwrap();
    settle(cx);
}

/// The frame the view asked for, drawn; whether it asked for one.
fn next_frame(session: &Session, cx: &mut TestAppContext) -> bool {
    let asked = cx
        .update(|cx| {
            cx.update_window(session.window.into(), |_, window, cx| {
                window.simulate_next_frame(cx)
            })
        })
        .unwrap();
    settle(cx);
    asked > 0
}

/// How far down the transcript is scrolled.
fn scrolled(session: &Session, cx: &mut TestAppContext) -> f32 {
    session.read(cx, |session_view, cx| {
        session_view.transcript.list().read(cx).scrolled()
    })
}

/// Whether the transcript's list is still gliding.
fn gliding(session: &Session, cx: &mut TestAppContext) -> bool {
    session.read(cx, |session_view, cx| {
        session_view.transcript.list().read(cx).is_gliding()
    })
}

/// The frames drawn while the transcript glides: how many.
fn frames_while_gliding(session: &Session, cx: &mut TestAppContext) -> usize {
    let mut frames = 0;
    while gliding(session, cx) {
        assert!(next_frame(session, cx), "a glide asks for its next frame");
        frames += 1;
        assert!(frames < 200, "the glide never ended");
    }
    frames
}

/// The frames drawn until the view asks for no more: how many.
fn frames_until_still(session: &Session, cx: &mut TestAppContext) -> usize {
    let mut frames = 0;
    while next_frame(session, cx) {
        frames += 1;
        assert!(frames < 200, "the glide never ended");
    }
    frames
}

/// A notch of `lines` over the transcript, glided out: how far it moved.
fn glided(session: &Session, cx: &mut TestAppContext, lines: f32) -> f32 {
    let before = scrolled(session, cx);
    wheel(session, cx, 400., ScrollDelta::Lines(point(0., lines)));
    frames_while_gliding(session, cx);
    before - scrolled(session, cx)
}

/// A long answer, read from a little above its end (the list's first move
/// off its end also leaves the space it keeps below the last row).
fn scrolled_up(cx: &mut TestAppContext) -> Session {
    let session = session_of(cx, Time::Held, false);
    long_answer(&session, cx);
    assert!(
        scrolled(&session, cx) > 400.,
        "the answer is taller than the window"
    );
    glided(&session, cx, 2.);
    session
}

#[gpui::test]
fn a_notch_moves_the_transcript_over_frames(cx: &mut TestAppContext) {
    let session = scrolled_up(cx);
    let line = glided(&session, cx, 1.);
    assert!(line > 10., "a line is {line} px");
    let before = scrolled(&session, cx);
    wheel(&session, cx, 400., ScrollDelta::Lines(point(0., 3.)));
    // A part at once, not all of it.
    let first = before - scrolled(&session, cx);
    assert!(first > 0. && first < 3. * line, "{first} of {}", 3. * line);
    let frames = frames_while_gliding(&session, cx);
    assert!(frames > 4, "{frames}");
    // All three lines in the end.
    let moved = before - scrolled(&session, cx);
    assert!((moved - 3. * line).abs() < 0.5, "{moved} of {}", 3. * line);
}

#[gpui::test]
fn a_notch_back_turns_the_transcript_back_at_once(cx: &mut TestAppContext) {
    let session = scrolled_up(cx);
    let line = glided(&session, cx, 1.);
    wheel(&session, cx, 400., ScrollDelta::Lines(point(0., 10.)));
    next_frame(&session, cx);
    let up = scrolled(&session, cx);
    // What is left of the ten lines up is dropped; one line down is taken.
    let down = glided(&session, cx, -1.);
    assert!((down + line).abs() < 0.5, "{down} after {up}");
}

#[gpui::test]
fn a_trackpad_moves_the_transcript_at_once(cx: &mut TestAppContext) {
    let session = scrolled_up(cx);
    let before = scrolled(&session, cx);
    wheel(
        &session,
        cx,
        400.,
        ScrollDelta::Pixels(point(px(0.), px(120.))),
    );
    assert!((before - scrolled(&session, cx) - 120.).abs() < 0.5);
    assert!(!gliding(&session, cx));
}

#[gpui::test]
fn a_notch_pans_the_trace_over_frames(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    for _ in 0..6 {
        super::pane_frames::two_steps(&session, cx);
    }
    session.update(cx, |session_view, _, cx| {
        session_view.set_view(CentreColumn::Trace, cx);
    });
    // The plane measures its view at its first frame and places itself at
    // the next.
    frames_until_still(&session, cx);
    let pan = |cx: &mut TestAppContext| {
        session.read(cx, |session_view, _| {
            session_view.trace_state().pan().unwrap().y
        })
    };
    let before = pan(cx);
    // Up, away from the newest turn the plane opens on.
    wheel(&session, cx, 400., ScrollDelta::Lines(point(0., 3.)));
    let first = pan(cx);
    let frames = frames_until_still(&session, cx);
    let after = pan(cx);
    assert!(after > first && first > before, "{before} {first} {after}");
    assert!(frames > 2, "{frames}");
    // Three lines of 16 px, as the plane's own wheel moves it.
    assert!((after - before - 48.).abs() < 0.5, "{before} then {after}");
}
