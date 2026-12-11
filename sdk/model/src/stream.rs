use crate::inference::StopReason;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    /// Total prompt-side tokens for this request. Providers must normalize this
    /// to include cached prompt tokens when their native `input` field reports
    /// cache reads/creations separately.
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// Prompt tokens served from a provider cache, when the provider reports
    /// them separately. Already included in [`Self::input_tokens`].
    #[serde(default)]
    pub cache_read_tokens: u32,
    /// Prompt tokens written into a provider cache, when reported separately.
    /// Already included in [`Self::input_tokens`].
    #[serde(default)]
    pub cache_creation_tokens: u32,
}

/// Raw provider-level event emitted during streaming. Higher-level
/// `RunEvent` (turn-aware events from the agent run-loop) lives in
/// the `agent` crate.
#[derive(Debug, Clone)]
pub enum StreamEvent {
    TextDelta(String),
    ThinkingDelta(String),
    /// Anthropic extended-thinking signature fragment — accumulated and
    /// attached to the thinking block so it can be replayed verbatim.
    SignatureDelta(String),
    ToolCallStart {
        id: String,
        name: String,
    },
    ToolCallArgsDelta {
        id: String,
        fragment: String,
    },
    ToolCallEnd {
        id: String,
    },
    /// Mid-stream usage update. Anthropic emits one on `message_start`
    /// (`input_tokens`, before any text deltas) and on each
    /// `message_delta` (cumulative `output_tokens`). `OpenAI` typically
    /// only sends usage in the very last chunk — providers without
    /// per-chunk usage simply skip emitting this and the UI's running
    /// counts stay 0 until `Done`. The CLI uses these to keep the
    /// "Working" bar showing live token counts in the same shape as
    /// the end-of-turn stats line.
    UsageUpdate {
        input: u32,
        output: u32,
    },
    Done {
        usage: Usage,
        /// Provider-reported terminal stop reason, when the stream carried
        /// one. `Some(StopReason::MaxTokens)` means the response was cut off
        /// by the token cap — consumers surface a truncation notice instead
        /// of treating it as a clean finish (H7). `None` when the provider
        /// didn't report a reason (the stop is then inferred from content).
        stop: Option<StopReason>,
    },
}

impl StreamEvent {
    /// Whether this event is the model producing output: a non-empty text,
    /// reasoning or signature fragment, a tool call's start, or a non-empty
    /// piece of its arguments. Bookkeeping (usage, a call's end, the stream's
    /// end) and empty fragments are not output. The silent-stream watchdog and
    /// the first-token timer both read the stream through this one test.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn is_output(&self) -> bool {
        match self {
            Self::TextDelta(s) | Self::ThinkingDelta(s) | Self::SignatureDelta(s) => !s.is_empty(),
            Self::ToolCallArgsDelta { fragment, .. } => !fragment.is_empty(),
            Self::ToolCallStart { .. } => true,
            Self::ToolCallEnd { .. } | Self::UsageUpdate { .. } | Self::Done { .. } => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_empty_deltas_and_call_starts_are_output() {
        assert!(StreamEvent::TextDelta("a".into()).is_output());
        assert!(StreamEvent::ThinkingDelta("a".into()).is_output());
        assert!(StreamEvent::SignatureDelta("a".into()).is_output());
        assert!(StreamEvent::ToolCallArgsDelta {
            id: "c".into(),
            fragment: "{".into()
        }
        .is_output());
        assert!(StreamEvent::ToolCallStart {
            id: "c".into(),
            name: "read".into()
        }
        .is_output());
    }

    #[test]
    fn empty_fragments_and_bookkeeping_are_not_output() {
        assert!(!StreamEvent::TextDelta(String::new()).is_output());
        assert!(!StreamEvent::ThinkingDelta(String::new()).is_output());
        assert!(!StreamEvent::SignatureDelta(String::new()).is_output());
        assert!(!StreamEvent::ToolCallArgsDelta {
            id: "c".into(),
            fragment: String::new()
        }
        .is_output());
        assert!(!StreamEvent::ToolCallEnd { id: "c".into() }.is_output());
        assert!(!StreamEvent::UsageUpdate {
            input: 1,
            output: 0
        }
        .is_output());
        assert!(!StreamEvent::Done {
            usage: Usage::default(),
            stop: None
        }
        .is_output());
    }
}
