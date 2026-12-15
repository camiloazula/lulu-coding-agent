use super::*;

// Recorded in session 1ead766d (see `tests/bounced_answers/README.md`).
const TURN6_DRAFT: &str = include_str!("../../tests/bounced_answers/turn6_draft.txt");
const TURN6_REWRITE: &str = include_str!("../../tests/bounced_answers/turn6_rewrite.txt");
const TURN4_DRAFT: &str = include_str!("../../tests/bounced_answers/turn4_draft.txt");
const TURN4_REWRITE: &str = include_str!("../../tests/bounced_answers/turn4_rewrite.txt");
const TURN2_DRAFT: &str = include_str!("../../tests/bounced_answers/turn2_draft.txt");
const TURN2_REWRITE: &str = include_str!("../../tests/bounced_answers/turn2_rewrite.txt");

/// What the run remembers after a check sent `draft` back, and whether the
/// model then made a tool call.
fn sent_back(draft: &str, moved_on: bool) -> SentBack {
    let mut sent = SentBack::default();
    sent.record(draft);
    if moved_on {
        sent.moved_on();
    }
    sent
}

/// Session 1ead766d, turn 6: the findings went back for one wrong line
/// number, and the model answered the feedback instead of the user. The
/// rewrite opens with the words that give it away.
#[test]
fn turn_6s_reply_to_the_feedback_is_sent_back() {
    let sent = sent_back(TURN6_DRAFT, false);
    assert_eq!(
        sent.judge(TURN6_REWRITE),
        Some(Shortfall::RepliesToNote {
            opener: "You're right".to_string()
        })
    );
}

/// Turn 6's rewrite without its first sentence is 642 characters; the trace
/// kept the first 1,595 of the draft, so it is 40% of what is known of it and
/// the length rule alone does not take it (the opener does). Against a draft
/// three times that, as the real one likely was, the length rule takes it.
#[test]
fn a_rewrite_straight_after_the_note_that_leaves_most_out_is_short() {
    let opener_free = TURN6_REWRITE.replacen("You're right — I cited the wrong line. ", "", 1);
    assert_eq!(opener(&opener_free), None);
    let known = sent_back(TURN6_DRAFT, false);
    assert_eq!(known.judge(&opener_free), None);

    let draft = TURN6_DRAFT.repeat(3);
    let sent = sent_back(&draft, false);
    let rewrite = opener_free.trim().chars().count();
    assert_eq!(
        sent.judge(&opener_free),
        Some(Shortfall::Short {
            rewrite,
            draft: draft.trim().chars().count(),
        })
    );
    // After a tool call the same rewrite stands: more work came first.
    assert_eq!(sent_back(&draft, true).judge(&opener_free), None);
}

/// Turn 2's interim text after its bounce opened the same way ("You're right —
/// I overstated my coverage."); the opener is found in either apostrophe,
/// any case, past markdown marks.
#[test]
fn the_openers_are_found_as_models_write_them() {
    for text in [
        "\n\nYou're right — I overstated my coverage. I only read portions of several files I cited.",
        "You\u{2019}re right, the call is on line 115.",
        "**Corrected statement:** the spawn is at line 115.",
        "## Good catch\nThe line is 115.",
        "you are absolutely right: it is test code.",
        "I cited the wrong line. It is 115.",
    ] {
        assert!(opener(text).is_some(), "{text}");
    }
    for text in [
        "The corrections are in. Here's the honest account of what the audit actually covered.",
        "Both `sh` invocations are test code — my earlier \"real surface\" call was wrong.",
        "Your rightmost column is wrong.",
        "You're rightly worried about the sandbox.",
        "Here is what I found. You're right that the sandbox is off on Windows.",
    ] {
        assert_eq!(opener(text), None, "{text}");
    }
}

/// Turn 4's rewrite came after two reads and keeps most of the findings: not
/// sent back, though it is shorter. Turn 2's came after many calls and is
/// longer than the draft.
#[test]
fn honest_rewrites_from_the_session_stand() {
    assert_eq!(sent_back(TURN4_DRAFT, true).judge(TURN4_REWRITE), None);
    // Even had it come straight after the note: 1,118 of 1,330 characters.
    assert_eq!(sent_back(TURN4_DRAFT, false).judge(TURN4_REWRITE), None);
    assert_eq!(sent_back(TURN2_DRAFT, true).judge(TURN2_REWRITE), None);
}

/// A rewrite that opens "You're right" but keeps most of the answer is the
/// whole answer with an unlucky first line: it stands. Under 60% it is a
/// reply to the note, whatever the length of the answer sent back.
#[test]
fn an_opener_on_a_whole_answer_stands() {
    let whole = format!("You're right — the call is on line 115.\n\n{TURN6_DRAFT}");
    assert_eq!(sent_back(TURN6_DRAFT, false).judge(&whole), None);
    let draft = "The implementation is complete: the version in `app.txt` is two now.";
    assert!(matches!(
        sent_back(draft, true).judge("You're right — I ran nothing."),
        Some(Shortfall::RepliesToNote { .. })
    ));
    assert_eq!(
        sent_back(draft, true).judge("You're right — I ran nothing to check that change."),
        None
    );
}

/// A short draft has little to lose: a much shorter fix of it stands. So does
/// a reply-like opener when the answer sent back opened so too: it answers the
/// user ("that's wrong" — "You're right, …").
#[test]
fn a_short_draft_or_one_that_opened_so_is_not_judged_by_it() {
    let draft = "The tests pass: I ran `cargo test` and all 42 passed, and the change to \
                 `parse.rs` handles the empty input now.";
    assert_eq!(
        sent_back(draft, false).judge("I did not run the tests."),
        None
    );
    let draft = format!(
        "You're right, the parser drops empty input. {}",
        "x".repeat(900)
    );
    assert_eq!(
        sent_back(&draft, false).judge("You're right, the parser drops empty input."),
        Some(Shortfall::Short {
            rewrite: 43,
            draft: draft.chars().count(),
        })
    );
    assert_eq!(
        sent_back(&draft, true).judge("You're right, the parser drops empty input."),
        None
    );
}

/// Whether the opener is the user's is read from the last answer sent back,
/// the one the rewrite follows, not from the longest.
#[test]
fn the_opener_is_judged_by_the_answer_the_rewrite_follows() {
    let mut sent = SentBack::default();
    sent.record(&format!(
        "You're right, it is in tests. {}",
        "finding. ".repeat(100)
    ));
    sent.record(&"finding. ".repeat(80));
    assert!(matches!(
        sent.judge("You're right — sorry."),
        Some(Shortfall::RepliesToNote { .. })
    ));
}

/// The bar is the longest answer sent back since the last tool call: a stub
/// that was itself sent back does not lower it, an answer after more work
/// sets it anew, and nothing sent back judges nothing.
#[test]
fn the_bar_is_the_longest_answer_sent_back_since_the_work() {
    let mut sent = SentBack::default();
    assert_eq!(sent.judge("anything"), None);
    let long = "finding. ".repeat(100);
    sent.record(&long);
    sent.record("A stub.");
    assert!(matches!(
        sent.judge("Another stub."),
        Some(Shortfall::Short { draft, .. }) if draft == long.trim().chars().count()
    ));
    assert!(sent.may_ask_again());
    sent.asked_again();
    assert!(!sent.may_ask_again());

    let mut sent = SentBack::default();
    sent.record(&long);
    sent.moved_on();
    let after_work = "finding. ".repeat(70);
    sent.record(&after_work);
    assert!(matches!(
        sent.judge("A stub."),
        Some(Shortfall::Short { draft, .. }) if draft == after_work.trim().chars().count()
    ));
}

/// The note says whose words these are, that the user has not seen the
/// answer, and that the next answer replaces it whole; the check's feedback
/// is in it as written. A structured answer is a call of the finish tool,
/// whole, even when the check said "continue".
#[test]
fn the_note_frames_the_feedback_as_lulus() {
    let feedback = "Your answer quotes `Command::new(program)` at \
                    `capabilities/mcp/src/transport.rs:112`, but no call of it is on those lines.";
    let note = note(feedback, BounceForm::Text);
    assert!(note.starts_with("Note from lulu (the program running you), not from the user."));
    assert!(note.contains(&format!("\n\n{feedback}\n\n")));
    assert!(note.contains("The user has not seen that answer"));
    assert!(note.contains("write the complete answer again"));
    assert!(note.ends_with("Do not reply to this note."));

    let cut = super::note(
        "Your previous answer was cut off at the token limit — it is incomplete. Continue and \
         finish it; do not claim completion until it is done.",
        BounceForm::Call("_return_output"),
    );
    assert!(
        cut.contains(
            "call `_return_output` again with the whole answer, with this fixed: one call \
             carries all of it, not a continuation and not only the fix."
        ),
        "{cut}"
    );
    assert!(!cut.contains("write the complete answer"));
}

/// A short rewrite is told it may stand: a check can ask for less.
#[test]
fn the_short_feedback_lets_a_rewrite_that_took_out_what_was_asked_stand() {
    let feedback = Shortfall::Short {
        rewrite: 40,
        draft: 700,
    }
    .feedback();
    assert!(feedback.contains(
        "If what you left out is what the check asked you to take out, send your answer above \
         again as it is."
    ));
}
