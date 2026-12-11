//! Tests of an approval's choices.

use super::allow_for_session;

/// An approval's choices read as the question card's (§9.11).
#[test]
fn an_approvals_choices_are_the_question_cards_words() {
    assert_eq!(super::ALLOW_ONCE, "Allow once");
    assert_eq!(
        allow_for_session("cargo test"),
        "Allow cargo test for this session"
    );
    assert_eq!(super::DENY_AND_SAY_WHY, "Deny, and tell Lulu why");
}
