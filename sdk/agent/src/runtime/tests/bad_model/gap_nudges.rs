//! Bad-model tests of the stall nudge: a blank-line gap or a tool-use stop with no call.

use super::*;

/// Answers that only look like announcements are accepted as they are.
#[tokio::test]
async fn a_listed_answer_or_let_me_know_is_not_nudged() {
    for answer in [
        "Here are the options:\n\n1. keep the cache\n2. drop it",
        "notes.md says alpha-marker. Let me know if you want more.",
        "Let me know if you want more.",
    ] {
        let (result, requests) = run_stall(vec![text_turn(answer)]).await;
        assert_eq!(result.end, RunEnd::Output(answer.into()), "{answer}");
        assert_eq!(requests.len(), 1, "{answer}");
    }
}

/// The newlines a model writes before a tool call, with no call after
/// them, are a stall even when no sentence announces one.
#[tokio::test]
async fn a_blank_line_gap_is_nudged() {
    let gap = "\n".repeat(STALL_BLANK_RUN + 2);
    let (result, requests) = run_stall(vec![
        text_turn(&format!("Reading the notes.{gap}Reading the notes again.")),
        text_turn("notes.md says alpha-marker."),
    ])
    .await;

    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].tool_choice, ToolChoice::Required);
    assert_eq!(stall_nudges(&requests[1]), 1);
}

/// The stall checks judge the raw reply, never the cleaned one: with the
/// sanitizer registered, a blank-line gap (which cleaning would collapse into
/// a paragraph break) is still caught and nudged, the retry carries the reply
/// as the model wrote it, and only the accepted answer is cleaned, its code
/// block byte for byte as written.
#[tokio::test]
async fn a_blank_line_gap_is_caught_before_the_answer_is_cleaned() {
    let gap = "\n".repeat(STALL_BLANK_RUN + 2);
    let stalled = format!("Reading the notes.   {gap}Reading the notes again.");
    let code = "```text\nalpha-marker  \n\n\n\n```\n";
    let (result, requests) = run_stall(vec![
        text_turn(&stalled),
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn(&format!("notes.md says:  \n\n\n\n{code}")),
    ])
    .await;

    assert_eq!(
        result.end,
        RunEnd::Output(format!("notes.md says:\n\n{code}"))
    );
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].tool_choice, ToolChoice::Required);
    assert_eq!(stall_nudges(&requests[1]), 1);
    let kept = &requests[1].messages[requests[1].messages.len() - 2];
    assert_eq!(kept.role, Role::Assistant);
    assert_eq!(kept.text_content(), stalled);
}

/// The server says the reply stopped to call a tool, but no call arrived:
/// believe the stop reason, with or without text.
#[tokio::test]
async fn a_tool_use_stop_with_no_call_is_nudged() {
    for text in ["notes.md holds one marker.", ""] {
        let (result, requests) = run_stall(vec![
            stop_turn(text, StopReason::ToolUse),
            call_turn("r1", "read", &read_args("notes.md")),
            text_turn("It says alpha-marker."),
        ])
        .await;

        assert_eq!(
            result.end,
            RunEnd::Output("It says alpha-marker.".into()),
            "{text:?}"
        );
        assert_eq!(requests.len(), 3, "{text:?}");
        assert_eq!(requests[1].tool_choice, ToolChoice::Required, "{text:?}");
        let nudge = requests[1]
            .messages
            .last()
            .map(Message::text_content)
            .unwrap_or_default();
        assert!(nudge.contains("no tool call arrived"), "{nudge}");
        // An empty reply is kept as a placeholder, never as empty parts.
        let kept = &requests[1].messages[requests[1].messages.len() - 2];
        assert_eq!(kept.role, Role::Assistant);
        assert!(!kept.parts.is_empty(), "{text:?}");
    }
}
