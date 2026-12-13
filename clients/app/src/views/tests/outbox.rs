//! Pins of the messages that wait behind a turn: written while it runs
//! they queue, they leave one at each end, a `/clear` holds them until the
//! agent answers it, and one can be taken back to edit.

use agent::AgentEvent;
use gpui::TestAppContext;

use super::{session_of, Session, Time};
use crate::views::test_support::question;

/// Write `text` in the composer and press `enter`.
fn enter(session: &Session, cx: &mut TestAppContext, text: &str) {
    session.update(cx, |ws, window, cx| {
        ws.set_text(text, window, cx);
        ws.send(window, cx);
    });
}

fn queued(session: &Session, cx: &mut TestAppContext) -> Vec<String> {
    session.read(cx, |ws, _| ws.queued_messages())
}

/// The messages the conversation shows, in order.
fn said(session: &Session, cx: &mut TestAppContext) -> Vec<String> {
    session.read(cx, |ws, _| {
        ws.conversation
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
    session.update(cx, |ws, _, cx| ws.send_next_queued(cx));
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
    session.update(cx, |ws, _, cx| ws.begin_turn("first", cx));
    session.update(cx, |ws, _, cx| ws.clear_now(cx));
    assert!(session.read(cx, |ws, _| ws.composer.outbox.is_clearing()));
    assert!(said(&session, cx).is_empty(), "the view is cleared at once");
    enter(&session, cx, "after the clear");
    assert_eq!(queued(&session, cx), ["after the clear"]);
    // What the old turn still sends is dropped, and holds the queue.
    session.apply(cx, vec![AgentEvent::TurnIdle]);
    assert_eq!(queued(&session, cx), ["after the clear"]);
    assert!(session.read(cx, |ws, _| ws.composer.outbox.is_clearing()));
    // The agent's answer lets it go.
    session.apply(cx, vec![AgentEvent::SessionCleared]);
    assert!(!session.read(cx, |ws, _| ws.composer.outbox.is_clearing()));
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
    session.update(cx, |ws, window, cx| ws.edit_queued(0, window, cx));
    assert_eq!(queued(&session, cx), ["third"]);
    assert_eq!(session.read(cx, super::super::SessionView::draft), "second");
    // With a draft, it leaves the queue for the history, and the draft stays.
    session.update(cx, |ws, window, cx| ws.edit_queued(0, window, cx));
    assert!(queued(&session, cx).is_empty());
    assert_eq!(session.read(cx, super::super::SessionView::draft), "second");
    assert_eq!(
        session.read(cx, |ws, cx| ws.composer.transient(ws, cx)),
        Some("Your draft is kept; the message is in your history.".to_string())
    );
}
