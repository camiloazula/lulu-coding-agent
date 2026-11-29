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

use capabilities_core::budget::WindowPlan;
use capabilities_core::CompactionEstimate;
use model::{estimate, Message, Part, Role, ToolDef};

/// The label of the conversation segment.
pub const HISTORY_SEGMENT: &str = "Carried history";
/// The label of the tool schemas segment.
pub const TOOLS_SEGMENT: &str = "Tool schemas";
/// The label of the system prompt segment.
pub const SYSTEM_SEGMENT: &str = "System prompt";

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

/// What a [`ContextBreakdown`] says beyond its segments (the context inspector's
/// figures), from the same request. `workspace_tokens` is a share of the
/// system prompt segment, so no token is counted twice; the server's counts
/// correct it with the segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ContextDetail {
    /// What capabilities add to the system prompt of every request: the
    /// workspace (its date, folder and branch, the project guide it names,
    /// not inlines) and the skills. A part of the "System prompt" segment.
    pub workspace_tokens: usize,
    /// The turns in the carried history: the user's own messages.
    pub turns: usize,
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
    let ContextSplit {
        system: system_tokens,
        tools: tools_tokens,
        messages: messages_tokens,
    } = ContextSplit::of_request(messages, tool_defs);
    let used_tokens = messages_tokens + tools_tokens + system_tokens;
    let detail = ContextDetail {
        workspace_tokens: estimate::text_tokens(system_suffix).min(system_tokens),
        turns: 0,
        compaction: None,
    };

    let segments = vec![
        ContextSegment {
            label: HISTORY_SEGMENT.into(),
            tokens: messages_tokens,
        },
        ContextSegment {
            label: TOOLS_SEGMENT.into(),
            tokens: tools_tokens,
        },
        ContextSegment {
            label: SYSTEM_SEGMENT.into(),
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

/// What a request carries, in the three parts every frontend's meter names:
/// the system prompt (the leading system message, with what capabilities add
/// to it), the tool definitions, and the messages. It travels with each
/// [`crate::AgentEvent::ContextUsage`] and adds up to its `used_tokens`, so
/// a meter's figure and its parts are one count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ContextSplit {
    pub system: usize,
    pub tools: usize,
    pub messages: usize,
}

impl ContextSplit {
    /// The three parts together.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.system + self.tools + self.messages
    }

    /// Each part with its name, in the order a meter draws them: `System
    /// prompt`, `Tool definitions`, `Messages`.
    #[must_use]
    pub const fn parts(&self) -> [(&'static str, usize); 3] {
        [
            ("System prompt", self.system),
            ("Tool definitions", self.tools),
            ("Messages", self.messages),
        ]
    }

    /// The estimate of an assembled request: its leading system messages,
    /// its tool definitions, and every other message.
    pub(crate) fn of_request(messages: &[Message], tool_defs: &[ToolDef]) -> Self {
        let system = messages
            .iter()
            .take_while(|message| message.role == Role::System)
            .count();
        Self {
            system: estimate::history_tokens(&messages[..system]),
            tools: estimate::tooldefs_tokens(tool_defs),
            messages: estimate::history_tokens(&messages[system..]),
        }
    }

    /// The split scaled so its parts add up to `total` exactly (a count the
    /// server reported for the whole request), each in its share; the
    /// rounding goes to the messages. A split of nothing puts it all there.
    #[must_use]
    pub fn scaled_to(self, total: usize) -> Self {
        let whole = self.total();
        if whole == 0 {
            return Self {
                messages: total,
                ..Self::default()
            };
        }
        let share = |part: usize| {
            usize::try_from(part as u128 * total as u128 / whole as u128).unwrap_or(usize::MAX)
        };
        let system = share(self.system);
        let tools = share(self.tools);
        Self {
            system,
            tools,
            messages: total.saturating_sub(system + tools),
        }
    }
}

impl ContextBreakdown {
    /// The breakdown's segments as the meter's three parts; they add up to
    /// `used_tokens`.
    #[must_use]
    pub fn split(&self) -> ContextSplit {
        ContextSplit {
            system: self.segment_tokens(SYSTEM_SEGMENT),
            tools: self.segment_tokens(TOOLS_SEGMENT),
            messages: self.segment_tokens(HISTORY_SEGMENT),
        }
    }

    /// The tokens of the segment `label` ([`HISTORY_SEGMENT`],
    /// [`TOOLS_SEGMENT`], [`SYSTEM_SEGMENT`]); `0` for a label it has none of.
    #[must_use]
    pub fn segment_tokens(&self, label: &str) -> usize {
        self.segments
            .iter()
            .find(|segment| segment.label == label)
            .map_or(0, |segment| segment.tokens)
    }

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
        if let Some(compaction) = &mut detail.compaction {
            compaction.folded_tokens = count.count(model, compaction.folded_tokens);
            compaction.summary_tokens = count.count(model, compaction.summary_tokens);
        }
        self
    }

    /// The breakdown with what is known of the saved conversation `history`:
    /// its turns (the user's own messages, which the request's own context
    /// blocks do not add to), and `compaction`, what compacting it would do.
    pub(crate) fn with_saved(
        mut self,
        history: &[Message],
        compaction: Option<CompactionEstimate>,
    ) -> Self {
        self.detail.turns = history
            .iter()
            .filter(|message| {
                message.role == Role::User
                    && !message
                        .parts
                        .iter()
                        .any(|part| matches!(part, Part::ToolResult { .. }))
            })
            .count();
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

    /// A split scaled to a reported count keeps its shares and adds up to the
    /// count exactly; a split of nothing is all messages.
    #[test]
    fn a_split_scales_to_the_count_and_adds_up() {
        let split = ContextSplit {
            system: 1_000,
            tools: 3_000,
            messages: 6_000,
        };
        let scaled = split.scaled_to(15_001);
        assert_eq!((scaled.system, scaled.tools), (1_500, 4_500));
        assert_eq!(scaled.messages, 9_001, "the rounding goes to the messages");
        assert_eq!(scaled.total(), 15_001);
        assert_eq!(split.scaled_to(split.total()), split);
        assert_eq!(
            ContextSplit::default().scaled_to(42),
            ContextSplit {
                messages: 42,
                ..ContextSplit::default()
            }
        );
    }

    /// A request's split is its leading system message, its tools and the
    /// rest, and adds up to what the run estimates it sends.
    #[test]
    fn a_request_splits_into_system_tools_and_messages() {
        let messages = vec![
            Message::system("You are lulu.".repeat(10)),
            Message::user("hello there"),
            Message::assistant_text("hi"),
        ];
        let tools = vec![ToolDef::new(
            "read",
            "Read a file.",
            serde_json::json!({"type": "object"}),
        )];
        let split = ContextSplit::of_request(&messages, &tools);
        assert_eq!(split.system, estimate::history_tokens(&messages[..1]));
        assert_eq!(split.messages, estimate::history_tokens(&messages[1..]));
        assert_eq!(split.tools, estimate::tooldefs_tokens(&tools));
        assert_eq!(
            split.total(),
            estimate::history_tokens(&messages) + estimate::tooldefs_tokens(&tools)
        );
    }

    /// A breakdown's split is its segments by their labels, adding up to its
    /// total.
    #[test]
    fn a_breakdown_splits_by_its_segments() {
        let segment = |label: &str, tokens| ContextSegment {
            label: label.into(),
            tokens,
        };
        let breakdown = ContextBreakdown {
            window_tokens: 32_768,
            used_tokens: 1_600,
            segments: vec![
                segment(HISTORY_SEGMENT, 1_000),
                segment(TOOLS_SEGMENT, 500),
                segment(SYSTEM_SEGMENT, 100),
            ],
            plan: WindowPlan::new(32_768),
            detail: ContextDetail::default(),
        };
        let split = breakdown.split();
        assert_eq!(
            (split.system, split.tools, split.messages),
            (100, 500, 1_000)
        );
        assert_eq!(split.total(), breakdown.used_tokens);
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
