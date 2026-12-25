//! Recovery tests of what a stopped or failed turn keeps in its marker.

use super::*;

/// What a stopped turn did before the stop is kept: the saved marker names
/// the calls that finished (the aborted run left no messages), the next
/// request carries the same lines in its note, and a later turn still reads
/// them in the history.
#[tokio::test]
async fn what_a_stopped_turn_read_is_kept_in_its_marker_and_the_note() {
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("never streamed"),
        text_turn("notes.md says alpha-marker."),
        text_turn("Nothing more to add."),
    ])
    .hanging(&[1]);
    let session = Session::new(model, "20261210-stopped-work");

    session.turn_cancelled_at(QUESTION, 2).await;

    let transcript = session.transcript().await;
    assert_eq!(transcript.len(), 2, "{transcript:?}");
    let marker = &transcript[1];
    assert!(marker.starts_with("<turn_cancelled>"), "{marker}");
    assert!(
        marker.contains("What it did before the stop:\n- read notes.md -> ok"),
        "{marker}"
    );
    assert!(marker.contains("no assistant answer was completed or saved"));
    assert!(!marker.contains("background job"), "no job was started");

    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let note = last_message(&requests[2]);
    assert!(note.starts_with(RESUME_OPEN), "{note}");
    assert!(
        note.contains("What you did before it stopped, oldest first:\n- read notes.md -> ok"),
        "{note}"
    );
    assert!(
        !mentions(&requests[2], "<turn_cancelled>"),
        "the marker is out of sight"
    );

    // The next turn after that reads the saved marker in the history.
    session.turn("and now?", false).await.expect("it settles");
    let requests = session.requests();
    let later = requests.last().expect("a request");
    assert!(
        mentions(later, "What it did before the stop:\n- read notes.md -> ok"),
        "{:?}",
        later
            .messages
            .iter()
            .map(Message::text_content)
            .collect::<Vec<_>>()
    );
}

/// A turn that failed keeps what it did the same way.
#[tokio::test]
async fn what_a_failed_turn_did_is_kept_in_its_marker() {
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("never streamed"),
    ])
    .failing(&[1]);
    let session = Session::new(model, "20261210-failed-work");

    assert!(session.turn(QUESTION, false).await.is_none());

    let transcript = session.transcript().await;
    assert!(
        transcript[1].starts_with("<turn_errored>"),
        "{transcript:?}"
    );
    assert!(
        transcript[1].contains("What it did before it failed:\n- read notes.md -> ok"),
        "{}",
        transcript[1]
    );
}
