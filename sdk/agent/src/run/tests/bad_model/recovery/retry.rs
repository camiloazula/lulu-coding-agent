//! Recovery tests of retry, continue and the turn after a capped one.

use super::*;

/// `/retry` runs the last question again from scratch: the question as the
/// message, none of its earlier attempts in sight, no note, no forced call.
/// It works after the second strike too, and starts the count over.
#[tokio::test]
async fn retry_runs_the_last_question_from_scratch() {
    let mut turns = stall_twice();
    turns.extend(stall_twice());
    turns.push(text_turn("notes.md says alpha-marker."));
    let session = Session::new(ScriptedModel::new(turns), "20260926-retry");
    assert!(
        session.bundle.retry_question(&session.id).await.is_none(),
        "nothing to retry yet"
    );

    session.turn(QUESTION, false).await.expect("it settles");
    session.turn("go on", false).await.expect("it settles");
    let (question, images) = session
        .bundle
        .retry_question(&session.id)
        .await
        .expect("the question can be retried");
    assert_eq!(question, QUESTION, "the question, not the resuming message");
    assert!(images.is_empty());

    let retried = session.turn(&question, true).await.expect("it settles");
    assert_eq!(retried.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = requests.last().expect("the retry asked the model");
    assert_eq!(opening.tool_choice, ToolChoice::Auto);
    assert_eq!(last_message(opening), QUESTION);
    assert_eq!(
        opening
            .messages
            .iter()
            .filter(|message| message.role != Role::System)
            .count(),
        1,
        "the attempts are out of sight: {:?}",
        opening.messages
    );
    assert_eq!(
        session
            .journal()
            .iter()
            .filter(|event| event.kind == history::HistoryKind::TurnRecovered)
            .count(),
        1,
        "only the message after the stall resumed; the retry did not"
    );
}

/// A resume that does not require a call is still the first strike: stalling
/// again gives up, and the message after that is an ordinary turn.
#[tokio::test]
async fn a_second_stall_after_a_free_resume_still_gives_up() {
    let mut turns = stall_twice();
    turns.extend(stall_twice());
    turns.push(text_turn("Here is what I know."));
    let session = Session::new(ScriptedModel::new(turns), "20261206-free-resume-strikes");

    let first = session.turn(QUESTION, false).await.expect("it settles");
    assert!(!first.incomplete().expect("incomplete").recovery_spent);

    let again = session
        .turn("and the other file?", false)
        .await
        .expect("it settles");
    let ending = again.incomplete().expect("the resumed turn stalls too");
    assert!(ending.recovery_spent, "the second strike");
    let requests = session.requests();
    assert_eq!(requests[2].tool_choice, ToolChoice::Auto, "a free resume");
    assert!(last_message(&requests[2]).starts_with(RESUME_OPEN));

    let after = session
        .turn("and the third file?", false)
        .await
        .expect("it settles");
    assert_eq!(after.output(), "Here is what I know.");
    let requests = session.requests();
    assert!(
        !mentions(&requests[4], RESUME_KIND),
        "nothing resumes the turn after the second strike"
    );
}

/// "continue" with an image is a new message (it brings something), so the
/// turn resumes with the note and a free choice, and the image rides with it.
#[tokio::test]
async fn continue_with_an_image_does_not_require_a_call() {
    let mut turns = stall_twice();
    turns.push(call_turn("r2", "read", &read_args("notes.md")));
    turns.push(text_turn("notes.md says alpha-marker."));
    let session = Session::new(ScriptedModel::new(turns), "20261206-continue-image");
    session.turn(QUESTION, false).await.expect("it settles");

    let image = Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    let resumed = session
        .turn_with_images("continue", vec![image])
        .await
        .expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = &requests[2];
    assert!(last_message(opening).starts_with(RESUME_OPEN));
    assert_eq!(opening.tool_choice, ToolChoice::Auto, "an image is new");
}

/// A turn that ended at the iteration limit with a report is not resumed with a
/// forced call, and the model that answers the next message reads the report
/// the user read: the turn's own messages are out of its view, so the note
/// carries it.
#[tokio::test]
async fn the_turn_after_a_capped_turn_sees_its_report() {
    for words in ["go on", "and what about the other file?"] {
        let session = Session::capped(
            ScriptedModel::new(vec![
                call_turn("r1", "read", &read_args("notes.md")),
                text_turn("Found: notes.md says alpha-marker. Left: the other files."),
                text_turn("Going on from the report."),
            ]),
            "20261206-capped-report",
            None,
            1,
        );
        let first = session.turn(QUESTION, false).await.expect("it settles");
        let ending = first
            .incomplete()
            .expect("the cap ends the turn incomplete");
        assert_eq!(ending.reason, IncompleteReason::IterationCap);

        let second = session.turn(words, false).await.expect("it settles");
        assert_eq!(second.output(), "Going on from the report.", "{words}");

        let requests = session.requests();
        let opening = requests.last().expect("a request");
        assert_eq!(
            opening.tool_choice,
            ToolChoice::Auto,
            "{words}: a call is not forced after a report"
        );
        let message = last_message(opening);
        assert!(
            message.contains("Found: notes.md says alpha-marker. Left: the other files."),
            "{words}: {message}"
        );
        assert!(!message.contains("make the tool call now"), "{message}");
        assert!(!message.contains("<turn_incomplete"), "{message}");
    }
}
