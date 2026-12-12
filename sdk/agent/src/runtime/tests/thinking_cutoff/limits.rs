//! Thinking cut-off tests of which limit and recovery the guard picks for a request.

use super::*;

/// Thinking within the backstop is left alone where the engine has no off
/// switch: a thousand tokens of it, in one request, with nothing said.
#[tokio::test]
async fn thinking_within_the_backstop_is_untouched_where_the_engine_has_no_off_switch() {
    let mut turn = varied_thinking(4_096);
    turn.extend(text_turn("alpha-marker"));
    let run = run_on(model::EngineProfile::UNKNOWN, vec![turn]).await;
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(run.requests.len(), 1);
    assert!(recoveries(&run).is_empty());
    assert!(cuts(&run).is_empty());
}

/// Late in a turn the window leaves little for the reply: `max_tokens` shrinks
/// to little more than the answer's room. A healthy thought that fits in it,
/// with a call after it, is not a runaway (it ran to its end on main), on an
/// engine whose thinking cannot be turned off as on any other.
#[tokio::test]
async fn a_healthy_thought_late_in_a_turn_is_left_alone_where_the_engine_has_no_off_switch() {
    // A conversation that fills most of the small window.
    let earlier = vec![
        Message::user("x".repeat(19_000)),
        Message::assistant_text("Noted."),
    ];
    let mut turn = varied_thinking(3_600);
    turn.extend(call_turn("r1", "read_big", "{}"));
    let model = ScriptedModel::new(vec![turn, text_turn("alpha-marker")])
        .with_context_window(WINDOW)
        .with_engine_profile(model::EngineProfile::UNKNOWN);
    let run = run_model_after(model, &earlier).await;
    let max_tokens = run.requests[0].max_tokens.expect("a request sets it") as usize;
    // 900 tokens of thinking: more than the room `max_tokens` leaves beyond
    // the least answer (1,024), less than `max_tokens` itself.
    assert!(
        (900..1_900).contains(&max_tokens),
        "the late request's max_tokens: {max_tokens}"
    );
    assert!(max_tokens - 1_024 < 900, "{max_tokens}");
    assert_eq!(run.result.end, RunEnd::Output("alpha-marker".into()));
    assert_eq!(
        run.requests.len(),
        2,
        "the second is the answer to the call"
    );
    assert!(recoveries(&run).is_empty(), "{:?}", recoveries(&run));
    assert!(cuts(&run).is_empty());
}

/// What the guard does for a request, at the numbers of the incident (a
/// request for 10,240 tokens, a plan allowing 2,048 of thinking): where the
/// engine controls the thinking (a cap, or a level that goes on the wire) the
/// run adds no cut of its own, and its allowance is a fallback for a request
/// nothing controls; the person's `reasoning_budget` is held on any engine.
#[test]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn the_guard_picks_a_limit_and_a_recovery_for_each_request() {
    use super::super::super::thinking_stop::{thinking_guard, ThinkingFacts};
    use capabilities_core::budget::WindowPlan;
    use model::EffortStep;
    use ThinkingRecovery::{ReasoningOff, SteppedDown, Told};

    let plan = WindowPlan {
        reply: 8_192,
        reasoning_allowance: 2_048,
        ..WindowPlan::new(65_536)
    };
    let budgeted = WindowPlan {
        reasoning_allowance: 1_000,
        reasoning_budget_set: true,
        ..plan
    };
    let effort = Reasoning::Effort("high".into());
    let capped = Reasoning::capped(1_000);
    let facts = |off_switch, step| ThinkingFacts { off_switch, step };
    let nothing = facts(false, None);
    let off = facts(true, None);
    let levels = |below| {
        facts(
            false,
            Some(EffortStep {
                sent: "high",
                below,
            }),
        )
    };

    // No off switch, no level on the wire: the backstop is the request's own
    // `max_tokens`, and the model is told.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    // Late in a turn `max_tokens` is little more than the answer's room, and
    // is still the backstop: a thought that fits in it is left alone.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, Some(1_692)),
        (Some(1_692), Told)
    );
    // A capped request has half as long again as its cap where that is more.
    assert_eq!(
        thinking_guard(Some(&capped), nothing, &plan, Some(800)),
        (Some(1_500), Told)
    );
    assert_eq!(
        thinking_guard(Some(&capped), nothing, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(Some(&capped), nothing, &plan, None),
        (Some(1_500), Told)
    );
    // An off switch and a request for an effort that goes nowhere: the
    // allowance is the fallback, asked again with reasoning off.
    assert_eq!(
        thinking_guard(Some(&effort), off, &plan, Some(10_240)),
        (Some(2_048), ReasoningOff)
    );
    // A capped request with an off switch: half as long again as its cap, and
    // off, never a level down.
    assert_eq!(
        thinking_guard(Some(&capped), off, &plan, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
    let stepped = facts(
        true,
        Some(EffortStep {
            sent: "high",
            below: Some("medium"),
        }),
    );
    assert_eq!(
        thinking_guard(Some(&capped), stepped, &plan, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
    // A level on the wire: the engine controls the thinking, the run adds no
    // allowance cut, and the recovery is the level below, else off, else told.
    assert_eq!(
        thinking_guard(Some(&effort), levels(Some("medium")), &plan, Some(10_240)),
        (Some(10_240), SteppedDown { to: "medium" })
    );
    assert_eq!(
        thinking_guard(Some(&effort), levels(None), &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(Some(&effort), stepped, &plan, Some(10_240)),
        (Some(10_240), SteppedDown { to: "medium" })
    );
    let weakest = facts(
        true,
        Some(EffortStep {
            sent: "low",
            below: None,
        }),
    );
    assert_eq!(
        thinking_guard(Some(&effort), weakest, &plan, Some(10_240)),
        (Some(10_240), ReasoningOff)
    );
    // The person's budget is held on any engine: cut at it, the recovery as
    // the engine allows (and told where nothing can be lowered).
    assert_eq!(
        thinking_guard(Some(&effort), stepped, &budgeted, Some(10_240)),
        (Some(1_000), SteppedDown { to: "medium" })
    );
    assert_eq!(
        thinking_guard(Some(&effort), off, &budgeted, Some(10_240)),
        (Some(1_000), ReasoningOff)
    );
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &budgeted, Some(10_240)),
        (Some(1_000), Told)
    );
    // The budget is the cap's own where the request is capped.
    assert_eq!(
        thinking_guard(Some(&capped), off, &budgeted, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
    // The re-ask itself (reasoning already off) and a request that never
    // reasoned: the backstop again, told.
    assert_eq!(
        thinking_guard(Some(&Reasoning::Off), off, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(Some(&Reasoning::Off), off, &budgeted, Some(10_240)),
        (Some(10_240), Told)
    );
    assert_eq!(
        thinking_guard(None, off, &plan, Some(10_240)),
        (Some(10_240), Told)
    );
    // No `max_tokens`: no length limit (the repeat watch still reads), but an
    // allowance still stands where the engine can be asked again.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, None),
        (None, Told)
    );
    assert_eq!(
        thinking_guard(Some(&effort), off, &plan, None),
        (Some(2_048), ReasoningOff)
    );
    assert_eq!(
        thinking_guard(Some(&effort), stepped, &plan, None),
        (None, SteppedDown { to: "medium" })
    );
    // No allowance and an off switch: the backstop stands in, asked again.
    let none = WindowPlan {
        reasoning_allowance: 0,
        ..plan
    };
    assert_eq!(
        thinking_guard(Some(&effort), off, &none, Some(10_240)),
        (Some(10_240), ReasoningOff)
    );
    // No room beyond the answer's: still `max_tokens`.
    assert_eq!(
        thinking_guard(Some(&effort), nothing, &plan, Some(1_024)),
        (Some(1_024), Told)
    );
}
