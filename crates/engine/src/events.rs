use serde_json::Value;

// `EngineEvent` crosses only an in-process tokio mpsc channel (engine → CLI),
// where it is matched by variant — it is never serialized — so it carries no
// serde derive.
#[derive(Debug, Clone)]
pub enum EngineEvent {
    TextDelta {
        data: String,
    },
    ThinkingDelta {
        data: String,
    },
    ToolStart {
        name: String,
        args: Value,
        call_id: String,
    },
    ToolEnd {
        call_id: String,
        result: String,
    },
    /// Mid-stream cumulative usage. Forwarded from the model provider
    /// when it reports incremental usage (Anthropic does this on
    /// `message_start` and each `message_delta`; `OpenAI`'s stream
    /// typically only reports usage in the final chunk). The CLI uses
    /// these to keep the "Working" bar showing live token counts in
    /// the same shape as the end-of-turn stats line.
    UsageUpdate {
        input_tokens: u32,
        output_tokens: u32,
    },
    Done {
        input_tokens: u32,
        output_tokens: u32,
    },
    Error {
        message: String,
        source: EngineErrorSource,
    },
    Compacted {
        before: usize,
        after: usize,
    },
    /// Estimated size of the next turn's request (carried history +
    /// system prompt + tool schemas) vs. the model's input context
    /// window. Emitted after `Compacted`, after each completed turn, and
    /// after a config reload (the window can change with the model).
    /// Drives the CLI context-utilisation gauge. `used_tokens` is the
    /// cheap char-based estimate (see `model::estimate`), not a true
    /// tokenisation — err generous.
    ContextUsage {
        used_tokens: usize,
        window_tokens: usize,
    },
    SessionSaved {
        session_id: String,
    },
    /// The engine applied `EngineOp::NewSession`: history and capability
    /// session state are now reset. The CLI uses this as the boundary for
    /// ignoring stale events after `/clear` cancels an in-flight turn.
    SessionCleared,
    /// Interactive approval request emitted by the agent's approval gateway
    /// when the current mode requires user confirmation for a tool call.
    /// The CLI is expected to surface a prompt and send back an
    /// `EngineOp::ApprovalResponse { approval_id, allow }`. While the
    /// engine is awaiting the response, the chat turn is paused.
    ApprovalRequest {
        approval_id: u64,
        tool_name: String,
        args_summary: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineErrorSource {
    Agent,
    Cancel,
    Engine,
}
