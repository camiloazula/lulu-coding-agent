//! The context budget's tests: the window plan, the reply's room and shedding old results.
use super::*;
use model::Role;

fn assert_ordering(plan: WindowPlan) {
    assert!(plan.soft_input <= plan.usable_input, "{plan:?}");
    assert!(plan.soft_input <= plan.proactive, "{plan:?}");
    assert!(plan.proactive <= plan.compact_trigger, "{plan:?}");
    assert!(plan.compact_trigger <= plan.hard_window, "{plan:?}");
    assert!(plan.usable_input <= plan.hard_input, "{plan:?}");
    assert!(plan.compact_trigger <= plan.hard_input, "{plan:?}");
    assert!(plan.hard_input <= plan.hard_window, "{plan:?}");
}

fn tool_result(call_id: &str, body: &str) -> Message {
    Message::new(
        Role::User,
        vec![Part::ToolResult {
            call_id: call_id.into(),
            content: body.into(),
        }],
    )
}

/// [`super::shed_stale_tool_results`] with every result shed for the first
/// time, returning the ids of the calls shed.
fn shed_stale_tool_results(target: ToolResultShedTarget<'_>, keep: usize) -> Vec<String> {
    super::shed_stale_tool_results(target, keep, &mut |_| ShedKind::First)
        .into_iter()
        .map(|shed| shed.call_id)
        .collect()
}

/// The caller chooses the stub of each result, is told the run that made
/// the call and the body it had, and a body with a spill path keeps its
/// path-preserving stub whichever it chooses. A shed-again stub is a stub:
/// a second pass leaves it.
#[test]
fn the_caller_chooses_the_stub_and_is_told_what_was_shed() {
    let spilled = format!(
        "head\n\n{}\n\ntail",
        crate::spill::offload_marker(9000, ".lulu/sessions/s/tool-cache/call-1.txt")
    );
    let mut history = vec![
        tool_result("a", "first body"),
        tool_result("b", "second body"),
        tool_result("c", &spilled),
        tool_result("d", "recent"),
    ];
    history[1].run_id = Some(Arc::from("run-1"));
    let mut seen = Vec::new();
    let shed = super::shed_stale_tool_results(
        ToolResultShedTarget::TurnTail(&mut history),
        1,
        &mut |shed| {
            seen.push(shed.call_id.clone());
            if shed.call_id == "a" {
                ShedKind::First
            } else {
                ShedKind::Again
            }
        },
    );
    assert_eq!(seen, ["a", "b", "c"]);
    assert_eq!(shed.len(), 3);
    assert_eq!(shed[1].run_id.as_deref(), Some("run-1"));
    assert_eq!(shed[0].run_id, None);
    assert_eq!(shed[1].body.as_ref(), "second body");
    let bodies: Vec<String> = history
        .iter()
        .map(|message| match &message.parts[0] {
            Part::ToolResult { content, .. } => content.to_string(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(bodies[0], SHED_STUB);
    assert_eq!(
        bodies[1],
        "[tool output elided again: it does not fit the context window. Ask for less: a line \
             range, a narrower path or a filter]"
    );
    assert!(bodies[2].contains("call-1.txt") && !bodies[2].contains("elided again"));
    assert_eq!(bodies[3], "recent");
    assert!(is_stub(&bodies[1]));
    assert!(shed_stale_tool_results(ToolResultShedTarget::TurnTail(&mut history), 1).is_empty());
}

/// How many spilled outputs recall lists is the count it had when the
/// memory capability scaled it by the window itself: one per 8,192 tokens,
/// three at fewest, ten at most, ten for an unknown window.
#[test]
fn recall_entries_keep_the_counts_recall_always_had() {
    let pinned: [(usize, usize); 15] = [
        (0, 10),
        (1, 3),
        (4_096, 3),
        (8_192, 3),
        (24_575, 3),
        (24_576, 3),
        (32_767, 3),
        (32_768, 4),
        (40_960, 5),
        (65_536, 8),
        (81_919, 9),
        (81_920, 10),
        (200_000, 10),
        (1_000_000, 10),
        (usize::MAX, 10),
    ];
    for (window, entries) in pinned {
        assert_eq!(WindowPlan::new(window).recall_entries, entries, "{window}");
    }
}

#[test]
fn shed_keeps_recent_and_stubs_old() {
    let mut history = vec![
        tool_result("a", &"x".repeat(5000)),
        tool_result("b", &"y".repeat(5000)),
        tool_result("c", &"z".repeat(5000)),
    ];
    let shed = shed_stale_tool_results(ToolResultShedTarget::RequestWorkingCopy(&mut history), 1);
    // The calls whose results were shed, oldest first.
    assert_eq!(shed, ["a", "b"]);
    // Oldest two stubbed, newest intact.
    assert!(
        matches!(&history[0].parts[0], Part::ToolResult { content, .. } if content.as_ref() == SHED_STUB)
    );
    assert!(
        matches!(&history[1].parts[0], Part::ToolResult { content, .. } if content.as_ref() == SHED_STUB)
    );
    assert!(
        matches!(&history[2].parts[0], Part::ToolResult { content, .. } if content.len() == 5000)
    );
}

#[test]
fn guide_bytes_scale_with_the_window_above_a_floor() {
    // Unknown window: a fixed allowance, not the floor, so a local model
    // whose window was never discovered still reads a whole guide.
    assert_eq!(WindowPlan::new(0).guide_bytes, 32 * 1024);
    // A tiny window bottoms out at the floor.
    assert_eq!(WindowPlan::new(1_000).guide_bytes, 4096);
    assert_eq!(WindowPlan::new(8_000).guide_bytes, 4800);
    // 32k tokens: enough for a 16 KB guide and the framing around it.
    assert_eq!(WindowPlan::new(32_768).guide_bytes, 19_660);
    assert_eq!(WindowPlan::new(200_000).guide_bytes, 120_000);
}

#[test]
fn window_plan_maps_current_thresholds_and_ordering() {
    let large = WindowPlan::new(100_000);
    assert_eq!(large.soft_input, 70_000);
    assert_eq!(large.usable_input, 80_000);
    assert_eq!(large.proactive, 80_000);
    assert_eq!(large.compact_trigger, 90_000);
    assert_eq!(large.hard_window, 100_000);
    assert_ordering(large);

    let small = WindowPlan::new(1_000);
    assert_eq!(small.reply, 250, "a quarter of a tiny window");
    assert_eq!(small.soft_input, 700);
    assert_eq!(small.usable_input, 750);
    assert_eq!(small.proactive, 750);
    assert_eq!(small.compact_trigger, 750, "never above the refusal point");
    assert_eq!(small.hard_input, 750);
    assert_eq!(small.hard_window, 1_000);
    assert_ordering(small);

    for window in [1, 512, 1_024, 4_096, 128_000] {
        assert_ordering(WindowPlan::new(window));
    }

    let unbounded = WindowPlan::new(0);
    assert!(!unbounded.is_bounded());
    assert_eq!(unbounded.soft_input, usize::MAX);
    assert_eq!(unbounded.usable_input, usize::MAX);
    assert_eq!(unbounded.proactive, usize::MAX);
    assert_eq!(unbounded.compact_trigger, usize::MAX);
    assert_eq!(unbounded.hard_window, usize::MAX);
}

/// The reply held back is the `max_tokens` a request sends, and the
/// input budget is the rest of the window.
#[test]
fn the_reply_is_held_back_and_the_input_budget_is_the_rest() {
    // 8k: a quarter of the window, not 8192 (which would not fit).
    let eight = WindowPlan::new(8_192);
    assert_eq!(eight.reply, 2_048);
    assert_eq!(eight.usable_input, 6_144);
    assert_eq!(eight.hard_input, 7_168, "a 1024-token answer still fits");
    // 32k: today's 8192.
    let thirty_two = WindowPlan::new(32_768);
    assert_eq!(thirty_two.reply, 8_192);
    assert_eq!(thirty_two.usable_input, 24_576);
    // 262k: a fifth of the window, capped.
    let large = WindowPlan::new(262_144);
    assert_eq!(large.reply, 32_768);
    assert_eq!(large.usable_input, 229_376);
    // Unknown window: the default reply, no thresholds.
    let unknown = WindowPlan::new(0);
    assert_eq!(unknown.reply, 8_192);
    assert_eq!(unknown.max_tokens_for(1_000_000, false), 8_192);
    for plan in [eight, thirty_two, large] {
        assert_eq!(plan.usable_input + plan.reply, plan.window);
        assert_ordering(plan);
    }
}

/// A configured `max_tokens` is the reply; an output cap from elsewhere
/// only clamps the default; a separate input limit bounds the input
/// budget.
#[test]
fn configured_reply_cap_and_input_limit_shape_the_plan() {
    let configured = ModelLimits {
        output_cap: Some(Limit::new(4_000, LimitSource::Configured)),
        ..ModelLimits::with_window(32_768, LimitSource::Engine)
    };
    assert_eq!(
        WindowPlan::compute(&configured, &EngineProfile::UNKNOWN).reply,
        4_000
    );
    let capped = ModelLimits {
        output_cap: Some(Limit::new(16_384, LimitSource::CloudFacts)),
        ..ModelLimits::with_window(128_000, LimitSource::CloudFacts)
    };
    assert_eq!(
        WindowPlan::compute(&capped, &EngineProfile::UNKNOWN).reply,
        16_384
    );
    let input = ModelLimits {
        input: Some(Limit::new(100_000, LimitSource::Engine)),
        ..ModelLimits::with_window(262_144, LimitSource::Engine)
    };
    let plan = WindowPlan::compute(&input, &EngineProfile::UNKNOWN);
    assert_eq!(plan.usable_input, 100_000);
    assert_eq!(plan.hard_input, 100_000);
    // A configured reply as large as the window still leaves the prompt
    // half of it.
    let huge = ModelLimits {
        output_cap: Some(Limit::new(32_768, LimitSource::Configured)),
        ..ModelLimits::with_window(32_768, LimitSource::Configured)
    };
    let plan = WindowPlan::compute(&huge, &EngineProfile::UNKNOWN);
    assert_eq!(plan.usable_input, 16_384);
    assert_ordering(plan);
}

/// Compaction fires before a turn would be refused, at any window size
/// and under a separate input limit.
#[test]
fn compaction_fires_before_context_full() {
    for window in [1, 100, 1_024, 4_096, 8_192, 32_768, 262_144] {
        let plan = WindowPlan::new(window);
        assert!(plan.compact_trigger <= plan.hard_input, "{plan:?}");
        assert_ordering(plan);
    }
    let input_limited = ModelLimits {
        input: Some(Limit::new(922_000, LimitSource::CloudFacts)),
        ..ModelLimits::with_window(1_050_000, LimitSource::CloudFacts)
    };
    let plan = WindowPlan::compute(&input_limited, &EngineProfile::UNKNOWN);
    assert!(plan.compact_trigger <= 922_000, "{plan:?}");
}

/// Under an input limit below the window the shares are of the limit:
/// shedding and compaction keep their headroom before it, in the order a
/// plain window gives, instead of all landing on the limit itself.
#[test]
fn an_input_limit_below_the_window_keeps_the_headroom_before_it() {
    let limited = ModelLimits {
        input: Some(Limit::new(60_000, LimitSource::Engine)),
        ..ModelLimits::with_window(100_000, LimitSource::Engine)
    };
    let plan = WindowPlan::compute(&limited, &EngineProfile::UNKNOWN);
    assert_eq!(plan.soft_input, 42_000);
    assert_eq!(plan.proactive, 48_000);
    assert_eq!(plan.compact_trigger, 54_000);
    assert_eq!(plan.usable_input, 60_000);
    assert_eq!(plan.hard_input, 60_000);
    assert_ordering(plan);

    // A limit at or above the window changes nothing: the plan of the
    // window alone.
    for tokens in [100_000, 150_000] {
        let loose = ModelLimits {
            input: Some(Limit::new(tokens, LimitSource::Engine)),
            ..ModelLimits::with_window(100_000, LimitSource::Engine)
        };
        assert_eq!(
            WindowPlan::compute(&loose, &EngineProfile::UNKNOWN),
            WindowPlan::new(100_000),
            "{tokens}"
        );
    }
}

/// A reasoning request asks for the answer's room plus the thinking
/// allowance, never past the output cap nor half the window: its thinking
/// counts against `max_tokens`.
#[test]
fn a_reasoning_request_asks_for_the_answers_room_plus_the_allowance() {
    let cloud = ModelLimits {
        output_cap: Some(Limit::new(128_000, LimitSource::CloudFacts)),
        ..ModelLimits::with_window(1_050_000, LimitSource::CloudFacts)
    };
    let plan = WindowPlan::compute(&cloud, &EngineProfile::UNKNOWN);
    assert_eq!(plan.max_tokens_for(10_000, false), 32_768);
    // The answer's 32,768 and a quarter of the 128,000 cap.
    assert_eq!(plan.max_tokens_for(10_000, true), 64_768);
    assert_eq!(plan.reasoning_allowance, 32_000);
    let small_cap_window = ModelLimits {
        output_cap: Some(Limit::new(128_000, LimitSource::CloudFacts)),
        ..ModelLimits::with_window(100_000, LimitSource::CloudFacts)
    };
    // The cap counted at half the window (50,000): a quarter is 12,500
    // on top of the answer's 20,000.
    assert_eq!(
        WindowPlan::compute(&small_cap_window, &EngineProfile::UNKNOWN).max_tokens_for(1_000, true),
        32_500
    );
    // No cap: a quarter of the plain reply beyond it.
    let local = WindowPlan::new(262_144);
    assert_eq!(local.max_tokens_for(10_000, true), 40_960);
    let configured = ModelLimits {
        output_cap: Some(Limit::new(4_000, LimitSource::Configured)),
        ..ModelLimits::with_window(1_050_000, LimitSource::Configured)
    };
    assert_eq!(
        WindowPlan::compute(&configured, &EngineProfile::UNKNOWN).max_tokens_for(10_000, true),
        4_000,
        "a configured `max_tokens` is the whole reply"
    );
    // A configured budget replaces the default allowance.
    let budgeted = ModelLimits {
        reasoning_budget: Some(Limit::new(1_000, LimitSource::Configured)),
        ..ModelLimits::with_window(262_144, LimitSource::Engine)
    };
    let plan = WindowPlan::compute(&budgeted, &EngineProfile::UNKNOWN);
    assert_eq!(plan.max_tokens_for(10_000, true), 33_768);
    assert_eq!(plan.reasoning_allowance, 1_000);
    assert!(plan.reasoning_budget_set);
    // The default allowance is not a budget the person set.
    let defaulted = WindowPlan::compute(
        &ModelLimits::with_window(262_144, LimitSource::Engine),
        &EngineProfile::UNKNOWN,
    );
    assert!(!defaulted.reasoning_budget_set);
    assert!(!WindowPlan::new(0).reasoning_budget_set);
}

/// The thinking cap keeps the answer its room as `max_tokens` shrinks.
#[test]
fn the_thinking_room_is_what_max_tokens_has_beyond_the_answers_room() {
    let plan = WindowPlan::new(262_144);
    assert_eq!(plan.thinking_room(40_960), 39_936);
    // The answer is kept the least a request may ask for (1,024).
    assert_eq!(plan.thinking_room(1_100), 76);
    assert_eq!(plan.thinking_room(1_024), 0);
    assert_eq!(plan.thinking_room(10), 0);
}

/// The thinking backstop is three quarters of the whole reply of the request's
/// kind: the reasoning reply when it reasons, the plain reply when it does not.
#[test]
fn the_thinking_backstop_is_three_quarters_of_the_reply_of_the_requests_kind() {
    let plan = WindowPlan {
        reply: 8_192,
        reasoning_reply: 10_240,
        reasoning_allowance: 2_048,
        ..WindowPlan::new(65_536)
    };
    assert_eq!(plan.thinking_backstop(true), 7_680);
    assert_eq!(plan.thinking_backstop(false), 6_144);
    // The default plan of a window: a reply of 8,192 and a quarter of it on top.
    let window = WindowPlan::new(32_768);
    assert_eq!(window.thinking_backstop(true), 7_680);
    assert_eq!(window.thinking_backstop(false), 6_144);
    // A reply that three does not divide is rounded down, and none is none.
    let odd = WindowPlan {
        reply: 1_025,
        reasoning_reply: 1_025,
        ..plan
    };
    assert_eq!(odd.thinking_backstop(true), 768);
    let none = WindowPlan {
        reply: 0,
        reasoning_reply: 0,
        ..plan
    };
    assert_eq!(none.thinking_backstop(true), 0);
    assert_eq!(none.thinking_backstop(false), 0);
}

/// Near the end of the window the request asks for what is left.
#[test]
fn max_tokens_shrink_near_the_end_of_the_window() {
    let plan = WindowPlan::new(32_768);
    assert_eq!(plan.max_tokens_for(10_000, false), 8_192);
    assert_eq!(plan.max_tokens_for(24_576, false), 8_192);
    assert_eq!(plan.max_tokens_for(30_000, false), 2_768);
    assert_eq!(plan.max_tokens_for(plan.hard_input, false), 1_024);
}

/// What is already as small as shedding makes it (a superseded read, a
/// cut failure, a stub) is never stubbed over; a whole body is.
#[test]
fn a_superseded_read_or_a_cut_failure_is_not_stubbed_over() {
    let superseded = superseded_stub("a.rs", 2);
    let cut = r#"{"code":"error","summary":"pattern not found"}"#;
    let mut history = vec![
        tool_result("a", &"x".repeat(5000)),
        tool_result("b", &superseded),
        tool_result("c", cut),
        tool_result("d", "recent"),
    ];
    assert_eq!(
        shed_stale_tool_results(ToolResultShedTarget::TurnTail(&mut history), 1),
        ["a"]
    );
    let bodies: Vec<String> = history
        .iter()
        .map(|message| match &message.parts[0] {
            Part::ToolResult { content, .. } => content.to_string(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(bodies, [SHED_STUB, superseded.as_str(), cut, "recent"]);
    assert!(shed_stale_tool_results(ToolResultShedTarget::TurnTail(&mut history), 1).is_empty());
}

#[test]
fn shed_is_idempotent_returns_nothing_when_nothing_new() {
    let mut history = vec![tool_result("a", "big"), tool_result("b", "big")];
    assert_eq!(
        shed_stale_tool_results(ToolResultShedTarget::RequestWorkingCopy(&mut history), 1),
        ["a"]
    );
    // Second pass: the only sheddable one is already a stub.
    assert!(
        shed_stale_tool_results(ToolResultShedTarget::RequestWorkingCopy(&mut history), 1)
            .is_empty()
    );
}

#[test]
fn shed_noop_when_within_keep() {
    let mut history = vec![tool_result("a", "big")];
    assert!(shed_stale_tool_results(ToolResultShedTarget::TurnTail(&mut history), 3).is_empty());
}

#[test]
fn shed_preserves_spill_path_from_offload_marker() {
    let marker =
        crate::spill::offload_marker(9000, ".lulu/sessions/test-session/tool-cache/call-3.txt");
    let offloaded = format!("head bytes\n\n{marker}\n\ntail bytes");
    let mut history = vec![
        tool_result("a", &offloaded),
        tool_result("b", "recent"),
        tool_result("c", "recent"),
    ];
    assert_eq!(
        shed_stale_tool_results(ToolResultShedTarget::RequestWorkingCopy(&mut history), 2),
        ["a"]
    );
    let Part::ToolResult { content, .. } = &history[0].parts[0] else {
        panic!("expected tool result");
    };
    // The stub keeps the spill path (the full output stays reachable)…
    assert!(
        content.contains(".lulu/sessions/test-session/tool-cache/call-3.txt"),
        "{content}"
    );
    // …and is itself recognized as shed, so a second pass is a no-op.
    assert!(
        shed_stale_tool_results(ToolResultShedTarget::RequestWorkingCopy(&mut history), 2)
            .is_empty()
    );
}

#[test]
fn estimate_scales_with_content() {
    let small = vec![Message::user("hi")];
    let big = vec![tool_result("a", &"x".repeat(40_000))];
    assert!(estimate_request_tokens("", &big, &[]) > estimate_request_tokens("", &small, &[]) * 50);
}

/// Only a count within the margin of a threshold, on either side, is
/// worth an exact count; an unbounded window never is.
#[test]
fn near_means_within_the_margin_of_a_threshold() {
    let plan = WindowPlan::new(100_000);
    let trigger = plan.compact_trigger;
    assert!(plan.near(trigger, trigger));
    assert!(plan.near(trigger - trigger / 20, trigger));
    assert!(plan.near(trigger + trigger / 20, trigger));
    assert!(!plan.near(trigger / 2, trigger));
    assert!(!plan.near(trigger * 2, trigger));
    let unbounded = WindowPlan::new(0);
    assert!(!unbounded.near(10, unbounded.compact_trigger));
}
