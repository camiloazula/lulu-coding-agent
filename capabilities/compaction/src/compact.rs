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

/// True when `message` carries any `Part::ToolResult`. Tool results are emitted
/// in their own `Role::User` message immediately after the assistant's
/// `Part::ToolCall`, so such a message at the head of the tail is an
/// orphaned result unless its call message is also kept.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_tool_result_message(message: &Message) -> bool {
    message
        .parts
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
    for message in messages {
        match message.role {
            Role::System => continue,
            Role::User => {
                let text = message.text_content();
                if !text.is_empty() {
                    lines.push(format!("USER: {text}"));
                }
            }
            Role::Assistant => {
                for part in &message.parts {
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
    for message in messages {
        match out.last_mut() {
            Some(last) if last.role == message.role => {
                last.parts.extend(message.parts);
            }
            _ => out.push(message),
        }
    }
    out
}

#[cfg(test)]
mod tests;
