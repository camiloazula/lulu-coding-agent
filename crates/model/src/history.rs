//! Message-history normalization: truncate oversize parts and drop thinking
//! blocks before a transcript is persisted by the `sessions` store.
//!
//! A single fixed policy (the constants below). There is currently one caller
//! — `normalize_messages_default` — and no need to vary the caps per call
//! site; reintroduce a policy parameter if a second caller ever wants
//! different limits.

use crate::messages::{Message, Part, Role};

// Per-part character caps. Generous: large enough to keep real content, small
// enough that a runaway tool dump can't bloat the persisted transcript.
const MAX_USER_PROMPT_CHARS: usize = 20_000;
const MAX_SYSTEM_PROMPT_CHARS: usize = 8_000;
const MAX_TEXT_PART_CHARS: usize = 4_000;
const MAX_TOOL_CALL_ARG_CHARS: usize = 4_000;
const MAX_TOOL_RETURN_CHARS: usize = 2_200;

fn truncate(s: &str, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    if s.len() <= n {
        return s.to_string();
    }
    // Find the largest byte boundary <= n.saturating_sub(1) so we never
    // slice through the middle of a multi-byte UTF-8 character (em dashes,
    // emoji, accented letters, …).
    let mut cut = n.saturating_sub(1);
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &s[..cut])
}

fn normalize_part(part: Part, role: &Role) -> Option<Part> {
    match part {
        Part::Text { content } => {
            let cap = match role {
                Role::System => MAX_SYSTEM_PROMPT_CHARS,
                Role::User => MAX_USER_PROMPT_CHARS,
                _ => MAX_TEXT_PART_CHARS,
            };
            let truncated = truncate(&content, cap);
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
                for val in map.values_mut() {
                    if let serde_json::Value::String(s) = val {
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
fn normalize_message(msg: Message) -> Option<Message> {
    let Message {
        role,
        parts,
        run_id,
        conversation_id,
    } = msg;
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
pub fn normalize_messages_default(msgs: Vec<Message>) -> Vec<Message> {
    msgs.into_iter().filter_map(normalize_message).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn normalizing_a_loaded_transcript_keeps_message_identity() {
        let run: Arc<str> = Arc::from("run-1");
        let conversation: Arc<str> = Arc::from("session-1");
        let message = Message::user("x".repeat(MAX_USER_PROMPT_CHARS + 10))
            .stamped(Some(&run), Some(&conversation));
        let normalized = normalize_messages_default(vec![message]);
        assert_eq!(normalized.len(), 1);
        assert_eq!(normalized[0].run_id.as_deref(), Some("run-1"));
        assert_eq!(normalized[0].conversation_id.as_deref(), Some("session-1"));
    }
}
