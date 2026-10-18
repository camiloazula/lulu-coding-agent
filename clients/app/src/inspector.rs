//! The context inspector as plain data (`app.md` §9.19): what the next
//! request carries, split in the four parts the meter's popover draws, what
//! compacting now would fold and free, and when autocompaction fires. Every
//! figure is the SDK's: the segments of the same [`ContextBreakdown`] that
//! `/context` lists in the terminal (its three segments, one divided by
//! [`agent::ContextDetail`], never counted again), the thresholds of its
//! [`WindowPlan`], the words of `agent::present`. `views::inspector` draws
//! it. Nothing here touches a window, so its tests run without one.

use agent::capabilities_core::budget::WindowPlan;
use agent::present::tokens;
use agent::{ContextBreakdown, HISTORY_SEGMENT, SYSTEM_SEGMENT, TOOLS_SEGMENT};

/// One of the four parts of the bar, in the order it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The base system prompt and the tool definitions.
    Prompt,
    /// What capabilities add to the system prompt: the workspace and the
    /// skills.
    Workspace,
    /// The carried conversation: what the session saved of its turns.
    Conversation,
    /// The room the request keeps free for the reply.
    Reply,
}

/// One row of the legend and one piece of the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub part: Part,
    pub label: String,
    /// The estimate, corrected by what the server last reported.
    pub tokens: usize,
}

impl Segment {
    /// The figure on the right: `1.3k`.
    pub fn figure(&self) -> String {
        tokens(self.tokens as u64)
    }
}

/// What the buttons offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remedies {
    /// Compact now runs `AgentOp::Compact`; offered while there is a
    /// conversation long enough to fold.
    pub can_compact: bool,
}

/// The inspector as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspector {
    /// The window, `0` when unknown.
    pub window: usize,
    /// The next request, as `/context` counts it.
    pub used: usize,
    pub segments: Vec<Segment>,
    /// The words after the title: `the next request · 32k window`.
    pub subtitle: String,
    /// The percent, with the mark when past it: `82% · past the 75% mark`.
    pub status: Option<String>,
    /// The status is past the proactive threshold, so it is `warn`.
    pub warn: bool,
    /// What compacting now would do, and when autocompaction fires.
    pub paragraph: String,
    pub remedies: Remedies,
}

impl Inspector {
    /// The inspector of `report`, the figures `/context` shows.
    pub fn of(report: &ContextBreakdown) -> Self {
        let detail = &report.detail;
        let history = report.segment_tokens(HISTORY_SEGMENT);
        let tools = report.segment_tokens(TOOLS_SEGMENT);
        let system = report.segment_tokens(SYSTEM_SEGMENT);
        let workspace = detail.workspace_tokens.min(system);
        let turns = detail.turns;
        let parts = [
            Segment {
                part: Part::Prompt,
                label: "System prompt and tool definitions".to_string(),
                tokens: system - workspace + tools,
            },
            Segment {
                part: Part::Workspace,
                label: "Workspace and skills".to_string(),
                tokens: workspace,
            },
            Segment {
                part: Part::Conversation,
                label: format!("Conversation, {turns} {}", plural(turns, "turn", "turns")),
                tokens: history,
            },
            Segment {
                part: Part::Reply,
                label: "Reply room, kept free".to_string(),
                tokens: report.plan.reply,
            },
        ];
        let window = report.window_tokens;
        let (status, warn) = status(report);
        Self {
            window,
            used: report.used_tokens,
            segments: parts.into(),
            subtitle: subtitle(window),
            status,
            warn,
            paragraph: paragraph(report),
            remedies: Remedies {
                can_compact: detail.compaction.is_some(),
            },
        }
    }

    /// The tokens of the parts that the next request carries; the reply
    /// room is held back, not carried.
    pub fn carried(&self) -> usize {
        self.segments
            .iter()
            .filter(|segment| segment.part != Part::Reply)
            .map(|segment| segment.tokens)
            .sum()
    }

    /// The share of the bar each segment takes, in order, 0 to 1: of the
    /// window, with the reply room cut where the window ends. With no known
    /// window the bar is what is carried and the reply room beside it.
    pub fn shares(&self) -> Vec<f32> {
        let scale = if self.window > 0 {
            self.window
        } else {
            (self.carried() + self.reply()).max(1)
        } as f32;
        let mut taken = 0.0_f32;
        self.segments
            .iter()
            .map(|segment| {
                let share = (segment.tokens as f32 / scale).min(1.0 - taken).max(0.0);
                taken += share;
                share
            })
            .collect()
    }

    fn reply(&self) -> usize {
        self.segments
            .iter()
            .find(|segment| segment.part == Part::Reply)
            .map_or(0, |segment| segment.tokens)
    }
}

/// `1 turn`, `14 turns`.
fn plural(count: usize, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 {
        one
    } else {
        many
    }
}

/// `the next request · 32k window`; an unknown window says so.
fn subtitle(window: usize) -> String {
    let window = if window > 0 {
        format!("{} window", tokens(window as u64))
    } else {
        "window unknown".to_string()
    };
    format!("the next request{}{window}", agent::present::FACT_SEPARATOR)
}

/// The figure and whether it is past the plan's proactive mark. The percent
/// rounds down, as the meter's does, so it never reads as the mark before
/// the meter turns `warn`.
fn status(report: &ContextBreakdown) -> (Option<String>, bool) {
    if report.window_tokens == 0 {
        return (None, false);
    }
    let percent = share(report.used_tokens, report.window_tokens);
    let warn = report.plan.is_bounded() && report.used_tokens >= report.plan.proactive;
    let words = if warn {
        format!(
            "{percent}%{}past the {}% mark",
            agent::present::FACT_SEPARATOR,
            share(report.plan.proactive, report.window_tokens)
        )
    } else {
        format!("{percent}%")
    };
    (Some(words), warn)
}

/// `part` of `whole` in whole percent, rounded down.
fn share(part: usize, whole: usize) -> usize {
    part.saturating_mul(100).checked_div(whole).unwrap_or(0)
}

/// What compacting now would fold and free, and when autocompaction fires.
fn paragraph(report: &ContextBreakdown) -> String {
    let compaction = match report.detail.compaction {
        Some(fold) => format!(
            "Compacting now would fold {} {} into a summary of about {} and free about {}.",
            fold.folded_turns,
            plural(fold.folded_turns, "turn", "turns"),
            tokens(fold.summary_tokens as u64),
            tokens(fold.freed_tokens() as u64),
        ),
        None => "There is not enough conversation to compact yet.".to_string(),
    };
    format!(
        "{compaction} {}",
        autocompaction(report.window_tokens, &report.plan)
    )
}

/// When autocompaction fires, from the window plan's trigger.
fn autocompaction(window: usize, plan: &WindowPlan) -> String {
    if window == 0 || !plan.is_bounded() {
        return "Autocompaction waits until the window is known.".to_string();
    }
    format!(
        "A turn that ends past {} ({}% of the window) is compacted without asking.",
        tokens(plan.compact_trigger as u64),
        share(plan.compact_trigger, window)
    )
}

#[cfg(test)]
mod tests {
    use agent::capabilities_core::CompactionEstimate;
    use agent::{ContextDetail, ContextSegment};

    use super::*;

    fn segment(label: &str, tokens: usize) -> ContextSegment {
        ContextSegment {
            label: label.to_string(),
            tokens,
        }
    }

    /// The scripted session of the board: a 32k window at 82%.
    fn scripted() -> ContextBreakdown {
        ContextBreakdown {
            window_tokens: 32_768,
            used_tokens: 26_900,
            segments: vec![
                segment(HISTORY_SEGMENT, 22_700),
                segment(TOOLS_SEGMENT, 700),
                segment(SYSTEM_SEGMENT, 3_500),
            ],
            plan: WindowPlan::new(32_768),
            detail: ContextDetail {
                workspace_tokens: 2_900,
                turns: 14,
                compaction: Some(CompactionEstimate {
                    folded_messages: 42,
                    folded_turns: 11,
                    folded_tokens: 20_200,
                    summary_tokens: 1_200,
                }),
            },
        }
    }

    fn figures(inspector: &Inspector) -> Vec<(String, String)> {
        inspector
            .segments
            .iter()
            .map(|segment| (segment.label.clone(), segment.figure()))
            .collect()
    }

    #[test]
    fn the_four_parts_are_the_segments_of_context_divided() {
        let report = scripted();
        let inspector = Inspector::of(&report);
        assert_eq!(
            figures(&inspector),
            [
                ("System prompt and tool definitions", "1.3k"),
                ("Workspace and skills", "2.9k"),
                ("Conversation, 14 turns", "22k"),
                ("Reply room, kept free", "8.1k"),
            ]
            .map(|(label, figure)| (label.to_string(), figure.to_string()))
        );
    }

    /// `/context` lists the segments of the report; the inspector divides
    /// them and counts nothing of its own, so its parts add up to the same
    /// total, segment by segment.
    #[test]
    fn the_figures_equal_what_context_shows() {
        let report = scripted();
        let inspector = Inspector::of(&report);
        let tokens_of = |part: Part| {
            inspector
                .segments
                .iter()
                .find(|segment| segment.part == part)
                .unwrap()
                .tokens
        };
        assert_eq!(
            tokens_of(Part::Prompt) + tokens_of(Part::Workspace),
            report.segment_tokens(SYSTEM_SEGMENT) + report.segment_tokens(TOOLS_SEGMENT),
            "the system prompt and the tools"
        );
        assert_eq!(
            tokens_of(Part::Conversation),
            report.segment_tokens(HISTORY_SEGMENT),
            "the carried history"
        );
        assert_eq!(inspector.carried(), report.used_tokens);
        assert_eq!(inspector.used, report.used_tokens);
        assert_eq!(
            tokens_of(Part::Reply),
            report.plan.reply,
            "the reply room is WindowPlan's, the row /context lists"
        );
        let rows = agent::present::plan_rows(&report.plan);
        let reply = rows.iter().find(|row| row.field == "Reply room").unwrap();
        assert_eq!(
            reply.value,
            format!(
                "{} tokens",
                agent::present::exact_tokens(tokens_of(Part::Reply))
            )
        );
    }

    #[test]
    fn past_the_proactive_mark_the_status_warns_and_names_the_mark() {
        let report = scripted();
        let inspector = Inspector::of(&report);
        assert!(inspector.warn);
        assert_eq!(
            inspector.status.as_deref(),
            Some("82% · past the 75% mark"),
            "WindowPlan's proactive threshold at 32k is the input budget"
        );
        let mut calm = scripted();
        calm.used_tokens = 12_000;
        let inspector = Inspector::of(&calm);
        assert!(!inspector.warn);
        assert_eq!(inspector.status.as_deref(), Some("36%"));
    }

    #[test]
    fn an_unknown_window_makes_up_no_percent_and_no_mark() {
        let mut report = scripted();
        report.window_tokens = 0;
        report.plan = WindowPlan::new(0);
        let inspector = Inspector::of(&report);
        assert_eq!(inspector.status, None);
        assert!(!inspector.warn);
        assert!(inspector.subtitle.ends_with("window unknown"));
        assert!(inspector.paragraph.contains("until the window is known"));
        let shares = inspector.shares();
        assert!(
            (shares.iter().sum::<f32>() - 1.0).abs() < 1e-4,
            "the bar is what is carried and the reply beside it: {shares:?}"
        );
    }

    #[test]
    fn the_paragraph_says_what_compacting_frees_and_when_it_fires() {
        let inspector = Inspector::of(&scripted());
        assert!(
            inspector.paragraph.starts_with(
                "Compacting now would fold 11 turns into a summary of about 1.2k and free about 19k."
            ),
            "{}",
            inspector.paragraph
        );
        let plan = WindowPlan::new(32_768);
        assert!(
            inspector.paragraph.ends_with(&format!(
                "A turn that ends past {} ({}% of the window) is compacted without asking.",
                tokens(plan.compact_trigger as u64),
                plan.compact_trigger * 100 / 32_768
            )),
            "{}",
            inspector.paragraph
        );
        assert!(inspector.remedies.can_compact);
    }

    #[test]
    fn a_short_conversation_offers_no_compaction() {
        let mut report = scripted();
        report.detail.compaction = None;
        let inspector = Inspector::of(&report);
        assert!(!inspector.remedies.can_compact);
        assert!(inspector.paragraph.starts_with("There is not enough"));
    }

    #[test]
    fn the_bar_is_the_window_and_the_reply_is_cut_where_it_ends() {
        let inspector = Inspector::of(&scripted());
        let shares = inspector.shares();
        assert_eq!(shares.len(), 4);
        let used: f32 = shares[..3].iter().sum();
        assert!((used - 26_900. / 32_768.).abs() < 1e-4, "{shares:?}");
        assert!(
            (shares.iter().sum::<f32>() - 1.0).abs() < 1e-4,
            "reply room fills the rest up to the window's edge: {shares:?}"
        );
    }

    #[test]
    fn one_turn_is_singular() {
        let mut report = scripted();
        report.detail.turns = 1;
        let inspector = Inspector::of(&report);
        assert_eq!(inspector.segments[2].label, "Conversation, 1 turn");
    }

    #[test]
    fn a_part_larger_than_its_segment_is_held_to_it() {
        let mut report = scripted();
        report.detail.workspace_tokens = 99_999;
        let inspector = Inspector::of(&report);
        assert_eq!(inspector.carried(), report.used_tokens);
    }
}
