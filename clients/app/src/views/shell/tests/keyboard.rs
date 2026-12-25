//! Pins of the window's keys when what had the keyboard is drawn no more: an
//! answer keeps its focus handle out of sight, and the shell takes the
//! keyboard back, but not from a sheet.

use std::fmt::Write as _;

use agent::AgentEvent;
use gpui::{
    AnyWindowHandle, AppContext as _, Modifiers, MouseButton, TestAppContext, VisualTestContext,
};
use gpui_kit::test::TestWindowExt as _;

use super::{settle, window_of, Opened};
use crate::help_sections::HelpSection;
use crate::views::test_support::wheel;

/// An answer well past what is parsed as it is set, so its view is kept.
fn long_answer() -> Vec<AgentEvent> {
    let mut prose = String::new();
    for paragraph in 0..80 {
        let _ = write!(
            prose,
            "Paragraph {paragraph} of the answer says enough to take up its own \
             line in the column of the transcript.\n\n"
        );
    }
    vec![
        AgentEvent::TextDelta { data: prose },
        AgentEvent::Done {
            input_tokens: 100,
            output_tokens: 10,
        },
        AgentEvent::TurnIdle,
    ]
}

/// Whether the answer of the second turn, the list's fifth row, is drawn.
fn second_answer_drawn(window: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
    cx.update_window(window, |_, window, _| {
        window.try_find(("answer", 4usize)).is_some()
    })
    .unwrap()
}

fn has_keyboard_keys(opened: &Opened, cx: &mut TestAppContext) -> bool {
    opened.update(cx, |shell, window, _| {
        shell.keyboard.keys().is_focused(window)
    })
}

#[gpui::test]
fn the_window_keys_are_heard_after_a_clicked_answer_scrolls_out_of_sight(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[("s1", "One")]], &[(0, Some("s1"))]);
    cx.update(crate::keymap::bind);
    for prompt in ["one", "two"] {
        cx.update(|cx| {
            opened.sessions[0].update(cx, |session_view, cx| {
                session_view.begin_turn(prompt, cx);
                session_view.apply_events(long_answer(), cx);
            });
        });
        settle(cx);
    }
    let window: AnyWindowHandle = opened.window.into();
    // A press on the words in view, at the end of the second answer.
    let at = cx
        .update_window(window, |_, window, _| {
            let transcript = window.find("transcript").bounds();
            let answer = window.find(("answer", 4usize)).bounds();
            gpui::point(answer.left() + gpui::px(30.), transcript.center().y)
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    settle(cx);
    let clicked = cx
        .update_window(window, |_, window, cx| window.focused(cx))
        .unwrap()
        .expect("the answer has the keyboard");

    for _ in 0..20 {
        wheel(window, cx, 500.);
    }
    assert!(!second_answer_drawn(window, cx), "it is out of sight");
    assert!(
        has_keyboard_keys(&opened, cx),
        "the shell has it, not the answer's {clicked:?}"
    );

    VisualTestContext::from_window(window, cx).simulate_keystrokes("cmd-b");
    settle(cx);
    assert!(
        opened.read(cx, |shell, _| shell.dock.is_hidden()),
        "the sidebar's chord was heard"
    );
}

#[gpui::test]
fn a_keyboard_lost_under_a_sheet_is_left_to_the_sheet(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[("s1", "One")]], &[(0, Some("s1"))]);
    opened.update(cx, |shell, window, cx| {
        shell.show_help(HelpSection::Keys, window, cx);
    });
    // Something that is never drawn, as a control that left its page.
    let gone = opened.update(cx, |_, window, cx| {
        let gone = cx.focus_handle();
        window.focus(&gone, cx);
        gone
    });
    assert!(
        opened.update(cx, |_, window, _| gone.is_focused(window)),
        "the shell took the keyboard from under the sheet"
    );
}
