//! The window plan's golden numbers: for every engine and a spread of
//! windows and limits, the plan equals what the scattered constants gave
//! before `WindowPlan` (#200). No engine fact changes it yet (D9 of epic
//! #218), so a row here changes only when a measurement says the plan should.

use capabilities_core::budget::WindowPlan;
use model::{Engine, Limit, LimitSource, ModelLimits};

const MAX: usize = usize::MAX;

/// One row of the table: `[reply, reasoning_reply, soft_input, proactive,
/// compact_trigger, usable_input, hard_input, hard_window, guide_bytes,
/// offload_bytes, deliverable_offload_bytes]`.
type Numbers = [usize; 11];

/// `(window, limits variant, numbers)`, taken from the code before the plan
/// replaced its constants. The variants: the window alone; with an engine
/// output cap of 8,192 or 128,000; with a configured output cap of 4,000;
/// with an input limit of three quarters of the window.
const GOLDEN: [(usize, &str, Numbers); 39] = [
    (
        0,
        "window",
        [8192, 8192, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000],
    ),
    (
        0,
        "cap8k",
        [8192, 8192, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000],
    ),
    (
        0,
        "cap128k",
        [
            8192, 128_000, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000,
        ],
    ),
    (
        0,
        "cfg4k",
        [4000, 4000, MAX, MAX, MAX, MAX, MAX, MAX, 32_768, 4000, 8000],
    ),
    (
        2048,
        "window",
        [
            512, 512, 1433, 1536, 1536, 1536, 1536, 2048, 4096, 1000, 2000,
        ],
    ),
    (
        2048,
        "cap8k",
        [
            512, 1024, 1433, 1536, 1536, 1536, 1536, 2048, 4096, 1000, 2000,
        ],
    ),
    (
        2048,
        "cap128k",
        [
            512, 1024, 1433, 1536, 1536, 1536, 1536, 2048, 4096, 1000, 2000,
        ],
    ),
    (
        2048,
        "cfg4k",
        [
            4000, 4000, 1024, 1024, 1024, 1024, 1024, 2048, 4096, 1000, 2000,
        ],
    ),
    (
        2048,
        "input",
        [
            512, 512, 1433, 1536, 1536, 1536, 1536, 2048, 4096, 1000, 2000,
        ],
    ),
    (
        4096,
        "window",
        [
            1024, 1024, 2867, 3072, 3072, 3072, 3072, 4096, 4096, 1536, 3072,
        ],
    ),
    (
        4096,
        "cap8k",
        [
            1024, 2048, 2867, 3072, 3072, 3072, 3072, 4096, 4096, 1536, 3072,
        ],
    ),
    (
        4096,
        "cap128k",
        [
            1024, 2048, 2867, 3072, 3072, 3072, 3072, 4096, 4096, 1536, 3072,
        ],
    ),
    (
        4096,
        "cfg4k",
        [
            4000, 4000, 2048, 2048, 3072, 2048, 3072, 4096, 4096, 1536, 3072,
        ],
    ),
    (
        4096,
        "input",
        [
            1024, 1024, 2867, 3072, 3072, 3072, 3072, 4096, 4096, 1536, 3072,
        ],
    ),
    (
        8192,
        "window",
        [
            2048, 2048, 5734, 6144, 7168, 6144, 7168, 8192, 4915, 3072, 6144,
        ],
    ),
    (
        8192,
        "cap8k",
        [
            2048, 4096, 5734, 6144, 7168, 6144, 7168, 8192, 4915, 3072, 6144,
        ],
    ),
    (
        8192,
        "cap128k",
        [
            2048, 4096, 5734, 6144, 7168, 6144, 7168, 8192, 4915, 3072, 6144,
        ],
    ),
    (
        8192,
        "cfg4k",
        [
            4000, 4000, 4192, 4192, 7168, 4192, 7168, 8192, 4915, 3072, 6144,
        ],
    ),
    (
        8192,
        "input",
        [
            2048, 2048, 5734, 6144, 6144, 6144, 6144, 8192, 4915, 3072, 6144,
        ],
    ),
    (
        32_768,
        "window",
        [
            8192, 8192, 22_937, 24_576, 29_491, 24_576, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "cap8k",
        [
            8192, 8192, 22_937, 24_576, 29_491, 24_576, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "cap128k",
        [
            8192, 16_384, 22_937, 24_576, 29_491, 24_576, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "cfg4k",
        [
            4000, 4000, 22_937, 26_214, 29_491, 28_768, 31_744, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        32_768,
        "input",
        [
            8192, 8192, 22_937, 24_576, 24_576, 24_576, 24_576, 32_768, 19_660, 4000, 8000,
        ],
    ),
    (
        131_072,
        "window",
        [
            26_214, 26_214, 91_750, 104_857, 117_964, 104_858, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "cap8k",
        [
            8192, 8192, 91_750, 104_857, 117_964, 122_880, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "cap128k",
        [
            26_214, 65_536, 91_750, 104_857, 117_964, 104_858, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "cfg4k",
        [
            4000, 4000, 91_750, 104_857, 117_964, 127_072, 130_048, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        131_072,
        "input",
        [
            26_214, 26_214, 91_750, 98_304, 98_304, 98_304, 98_304, 131_072, 78_643, 4000, 8000,
        ],
    ),
    (
        262_144,
        "window",
        [
            32_768, 32_768, 183_500, 209_715, 235_929, 229_376, 261_120, 262_144, 157_286, 4000,
            8000,
        ],
    ),
    (
        262_144,
        "cap8k",
        [
            8192, 8192, 183_500, 209_715, 235_929, 253_952, 261_120, 262_144, 157_286, 4000, 8000,
        ],
    ),
    (
        262_144,
        "cap128k",
        [
            32_768, 128_000, 183_500, 209_715, 235_929, 229_376, 261_120, 262_144, 157_286, 4000,
            8000,
        ],
    ),
    (
        262_144,
        "cfg4k",
        [
            4000, 4000, 183_500, 209_715, 235_929, 258_144, 261_120, 262_144, 157_286, 4000, 8000,
        ],
    ),
    (
        262_144,
        "input",
        [
            32_768, 32_768, 183_500, 196_608, 196_608, 196_608, 196_608, 262_144, 157_286, 4000,
            8000,
        ],
    ),
    (
        1_000_000,
        "window",
        [
            32_768, 32_768, 700_000, 800_000, 900_000, 967_232, 998_976, 1_000_000, 600_000, 4000,
            8000,
        ],
    ),
    (
        1_000_000,
        "cap8k",
        [
            8192, 8192, 700_000, 800_000, 900_000, 991_808, 998_976, 1_000_000, 600_000, 4000, 8000,
        ],
    ),
    (
        1_000_000,
        "cap128k",
        [
            32_768, 128_000, 700_000, 800_000, 900_000, 967_232, 998_976, 1_000_000, 600_000, 4000,
            8000,
        ],
    ),
    (
        1_000_000,
        "cfg4k",
        [
            4000, 4000, 700_000, 800_000, 900_000, 996_000, 998_976, 1_000_000, 600_000, 4000, 8000,
        ],
    ),
    (
        1_000_000,
        "input",
        [
            32_768, 32_768, 700_000, 750_000, 750_000, 750_000, 750_000, 1_000_000, 600_000, 4000,
            8000,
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
        plan.reasoning_reply,
        plan.soft_input,
        plan.proactive,
        plan.compact_trigger,
        plan.usable_input,
        plan.hard_input,
        plan.hard_window,
        plan.guide_bytes,
        plan.offload_bytes,
        plan.deliverable_offload_bytes,
    ]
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
                expected[9]
            );
            assert_eq!(
                capabilities_core::spill::deliverable_offload_budget(window),
                expected[10]
            );
        }
    }
}
