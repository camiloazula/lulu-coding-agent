//! Message-history normalization: truncate oversize parts and drop thinking
//! blocks before a transcript is persisted by the `sessions` store.
//!
//! A single fixed policy (the constants below). There is currently one caller
//! — `normalize_messages_default` — and no need to vary the caps per call
//! site; reintroduce a policy parameter if a second caller ever wants
//! different limits.

use crate::messages::{Message, Part, Role};

// Per-part byte caps. Generous: large enough to keep real content, small
// enough that a runaway tool dump can't bloat the persisted transcript.
const MAX_USER_PROMPT_CHARS: usize = 20_000;
const MAX_SYSTEM_PROMPT_CHARS: usize = 8_000;
/// Bytes of one assistant text part kept when a saved conversation is loaded.
/// An answer the agent keeps whole is at most the deliverable offload budget
/// (8,000 characters at the largest window) and a longer one is saved as head,
/// offload marker and tail, which is shorter; a character takes up to four
/// bytes, so the cap is four bytes per budgeted character and then some. A
/// reply that long is never cut on load; only a part from another source is.
/// The agent crate pins that this holds the largest such view.
pub const MAX_ASSISTANT_TEXT_BYTES: usize = 40_000;
const MAX_TOOL_CALL_ARG_CHARS: usize = 4_000;
const MAX_TOOL_RETURN_CHARS: usize = 2_200;

/// Cut `s` to at most `n` bytes, on a character boundary. A cut text ends
/// with a note that says it and how much was kept (`…[cut: 3998 of 6871 bytes
/// kept]`), so a reader knows the rest is gone and not merely hidden.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn truncate(s: &str, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    if s.len() <= n {
        return s.to_string();
    }
    // The note counts toward `n`: size it for the longest it can be.
    let room = n.saturating_sub(cut_note(n, s.len()).len());
    // Find the largest byte boundary <= room so we never slice through the
    // middle of a multi-byte UTF-8 character (em dashes, emoji, accented
    // letters, …).
    let mut cut = room;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{}", &s[..cut], cut_note(cut, s.len()))
}

fn cut_note(kept: usize, total: usize) -> String {
    format!("…[cut: {kept} of {total} bytes kept]")
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn normalize_part(part: Part, role: &Role) -> Option<Part> {
    match part {
        Part::Text { content } => {
            let limit = match role {
                Role::System => MAX_SYSTEM_PROMPT_CHARS,
                Role::User => MAX_USER_PROMPT_CHARS,
                Role::Assistant => MAX_ASSISTANT_TEXT_BYTES,
            };
            let truncated = truncate(&content, limit);
            if truncated.is_empty() {
                None
            } else {
                Some(Part::Text {
                    content: truncated.into(),
                })
            }
        }
        // Thinking blocks are dropped from the persisted/replayed history:
        // they are provider-internal reasoning, not part of the durable
        // transcript, and replaying a truncated/stale signature to Anthropic
        // would be rejected.
        Part::Thinking { .. } => None,
        Part::ToolCall { id, name, args } => {
            // Cap each string-valued arg.
            let args = if let serde_json::Value::Object(mut map) = args {
                for value in map.values_mut() {
                    if let serde_json::Value::String(s) = value {
                        if s.len() > MAX_TOOL_CALL_ARG_CHARS {
                            *s = truncate(s, MAX_TOOL_CALL_ARG_CHARS);
                        }
                    }
                }
                serde_json::Value::Object(map)
            } else {
                args
            };
            Some(Part::ToolCall { id, name, args })
        }
        Part::ToolResult { call_id, content } => Some(Part::ToolResult {
            call_id,
            content: truncate(&content, MAX_TOOL_RETURN_CHARS).into(),
        }),
        Part::Image { .. } => Some(part), // pass through
    }
}

/// Normalize a message. Returns `None` if the message becomes empty after
/// part-level filtering (e.g. a lone thinking block).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn normalize_message(message: Message) -> Option<Message> {
    let Message {
        role,
        parts,
        run_id,
        conversation_id,
    } = message;
    let parts: Vec<Part> = parts
        .into_iter()
        .filter_map(|p| normalize_part(p, &role))
        .collect();

    if parts.is_empty() {
        None
    } else {
        // Normalization trims content; identity is kept as-is.
        Some(Message {
            role,
            parts,
            run_id,
            conversation_id,
        })
    }
}

/// Normalize a whole conversation history through the fixed default policy.
pub fn normalize_messages_default(messages: Vec<Message>) -> Vec<Message> {
    messages.into_iter().filter_map(normalize_message).collect()
}

#[cfg(test)]
mod tests;
