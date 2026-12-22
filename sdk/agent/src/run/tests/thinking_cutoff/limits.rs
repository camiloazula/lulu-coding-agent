//! Thinking cut-off tests of which limit and recovery the guard picks for a request.

use super::*;
use crate::run::stream::thinking_stop::{thinking_guard, thinking_repeat_recovery, ThinkingFacts};
use capabilities_core::budget::WindowPlan;
use model::EffortStep;
use ThinkingRecovery::{ReasoningOff, SteppedDown, Told};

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

/// What the guard is asked about, at the numbers of the incident (a request
/// for 10,240 tokens, a plan allowing 2,048 of thinking, so a backstop of
/// 7,680 and, for a request that does not reason, of 6,144): where the engine
/// controls the thinking (a cap, or a level that goes on the wire) the run
/// adds no cut of its own, and its allowance is a fallback for a request
/// nothing controls; the person's `reasoning_budget` is held on any engine.
struct Rig {
    plan: WindowPlan,
    /// The plan where the person set a `reasoning_budget`.
    budgeted: WindowPlan,
    effort: Reasoning,
    capped: Reasoning,
    /// No off switch, and no level on the wire.
    nothing: ThinkingFacts,
    /// An off switch, and no level on the wire.
    off: ThinkingFacts,
    /// An off switch, and a level on the wire with one below it.
    stepped: ThinkingFacts,
}

fn rig() -> Rig {
    let plan = WindowPlan {
        reply: 8_192,
        reasoning_reply: 10_240,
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
    let nothing = facts(false, None);
    let off = facts(true, None);
    let stepped = facts(
        true,
        Some(EffortStep {
            sent: "high",
            below: Some("medium"),
        }),
    );
    Rig {
        plan,
        budgeted,
        effort,
        capped,
        nothing,
        off,
        stepped,
    }
}

/// What the run knows of the engine: whether it has an off switch, and the
/// step of the level the request carries.
fn facts(off_switch: bool, step: Option<EffortStep>) -> ThinkingFacts {
    ThinkingFacts { off_switch, step }
}

/// What the guard says of a request: its limit and the recovery from a stop at
/// it. The recovery from a thought that repeated itself is the request's own
/// ladder in every row.
fn guarded(
    reasoning: Option<&Reasoning>,
    facts: ThinkingFacts,
    plan: &WindowPlan,
    max_tokens: Option<u32>,
) -> (Option<usize>, ThinkingRecovery) {
    let guard = thinking_guard(reasoning, facts, plan, max_tokens);
    assert_eq!(
        guard.repeat_recovery,
        thinking_repeat_recovery(reasoning, facts)
    );
    (guard.limit, guard.recovery)
}

/// No off switch, no level on the wire: the backstop is three quarters of the
/// plan's whole reply (7,680 of 10,240), and the model is told.
#[test]
fn the_backstop_is_three_quarters_of_the_reply_and_the_model_is_told() {
    let Rig {
        plan,
        effort,
        nothing,
        ..
    } = rig();
    assert_eq!(
        guarded(Some(&effort), nothing, &plan, Some(10_240)),
        (Some(7_680), Told)
    );
    // A request for more than the plan's reply is held to the plan's share.
    assert_eq!(
        guarded(Some(&effort), nothing, &plan, Some(20_000)),
        (Some(7_680), Told)
    );
}

/// Late in a turn `max_tokens` shrinks to little more than the answer's room,
/// and is the backstop where that is less than the plan's share: a thought
/// that fits in it is left alone, and the backstop is not three quarters of
/// the shrunk number.
#[test]
fn late_in_a_turn_the_backstop_is_the_requests_max_tokens() {
    let Rig {
        plan,
        effort,
        nothing,
        off,
        ..
    } = rig();
    assert_eq!(
        guarded(Some(&effort), nothing, &plan, Some(1_692)),
        (Some(1_692), Told)
    );
    // No room beyond the answer's: still `max_tokens`.
    assert_eq!(
        guarded(Some(&effort), nothing, &plan, Some(1_024)),
        (Some(1_024), Told)
    );
    // Just under the plan's share, and just over it.
    assert_eq!(
        guarded(Some(&effort), nothing, &plan, Some(7_000)),
        (Some(7_000), Told)
    );
    assert_eq!(
        guarded(Some(&effort), nothing, &plan, Some(7_681)),
        (Some(7_680), Told)
    );
    // Where the engine has an off switch the backstop turns reasoning off,
    // however little room is left.
    assert_eq!(
        guarded(
            Some(&effort),
            off,
            &WindowPlan {
                reasoning_allowance: 0,
                ..plan
            },
            Some(1_692)
        ),
        (Some(1_692), ReasoningOff)
    );
}

/// A plan that has no reply leaves the request's own `max_tokens` as the
/// backstop, as it was.
#[test]
fn a_plan_with_no_reply_leaves_max_tokens_as_the_backstop() {
    let Rig {
        plan,
        effort,
        nothing,
        ..
    } = rig();
    let none = WindowPlan {
        reply: 0,
        reasoning_reply: 0,
        ..plan
    };
    assert_eq!(
        guarded(Some(&effort), nothing, &none, Some(10_240)),
        (Some(10_240), Told)
    );
}

/// A capped request has half as long again as its cap where that is more.
#[test]
fn a_capped_request_has_half_as_long_again_as_its_cap() {
    let Rig {
        plan,
        capped,
        nothing,
        ..
    } = rig();
    assert_eq!(
        guarded(Some(&capped), nothing, &plan, Some(800)),
        (Some(1_500), Told)
    );
    // Past half as long again, the backstop is the plan's share.
    assert_eq!(
        guarded(Some(&capped), nothing, &plan, Some(10_240)),
        (Some(7_680), Told)
    );
    assert_eq!(
        guarded(Some(&capped), nothing, &plan, None),
        (Some(1_500), Told)
    );
}

/// An off switch and a request for an effort that goes nowhere: the
/// allowance is the fallback, asked again with reasoning off.
#[test]
fn an_off_switch_falls_back_on_the_allowance_and_asks_again_with_reasoning_off() {
    let Rig {
        plan,
        effort,
        capped,
        off,
        stepped,
        ..
    } = rig();
    assert_eq!(
        guarded(Some(&effort), off, &plan, Some(10_240)),
        (Some(2_048), ReasoningOff)
    );
    // A capped request with an off switch: half as long again as its cap, and
    // off, never a level down.
    assert_eq!(
        guarded(Some(&capped), off, &plan, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
    assert_eq!(
        guarded(Some(&capped), stepped, &plan, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
}

/// A stop at the backstop turns reasoning off where the engine has the
/// switch, whatever level is below the one the request carried, and the
/// repeat watch's recovery is the request's ladder as it was.
#[test]
fn a_stop_at_the_backstop_turns_reasoning_off_even_with_a_level_below() {
    let Rig {
        plan,
        effort,
        nothing,
        stepped,
        ..
    } = rig();
    // A level on the wire with one below it, and the switch: the backstop is
    // the limit, and off the recovery.
    assert_eq!(
        guarded(Some(&effort), stepped, &plan, Some(10_240)),
        (Some(7_680), ReasoningOff)
    );
    assert_eq!(
        thinking_repeat_recovery(Some(&effort), stepped),
        SteppedDown { to: "medium" }
    );
    // No switch: the ladder, a level down, else told.
    let levels = facts(
        false,
        Some(EffortStep {
            sent: "high",
            below: Some("medium"),
        }),
    );
    assert_eq!(
        guarded(Some(&effort), levels, &plan, Some(10_240)),
        (Some(7_680), SteppedDown { to: "medium" })
    );
    assert_eq!(
        guarded(Some(&effort), nothing, &plan, Some(10_240)),
        (Some(7_680), Told)
    );
    // A request that already has reasoning off has nothing to turn off.
    let off = facts(true, None);
    assert_eq!(
        guarded(Some(&Reasoning::Off), off, &plan, Some(10_240)),
        (Some(6_144), Told)
    );
    assert_eq!(thinking_repeat_recovery(Some(&Reasoning::Off), off), Told);
}

/// A level on the wire: the engine controls the thinking, the run adds no
/// allowance cut, and the recovery is the level below, else off, else told.
#[test]
fn a_level_on_the_wire_is_stepped_down_else_off_else_told() {
    let Rig { plan, effort, .. } = rig();
    let levels = |below| {
        facts(
            false,
            Some(EffortStep {
                sent: "high",
                below,
            }),
        )
    };
    assert_eq!(
        guarded(Some(&effort), levels(Some("medium")), &plan, Some(10_240)),
        (Some(7_680), SteppedDown { to: "medium" })
    );
    assert_eq!(
        guarded(Some(&effort), levels(None), &plan, Some(10_240)),
        (Some(7_680), Told)
    );
    // With the switch the backstop's stop turns reasoning off instead, even
    // with no level below (the stepped case is
    // `a_stop_at_the_backstop_turns_reasoning_off_even_with_a_level_below`).
    let weakest = facts(
        true,
        Some(EffortStep {
            sent: "low",
            below: None,
        }),
    );
    assert_eq!(
        guarded(Some(&effort), weakest, &plan, Some(10_240)),
        (Some(7_680), ReasoningOff)
    );
}

/// The person's budget is held on any engine: cut at it, the recovery as
/// the engine allows (and told where nothing can be lowered).
#[test]
fn the_persons_budget_is_held_on_any_engine() {
    let Rig {
        budgeted,
        effort,
        capped,
        nothing,
        off,
        stepped,
        ..
    } = rig();
    assert_eq!(
        guarded(Some(&effort), stepped, &budgeted, Some(10_240)),
        (Some(1_000), SteppedDown { to: "medium" })
    );
    assert_eq!(
        guarded(Some(&effort), off, &budgeted, Some(10_240)),
        (Some(1_000), ReasoningOff)
    );
    assert_eq!(
        guarded(Some(&effort), nothing, &budgeted, Some(10_240)),
        (Some(1_000), Told)
    );
    // The budget is the cap's own where the request is capped.
    assert_eq!(
        guarded(Some(&capped), off, &budgeted, Some(10_240)),
        (Some(1_500), ReasoningOff)
    );
}

/// A budget past the backstop is never reached before it: the limit is the
/// backstop, and a stop at it turns reasoning off where the engine has the
/// switch, else goes down the ladder. A budget under the backstop is the limit
/// as it was (`the_persons_budget_is_held_on_any_engine`).
#[test]
fn a_budget_past_the_backstop_is_held_at_the_backstop() {
    let Rig {
        plan,
        effort,
        nothing,
        off,
        stepped,
        ..
    } = rig();
    // The answer's room 4,096 and a budget of 16,384 on top: a reply of
    // 20,480, whose backstop is 15,360.
    let budgeted = WindowPlan {
        reply: 4_096,
        reasoning_reply: 20_480,
        reasoning_allowance: 16_384,
        reasoning_budget_set: true,
        ..plan
    };
    assert_eq!(
        guarded(Some(&effort), off, &budgeted, Some(20_480)),
        (Some(15_360), ReasoningOff)
    );
    assert_eq!(
        guarded(Some(&effort), stepped, &budgeted, Some(20_480)),
        (Some(15_360), ReasoningOff)
    );
    // No switch: the ladder, a level down else told.
    let levels = facts(
        false,
        Some(EffortStep {
            sent: "high",
            below: Some("medium"),
        }),
    );
    assert_eq!(
        guarded(Some(&effort), levels, &budgeted, Some(20_480)),
        (Some(15_360), SteppedDown { to: "medium" })
    );
    assert_eq!(
        guarded(Some(&effort), nothing, &budgeted, Some(20_480)),
        (Some(15_360), Told)
    );
    // A request that has shrunk below the budget is held to its `max_tokens`.
    assert_eq!(
        guarded(Some(&effort), off, &budgeted, Some(9_000)),
        (Some(9_000), ReasoningOff)
    );
    // A budget just under the backstop is the limit, and just over is not.
    let under = WindowPlan {
        reasoning_allowance: 15_360,
        ..budgeted
    };
    assert_eq!(
        guarded(Some(&effort), stepped, &under, Some(20_480)),
        (Some(15_360), SteppedDown { to: "medium" })
    );
    let over = WindowPlan {
        reasoning_allowance: 15_361,
        ..budgeted
    };
    assert_eq!(
        guarded(Some(&effort), stepped, &over, Some(20_480)),
        (Some(15_360), ReasoningOff)
    );
    // No `max_tokens`, no backstop: the budget is the limit, as it was.
    assert_eq!(
        guarded(Some(&effort), stepped, &budgeted, None),
        (Some(16_384), SteppedDown { to: "medium" })
    );
}

/// The re-ask itself (reasoning already off) and a request that never
/// reasoned: the backstop of a request that does not reason (three quarters
/// of the plain reply, 6,144), told.
#[test]
fn the_re_ask_and_a_request_that_never_reasoned_have_the_backstop() {
    let Rig {
        plan,
        budgeted,
        off,
        ..
    } = rig();
    // The re-ask asks for the plain reply: 8,192.
    assert_eq!(
        guarded(Some(&Reasoning::Off), off, &plan, Some(8_192)),
        (Some(6_144), Told)
    );
    assert_eq!(
        guarded(Some(&Reasoning::Off), off, &budgeted, Some(8_192)),
        (Some(6_144), Told)
    );
    assert_eq!(guarded(None, off, &plan, Some(8_192)), (Some(6_144), Told));
    // Less than the plain reply left, as late in a turn: `max_tokens`.
    assert_eq!(
        guarded(Some(&Reasoning::Off), off, &plan, Some(2_000)),
        (Some(2_000), Told)
    );
}

/// No `max_tokens`: no length limit (the repeat watch still reads), but an
/// allowance still stands where the engine can be asked again.
#[test]
fn with_no_max_tokens_only_an_allowance_limits_the_thinking() {
    let Rig {
        plan,
        effort,
        nothing,
        off,
        stepped,
        ..
    } = rig();
    assert_eq!(guarded(Some(&effort), nothing, &plan, None), (None, Told));
    assert_eq!(
        guarded(Some(&effort), off, &plan, None),
        (Some(2_048), ReasoningOff)
    );
    assert_eq!(
        guarded(Some(&effort), stepped, &plan, None),
        (None, SteppedDown { to: "medium" })
    );
}

/// No allowance and an off switch: the backstop stands in, asked again.
#[test]
fn with_no_allowance_an_off_switch_has_the_backstop_and_asks_again() {
    let Rig {
        plan, effort, off, ..
    } = rig();
    let none = WindowPlan {
        reasoning_allowance: 0,
        ..plan
    };
    assert_eq!(
        guarded(Some(&effort), off, &none, Some(10_240)),
        (Some(7_680), ReasoningOff)
    );
}
