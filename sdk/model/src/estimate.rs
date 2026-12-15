//! Generous byte-based token estimation.
//!
//! Single estimator shared by every layer that budgets context — the
//! agent's proactive-compaction trigger and `/context` report, and the
//! agent run-loop's tool-result shedding — so their thresholds cannot
//! drift apart silently. Once a server has reported a request's real size,
//! `capabilities_core::budget::RequestCount` corrects these numbers; they
//! stand alone only for a request with nothing reported before it.
//!
//! Measured on lulu's own text (`docs/design/engines.md`, "Measurements"):
//! Rust code runs ~5 bytes a token, prose ~4, JSON 3.5–3.8 and search output
//! 3.1–3.4, and each message adds ~8 tokens of chat-template framing. The
//! constants sit at the generous end of those (estimate high), so any
//! threshold derived from them fires before the provider rejects for length.

use crate::{Message, Part, ToolDef};

/// Bytes a token, below the lowest measured (3.10, search output). It counts
/// bytes (`str::len`), not chars. See module docs.
pub const BYTES_PER_TOKEN: usize = 3;

/// Bytes a token for prose and markdown (measured 3.9–4.3): the rate for
/// turning a token share into a byte budget for injected guides, which are
/// prose. Request sizes always use [`BYTES_PER_TOKEN`].
pub const PROSE_BYTES_PER_TOKEN: usize = 4;

/// Approximate chat-template framing cost per message (role marker, separators,
/// and provider-specific envelope tokens). Charging this explicitly avoids the
/// old estimator's pathological `0 tokens` result for short messages. The
/// highest measured (Ornith's template, 8.0).
const MESSAGE_OVERHEAD_TOKENS: usize = 8;

/// Flat charge for an image part — images cost hundreds to low thousands
/// of tokens depending on resolution; this sits at the generous end.
const IMAGE_TOKENS: usize = 1500;

/// Estimate for a plain string (system prompt, raw text).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn text_tokens(s: &str) -> usize {
    s.len().div_ceil(BYTES_PER_TOKEN)
}

/// Estimate for a single message part.
///
/// A thinking part counts only when it is signed: Anthropic's signed blocks
/// are the only thinking any transport sends back. The `OpenAI` transport
/// sends none, and unsigned thinking (every local engine's) goes nowhere, so
/// counting it made a turn that reasons at length look far larger than the
/// server's report, until the run took an honest report for a silent cut
/// (#762).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn part_tokens(part: &Part) -> usize {
    let chars = match part {
        Part::Thinking { signature, .. } if signature.is_empty() => return 0,
        Part::Text { content } | Part::Thinking { content, .. } => content.len(),
        Part::ToolCall { name, args, .. } => {
            name.len() + serde_json::to_string(args).map_or(0, |s| s.len())
        }
        Part::ToolResult { content, .. } => content.len(),
        Part::Image { .. } => return IMAGE_TOKENS,
    };
    chars.div_ceil(BYTES_PER_TOKEN)
}

/// Estimate for one message (sum of its parts).
pub(crate) fn message_tokens(message: &Message) -> usize {
    MESSAGE_OVERHEAD_TOKENS + message.parts.iter().map(part_tokens).sum::<usize>()
}

/// Estimate for a whole conversation history.
pub fn history_tokens(messages: &[Message]) -> usize {
    messages.iter().map(message_tokens).sum()
}

/// Estimate the token cost of the tool schemas shipped with every request:
/// each tool contributes its name, description, and serialised JSON
/// parameters. These bytes ride along on every call but are invisible to
/// the message-history estimate.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn tooldefs_tokens(defs: &[ToolDef]) -> usize {
    let chars: usize = defs
        .iter()
        .map(|d| {
            d.name.len()
                + d.description.len()
                + serde_json::to_string(&d.parameters).map_or(0, |s| s.len())
        })
        .sum();
    chars.div_ceil(BYTES_PER_TOKEN)
}

/// Generous estimate of everything a request costs: system prompt + full
/// history + tool schemas.
pub fn request_tokens(system_prompt: &str, history: &[Message], tools: &[ToolDef]) -> usize {
    text_tokens(system_prompt) + history_tokens(history) + tooldefs_tokens(tools)
}

/// Same as [`request_tokens`], but takes an already-computed tool-schema
/// token cost instead of re-serializing every tool's JSON schema. The tool
/// set is fixed for an entire agent run, so a caller that estimates the
/// request on every loop iteration (proactive budget shedding) can compute
/// `tooldefs_tokens` once and reuse it, instead of paying the
/// `serde_json::to_string` cost per tool on every iteration.
pub fn request_tokens_with_tools_cost(
    system_prompt: &str,
    history: &[Message],
    tools_tokens: usize,
) -> usize {
    text_tokens(system_prompt) + history_tokens(history) + tools_tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_tokens_scales_with_content_length() {
        let short = Message::user("hi");
        let long = Message::user("a".repeat(4000));
        assert!(message_tokens(&long) > message_tokens(&short) * 100);
    }

    /// Only signed thinking is ever sent (#762): unsigned thinking costs
    /// nothing, a signed block costs what it holds.
    #[test]
    fn only_signed_thinking_is_counted() {
        let thought = "t".repeat(3_000);
        let unsigned = Part::Thinking {
            content: thought.clone().into(),
            signature: String::new(),
        };
        let signed = Part::Thinking {
            content: thought.into(),
            signature: "sig".to_string(),
        };
        assert_eq!(part_tokens(&unsigned), 0);
        assert_eq!(part_tokens(&signed), 1_000);
        let step = Message::new(
            crate::Role::Assistant,
            vec![
                unsigned,
                Part::Text {
                    content: "ok".into(),
                },
            ],
        );
        assert_eq!(
            message_tokens(&step),
            message_tokens(&Message::assistant_text("ok"))
        );
    }

    #[test]
    fn request_estimate_counts_all_components() {
        let history = vec![Message::user("x".repeat(400))];
        let base = request_tokens("", &history, &[]);
        let with_sys = request_tokens(&"s".repeat(400), &history, &[]);
        assert!(with_sys > base, "system prompt must contribute");
    }
}
