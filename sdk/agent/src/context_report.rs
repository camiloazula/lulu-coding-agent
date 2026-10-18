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

use capabilities_core::budget::{ShedEstimate, WindowPlan};
use capabilities_core::CompactionEstimate;
use model::{estimate, Message, Part, Role, ToolDef};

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
    /// What each part of a request may take, beside the window
    /// ([`crate::present::plan_rows`]).
    pub plan: WindowPlan,
    /// What the segments are made of, and what could be done about it: the
    /// context inspector's figures, taken from the same request (never a second
    /// count).
    pub detail: ContextDetail,
}

/// The parts the segments of a [`ContextBreakdown`] divide into. Each is a
/// share of one segment, so no token is counted twice: `workspace_tokens`
/// is part of the system prompt, `tool_output_tokens` part of the carried
/// history. They are corrected by the server's counts with the segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ContextDetail {
    /// What capabilities add to the system prompt of every request: the
    /// workspace (its date, folder and branch, the project guide it names,
    /// not inlines) and the skills. A part of the "System prompt" segment.
    pub workspace_tokens: usize,
    /// The bodies of the tool results in the carried history. A part of the
    /// "Carried history" segment.
    pub tool_output_tokens: usize,
    /// The turns in the carried history: the user's own messages.
    pub turns: usize,
    /// What shedding old tool output holds, as the run keeps the latest few.
    pub shed: ShedEstimate,
    /// What compacting now would fold and free, where a compaction capability
    /// is loaded and the conversation is long enough to fold.
    pub compaction: Option<CompactionEstimate>,
}

/// Assemble the breakdown from a request working copy after the same
/// `before_request` edit pipeline the agent uses has run. This keeps `/context`
/// aligned with transient capability context and per-request tool filtering.
pub(crate) fn build_breakdown_from_request(
    messages: &[Message],
    tool_defs: &[ToolDef],
    window_tokens: usize,
    plan: WindowPlan,
    system_suffix: &str,
) -> ContextBreakdown {
    let (system_messages, carried_messages) = match messages.first() {
        Some(first) if first.role == Role::System => messages.split_at(1),
        _ => messages.split_at(0),
    };

    let messages_tokens = estimate::history_tokens(carried_messages);
    let tools_tokens = estimate::tooldefs_tokens(tool_defs);
    let system_tokens = estimate::history_tokens(system_messages);
    let used_tokens = messages_tokens + tools_tokens + system_tokens;
    let detail = ContextDetail {
        workspace_tokens: estimate::text_tokens(system_suffix).min(system_tokens),
        tool_output_tokens: estimate::tool_output_tokens(carried_messages),
        turns: carried_messages
            .iter()
            .filter(|message| {
                message.role == Role::User
                    && !message
                        .parts
                        .iter()
                        .any(|part| matches!(part, Part::ToolResult { .. }))
            })
            .count(),
        shed: ShedEstimate::default(),
        compaction: None,
    };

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
        plan,
        detail,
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
        let detail = &mut self.detail;
        detail.workspace_tokens = count.count(model, detail.workspace_tokens);
        detail.tool_output_tokens = count.count(model, detail.tool_output_tokens);
        detail.shed.freed_tokens = count.count(model, detail.shed.freed_tokens);
        if let Some(compaction) = &mut detail.compaction {
            compaction.folded_tokens = count.count(model, compaction.folded_tokens);
            compaction.summary_tokens = count.count(model, compaction.summary_tokens);
        }
        self
    }

    /// The breakdown with what could be done to the saved conversation
    /// `history`: what shedding its old tool output (all but the latest
    /// `keep_recent` results) would free, and `compaction`, what compacting
    /// would fold.
    pub(crate) fn with_remedies(
        mut self,
        history: &[Message],
        keep_recent: usize,
        compaction: Option<CompactionEstimate>,
    ) -> Self {
        self.detail.shed = capabilities_core::budget::shed_estimate(history, keep_recent);
        self.detail.compaction = compaction;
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
        // What each part of a request may take, in the words `/status` uses.
        lines.push(String::new());
        lines.push("| Plan | May take |".to_string());
        lines.push("| --- | --- |".to_string());
        for row in crate::present::plan_rows(&self.plan) {
            lines.push(format!("| {} | {} |", row.field, row.value));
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
            plan: WindowPlan::new(32_768),
            detail: ContextDetail::default(),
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

    /// What each part of a request may take follows the breakdown, in the
    /// words `/status` uses (`present::plan_rows`).
    #[test]
    fn markdown_shows_what_each_part_of_a_request_may_take() {
        let plan = WindowPlan::new(32_768);
        let text = ContextBreakdown {
            window_tokens: 32_768,
            used_tokens: 1_000,
            segments: Vec::new(),
            plan,
            detail: ContextDetail::default(),
        }
        .to_markdown();
        assert!(text.contains("| Plan | May take |"), "{text}");
        for row in crate::present::plan_rows(&plan) {
            assert!(
                text.contains(&format!("| {} | {} |", row.field, row.value)),
                "{} in {text}",
                row.field
            );
        }
    }

    #[test]
    fn markdown_names_an_unknown_window_without_fake_percentage() {
        let text = ContextBreakdown {
            window_tokens: 0,
            used_tokens: 4_371,
            segments: Vec::new(),
            plan: WindowPlan::new(0),
            detail: ContextDetail::default(),
        }
        .to_markdown();

        assert!(text.contains("4371 tokens used (window unknown)"));
        assert!(!text.contains("/ 0 tokens"));
        assert!(!text.contains("(0%)"));
    }
}
