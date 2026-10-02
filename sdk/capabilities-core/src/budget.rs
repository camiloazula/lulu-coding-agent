//! Context-budget primitives for the agent run-loop.
//!
//! A single agent *turn* can issue many tool calls whose results accumulate
//! and are re-sent on every iteration — so a deep investigation (a `repo_map`,
//! several `read`s, a few `text_search`es) can blow the context window mid-run
//! with no recovery, surfacing as a fatal "context overflow" that kills the
//! whole turn.
//!
//! These functions give the run-loop a cheap, deterministic way to stay under
//! budget: estimate the request size, and when it crosses the window, shed the
//! *oldest* tool-result bodies — replacing each with a short stub while leaving
//! the surrounding tool-call/tool-result structure intact (so the provider
//! never sees an orphaned `tool_use` and rejects with a 400). The model keeps
//! its recent grounding and its reasoning thread; only stale bulk it has
//! already moved past is dropped.
//!
//! These are correctness primitives shared by the agent's overflow floor /
//! reactive recovery and by the compaction capability's proactive shed — kept
//! here (not in the agent) so both can use them without a dependency cycle.

use model::{estimate, Message, Model, Part};

mod request_count;
pub use request_count::{Observed, RequestCount};

/// Post-hook request soft limit. Request-working-copy shedding starts here so
/// capability-injected context leaves room for the model's reply.
const POST_HOOK_SOFT_INPUT_FRACTION: f64 = 0.70;

/// Shed proactively once the estimated request crosses this fraction of the
/// window, leaving headroom for the model's own reply.
const PROACTIVE_FRACTION: f64 = 0.80;

/// Fraction of the context window where the agent auto-compacts recorded
/// history. Above the proactive shed threshold so compaction only trails
/// request-body shedding.
const COMPACT_TRIGGER_FRACTION: f64 = 0.90;

/// Output reserve kept out of post-hook request input budget.
const OUTPUT_RESERVE_FRACTION: f64 = 0.20;

/// Minimum output reserve kept out of post-hook request input budget.
const OUTPUT_RESERVE_MIN_TOKENS: usize = 512;

/// Fraction of the window the injected project guide may take, so a larger
/// model reads more of a long guide while a small one keeps its room. At a
/// 32k-token window this is ~19.6 KB: a pointer guide plus a ~16 KB guide it
/// names, with room to spare for the framing around both.
const GUIDE_FRACTION: f64 = 0.15;

/// The guide cap never drops below this for a known window.
const GUIDE_FLOOR_BYTES: usize = 4096;

/// The guide cap for an unknown window (`0`). An unknown window is common for
/// a local server that does not report one, and it is not a small window:
/// `Model::context_window_tokens` tells callers not to enforce a guessed
/// limit, so the guide is not squeezed to the floor either. It gets a fixed
/// allowance that holds a whole ordinary guide (~8k tokens at the estimator's
/// ratio), which even a modest local window can afford.
const GUIDE_UNKNOWN_BYTES: usize = 32 * 1024;

/// Placeholder swapped in for a shed tool-result body that was NOT spilled
/// to disk — re-running the tool is the only recovery. A body that carries
/// an offload marker gets `shed_stub_for`'s path-preserving stub instead:
/// stubbing away the only in-history copy of the spill path would tell the
/// model to "read the spill file" it can no longer name.
pub const SHED_STUB: &str =
    "[earlier tool output elided to fit the context window — re-run the tool \
     if you still need it]";

/// Every shed stub starts with this — the "already shed" test, kept as a
/// prefix (not equality against [`SHED_STUB`]) because path-preserving stubs
/// vary by spill path.
const SHED_STUB_PREFIX: &str = "[earlier tool output elided";

/// True when `content` is already a shed stub (either variant).
fn is_shed_stub(content: &str) -> bool {
    content.starts_with(SHED_STUB_PREFIX)
}

/// The stub for `content`: when the body carries an offload marker, keep the
/// spill path so the full output stays reachable; otherwise [`SHED_STUB`].
fn shed_stub_for(content: &str) -> String {
    match crate::spill::parse_offload_marker(content) {
        Some(path) => format!(
            "[earlier tool output elided to fit the context window — full \
             output preserved at {path}; `read` it if you still need it]"
        ),
        None => SHED_STUB.to_string(),
    }
}

/// The window the run-loop budgets against: the model's window, which now
/// already incorporates the per-model `context_window` config (the provider's
/// `context_window_tokens()` returns the configured value when set). `0` means
/// unknown and intentionally disables guessed local thresholds. Kept as a named
/// helper so call sites read intentionally.
pub fn effective_window(model: &dyn Model) -> usize {
    model.context_window_tokens()
}

/// All context-budget thresholds derived from one model window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetLadder {
    pub window: usize,
    pub soft_input: usize,
    pub proactive: usize,
    pub compact_trigger: usize,
    pub usable_input: usize,
    pub hard_window: usize,
}

impl BudgetLadder {
    pub fn new(window: usize) -> Self {
        if window == 0 {
            return Self {
                window,
                soft_input: usize::MAX,
                proactive: usize::MAX,
                compact_trigger: usize::MAX,
                usable_input: usize::MAX,
                hard_window: usize::MAX,
            };
        }

        let reserve =
            ((window as f64 * OUTPUT_RESERVE_FRACTION) as usize).max(OUTPUT_RESERVE_MIN_TOKENS);
        let usable_input = window.saturating_sub(reserve);
        let soft_input =
            ((window as f64 * POST_HOOK_SOFT_INPUT_FRACTION) as usize).min(usable_input);
        let proactive = (window as f64 * PROACTIVE_FRACTION) as usize;
        let compact_trigger = (window as f64 * COMPACT_TRIGGER_FRACTION) as usize;
        let hard_window = window;

        debug_assert!(soft_input <= usable_input);
        debug_assert!(soft_input <= proactive);
        debug_assert!(proactive <= compact_trigger);
        debug_assert!(compact_trigger <= hard_window);
        debug_assert!(usable_input <= hard_window);

        Self {
            window,
            soft_input,
            proactive,
            compact_trigger,
            usable_input,
            hard_window,
        }
    }

    pub fn is_bounded(self) -> bool {
        self.window != 0
    }

    /// Bytes of project guide injected per request: `GUIDE_FRACTION` of the
    /// window at the measured prose rate (guides are prose), never below
    /// `GUIDE_FLOOR_BYTES`. An unknown window (`0`) gets
    /// `GUIDE_UNKNOWN_BYTES`. The cap covers the guide text, truncation marker
    /// included; the few lines of framing around each guide are outside it.
    pub fn guide_bytes(self) -> usize {
        if !self.is_bounded() {
            return GUIDE_UNKNOWN_BYTES;
        }
        let scaled = (self.window.saturating_mul(estimate::PROSE_BYTES_PER_TOKEN) as f64
            * GUIDE_FRACTION) as usize;
        scaled.max(GUIDE_FLOOR_BYTES)
    }
}

pub fn effective_ladder(model: &dyn Model) -> BudgetLadder {
    BudgetLadder::new(effective_window(model))
}

/// Generous estimate of the tokens a request will cost: system prompt + every
/// message + the tool schemas (which are re-sent each call). Delegates to the
/// shared [`model::estimate`] so this threshold and the agent's compaction
/// trigger budget with the same numbers.
pub fn estimate_request_tokens(
    system_prompt: &str,
    history: &[Message],
    tools: &[model::ToolDef],
) -> usize {
    estimate::request_tokens(system_prompt, history, tools)
}

/// True when the estimated request exceeds the proactive shed threshold.
pub fn over_budget(
    system_prompt: &str,
    history: &[Message],
    tools: &[model::ToolDef],
    window: usize,
) -> bool {
    estimate_request_tokens(system_prompt, history, tools) > BudgetLadder::new(window).proactive
}

/// Same as [`over_budget`], but takes an already-computed tool-schema token
/// cost (see [`model::estimate::request_tokens_with_tools_cost`]) instead of
/// re-serializing every tool's JSON schema on every call. The run-loop's
/// proactive shed check calls this once per shedding pass per iteration —
/// the tool set never changes mid-run, so the schema cost only needs
/// computing once.
pub fn over_budget_with_tools_cost(
    system_prompt: &str,
    history: &[Message],
    tools_tokens: usize,
    window: usize,
) -> bool {
    estimate::request_tokens_with_tools_cost(system_prompt, history, tools_tokens)
        > BudgetLadder::new(window).proactive
}

/// The only message collections a caller may ask the budget shedder to mutate.
///
/// Durable caller-owned prefixes should not be passed here. The agent exposes
/// only its current-turn tail through `TurnTail`, and request assembly exposes
/// a disposable provider-request copy through `RequestWorkingCopy`.
pub enum ToolResultShedTarget<'a> {
    TurnTail(&'a mut [Message]),
    RequestWorkingCopy(&'a mut [Message]),
}

impl ToolResultShedTarget<'_> {
    fn messages(&mut self) -> &mut [Message] {
        match self {
            Self::TurnTail(messages) | Self::RequestWorkingCopy(messages) => messages,
        }
    }
}

/// Replace the body of every tool result EXCEPT the most recent `keep_recent`
/// with [`SHED_STUB`]. Parts are mutated in place, never removed, so each
/// `tool_use` keeps its paired `tool_result` and the provider sees a valid
/// transcript. Returns `true` if anything was newly shed — `false` once the
/// older results are all already stubs (the caller uses this to know whether
/// retrying could help or the overflow is irreducible).
pub fn shed_stale_tool_results(mut target: ToolResultShedTarget<'_>, keep_recent: usize) -> bool {
    let history = target.messages();
    let positions: Vec<(usize, usize)> = history
        .iter()
        .enumerate()
        .flat_map(|(mi, m)| {
            m.parts
                .iter()
                .enumerate()
                .filter(|(_, p)| matches!(p, Part::ToolResult { .. }))
                .map(move |(pi, _)| (mi, pi))
        })
        .collect();

    if positions.len() <= keep_recent {
        return false;
    }
    let cutoff = positions.len() - keep_recent;
    let mut changed = false;
    for &(mi, pi) in &positions[..cutoff] {
        if let Part::ToolResult { content, .. } = &mut history[mi].parts[pi] {
            if !is_shed_stub(content) {
                *content = shed_stub_for(content).into();
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Role;

    fn assert_ordering(ladder: BudgetLadder) {
        assert!(ladder.soft_input <= ladder.usable_input, "{ladder:?}");
        assert!(ladder.soft_input <= ladder.proactive, "{ladder:?}");
        assert!(ladder.proactive <= ladder.compact_trigger, "{ladder:?}");
        assert!(ladder.compact_trigger <= ladder.hard_window, "{ladder:?}");
        assert!(ladder.usable_input <= ladder.hard_window, "{ladder:?}");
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

    #[test]
    fn shed_keeps_recent_and_stubs_old() {
        let mut h = vec![
            tool_result("a", &"x".repeat(5000)),
            tool_result("b", &"y".repeat(5000)),
            tool_result("c", &"z".repeat(5000)),
        ];
        let changed = shed_stale_tool_results(ToolResultShedTarget::RequestWorkingCopy(&mut h), 1);
        assert!(changed);
        // Oldest two stubbed, newest intact.
        assert!(
            matches!(&h[0].parts[0], Part::ToolResult { content, .. } if content.as_ref() == SHED_STUB)
        );
        assert!(
            matches!(&h[1].parts[0], Part::ToolResult { content, .. } if content.as_ref() == SHED_STUB)
        );
        assert!(
            matches!(&h[2].parts[0], Part::ToolResult { content, .. } if content.len() == 5000)
        );
    }

    #[test]
    fn guide_bytes_scale_with_the_window_above_a_floor() {
        // Unknown window: a fixed allowance, not the floor, so a local model
        // whose window was never discovered still reads a whole guide.
        assert_eq!(BudgetLadder::new(0).guide_bytes(), 32 * 1024);
        // A tiny window bottoms out at the floor.
        assert_eq!(BudgetLadder::new(1_000).guide_bytes(), 4096);
        assert_eq!(BudgetLadder::new(8_000).guide_bytes(), 4800);
        // 32k tokens: enough for this repository's pointer, its whole
        // GUIDELINES.md (~15.8 KB), and the framing around both.
        assert_eq!(BudgetLadder::new(32_768).guide_bytes(), 19_660);
        assert_eq!(BudgetLadder::new(200_000).guide_bytes(), 120_000);
    }

    #[test]
    fn budget_ladder_maps_current_thresholds_and_ordering() {
        let large = BudgetLadder::new(100_000);
        assert_eq!(large.soft_input, 70_000);
        assert_eq!(large.usable_input, 80_000);
        assert_eq!(large.proactive, 80_000);
        assert_eq!(large.compact_trigger, 90_000);
        assert_eq!(large.hard_window, 100_000);
        assert_ordering(large);

        let small = BudgetLadder::new(1_000);
        assert_eq!(small.soft_input, 488);
        assert_eq!(small.usable_input, 488);
        assert_eq!(small.proactive, 800);
        assert_eq!(small.compact_trigger, 900);
        assert_eq!(small.hard_window, 1_000);
        assert_ordering(small);

        for window in [1, 512, 1_024, 4_096, 128_000] {
            assert_ordering(BudgetLadder::new(window));
        }

        let unbounded = BudgetLadder::new(0);
        assert!(!unbounded.is_bounded());
        assert_eq!(unbounded.soft_input, usize::MAX);
        assert_eq!(unbounded.usable_input, usize::MAX);
        assert_eq!(unbounded.proactive, usize::MAX);
        assert_eq!(unbounded.compact_trigger, usize::MAX);
        assert_eq!(unbounded.hard_window, usize::MAX);
    }

    #[test]
    fn shed_is_idempotent_returns_false_when_nothing_new() {
        let mut h = vec![tool_result("a", "big"), tool_result("b", "big")];
        assert!(shed_stale_tool_results(
            ToolResultShedTarget::RequestWorkingCopy(&mut h),
            1
        ));
        // Second pass: the only sheddable one is already a stub.
        assert!(!shed_stale_tool_results(
            ToolResultShedTarget::RequestWorkingCopy(&mut h),
            1
        ));
    }

    #[test]
    fn shed_noop_when_within_keep() {
        let mut h = vec![tool_result("a", "big")];
        assert!(!shed_stale_tool_results(
            ToolResultShedTarget::TurnTail(&mut h),
            3
        ));
    }

    #[test]
    fn shed_preserves_spill_path_from_offload_marker() {
        let marker =
            crate::spill::offload_marker(9000, ".lulu/sessions/test-session/tool-cache/call-3.txt");
        let offloaded = format!("head bytes\n\n{marker}\n\ntail bytes");
        let mut h = vec![
            tool_result("a", &offloaded),
            tool_result("b", "recent"),
            tool_result("c", "recent"),
        ];
        assert!(shed_stale_tool_results(
            ToolResultShedTarget::RequestWorkingCopy(&mut h),
            2
        ));
        let Part::ToolResult { content, .. } = &h[0].parts[0] else {
            panic!("expected tool result");
        };
        // The stub keeps the spill path (the full output stays reachable)…
        assert!(
            content.contains(".lulu/sessions/test-session/tool-cache/call-3.txt"),
            "{content}"
        );
        // …and is itself recognized as shed, so a second pass is a no-op.
        assert!(!shed_stale_tool_results(
            ToolResultShedTarget::RequestWorkingCopy(&mut h),
            2
        ));
    }

    #[test]
    fn estimate_scales_with_content() {
        let small = vec![Message::user("hi")];
        let big = vec![tool_result("a", &"x".repeat(40_000))];
        assert!(
            estimate_request_tokens("", &big, &[]) > estimate_request_tokens("", &small, &[]) * 50
        );
    }
}
