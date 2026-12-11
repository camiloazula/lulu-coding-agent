//! The window plan's golden numbers: for every engine and a spread of
//! windows and limits, the plan equals what the scattered constants gave
//! before `WindowPlan` (#200). No engine fact changes it yet (D9 of epic
//! #218), so a row here changes only when a measurement says the plan
//! should. The one exception is the input-limit rows: their shares are of the
//! limit (#304).

use capabilities_core::budget::WindowPlan;
use model::{Engine, Limit, LimitSource, ModelLimits};

const MAX: usize = usize::MAX;

/// One row of the table: `[reply, soft_input, proactive, compact_trigger,
/// usable_input, hard_input, hard_window, guide_bytes, offload_chars,
/// deliverable_offload_chars]`: the numbers the thinking allowance does not
/// touch, still today's (the reasoning reply has its own table).
type Numbers = [usize; 10];

/// `(window, limits variant, numbers)`, taken from the code before the plan
/// replaced its constants. The variants: the window alone; with an engine
/// output cap of 8,192 or 128,000; with a configured output cap of 4,000;
/// with an input limit of three quarters of the window (whose rows take
/// their shares of that limit, not of the window: #304).
const GOLDEN: [(usize, &str, Numbers); 39] = [
    (
        0,
        "window",
        [8192, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000],
    ),
    (
        0,
        "cap8k",
        [8192, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000],
    ),
    (
        0,
        "cap128k",
        [8192, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000],
    ),
    (
        0,
        "cfg4k",
        [4000, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000],
    ),
    (
        2048,
        "window",
        [512, 1433, 1536, 1536, 1536, 1536, 2048, 4096, 1000, 2000],
    ),
    (
        2048,
        "cap8k",
        [512, 1433, 1536, 1536, 1536, 1536, 2048, 4096, 1000, 2000],
    ),
    (
        2048,
        "cap128k",
        [512, 1433, 1536, 1536, 1536, 1536, 2048, 4096, 1000, 2000],
    ),
    (
        2048,
        "cfg4k",
        [4000, 1024, 1024, 1024, 1024, 1024, 2048, 4096, 1000, 2000],
    ),
    (
        2048,
        "input",
        [512, 1075, 1228, 1382, 1536, 1536, 2048, 4096, 1000, 2000],
    ),
    (
        4096,
        "window",
        [1024, 2867, 3072, 3072, 3072, 3072, 4096, 4096, 1536, 3072],
    ),
    (
        4096,
        "cap8k",
        [1024, 2867, 3072, 3072, 3072, 3072, 4096, 4096, 1536, 3072],
    ),
    (
        4096,
        "cap128k",
        [1024, 2867, 3072, 3072, 3072, 3072, 4096, 4096, 1536, 3072],
    ),
    (
        4096,
        "cfg4k",
        [4000, 2048, 2048, 3072, 2048, 3072, 4096, 4096, 1536, 3072],
    ),
    (
        4096,
        "input",
        [1024, 2150, 2457, 2764, 3072, 3072, 4096, 4096, 1536, 3072],
    ),
    (
        8192,
        "window",
        [2048, 5734, 6144, 7168, 6144, 7168, 8192, 4915, 3072, 6144],
    ),
    (
        8192,
        "cap8k",
        [2048, 5734, 6144, 7168, 6144, 7168, 8192, 4915, 3072, 6144],
    ),
    (
        8192,
        "cap128k",
        [2048, 5734, 6144, 7168, 6144, 7168, 8192, 4915, 3072, 6144],
    ),
    (
        8192,
        "cfg4k",
        [4000, 4192, 4192, 7168, 4192, 7168, 8192, 4915, 3072, 6144],
    ),
    (
        8192,
        "input",
        [2048, 4300, 4915, 5529, 6144, 6144, 8192, 4915, 3072, 6144],
    ),
    (
        32_768,
        "window",
        [
            8192, 22_937, 24_576, 29_491, 24_576, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "cap8k",
        [
            8192, 22_937, 24_576, 29_491, 24_576, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "cap128k",
        [
            8192, 22_937, 24_576, 29_491, 24_576, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "cfg4k",
        [
            4000, 22_937, 26_214, 29_491, 28_768, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "input",
        [
            8192, 17_203, 19_660, 22_118, 24_576, 24_576, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        131_072,
        "window",
        [
            26_214, 91_750, 104_857, 117_964, 104_858, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "cap8k",
        [
            8192, 91_750, 104_857, 117_964, 122_880, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "cap128k",
        [
            26_214, 91_750, 104_857, 117_964, 104_858, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "cfg4k",
        [
            4000, 91_750, 104_857, 117_964, 127_072, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "input",
        [
            26_214, 68_812, 78_643, 88_473, 98_304, 98_304, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        262_144,
        "window",
        [
            32_768, 183_500, 209_715, 235_929, 229_376, 261_120, 262_144, 157_286, 4000, 8000,
        ],
    ),
    (
        262_144,
        "cap8k",
        [
            8192, 183_500, 209_715, 235_929, 253_952, 261_120, 262_144, 157_286, 4000, 8000,
        ],
    ),
    (
        262_144,
        "cap128k",
        [
            32_768, 183_500, 209_715, 235_929, 229_376, 261_120, 262_144, 157_286, 4000, 8000,
        ],
    ),
    (
        262_144,
        "cfg4k",
        [
            4000, 183_500, 209_715, 235_929, 258_144, 261_120, 262_144, 157_286, 4000, 8000,
        ],
    ),
    (
        262_144,
        "input",
        [
            32_768, 137_625, 157_286, 176_947, 196_608, 196_608, 262_144, 157_286, 4000, 8000,
        ],
    ),
    (
        1_000_000,
        "window",
        [
            32_768, 700_000, 800_000, 900_000, 967_232, 998_976, 1_000_000, 600_000, 4000, 8000,
        ],
    ),
    (
        1_000_000,
        "cap8k",
        [
            8192, 700_000, 800_000, 900_000, 991_808, 998_976, 1_000_000, 600_000, 4000, 8000,
        ],
    ),
    (
        1_000_000,
        "cap128k",
        [
            32_768, 700_000, 800_000, 900_000, 967_232, 998_976, 1_000_000, 600_000, 4000, 8000,
        ],
    ),
    (
        1_000_000,
        "cfg4k",
        [
            4000, 700_000, 800_000, 900_000, 996_000, 998_976, 1_000_000, 600_000, 4000, 8000,
        ],
    ),
    (
        1_000_000,
        "input",
        [
            32_768, 525_000, 600_000, 675_000, 750_000, 750_000, 1_000_000, 600_000, 4000, 8000,
        ],
    ),
];

fn limits_of(window: usize, variant: &str) -> ModelLimits {
    let mut limits = if window == 0 {
        ModelLimits::UNKNOWN
    } else {
        ModelLimits::with_window(window, LimitSource::Engine)
    };
    match variant {
        "window" => {}
        "cap8k" => limits.output_cap = Some(Limit::new(8_192, LimitSource::Engine)),
        "cap128k" => limits.output_cap = Some(Limit::new(128_000, LimitSource::Engine)),
        "cfg4k" => limits.output_cap = Some(Limit::new(4_000, LimitSource::Configured)),
        "input" => limits.input = Some(Limit::new(window * 3 / 4, LimitSource::Memory)),
        other => panic!("unknown variant {other}"),
    }
    limits
}

fn numbers(plan: &WindowPlan) -> Numbers {
    [
        plan.reply,
        plan.soft_input,
        plan.proactive,
        plan.compact_trigger,
        plan.usable_input,
        plan.hard_input,
        plan.hard_window,
        plan.guide_bytes,
        plan.offload_chars,
        plan.deliverable_offload_chars,
    ]
}

/// Recall's spill count follows the window alone: every engine and every
/// limits variant lists as many as the window's own plan.
#[test]
fn the_recall_count_is_the_windows_alone() {
    for engine in Engine::ALL {
        let profile = providers::engine::engine_profile(engine);
        for (window, variant, _) in GOLDEN {
            let plan = WindowPlan::compute(&limits_of(window, variant), &profile);
            assert_eq!(
                plan.recall_entries,
                WindowPlan::new(window).recall_entries,
                "{engine} {window} {variant}"
            );
        }
    }
}

/// Every engine, every window and limits variant: the plan is today's.
#[test]
fn the_plan_equals_todays_numbers_for_every_engine() {
    for engine in Engine::ALL {
        let profile = providers::engine::engine_profile(engine);
        for (window, variant, expected) in GOLDEN {
            let plan = WindowPlan::compute(&limits_of(window, variant), &profile);
            assert_eq!(
                numbers(&plan),
                expected,
                "{engine}: window {window}, {variant}"
            );
        }
    }
}

/// A window alone gives the same plan as the model's limits with only a
/// window, and `offload_budget` / `guide_bytes` read the plan.
#[test]
fn a_window_alone_is_the_plan_of_its_limits() {
    for (window, variant, expected) in GOLDEN {
        if variant == "window" {
            assert_eq!(numbers(&WindowPlan::new(window)), expected, "{window}");
            assert_eq!(
                capabilities_core::spill::offload_budget(window),
                expected[8]
            );
            assert_eq!(
                capabilities_core::spill::deliverable_offload_budget(window),
                expected[9]
            );
        }
    }
}

/// A reasoning request asks for the room held for the answer plus a thinking
/// allowance, not the whole output cap (#205): the allowance is the
/// configured `reasoning_budget`, else a quarter of the whole cap (at most
/// half the window; the plain reply where there is no cap), and the sum
/// never passes the engine's own cap on a reply nor half the window. Worked
/// by hand from the plan's rules, one row each.
#[test]
fn a_reasoning_request_asks_for_the_answers_room_plus_the_allowance() {
    // (window, output cap, configured budget, reasoning reply, allowance)
    type Case = (usize, Option<Limit>, Option<usize>, usize, usize);
    let engine_cap = |tokens| Some(Limit::new(tokens, LimitSource::Engine));
    let cases: [(&str, Case); 9] = [
        // Unknown window, no cap: the 8,192 reply and a quarter of it.
        ("no window", (0, None, None, 10_240, 2_048)),
        ("window only", (32_768, None, None, 10_240, 2_048)),
        // The reply is 32,768; the whole cap 128,000, a quarter of it 32,000.
        (
            "a big cap",
            (262_144, engine_cap(128_000), None, 64_768, 32_000),
        ),
        (
            "a big cap in a big window",
            (1_000_000, engine_cap(128_000), None, 64_768, 32_000),
        ),
        // A cap equal to the reply leaves no room for thinking beyond it.
        ("a small cap", (262_144, engine_cap(8_192), None, 8_192, 0)),
        // A configured `max_tokens` is the person's whole reply.
        (
            "a configured cap",
            (
                32_768,
                Some(Limit::new(4_000, LimitSource::Configured)),
                None,
                4_000,
                0,
            ),
        ),
        // A configured budget comes on top of a configured `max_tokens`.
        (
            "a configured cap and a budget",
            (
                32_768,
                Some(Limit::new(4_000, LimitSource::Configured)),
                Some(1_000),
                5_000,
                1_000,
            ),
        ),
        // A configured budget replaces the default.
        ("a budget", (32_768, None, Some(1_000), 9_192, 1_000)),
        // Never past half the window: 2,048 for the answer, 2,048 more.
        ("a huge budget", (8_192, None, Some(100_000), 4_096, 2_048)),
    ];
    for engine in Engine::ALL {
        let profile = providers::engine::engine_profile(engine);
        for (name, (window, cap, budget, reply, allowance)) in cases {
            let mut limits = if window == 0 {
                ModelLimits::UNKNOWN
            } else {
                ModelLimits::with_window(window, LimitSource::Engine)
            };
            limits.output_cap = cap;
            limits.reasoning_budget =
                budget.map(|tokens| Limit::new(tokens, LimitSource::Configured));
            let plan = WindowPlan::compute(&limits, &profile);
            assert_eq!(
                (plan.reasoning_reply, plan.reasoning_allowance),
                (reply, allowance),
                "{engine}: {name}"
            );
            assert_eq!(
                plan.reasoning_reply - plan.reasoning_allowance,
                plan.reply,
                "{engine}: {name}: the allowance is what the reply has beyond the answer's room"
            );
            assert_eq!(
                plan.reasoning_budget_set,
                budget.is_some(),
                "{engine}: {name}: the plan says whether the person set the budget, \
                 even where the caps clamp the allowance"
            );
            // The request asks for it while the prompt leaves room.
            let room = if plan.window == 0 {
                usize::MAX
            } else {
                plan.window - 1_000
            };
            assert_eq!(
                plan.max_tokens_for(1_000, true),
                u32::try_from(plan.reasoning_reply.min(room)).unwrap_or(u32::MAX),
                "{engine}: {name}"
            );
        }
    }
}
