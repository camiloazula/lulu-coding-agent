//! Pins of the messages that wait behind a turn: written while it runs
//! they queue, at most a hundred, they leave one at each end, a `/clear`
//! holds them until the agent answers it, and one can be taken back to edit,
//! or to the history under a draft.

use agent::AgentEvent;
use gpui::TestAppContext;
use gpui_kit::component::input::MoveUp;

use super::{session_of, Session, Time};
use crate::views::test_support::question;

/// Write `text` in the composer and press `enter`.
fn enter(session: &Session, cx: &mut TestAppContext, text: &str) {
    session.update(cx, |session_view, window, cx| {
        session_view.set_text(text, window, cx);
        session_view.send(window, cx);
    });
}

fn queued(session: &Session, cx: &mut TestAppContext) -> Vec<String> {
    session.read(cx, |session_view, _| session_view.queued_messages())
}

/// The messages the conversation shows, in order.
fn said(session: &Session, cx: &mut TestAppContext) -> Vec<String> {
    session.read(cx, |session_view, _| {
        session_view
            .conversation
            .turns()
            .iter()
            .filter_map(|turn| turn.message.map(str::to_string))
            .collect()
    })
}

#[gpui::test]
fn enter_queues_while_a_turn_runs(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    enter(&session, cx, "first");
    assert!(queued(&session, cx).is_empty(), "nothing runs: it is sent");
    assert_eq!(said(&session, cx), ["first"]);
    enter(&session, cx, "second");
    enter(&session, cx, "third");
    assert_eq!(queued(&session, cx), ["second", "third"]);
    assert_eq!(said(&session, cx), ["first"]);
    assert_eq!(session.read(cx, super::super::SessionView::draft), "");
}

#[gpui::test]
fn the_next_leaves_at_idle_and_not_under_a_question(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    enter(&session, cx, "first");
    enter(&session, cx, "second");
    enter(&session, cx, "third");
    session.apply(cx, vec![question(1, "cargo test")]);
    assert_eq!(queued(&session, cx), ["second", "third"]);
    session.update(cx, |session_view, _, cx| session_view.send_next_queued(cx));
    assert_eq!(
        queued(&session, cx),
        ["second", "third"],
        "a question waits"
    );
    // Under a question the composer is not for writing.
    enter(&session, cx, "fourth");
    assert_eq!(queued(&session, cx), ["second", "third"]);
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    assert_eq!(queued(&session, cx), ["third"], "one leaves at each end");
    assert_eq!(said(&session, cx), ["first", "second"]);
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    assert!(queued(&session, cx).is_empty());
    assert_eq!(said(&session, cx), ["first", "second", "third"]);
}

#[gpui::test]
fn a_clear_holds_the_queue_until_the_agent_answers(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, true);
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("first", cx);
    });
    session.update(cx, |session_view, _, cx| session_view.clear_now(cx));
    assert!(session.read(cx, |session_view, _| session_view
        .composer
        .outbox
        .is_clearing()));
    assert!(said(&session, cx).is_empty(), "the view is cleared at once");
    enter(&session, cx, "after the clear");
    assert_eq!(queued(&session, cx), ["after the clear"]);
    // What the old turn still sends is dropped, and holds the queue.
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    assert_eq!(queued(&session, cx), ["after the clear"]);
    assert!(session.read(cx, |session_view, _| session_view
        .composer
        .outbox
        .is_clearing()));
    // The agent's answer lets it go.
    session.apply(cx, vec![AgentEvent::SessionCleared]);
    assert!(!session.read(cx, |session_view, _| session_view
        .composer
        .outbox
        .is_clearing()));
    assert!(queued(&session, cx).is_empty());
    assert_eq!(said(&session, cx), ["after the clear"]);
}

#[gpui::test]
fn edit_queued_takes_a_message_back_unless_a_draft_is_written(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    enter(&session, cx, "first");
    enter(&session, cx, "second");
    enter(&session, cx, "third");
    // With nothing written, the message comes back to the composer.
    session.update(cx, |session_view, window, cx| {
        session_view.edit_queued(0, window, cx);
    });
    assert_eq!(queued(&session, cx), ["third"]);
    assert_eq!(session.read(cx, super::super::SessionView::draft), "second");
    // With a draft, it leaves the queue for the history, and the draft stays.
    session.update(cx, |session_view, window, cx| {
        session_view.edit_queued(0, window, cx);
    });
    assert!(queued(&session, cx).is_empty());
    assert_eq!(session.read(cx, super::super::SessionView::draft), "second");
    assert_eq!(
        session.read(cx, |session_view, cx| session_view
            .composer
            .transient(session_view, cx)),
        Some("Your draft is kept; the message is in your history.".to_string())
    );
}

#[gpui::test]
fn a_queued_prompt_that_was_not_typed_is_in_the_history_after_edit_with_a_draft(
    cx: &mut TestAppContext,
) {
    let session = session_of(cx, Time::Held, false);
    // A typed message starts the turn and is in the history.
    enter(&session, cx, "typed");
    assert!(session.read(cx, |session_view, _| session_view.conversation.running()));
    // A prompt a command gave waits behind it.
    session.update(cx, |session_view, _, cx| {
        session_view.start_turn("p".to_string(), cx);
    });
    assert_eq!(queued(&session, cx), ["p"]);
    session.update(cx, |session_view, window, cx| {
        session_view.set_text("draft", window, cx);
        session_view.edit_queued(0, window, cx);
    });
    assert!(queued(&session, cx).is_empty());
    assert_eq!(session.read(cx, super::super::SessionView::draft), "draft");
    assert_eq!(
        session.read(cx, |session_view, cx| session_view
            .composer
            .transient(session_view, cx)),
        Some("Your draft is kept; the message is in your history.".to_string())
    );
    // `↑` walks the history: the prompt, then the typed message.
    session.update(cx, |session_view, window, cx| {
        session_view.composer_takes_keyboard(window, cx);
    });
    let mut recalled = Vec::new();
    for _ in 0..3 {
        session.update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(MoveUp), cx);
        });
        recalled.push(session.read(cx, super::super::SessionView::draft));
    }
    assert_eq!(recalled, ["p", "typed", "typed"]);
}

/// A file the loader takes for a PNG: the real signature, then filler.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-test-filler";

/// Start a turn, then give `count` prompts behind it as a command does.
fn fill(session: &Session, cx: &mut TestAppContext, count: usize) {
    session.update(cx, |session_view, _, cx| {
        session_view.begin_turn("first", cx);
    });
    session.update(cx, |session_view, _, cx| {
        for at in 1..=count {
            session_view.start_turn(format!("message {at}"), cx);
        }
    });
}

fn tray(session: &Session, cx: &mut TestAppContext) -> Option<String> {
    session.read(cx, |session_view, cx| {
        session_view.composer.transient(session_view, cx)
    })
}

#[gpui::test]
fn the_queue_refuses_a_hundred_and_first_message(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    fill(&session, cx, 101);
    let waiting = queued(&session, cx);
    assert_eq!(waiting.len(), 100, "as the TUI, the 101st is refused");
    assert_eq!(waiting[99], "message 100");
    assert_eq!(
        tray(&session, cx),
        Some("The queue is full (100 messages wait); the prompt was not queued.".to_string())
    );
    // What is written stays in the composer, its words and its image.
    session.update(cx, |session_view, window, cx| {
        session_view.set_text("late", window, cx);
        session_view.attach_image_bytes(PNG.to_vec(), window, cx);
        session_view.send(window, cx);
    });
    assert_eq!(
        session.read(cx, super::super::SessionView::draft),
        "[Image #1] late"
    );
    assert_eq!(queued(&session, cx).len(), 100);
    assert_eq!(
        tray(&session, cx),
        Some("The queue is full (100 messages wait); your message stays here.".to_string())
    );
    // The image is still held: with the turn over and the queue gone, the
    // message goes with it.
    session.update(cx, |session_view, _, _| session_view.clear_queue());
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    session.update(cx, super::super::SessionView::send);
    assert_eq!(
        said(&session, cx).last().map(String::as_str),
        Some("[Image #1] late")
    );
    let pictures = session.read(cx, |session_view, _| session_view.conversation.pictures());
    assert_eq!(pictures.last().map(Vec::len), Some(1));
}

#[gpui::test]
fn the_tray_says_the_queue_is_full_while_words_wait(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    fill(&session, cx, 99);
    session.update(cx, |session_view, window, cx| {
        session_view.set_text("late", window, cx);
    });
    assert_eq!(
        tray(&session, cx),
        Some("enter queues while the turn runs".to_string())
    );
    session.update(cx, |session_view, _, cx| {
        session_view.start_turn("message 100".to_string(), cx);
    });
    assert_eq!(queued(&session, cx).len(), 100);
    assert_eq!(
        tray(&session, cx),
        Some("the queue is full: 100 messages wait".to_string())
    );
}
