//! Mechanical compaction: truncation, the summary, the split, and no orphaned tool result.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

fn tool_call_msg(id: &str) -> Message {
    Message::new(
        Role::Assistant,
        vec![Part::ToolCall {
            id: id.into(),
            name: "read".into(),
            args: serde_json::json!({}),
        }],
    )
}

fn tool_result_msg(call_id: &str) -> Message {
    Message::new(
        Role::User,
        vec![Part::ToolResult {
            call_id: call_id.into(),
            content: "ok".into(),
        }],
    )
}

#[test]
fn truncate_chars_no_op_under_limit() {
    assert_eq!(truncate_chars("short", 100), "short");
}

#[test]
fn truncate_chars_appends_ellipsis() {
    let out = truncate_chars(&"a".repeat(100), 10);
    assert_eq!(out.chars().count(), 11);
    assert!(out.ends_with('…'));
}

#[test]
fn mechanical_summary_preserves_chronology_and_is_bounded() {
    let messages = vec![
        Message::user("request-one"),
        Message::assistant_text("answer-one"),
        Message::user("request-two"),
        Message::assistant_text("answer-two"),
        Message::user("request-three"),
        Message::assistant_text("answer-three"),
        Message::user("request-four"),
        Message::assistant_text("answer-four"),
    ];
    let compacted = compact(messages);
    let summary = compacted[1].text_content();
    let request = summary.find("request-one").expect("first request retained");
    let answer = summary.find("answer-one").expect("first answer retained");
    assert!(
        request < answer,
        "request/answer chronology must be retained"
    );
    assert!(
        summary.chars().count() <= MECHANICAL_SUMMARY_MAX_CHARS + 64,
        "summary envelope plus body stays bounded"
    );
    assert_eq!(
        compacted[0].text_content(),
        SUMMARY_PROMPT,
        "the mechanical summary opens with the one shared prompt"
    );
}

#[test]
fn mechanical_compaction_reduces_estimated_tokens_for_long_text() {
    let messages: Vec<Message> = (0..10)
        .flat_map(|i| {
            [
                Message::user(format!("request {i}: {}", "u".repeat(2_000))),
                Message::assistant_text(format!("answer {i}: {}", "a".repeat(2_000))),
            ]
        })
        .collect();
    let before = model::estimate::history_tokens(&messages);
    let compacted = compact(messages);
    let after = model::estimate::history_tokens(&compacted);
    assert!(after < before, "{after} must be smaller than {before}");
}

#[test]
fn split_walks_back_off_orphaned_tool_result() {
    // [user, asst(call c1), user(result c1), asst, user]
    let messages = vec![
        Message::user("hi"),
        tool_call_msg("c1"),
        tool_result_msg("c1"),
        Message::assistant_text("done"),
        Message::user("next"),
    ];
    // A split landing on the result message (index 2) must move back to
    // the call message (index 1) so the pair stays together in the tail.
    assert_eq!(split_keeping_tool_pairs(&messages, 2), 1);
}

#[test]
fn split_unchanged_when_tail_starts_clean() {
    let messages = vec![
        Message::user("hi"),
        Message::assistant_text("a"),
        Message::user("b"),
    ];
    assert_eq!(split_keeping_tool_pairs(&messages, 2), 2);
}

fn role_run_is_clean(messages: &[Message]) -> bool {
    messages.windows(2).all(|w| w[0].role != w[1].role)
}

/// Every `ToolResult` must sit in a message whose immediate predecessor
/// is an assistant message carrying the matching `ToolCall` id — the
/// API's tool-pairing rule. (After coalescing, the matching `ToolCall`
/// may share its assistant message with other parts, e.g. summary text.)
fn no_orphaned_tool_results(messages: &[Message]) -> bool {
    messages.iter().enumerate().all(|(i, m)| {
        m.parts.iter().all(|p| match p {
            Part::ToolResult { call_id, .. } => {
                i > 0
                    && messages[i - 1]
                        .parts
                        .iter()
                        .any(|q| matches!(q, Part::ToolCall { id, .. } if id == call_id))
            }
            _ => true,
        })
    })
}

#[test]
fn compact_does_not_orphan_tool_result_in_tail() {
    // Head will be summarized; ensure the tail it keeps never strands a
    // tool-result whose call got summarized away.
    let mut messages = vec![Message::user("start")];
    for i in 0..6 {
        messages.push(tool_call_msg(&format!("c{i}")));
        messages.push(tool_result_msg(&format!("c{i}")));
    }
    let out = compact(messages);
    assert!(out.len() > 2);
    assert!(role_run_is_clean(&out), "alternation must hold");
    assert!(
        no_orphaned_tool_results(&out),
        "every tool_result must keep its preceding tool_use"
    );
}

#[test]
fn coalesce_merges_adjacent_same_role() {
    let messages = vec![
        Message::user("u1"),
        Message::assistant_text("a1"),
        Message::assistant_text("a2"),
        Message::user("u2"),
    ];
    let out = coalesce_consecutive_roles(messages);
    // The two assistant messages fold into one; alternation restored.
    assert_eq!(out.len(), 3);
    assert!(role_run_is_clean(&out));
    assert_eq!(out[1].role, Role::Assistant);
    assert_eq!(out[1].parts.len(), 2, "both assistant parts preserved");
}

#[test]
fn compact_keeps_alternation_when_tail_starts_assistant() {
    // H6: an assistant tool-call sitting at the tail's front lands right
    // after the assistant summary message. Without coalescing that's two
    // consecutive assistant messages → Anthropic HTTP 400.
    let messages = vec![
        Message::user("start"),
        Message::assistant_text("a"),
        Message::user("b"),
        Message::assistant_text("c"),
        Message::user("d"),
        tool_call_msg("c1"), // index 5 == split (len 9 - TAIL_KEEP 4)
        tool_result_msg("c1"),
        Message::assistant_text("e"),
        Message::user("f"),
    ];
    let out = compact(messages);
    assert!(
        role_run_is_clean(&out),
        "no two consecutive messages may share a role: {:?}",
        out.iter().map(|m| &m.role).collect::<Vec<_>>()
    );
    // The summary text and the pulled-in tool-call must coexist in one
    // assistant message so the tool_use stays paired with its result.
    assert!(out[1]
        .parts
        .iter()
        .any(|p| matches!(p, Part::ToolCall { .. })));
}
