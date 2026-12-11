//! Mechanical history compaction.
//!
//! When the conversation grows long, drop the bulk of the head into a
//! synthetic summary message and keep a few recent turns intact. Pure
//! string manipulation — no LLM in the loop, no async I/O.
//!
//! Used as the mechanical fallback inside
//! [`crate::compactor::LlmSummaryCompactor`].

use model::{Message, Part, Role};

/// What the summary says to the model in place of the head of the
/// conversation, as a user message: the one text both compactors use.
pub(crate) const SUMMARY_PROMPT: &str =
    "Here is a summary of the conversation so far. Please continue from where we left off.";

const COMPACT_THRESHOLD: usize = 6;
pub(crate) const TAIL_KEEP: usize = 4;

/// Tool-result char cap for the mechanical transcript. Tighter than the LLM
/// path's cap because the mechanical summary is glued verbatim into history.
const MECHANICAL_TOOL_RESULT_CAP: usize = 800;
/// Absolute cap on the synthetic mechanical summary. The previous fallback
/// copied ordinary user/assistant text without a bound, so it could reduce the
/// message count while increasing the actual prompt. A small fixed ceiling is
/// intentionally friendly to weak local models.
const MECHANICAL_SUMMARY_MAX_CHARS: usize = 4_000;

/// True when `msg` carries any `Part::ToolResult`. Tool results are emitted
/// in their own `Role::User` message immediately after the assistant's
/// `Part::ToolCall`, so such a message at the head of the tail is an
/// orphaned result unless its call message is also kept.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_tool_result_message(msg: &Message) -> bool {
    msg.parts
        .iter()
        .any(|p| matches!(p, Part::ToolResult { .. }))
}

/// Adjust a head/tail split so the tail never *begins* with an orphaned
/// `Part::ToolResult` — one whose matching `Part::ToolCall` sits in the head
/// and would be summarized away. The model API rejects a `tool_result` with
/// no preceding `tool_use` (HTTP 400), so we walk the split backward until
/// the tail's first message isn't a tool-result message; that pulls the
/// preceding tool-call message into the tail, keeping the pair intact.
/// Returns the adjusted split (never larger than `split`; may reach 0).
pub(crate) fn split_keeping_tool_pairs(messages: &[Message], mut split: usize) -> usize {
    while split > 0 && split < messages.len() && is_tool_result_message(&messages[split]) {
        split -= 1;
    }
    split
}

/// Render a message slice into a structured transcript (USER / ASSISTANT /
/// TOOL[id]) that strips verbose tool output but keeps the shape. Shared by the
/// mechanical compactor and [`crate::compactor::LlmSummaryCompactor`]; they
/// differ only in `tool_result_cap` (how many chars of a tool result to keep)
/// and `show_args` (whether `ToolCall` arguments are rendered — the LLM path
/// wants them, the mechanical path uses `(...)`).
pub(crate) fn render_transcript(
    messages: &[Message],
    tool_result_cap: usize,
    show_args: bool,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    for msg in messages {
        match msg.role {
            Role::System => continue,
            Role::User => {
                let text = msg.text_content();
                if !text.is_empty() {
                    lines.push(format!("USER: {text}"));
                }
            }
            Role::Assistant => {
                for part in &msg.parts {
                    match part {
                        Part::Text { content } if !content.is_empty() => {
                            lines.push(format!("ASSISTANT: {content}"));
                        }
                        Part::ToolCall { name, args, .. } => {
                            if show_args {
                                let args_short = serde_json::to_string(args)
                                    .unwrap_or_else(|_| "{}".to_string());
                                let args_short = truncate_chars(&args_short, 200);
                                lines.push(format!("ASSISTANT calls {name}({args_short})"));
                            } else {
                                lines.push(format!("ASSISTANT calls {name}(...)"));
                            }
                        }
                        Part::ToolResult { call_id, content } => {
                            let snippet = truncate_chars(content, tool_result_cap);
                            lines.push(format!("TOOL[{call_id}] → {snippet}"));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    lines.join("\n")
}

/// Truncate `s` to at most `n` chars, appending `…` when cut. Char-boundary
/// safe. Shared by both transcript renderers.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n).collect();
        out.push('…');
        out
    }
}

/// Compact `messages`. Returns the messages unchanged when they're already
/// short; otherwise returns a `[user, assistant]` pair containing the
/// rendered summary plus the tail messages.
pub(crate) fn compact(messages: Vec<Message>) -> Vec<Message> {
    if messages.len() <= COMPACT_THRESHOLD {
        return messages;
    }

    let split = messages.len().saturating_sub(TAIL_KEEP);
    let split = split_keeping_tool_pairs(&messages, split);
    let (head, tail) = (&messages[..split], &messages[split..]);

    // Nothing to summarize once the split collapsed the head (e.g. the only
    // candidate boundary fell inside a tool-call/result pair).
    if head.is_empty() {
        return messages;
    }

    let transcript = render_transcript(head, MECHANICAL_TOOL_RESULT_CAP, false);

    // Keep the transcript in causal order. The former implementation grouped
    // every USER line before every ASSISTANT/TOOL line, destroying which answer
    // belonged to which request. The hard cap guarantees this fallback cannot
    // grow without bound; the raw recent tail below remains verbatim.
    let summary_text = format!(
        "## Conversation Summary (chronological)\n\n{}",
        truncate_chars(&transcript, MECHANICAL_SUMMARY_MAX_CHARS)
    );

    let mut result = vec![
        Message::user(SUMMARY_PROMPT.to_string()),
        Message::assistant_text(summary_text),
    ];
    result.extend_from_slice(tail);
    coalesce_consecutive_roles(result)
}

/// Merge any run of consecutive same-role messages into one, concatenating
/// their parts in order.
///
/// The summary envelope is a `[user, assistant]` pair spliced ahead of the
/// tail. `split_keeping_tool_pairs` can pull an assistant tool-call message
/// to the tail's front (to keep it with its result), so the tail may *begin*
/// with an assistant message — landing it directly after the assistant
/// summary. Two consecutive same-role messages are rejected by the Anthropic
/// API with HTTP 400. Coalescing folds that pair into one assistant message
/// (`[summary text, tool-call]`), preserving strict user/assistant
/// alternation while keeping each `tool_use` paired with its following
/// `tool_result`. The pass is a no-op on an already-alternating sequence.
///
/// Shared with [`crate::compactor::LlmSummaryCompactor`], which splices the
/// same envelope and so hits the same boundary.
pub(crate) fn coalesce_consecutive_roles(messages: Vec<Message>) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::with_capacity(messages.len());
    for msg in messages {
        match out.last_mut() {
            Some(last) if last.role == msg.role => {
                last.parts.extend(msg.parts);
            }
            _ => out.push(msg),
        }
    }
    out
}

#[cfg(test)]
mod tests {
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
        let msgs = vec![
            Message::user("hi"),
            tool_call_msg("c1"),
            tool_result_msg("c1"),
            Message::assistant_text("done"),
            Message::user("next"),
        ];
        // A split landing on the result message (index 2) must move back to
        // the call message (index 1) so the pair stays together in the tail.
        assert_eq!(split_keeping_tool_pairs(&msgs, 2), 1);
    }

    #[test]
    fn split_unchanged_when_tail_starts_clean() {
        let msgs = vec![
            Message::user("hi"),
            Message::assistant_text("a"),
            Message::user("b"),
        ];
        assert_eq!(split_keeping_tool_pairs(&msgs, 2), 2);
    }

    fn role_run_is_clean(msgs: &[Message]) -> bool {
        msgs.windows(2).all(|w| w[0].role != w[1].role)
    }

    /// Every `ToolResult` must sit in a message whose immediate predecessor
    /// is an assistant message carrying the matching `ToolCall` id — the
    /// API's tool-pairing rule. (After coalescing, the matching `ToolCall`
    /// may share its assistant message with other parts, e.g. summary text.)
    fn no_orphaned_tool_results(msgs: &[Message]) -> bool {
        msgs.iter().enumerate().all(|(i, m)| {
            m.parts.iter().all(|p| match p {
                Part::ToolResult { call_id, .. } => {
                    i > 0
                        && msgs[i - 1]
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
        let mut msgs = vec![Message::user("start")];
        for i in 0..6 {
            msgs.push(tool_call_msg(&format!("c{i}")));
            msgs.push(tool_result_msg(&format!("c{i}")));
        }
        let out = compact(msgs);
        assert!(out.len() > 2);
        assert!(role_run_is_clean(&out), "alternation must hold");
        assert!(
            no_orphaned_tool_results(&out),
            "every tool_result must keep its preceding tool_use"
        );
    }

    #[test]
    fn coalesce_merges_adjacent_same_role() {
        let msgs = vec![
            Message::user("u1"),
            Message::assistant_text("a1"),
            Message::assistant_text("a2"),
            Message::user("u2"),
        ];
        let out = coalesce_consecutive_roles(msgs);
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
        let msgs = vec![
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
        let out = compact(msgs);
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
}
