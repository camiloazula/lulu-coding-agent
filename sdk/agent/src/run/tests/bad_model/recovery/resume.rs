//! Recovery tests: the tail a turn leaves, and the next message resuming a stalled turn.

use super::*;

/// The tail says nothing the request already says (#677): the first request
/// of a fresh turn carries no task-state block (the question is the message
/// right above it, and nothing else is observed yet), and the next carries
/// what the turn read, not the question again.
#[tokio::test]
async fn a_fresh_turn_does_not_repeat_its_question_in_the_tail() {
    let session = Session::new(
        ScriptedModel::new(vec![
            call_turn("r1", "read", &read_args("notes.md")),
            text_turn("notes.md says alpha-marker."),
        ]),
        "20261106-fresh-turn-tail",
    );
    let ended = session.turn(QUESTION, false).await.expect("it settles");
    assert_eq!(ended.output(), "notes.md says alpha-marker.");

    let requests = session.requests();
    assert_eq!(requests.len(), 2);
    assert!(
        !mentions(&requests[0], "# Current task state"),
        "the first request repeats the question: {:?}",
        requests[0].messages.last().map(Message::text_content)
    );
    assert_eq!(last_message(&requests[0]), QUESTION);
    let second = &requests[1];
    assert!(mentions(second, "# Current task state"), "{second:?}");
    assert!(
        mentions(second, "- Inspected files: notes.md"),
        "{second:?}"
    );
    assert!(!mentions(second, "Latest user request"), "{second:?}");
}

/// A failing command of thousands of characters is not repeated in the tail
/// of every request after it: the task state shows its first line, once, and
/// the block stays small. The journal keeps the command whole.
#[tokio::test]
async fn a_failed_multi_line_command_is_one_short_line_in_the_tail() {
    let mut command = String::from("ls first-line-marker && false\n");
    while command.len() < 6_000 {
        command.push_str("# padding-marker that a model pasted into a script\n");
    }
    // The last line decides the exit status: the command fails.
    command.push_str("false\n");
    let session = Session::in_mode(
        ScriptedModel::new(vec![
            call_turn(
                "b1",
                "bash",
                &serde_json::json!({ "command": command }).to_string(),
            ),
            call_turn("r1", "read", &read_args("notes.md")),
            call_turn("b2", "bash", r#"{"command":"echo second-marker"}"#),
            text_turn("done"),
        ]),
        "20261110-failed-command-tail",
        Some("bypass"),
    );
    let ended = session.turn(QUESTION, false).await.expect("it settles");
    assert_eq!(ended.output(), "done");

    let requests = session.requests();
    assert_eq!(requests.len(), 4);
    let tail = tail_of(&requests[3]);
    assert_eq!(
        tail.matches("ls first-line-marker && false…").count(),
        1,
        "the first line, once: {tail}"
    );
    assert!(
        tail.contains("- Failed commands:\n  - ls first-line-marker && false…\n"),
        "{tail}"
    );
    assert!(
        tail.contains("- Passed commands:\n  - echo second-marker"),
        "{tail}"
    );
    assert!(!tail.contains("padding-marker"), "{tail}");
    assert!(
        tail.chars().count() < 1_000,
        "{} characters: {tail}",
        tail.chars().count()
    );
    // The events file has the command whole (a `history_lookup` of it shows
    // the cut of about 160 characters the event records).
    let journaled = session
        .journal()
        .into_iter()
        .find_map(|event| {
            event
                .command
                .filter(|found_command| found_command.contains("padding-marker"))
        })
        .expect("the command is journaled");
    assert_eq!(journaled, command);
}

/// After a stall, one message of any wording resumes the turn: the model no
/// longer sees its stalled turn, but a note on it (what it said, the files it
/// read) and the question restated. It must call a tool when the message only
/// asks to go on, and chooses freely when it is about something else. The
/// saved conversation keeps the user's own words.
#[tokio::test]
async fn the_next_message_resumes_a_stalled_turn_whatever_its_words() {
    for (words, first_choice) in [
        ("?", ToolChoice::Auto),
        ("and the other file?", ToolChoice::Auto),
        ("what is your session id?", ToolChoice::Auto),
        ("go on", ToolChoice::Required),
        ("Continue.", ToolChoice::Required),
    ] {
        let mut turns = vec![call_turn("r1", "read", &read_args("notes.md"))];
        turns.extend(stall_twice());
        turns.push(call_turn("r2", "read", &read_args("notes.md")));
        turns.push(text_turn("notes.md says alpha-marker."));
        let session = Session::new(ScriptedModel::new(turns), "20260926-resume-any-words");

        let first = session.turn(QUESTION, false).await.expect("it settles");
        let ending = first.incomplete().expect("the stall ends incomplete");
        assert!(!ending.recovery_spent, "{words}: the first strike");

        let resumed = session.turn(words, false).await.expect("it settles");
        assert_eq!(resumed.output(), "notes.md says alpha-marker.", "{words}");

        let requests = session.requests();
        assert_eq!(requests.len(), 5, "{words}");
        let opening = &requests[3];
        assert_eq!(opening.tool_choice, first_choice, "{words}");
        assert_eq!(
            requests[4].tool_choice,
            ToolChoice::Auto,
            "{words}: only the first request is forced"
        );
        let message = last_message(opening);
        assert!(message.starts_with(RESUME_OPEN), "{message}");
        // The note's call-order sentence follows the choice.
        let (said, unsaid) = if first_choice == ToolChoice::Required {
            (
                "Do not announce your next step: make the tool call now, then answer.",
                "is new: answer it",
            )
        } else {
            (
                "The user's message follows this note and is new: answer it, and make a tool call \
                 only if it needs one.",
                "make the tool call now",
            )
        };
        assert!(message.contains(said), "{words}: {message}");
        assert!(!message.contains(unsaid), "{words}: {message}");
        assert!(
            message.contains("it said \"I'll read the key crates next.\" but made no tool call"),
            "{message}"
        );
        assert!(
            message.contains("Files you already read for it: `notes.md`."),
            "{message}"
        );
        assert!(
            message.contains(&format!("The question you were answering: {QUESTION}")),
            "{message}"
        );
        assert!(
            message.ends_with(&format!("</lulu_notice>\n\n{words}")),
            "{message}"
        );
        // The note restates the question, so the tail does not.
        assert!(
            !mentions(opening, "Latest user request"),
            "{words}: the question is said twice"
        );
        // The stalled turn is out of sight: neither its narration, nor its
        // marker, nor the question as a message of its own.
        for gone in ["<turn_incomplete", "Let me read the remaining crates:"] {
            assert!(!mentions(opening, gone), "{words}: {gone} is still sent");
        }
        assert_eq!(
            opening
                .messages
                .iter()
                .filter(|sent| sent.role == Role::User)
                .count(),
            1,
            "{words}: the question is restated once, in the note"
        );

        let transcript = session.transcript().await;
        assert_eq!(transcript.len(), 4, "{words}: {transcript:?}");
        assert_eq!(transcript[0], QUESTION);
        assert!(
            transcript[1].starts_with("<turn_incomplete"),
            "{transcript:?}"
        );
        assert_eq!(transcript[2], words, "the user's own words are saved");
        assert_eq!(transcript[3], "notes.md says alpha-marker.");

        let journal = session.journal();
        let recovered: Vec<_> = journal
            .iter()
            .filter(|event| event.kind == history::HistoryKind::TurnRecovered)
            .collect();
        assert_eq!(recovered.len(), 1, "{journal:?}");
        assert_eq!(recovered[0].summary.as_deref(), Some(QUESTION));
        let asked = journal
            .iter()
            .find(|event| event.kind == history::HistoryKind::UserRequest)
            .expect("the question is journaled");
        assert_eq!(
            recovered[0].target.as_deref(),
            Some(asked.run_id.as_str()),
            "it names the run it resumed"
        );
    }
}

/// A resumed turn that stalls again is the second strike: it ends with the
/// plain give-up notice, and the message after it is an ordinary turn, with
/// no note and no forced call. Nothing loops.
#[tokio::test]
async fn a_second_stall_gives_up_and_the_next_message_does_not_resume() {
    let mut turns = stall_twice();
    turns.extend(stall_twice());
    turns.push(text_turn("Here is what I know."));
    let session = Session::new(ScriptedModel::new(turns), "20260926-two-strikes");

    let first = session.turn(QUESTION, false).await.expect("it settles");
    assert!(!first.incomplete().expect("incomplete").recovery_spent);

    let again = session.turn("continue", false).await.expect("it settles");
    let ending = again.incomplete().expect("the resumed turn stalls too");
    assert!(ending.recovery_spent, "the second strike");
    let notice = ending.notice();
    assert!(
        notice.starts_with("Stopped again before finishing"),
        "{notice}"
    );
    for choice in ["/retry", "rephrase", "stronger model"] {
        assert!(notice.contains(choice), "{notice}");
    }

    let after = session.turn("continue", false).await.expect("it settles");
    assert_eq!(after.output(), "Here is what I know.");
    let requests = session.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(
        requests
            .iter()
            .map(|request| request.tool_choice)
            .collect::<Vec<_>>(),
        [
            ToolChoice::Auto,
            ToolChoice::Required,
            ToolChoice::Required,
            ToolChoice::Required,
            ToolChoice::Auto,
        ],
        "the first turn's nudge, the resume and its nudge, then a plain turn"
    );
    assert!(last_message(&requests[2]).starts_with(RESUME_OPEN));
    assert_eq!(
        last_message(&requests[4]),
        "continue",
        "no note after giving up"
    );
    assert!(!mentions(&requests[4], RESUME_KIND));
}

/// A turn whose run failed is saved with its question and resumes the same
/// way: the note says it failed, the question is restated, a call is forced.
#[tokio::test]
async fn an_errored_turn_resumes_the_same_way() {
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("never streamed"),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .failing(&[1]);
    let session = Session::new(model, "20260926-errored-resume");

    assert!(
        session.turn(QUESTION, false).await.is_none(),
        "the run fails"
    );
    let transcript = session.transcript().await;
    assert_eq!(
        transcript[0], QUESTION,
        "the failed turn keeps its question"
    );
    assert!(
        transcript[1].starts_with("<turn_errored>"),
        "{transcript:?}"
    );

    let resumed = session.turn("try again", false).await.expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = &requests[2];
    assert_eq!(opening.tool_choice, ToolChoice::Required, "it continues");
    let message = last_message(opening);
    assert!(
        message.contains("it failed with an error (") && message.contains("went away"),
        "{message}"
    );
    assert!(message.contains("`notes.md`"), "{message}");
    assert!(message.contains(QUESTION), "{message}");
    assert!(!mentions(opening, "<turn_errored>"));
}

/// A cancelled turn resumes the same way.
#[tokio::test]
async fn a_cancelled_turn_resumes_the_same_way() {
    let model = ScriptedModel::new(vec![
        text_turn("never streamed"),
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("notes.md says alpha-marker."),
    ])
    .hanging(&[0]);
    let session = Session::new(model, "20260926-cancelled-resume");

    session.cancelled_turn(QUESTION).await;
    let resumed = session.turn("go on", false).await.expect("it settles");
    assert_eq!(resumed.output(), "notes.md says alpha-marker.");
    let requests = session.requests();
    let opening = &requests[1];
    assert_eq!(opening.tool_choice, ToolChoice::Required);
    let message = last_message(opening);
    assert!(message.contains("the user cancelled it"), "{message}");
    assert!(message.contains(QUESTION), "{message}");
    assert!(!mentions(opening, "<turn_cancelled>"));
}
