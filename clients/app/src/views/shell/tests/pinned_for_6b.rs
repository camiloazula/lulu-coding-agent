//! Pins of what phase 6b changes: today's behaviour, each to be turned round
//! by the commit that fixes it. A menu on a workspace keeps its place when a
//! workspace above it closes, a queued prompt nobody typed is not in the
//! history it is said to be kept in, and the app's queue has no limit where
//! the TUI's has a hundred.

use gpui::{AppContext as _, TestAppContext};
use gpui_kit::component::input::MoveUp;

use super::{window_of, Opened};
use crate::keymap::Act;
use crate::views::shell::row_menu::Item;
use crate::views::SessionView;

/// Act on the session in front of `opened`, the first it adopted, and let
/// the window settle.
fn on_session<R>(
    opened: &Opened,
    cx: &mut TestAppContext,
    act: impl FnOnce(&mut SessionView, &mut gpui::Window, &mut gpui::Context<SessionView>) -> R,
) -> R {
    let result = cx
        .update_window(opened.window.into(), |_, window, cx| {
            opened.sessions[0].update(cx, |ws, cx| act(ws, window, cx))
        })
        .unwrap();
    super::settle(cx);
    result
}

/// Read the session `opened` adopted first.
fn session<R>(
    opened: &Opened,
    cx: &mut TestAppContext,
    look: impl FnOnce(&SessionView, &gpui::App) -> R,
) -> R {
    cx.update(|cx| look(opened.sessions[0].read(cx), cx))
}

#[gpui::test]
fn a_menu_on_a_workspace_follows_it_when_one_above_closes(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[], &[], &[]], &[(1, None), (2, None), (0, None)]);
    let folders = opened.folders.clone();
    let paths = |cx: &mut TestAppContext| {
        opened.read(cx, |shell, _| {
            shell
                .lists()
                .groups()
                .iter()
                .map(|group| group.path.clone())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(paths(cx), folders);
    assert_eq!(opened.front(cx), Some(2), "the session of the first, idle");
    let second = opened.read(cx, |shell, _| shell.lists().groups()[1].key.clone());
    // The second workspace's menu, then the front session's workspace closes
    // under it by its chord.
    opened.update(cx, |shell, window, cx| {
        shell.open_group_menu(1, None, window, cx);
    });
    assert!(opened.read(cx, |shell, _| shell.menus().is_for_workspace(&second)));
    opened.update(cx, |shell, window, cx| {
        shell.run(Act::CloseWorkspace, window, cx)
    });
    assert_eq!(paths(cx), [folders[1].clone(), folders[2].clone()]);
    assert!(
        opened.read(cx, |shell, _| shell.menus().is_open()),
        "the menu stays up"
    );
    // Close project closes the workspace the menu was opened on.
    opened.update(cx, |shell, window, cx| {
        shell.choose(Item::CloseWorkspace, window, cx);
    });
    assert_eq!(paths(cx), [folders[2].clone()]);
}

#[gpui::test]
fn a_menu_closes_with_its_workspace(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[], &[]], &[(1, None), (0, None)]);
    assert_eq!(opened.front(cx), Some(1), "the session of the first, idle");
    opened.update(cx, |shell, window, cx| {
        shell.open_group_menu(0, None, window, cx);
    });
    assert!(opened.read(cx, |shell, _| shell.menus().is_open()));
    opened.update(cx, |shell, window, cx| {
        shell.run(Act::CloseWorkspace, window, cx)
    });
    assert_eq!(
        opened.read(cx, |shell, _| shell.lists().groups().len()),
        1,
        "the first closed"
    );
    assert!(!opened.read(cx, |shell, _| shell.menus().is_open()));
}

#[gpui::test]
fn a_queued_prompt_that_was_not_typed_is_in_the_history_after_edit_with_a_draft(
    cx: &mut TestAppContext,
) {
    let opened = window_of(cx, &[&[]], &[(0, None)]);
    // A typed message starts the turn and is in the history.
    on_session(&opened, cx, |ws, window, cx| {
        ws.set_text("typed", window, cx);
        ws.send(window, cx);
    });
    assert!(session(&opened, cx, |ws, _| ws.conversation.running()));
    // A prompt a command gave waits behind it.
    on_session(&opened, cx, |ws, _, cx| ws.start_turn("p".to_string(), cx));
    assert_eq!(session(&opened, cx, |ws, _| ws.queued_messages()), ["p"]);
    on_session(&opened, cx, |ws, window, cx| {
        ws.set_text("draft", window, cx);
        ws.edit_queued(0, window, cx);
    });
    assert!(session(&opened, cx, |ws, _| ws.queued_messages()).is_empty());
    assert_eq!(session(&opened, cx, SessionView::draft), "draft");
    assert_eq!(
        session(&opened, cx, |ws, cx| ws.composer.transient(ws, cx)),
        Some("Your draft is kept; the message is in your history.".to_string())
    );
    // `↑` walks the history: the prompt, then the typed message.
    on_session(&opened, cx, |ws, window, cx| {
        ws.composer_takes_keyboard(window, cx);
    });
    let mut recalled = Vec::new();
    for _ in 0..3 {
        on_session(&opened, cx, |_, window, cx| {
            window.dispatch_action(Box::new(MoveUp), cx);
        });
        recalled.push(session(&opened, cx, SessionView::draft));
    }
    assert_eq!(recalled, ["p", "typed", "typed"]);
}

#[gpui::test]
fn the_queue_refuses_a_hundred_and_first_message(cx: &mut TestAppContext) {
    let opened = window_of(cx, &[&[]], &[(0, None)]);
    on_session(&opened, cx, |ws, _, cx| ws.begin_turn("first", cx));
    on_session(&opened, cx, |ws, _, cx| {
        for at in 1..=101 {
            ws.queue_message(format!("message {at}"), cx);
        }
    });
    let queued = session(&opened, cx, |ws, _| ws.queued_messages());
    assert_eq!(queued.len(), 100, "as the TUI, the 101st is refused");
    assert_eq!(queued[99], "message 100");
    assert_eq!(
        session(&opened, cx, |ws, cx| ws.composer.transient(ws, cx)),
        Some("The queue is full (100 messages wait); the prompt was not queued.".to_string())
    );
    // What is written stays in the composer, its words and all.
    on_session(&opened, cx, |ws, window, cx| {
        ws.set_text("late", window, cx);
        ws.send(window, cx);
    });
    assert_eq!(session(&opened, cx, SessionView::draft), "late");
    assert_eq!(
        session(&opened, cx, |ws, _| ws.queued_messages()).len(),
        100
    );
    assert_eq!(
        session(&opened, cx, |ws, cx| ws.composer.transient(ws, cx)),
        Some("The queue is full (100 messages wait); your message stays here.".to_string())
    );
}
