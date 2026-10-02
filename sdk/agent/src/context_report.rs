//! `/context` report: a breakdown of what the next turn's request will
//! consume of the model's input context window, mirroring the structure
//! the CLI renders as a markdown table.
//!
//! The numbers are cheap char/4 estimates (see [`model::estimate`]) — not
//! a true tokenisation, and deliberately generous. The segments (carried
//! history, tool schemas, system prompt) cover every component the agent
//! actually ships on each request, so the report's total matches the
//! status-bar context circle. The CLI derives the reserve/free presentation
//! itself from the window and the used total; a headless frontend renders
//! [`ContextBreakdown::to_markdown`].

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

impl ContextBreakdown {
    /// The breakdown corrected by what the server last reported for `model`
    /// ([`capabilities_core::budget::RequestCount`]), segment by segment, so
    /// the gauge, `/context` and the compaction trigger read real tokens once
    /// a response has come back. Unchanged until then.
    pub(crate) fn counted(
        mut self,
        count: &capabilities_core::budget::RequestCount,
        model: &str,
    ) -> Self {
        if count.ratio(model).is_none() {
            return self;
        }
        for segment in &mut self.segments {
            segment.tokens = count.count(model, segment.tokens);
        }
        self.used_tokens = self.segments.iter().map(|segment| segment.tokens).sum();
        self
    }

    /// The `/context` text a headless frontend shows in place of the TUI's
    /// gauge. An unknown window (`0`) is named as such, never as a fake
    /// percentage.
    #[must_use]
    pub fn to_markdown(&self) -> String {
        let summary = if self.window_tokens == 0 {
            format!(
                "**Context:** {} tokens used (window unknown)",
                self.used_tokens
            )
        } else {
            let pct = self
                .used_tokens
                .saturating_mul(100)
                .checked_div(self.window_tokens)
                .unwrap_or(0);
            format!(
                "**Context:** {} / {} tokens ({pct}%)",
                self.used_tokens, self.window_tokens
            )
        };
        let mut lines = vec![
            summary,
            String::new(),
            "| Segment | Tokens |".to_string(),
            "| --- | --- |".to_string(),
        ];
        for seg in &self.segments {
            lines.push(format!(
                "| {} | {} |",
                seg.label.replace('|', "\\|"),
                seg.tokens
            ));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Once a response has reported a size, each segment is the server's
    /// tokens and they still add up to the total; before that, the estimate.
    #[test]
    fn a_breakdown_is_counted_once_a_size_is_reported() {
        let breakdown = || ContextBreakdown {
            window_tokens: 32_768,
            used_tokens: 1_500,
            segments: vec![
                ContextSegment {
                    label: "Carried history".into(),
                    tokens: 1_000,
                },
                ContextSegment {
                    label: "Tool schemas".into(),
                    tokens: 500,
                },
            ],
        };
        let count = capabilities_core::budget::RequestCount::default();
        assert_eq!(breakdown().counted(&count, "m").used_tokens, 1_500);
        count.observe("m", 1_000, 1_500);
        let counted = breakdown().counted(&count, "m");
        assert_eq!(
            counted
                .segments
                .iter()
                .map(|segment| segment.tokens)
                .collect::<Vec<_>>(),
            [1_500, 750]
        );
        assert_eq!(counted.used_tokens, 2_250);
    }

    #[test]
    fn markdown_names_an_unknown_window_without_fake_percentage() {
        let text = ContextBreakdown {
            window_tokens: 0,
            used_tokens: 4_371,
            segments: Vec::new(),
        }
        .to_markdown();

        assert!(text.contains("4371 tokens used (window unknown)"));
        assert!(!text.contains("/ 0 tokens"));
        assert!(!text.contains("(0%)"));
    }
}
