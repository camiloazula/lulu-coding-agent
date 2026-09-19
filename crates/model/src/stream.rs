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
/// `AgentEvent` (turn-aware events from the agent run-loop) lives in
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
