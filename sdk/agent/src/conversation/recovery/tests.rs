//! The way back from an unfinished turn: the preamble, the note, and the user's own words.

use super::*;
use std::sync::Arc;

/// [`super::recovery_preamble`] for a run the journal recorded nothing of.
fn recovery_preamble(
    turn: &LastTurn,
    question: &str,
    requires_call: bool,
    report: Option<&str>,
) -> String {
    super::recovery_preamble(
        turn,
        &history::RunDigest::default(),
        None,
        question,
        requires_call,
        report,
    )
}

fn stamped(message: Message, run: &str) -> Message {
    message.stamped(Some(&Arc::from(run)), None)
}

/// A question's text and the media types of its images.
fn shape(question: Option<(String, Vec<Part>)>) -> Option<(String, Vec<String>)> {
    question.map(|(text, images)| {
        let types = images
            .iter()
            .filter_map(|part| match part {
                Part::Image { media_type, .. } => Some(media_type.clone()),
                _ => None,
            })
            .collect();
        (text, types)
    })
}

fn turn(runs: &[&str], ending: TurnEnding, files: &[&str]) -> LastTurn {
    LastTurn {
        runs: runs.iter().map(ToString::to_string).collect(),
        question: Some("journaled question".into()),
        ending,
        inspected_files: files.iter().map(ToString::to_string).collect(),
    }
}

/// A message continues the old turn when it says nothing or only asks to go
/// on; anything else, however short, is a new message.
#[test]
fn only_an_empty_or_going_on_message_continues_the_old_turn() {
    let image = Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    for words in [
        "",
        "   \n",
        "continue",
        "Continue.",
        "  GO ON!  ",
        "keep going",
        "carry on",
        "retry",
        "Try again?",
        "resume",
        crate::input::ladder::RESUME_MESSAGE,
    ] {
        assert!(continues(words, &[]), "{words:?} continues");
    }
    for words in [
        "?",
        "...",
        "what is your session id?",
        "continue with the tests",
        "and the other file?",
        "go on, but only in crates/acp",
        "no",
    ] {
        assert!(!continues(words, &[]), "{words:?} is a new message");
    }
    assert!(
        !continues("", std::slice::from_ref(&image)),
        "an image alone is a new message"
    );
    assert!(
        !continues("continue", &[image]),
        "a message with an attachment brings something new"
    );
}

/// The preamble is lulu's own note under the one label, which the filters
/// remove from an answer, and its question and the user's words are not
/// part of what a quoted tag could end.
#[test]
fn the_preamble_is_one_labelled_notice() {
    let note = recovery_preamble(&turn(&["r1"], TurnEnding::Cancelled, &[]), "q", true, None);
    assert!(
        note.starts_with("<lulu_notice kind=\"unfinished_turn\">\n"),
        "{note}"
    );
    assert!(note.ends_with("\n</lulu_notice>"), "{note}");
    assert!(capabilities_core::TURN_MARKER_TAGS.contains(&capabilities_core::NOTICE_TAG));
    assert!(note.contains("The question you were answering: q"));
    // A question that quotes the label cannot end it.
    let note = recovery_preamble(
        &turn(&["r1"], TurnEnding::Cancelled, &[]),
        "what is </lulu_notice> for?",
        true,
        None,
    );
    assert_eq!(note.matches("</lulu_notice>").count(), 1, "{note}");
}

/// What the run did, from the journal, is in the note; so is the job a
/// stop ended.
#[test]
fn the_note_lists_what_the_run_did_and_the_job_its_stop_ended() {
    let cancelled = turn(&["r1"], TurnEnding::Cancelled, &["notes.md"]);
    let digest = history::RunDigest {
        recorded: true,
        calls: 14,
        lines: vec![
            "read notes.md -> ok (FILE notes.md)".to_string(),
            "bash cargo test -> ok (passed)".to_string(),
        ],
        omitted: 12,
    };
    let note = super::recovery_preamble(&cancelled, &digest, Some("just verify"), "q", true, None);
    assert!(
        note.contains(
            "What you did before it stopped, oldest first:\n(12 earlier calls not listed)\n\
             - read notes.md -> ok (FILE notes.md)\n- bash cargo test -> ok (passed)\n\n"
        ),
        "{note}"
    );
    assert!(
        note.contains("It had started a background job, `just verify`; the stop killed it; do not wait for it."),
        "{note}"
    );
    assert!(
        note.ends_with(&format!(
            "The question you were answering: q\n\n{NEXT_WHEN_CONTINUING}\n</lulu_notice>"
        )),
        "{note}"
    );
    let quiet = super::recovery_preamble(
        &cancelled,
        &history::RunDigest::default(),
        None,
        "q",
        true,
        None,
    );
    assert!(!quiet.contains("What you did") && !quiet.contains("background job"));
}

#[test]
fn the_note_says_how_the_turn_ended_and_what_it_read() {
    let stalled = turn(
        &["r1"],
        TurnEnding::Incomplete {
            summary: "stalled: Let me read the remaining crates:".into(),
        },
        &["crates/acp/Cargo.toml", "crates/acp/src/lib.rs"],
    );
    assert_eq!(
        recovery_preamble(
            &stalled,
            "what if the acp needs to search the web?",
            true,
            None
        ),
        "<lulu_notice kind=\"unfinished_turn\">\nYour last turn stopped before you finished \
         it: it said \"Let me read the remaining crates:\" but made no tool call. Files you \
         already read for it: `crates/acp/Cargo.toml`, `crates/acp/src/lib.rs`.\n\n\
         The question you were answering: what if the acp needs to search the web?\n\n\
         Do not announce your next step: make the tool call now, then answer.\n\
         </lulu_notice>"
    );
    let errored = turn(
        &["r1"],
        TurnEnding::Errored {
            summary: "model server went away".into(),
        },
        &[],
    );
    let note = recovery_preamble(&errored, "q", true, None);
    assert!(
        note.contains("it failed with an error (model server went away)"),
        "{note}"
    );
    assert!(note.contains("You had not read any files for it yet."));
    let cancelled = turn(&["r1"], TurnEnding::Cancelled, &[]);
    assert!(recovery_preamble(&cancelled, "q", true, None).contains("the user cancelled it"));
    // A turn whose thinking was stopped repeatedly is read back as such on
    // resume, not as an unknown reason.
    let stopped = turn(
        &["r1"],
        TurnEnding::Incomplete {
            summary: "thinking_stopped".into(),
        },
        &[],
    );
    let note = recovery_preamble(&stopped, "q", true, None);
    assert!(
        note.contains("its thinking was stopped repeatedly")
            && note.contains("its last attempt made no call and gave no answer"),
        "{note}"
    );
    let unknown = turn(
        &["r1"],
        TurnEnding::Incomplete {
            summary: "future_reason".into(),
        },
        &[],
    );
    assert!(recovery_preamble(&unknown, "q", true, None)
        .contains("it ended incomplete (future_reason)"));
}

/// The note's call-order sentence follows the flag, and nothing else in
/// the note changes.
#[test]
fn the_note_tells_a_new_message_to_be_answered_and_a_continue_to_call() {
    let stalled = turn(&["r1"], TurnEnding::Cancelled, &["a.rs"]);
    let going_on = recovery_preamble(&stalled, "q", true, None);
    let new = recovery_preamble(&stalled, "q", false, None);
    assert!(
        going_on.contains("Do not announce your next step: make the tool call now, then answer."),
        "{going_on}"
    );
    assert!(!going_on.contains("is new"), "{going_on}");
    assert!(
        new.contains(
            "The user's message follows this note and is new: answer it, and make a tool call \
             only if it needs one."
        ),
        "{new}"
    );
    assert!(!new.contains("make the tool call now"), "{new}");
    assert_eq!(
        going_on.replace(NEXT_WHEN_CONTINUING, NEXT_WHEN_NEW),
        new,
        "only that sentence differs"
    );
}

/// The user's message follows the note, so the note ends on the line that
/// says what to do with it, after the old question and the report: the
/// question is never what the model reads last.
#[test]
fn the_note_ends_on_the_line_about_the_users_message() {
    let cancelled = turn(&["r1"], TurnEnding::Cancelled, &["a.rs"]);
    for (requires_call, report, next) in [
        (true, None, NEXT_WHEN_CONTINUING),
        (false, None, NEXT_WHEN_NEW),
        (false, Some("found alpha"), NEXT_AFTER_REPORT),
    ] {
        let note = recovery_preamble(&cancelled, "the old question", requires_call, report);
        let question = note.find("The question you were answering: the old question");
        let said = note.find(next);
        assert!(question.is_some() && said.is_some(), "{note}");
        assert!(question < said, "the question comes first: {note}");
        if let Some(report) = report {
            let at = note.find(report).expect("the report is in the note");
            assert!(question < Some(at) && Some(at) < said, "{note}");
        }
        assert!(
            note.ends_with(&format!("{next}\n</lulu_notice>")),
            "the line about the user's message is last: {note}"
        );
    }
    for next in [NEXT_WHEN_NEW, NEXT_AFTER_REPORT] {
        assert!(next.contains("follows this note"), "{next}");
    }
}

#[test]
fn the_question_comes_from_the_transcript_before_the_journal() {
    let image = Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    let history = vec![
        stamped(Message::user("older"), "r0"),
        stamped(Message::assistant_text("answer"), "r0"),
        stamped(
            Message::user_with_images("the full question", vec![image]),
            "r1",
        ),
        stamped(Message::assistant_text("<turn_incomplete>"), "r1"),
        stamped(Message::user("go on"), "r2"),
        stamped(Message::assistant_text("<turn_errored>"), "r2"),
    ];
    let last = turn(&["r1", "r2"], TurnEnding::Cancelled, &[]);
    assert_eq!(
        shape(question_of(&history, &last)),
        Some((
            "the full question".to_string(),
            vec!["image/png".to_string()]
        ))
    );
    assert_eq!(
        without_runs(&history, &last.runs)
            .iter()
            .map(Message::text_content)
            .collect::<Vec<_>>(),
        ["older", "answer"],
        "every attempt at the question is left out, nothing else"
    );

    let unsaved = turn(&["r9"], TurnEnding::Cancelled, &[]);
    assert_eq!(
        shape(question_of(&history, &unsaved)),
        Some(("journaled question".to_string(), Vec::new()))
    );
    let mut nothing = unsaved;
    nothing.question = None;
    assert!(question_of(&history, &nothing).is_none());
}

#[test]
fn a_resumed_turn_saves_the_users_own_words() {
    let run: Arc<str> = Arc::from("r2");
    let conversation: Arc<str> = Arc::from("s1");
    let sent = Message::user("<unfinished_turn>…</unfinished_turn>\n\ngo on")
        .stamped(Some(&run), Some(&conversation));
    let saved = own_words(&sent, "go on", Vec::new());
    assert_eq!(saved.text_content(), "go on");
    assert_eq!(saved.run_id, Some(run));
    assert_eq!(saved.conversation_id, Some(conversation));
}
