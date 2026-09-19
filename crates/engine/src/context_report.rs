//! `/context` report: a breakdown of what the next turn's request will
//! consume of the model's input context window, mirroring the structure
//! the CLI renders as a markdown table.
//!
//! The numbers are cheap char/4 estimates (see [`model::estimate`]) — not
//! a true tokenisation, and deliberately generous. The segments (carried
//! history, tool schemas, system prompt) cover every component the engine
//! actually ships on each request, so the report's total matches the
//! status-bar context circle. The CLI derives the reserve/free presentation
//! itself from the window and the used total.

use model::{estimate, Message, Role, ToolDef};

/// One row of the breakdown — a named consumer and its estimated token cost.
#[derive(Debug, Clone)]
pub struct ContextSegment {
    pub label: String,
    pub tokens: usize,
}

/// Full context-window breakdown for the `/context` report. `used_tokens`
/// is the sum of every segment — messages + tool schemas + system prompt —
/// i.e. everything actually sent on each request.
#[derive(Debug, Clone)]
pub struct ContextBreakdown {
    /// Known window size, or `0` when the endpoint did not advertise one.
    pub window_tokens: usize,
    pub used_tokens: usize,
    pub segments: Vec<ContextSegment>,
}

/// Assemble the breakdown from a request working copy after the same
/// `before_request` edit pipeline the agent uses has run. This keeps `/context`
/// aligned with transient capability context and per-request tool filtering.
pub(crate) fn build_breakdown_from_request(
    messages: &[Message],
    tool_defs: &[ToolDef],
    window_tokens: usize,
) -> ContextBreakdown {
    let (system_messages, carried_messages) = match messages.first() {
        Some(first) if first.role == Role::System => messages.split_at(1),
        _ => messages.split_at(0),
    };

    let messages_tokens = estimate::history_tokens(carried_messages);
    let tools_tokens = estimate::tooldefs_tokens(tool_defs);
    let system_tokens = estimate::history_tokens(system_messages);
    let used_tokens = messages_tokens + tools_tokens + system_tokens;

    let segments = vec![
        ContextSegment {
            label: "Carried history".into(),
            tokens: messages_tokens,
        },
        ContextSegment {
            label: "Tool schemas".into(),
            tokens: tools_tokens,
        },
        ContextSegment {
            label: "System prompt".into(),
            tokens: system_tokens,
        },
    ];

    ContextBreakdown {
        window_tokens,
        used_tokens,
        segments,
    }
}
