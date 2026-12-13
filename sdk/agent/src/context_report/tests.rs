//! The `/context` report: the breakdown, its split of a request, and its markdown.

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
