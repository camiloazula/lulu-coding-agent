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

use std::sync::Arc;

use model::{estimate, EngineProfile, Limit, LimitSource, Message, Model, ModelLimits, Part};

use crate::spill::{MIN_OFFLOAD_THRESHOLD, OFFLOAD_THRESHOLD};

mod request_count;
pub use request_count::{Observed, RequestCount};

/// Post-hook request soft limit. Request-working-copy shedding starts here so
/// capability-injected context leaves room for the model's reply.
const POST_HOOK_SOFT_INPUT_FRACTION: f64 = 0.70;

/// Shed proactively once the estimated request crosses this fraction of the
/// prompt ceiling (the window, or a separate input limit below it), leaving
/// headroom for the model's own reply.
const PROACTIVE_FRACTION: f64 = 0.80;

/// Fraction of the prompt ceiling (the window, or a separate input limit below
/// it) where the agent auto-compacts recorded history. Above the proactive
/// shed threshold so compaction only trails request-body shedding.
const COMPACT_TRIGGER_FRACTION: f64 = 0.90;

/// How close to a threshold, as a fraction of it, a counted request must be
/// for the run to ask the engine for the exact size before it decides: the
/// corrected estimate is good to a few percent, so only a count this close
/// could fall on the wrong side.
const EXACT_COUNT_MARGIN: f64 = 0.10;

/// The default reply's share of the window, when nobody configured
/// `max_tokens`: the room held back for the model's answer.
const REPLY_SHARE: f64 = 0.20;

/// The default reply never drops below this (a quarter of the window, if
/// that is smaller), and it is the reply when the window is unknown.
const DEFAULT_REPLY_TOKENS: usize = 8_192;

/// The default reply never exceeds this: a cloud with a million-token window
/// does not need a 200k-token answer, and most models cap output well below.
const MAX_DEFAULT_REPLY_TOKENS: usize = 32_768;

/// The default thinking allowance is this fraction of the whole output cap
/// (a quarter), unless the person configured `reasoning_budget`.
const REASONING_ALLOWANCE_DIVISOR: usize = 4;

/// The client-side thinking backstop is this many parts, of
/// [`THINKING_BACKSTOP_DIVISOR`], of a request's whole reply (thinking and
/// answer together). lulu counts thinking at bytes over four, so a backstop
/// at the reply's whole length is never reached before the engine's own
/// length limit ends the stream, with no answer said; a quarter held back is
/// reached first, but only while the engine's own count is at least three
/// bytes a token. Text that runs at two or three bytes a token (Chinese,
/// Japanese, Korean) may still reach the engine's length limit first.
const THINKING_BACKSTOP_SHARE: usize = 3;

/// The divisor of [`THINKING_BACKSTOP_SHARE`]: three parts in four.
const THINKING_BACKSTOP_DIVISOR: usize = 4;

/// The least a request may ask the model to write. A prompt that leaves less
/// room than this does not fit: the turn ends "context full" instead of a
/// request the engine would reject or answer with a word.
const MIN_REPLY_TOKENS: usize = 1_024;

/// A single tool result may occupy at most this share of the window (an
/// eighth), counted in characters at the estimator's bytes-per-token ratio
/// (an eighth of the window for ASCII text; text of multi-byte characters may
/// take more of it), between the spill module's floor and its big-window cap.
const OFFLOAD_WINDOW_SHARE: usize = 8;

/// A final deliverable may run this many times a single tool result's
/// offload budget.
const DELIVERABLE_OFFLOAD_FACTOR: usize = 2;

/// Window tokens per spilled output the memory recall re-surfaces each
/// request: a per-item count, not a share of the window.
const RECALL_TOKENS_PER_ENTRY: usize = 8_192;

/// The fewest spilled outputs recall surfaces (a tiny-window local model still
/// gets the newest few), and the most (a large window, or an unknown one: not
/// a near-zero window).
const RECALL_MIN_ENTRIES: usize = 3;
const RECALL_MAX_ENTRIES: usize = 10;

/// Fraction of the window the injected project guide may take, so a larger
/// model reads more of a long guide while a small one keeps its room. At a
/// 32k-token window this is ~19.6 KB: a pointer guide plus a ~16 KB guide it
/// names, with room to spare for the framing around both.
const GUIDE_FRACTION: f64 = 0.15;

/// The guide cap never drops below this for a known window.
const GUIDE_FLOOR_BYTES: usize = 4096;

/// The guide cap for an unknown window (`0`). An unknown window is common for
/// a local server that does not report one, and it is not a small window:
/// `Model::limits` tells callers not to enforce a guessed limit, so the guide
/// is not squeezed to the floor either. It gets a fixed allowance that holds a
/// whole ordinary guide (~8k tokens at the estimator's ratio), which even a
/// modest local window can afford.
const GUIDE_UNKNOWN_BYTES: usize = 32 * 1024;

/// Placeholder swapped in for a shed tool-result body that was NOT spilled
/// to disk — re-running the tool is the only recovery. A body that carries
/// an offload marker gets `shed_stub_for`'s path-preserving stub instead:
/// stubbing away the only in-history copy of the spill path would tell the
/// model to "read the spill file" it can no longer name.
pub const SHED_STUB: &str =
    "[earlier tool output elided to fit the context window — re-run the tool \
     if you still need it]";

/// Placeholder for a result that is shed AGAIN: the same call was run after
/// its first result was shed, and its result does not fit either. Asking for
/// it again would shed it again, so the stub says what to do instead. A body
/// that carries an offload marker keeps the path-preserving stub: the path is
/// the way to get it.
pub const SHED_AGAIN_STUB: &str = "[tool output elided again: it does not fit the context \
     window. Ask for less: a line range, a narrower path or a filter]";

/// Every shed stub starts with this — the "already shed" test, kept as a
/// prefix (not equality against [`SHED_STUB`]) because path-preserving stubs
/// vary by spill path.
const SHED_STUB_PREFIX: &str = "[earlier tool output elided";

/// Every shed-again stub starts with this ([`SHED_AGAIN_STUB`]).
const SHED_AGAIN_PREFIX: &str = "[tool output elided again";

/// Which stub a result being shed gets, which the caller decides per result
/// ([`shed_stale_tool_results`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShedKind {
    /// The first time this call's result is shed: [`SHED_STUB`], which invites
    /// a re-run.
    First,
    /// A call that was run again after its result was shed: [`SHED_AGAIN_STUB`].
    Again,
}

/// A tool result that shedding stubbed: the call it answers, the run that
/// made the call (`None` for a message that carries none), and the body it
/// had before. The call id alone does not name a call: a provider may reuse
/// `call_0` in every response, and an earlier turn's history holds ids of its
/// own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shed {
    pub call_id: String,
    pub run_id: Option<Arc<str>>,
    pub body: Arc<str>,
}

/// Every superseded-read stub starts with this ([`superseded_stub`]).
const SUPERSEDED_PREFIX: &str = "[superseded: ";

/// The stub for a `read` of `path` that a later step (`step`) changed: the
/// lines it holds are no longer the file's, and a weak model copies an
/// edit's `old_str` from them. It says what to do instead.
#[must_use]
pub fn superseded_stub(path: &str, step: u32) -> String {
    format!(
        "{SUPERSEDED_PREFIX}{path} changed after this read (step {step}); read it again \
         before quoting or editing it]"
    )
}

/// True when `content` is a superseded-read stub ([`superseded_stub`]).
#[must_use]
pub fn is_superseded_stub(content: &str) -> bool {
    content.starts_with(SUPERSEDED_PREFIX)
}

/// True when `content` is a stub: shed (any variant) or superseded.
#[must_use]
pub fn is_stub(content: &str) -> bool {
    content.starts_with(SHED_STUB_PREFIX)
        || content.starts_with(SHED_AGAIN_PREFIX)
        || is_superseded_stub(content)
}

/// The most a cut failure can take (`{"code":…,"summary":…}`, the summary
/// trimmed to `MAX_SUMMARY_BYTES` and escaped), so a large body is never parsed to
/// learn it is not one.
const CUT_ERROR_MAX_BYTES: usize = 512;

/// True when `content` is already as small as shedding would make it: a shed
/// stub (either variant), a superseded read, or a failure cut to its code
/// and summary ([`crate::error_essentials`]), which is smaller than a stub
/// and still says why the call failed.
fn is_shed_stub(content: &str) -> bool {
    is_stub(content)
        || (content.len() <= CUT_ERROR_MAX_BYTES
            && crate::error_essentials(content).is_some_and(|cut| cut == content))
}

/// The stub for `content`: when the body carries an offload marker, keep the
/// spill path so the full output stays reachable; otherwise [`SHED_STUB`], or
/// [`SHED_AGAIN_STUB`] for a result shed again.
fn shed_stub_for(content: &str, kind: ShedKind) -> String {
    match (crate::spill::parse_offload_marker(content), kind) {
        (Some(path), _) => format!(
            "[earlier tool output elided to fit the context window — full \
             output preserved at {path}; `read` it if you still need it]"
        ),
        (None, ShedKind::First) => SHED_STUB.to_string(),
        (None, ShedKind::Again) => SHED_AGAIN_STUB.to_string(),
    }
}

/// The window the run-loop budgets against: the model's window
/// ([`Model::limits`]), which already puts a configured `context_window` first.
/// `0` means unknown and intentionally disables guessed local thresholds. Kept
/// as a named helper so call sites read intentionally.
pub fn effective_window(model: &dyn Model) -> usize {
    model.limits().window_tokens()
}

/// The one plan for how a window is split: every threshold and share derived
/// from a model's limits and its engine's profile, and the reply every
/// request holds back room for (`docs/design/engines.md`, "Holding back the
/// reply", "Window plan"). No other share of the window, or count scaled by it,
/// is hard-coded elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowPlan {
    pub window: usize,
    /// The `max_tokens` a request asks for when the prompt leaves room: the
    /// configured `max_tokens`, else a share of the window, clamped to the
    /// model's output cap. The input budget is what the window has left.
    pub reply: usize,
    /// The reply when the model reasons first: the room held for the answer
    /// ([`Self::reply`]) plus the thinking allowance, since reasoning counts
    /// against `max_tokens`. Never past the model's output cap, nor half the
    /// window.
    pub reasoning_reply: usize,
    /// The tokens a reply may spend thinking: `reasoning_budget` as the person
    /// configured it, else a quarter of the whole output cap (at most half
    /// the window, the plain reply where there is no cap), and in any case
    /// what [`Self::reasoning_reply`] has beyond [`Self::reply`]. `0` when
    /// the caps leave none.
    pub reasoning_allowance: usize,
    /// Whether [`Self::reasoning_allowance`] is the person's `reasoning_budget`
    /// and not the default quarter: an engine that cannot take the budget
    /// must still hold a reply to it, where the default allowance is only a
    /// fallback for an engine nothing else limits.
    pub reasoning_budget_set: bool,
    pub soft_input: usize,
    pub proactive: usize,
    pub compact_trigger: usize,
    /// The input budget: the window (or a separate input limit) less the
    /// reply. A prompt up to here gets the whole reply.
    pub usable_input: usize,
    /// The largest prompt that still leaves `MIN_REPLY_TOKENS` (or the
    /// whole reply, if smaller) to answer in; beyond it the turn cannot go on.
    pub hard_input: usize,
    pub hard_window: usize,
    /// Bytes of project guide injected per request: `GUIDE_FRACTION` of the
    /// window at the measured prose rate (guides are prose), never below
    /// `GUIDE_FLOOR_BYTES`; `GUIDE_UNKNOWN_BYTES` for an unknown window. The
    /// cap covers the guide text, truncation marker included; the few lines
    /// of framing around each guide are outside it.
    pub guide_bytes: usize,
    /// Characters one tool result may hold before it spills to disk (the spill
    /// compares `chars().count()`, not bytes): an eighth of the window
    /// for ASCII text, between `MIN_OFFLOAD_THRESHOLD` and `OFFLOAD_THRESHOLD`;
    /// an unknown window gets the cap.
    pub offload_chars: usize,
    /// The same for a final deliverable (the assistant's answer).
    pub deliverable_offload_chars: usize,
    /// How many spilled outputs the memory recall lists per request: one per
    /// 8,192 tokens of the window, between 3 and 10; an unknown window gets 10.
    pub recall_entries: usize,
}

impl WindowPlan {
    /// The plan for a window alone: the default reply, no input limit, no
    /// output cap, no engine. What a capability uses when it knows only a
    /// size (a result's budget, the guide budget).
    pub fn new(window: usize) -> Self {
        Self::build(window, None, None, None)
    }

    /// The plan for a model's limits ([`model::ModelLimits`]) on its engine
    /// ([`model::EngineProfile`]): the window, a separate input limit and the
    /// output cap shape the reply and the input budget. No recorded fact
    /// changes the numbers (the plan differs per engine only where a
    /// measurement says it should), so every engine's plan is
    /// the plan of its limits alone.
    pub fn compute(limits: &ModelLimits, profile: &EngineProfile) -> Self {
        let _ = profile;
        Self::build(
            limits.window_tokens(),
            limits.input.map(|input| input.tokens),
            limits.output_cap,
            limits.reasoning_budget,
        )
    }

    fn build(
        window: usize,
        input: Option<usize>,
        output_cap: Option<Limit>,
        reasoning_budget: Option<Limit>,
    ) -> Self {
        let reply = reply_tokens(window, output_cap);
        // The whole output cap, at most half the window: what a reasoning
        // request used to ask for, and the base of the default allowance.
        let ceiling = output_cap
            .filter(|output_limit| output_limit.source != LimitSource::Configured)
            .map_or(reply, |output_limit| {
                let whole = if window == 0 {
                    output_limit.tokens
                } else {
                    output_limit.tokens.min(window / 2)
                };
                whole.max(reply)
            });
        // The answer's room plus the allowance, never past the engine's own
        // cap on a reply nor half the window.
        let wanted = reply.saturating_add(
            reasoning_budget.map_or(ceiling / REASONING_ALLOWANCE_DIVISOR, |budget| {
                budget.tokens
            }),
        );
        // A configured `max_tokens` is the answer's room, and a configured
        // `reasoning_budget` comes on top of it; with no budget it is the
        // whole reply. Any other cap is the engine's own and always holds.
        let limit = output_cap
            .filter(|limit| limit.source != LimitSource::Configured || reasoning_budget.is_none());
        let wanted = limit.map_or(wanted, |limit| wanted.min(limit.tokens));
        let wanted = if window == 0 {
            wanted
        } else {
            wanted.min(window / 2)
        };
        let reasoning_reply = wanted.max(reply);
        let reasoning_allowance = reasoning_reply - reply;
        let reasoning_budget_set = reasoning_budget.is_some();
        let guide_bytes = guide_bytes(window);
        let offload_chars = offload_chars_for(window);
        let deliverable_offload_chars = offload_chars.saturating_mul(DELIVERABLE_OFFLOAD_FACTOR);
        let recall_entries = recall_entries_for(window);
        if window == 0 {
            return Self {
                window,
                reply,
                reasoning_reply,
                reasoning_allowance,
                reasoning_budget_set,
                soft_input: usize::MAX,
                proactive: usize::MAX,
                compact_trigger: usize::MAX,
                usable_input: usize::MAX,
                hard_input: usize::MAX,
                hard_window: usize::MAX,
                guide_bytes,
                offload_chars,
                deliverable_offload_chars,
                recall_entries,
            };
        }

        // Budgeting never holds back more than half the window, so even a
        // configured reply as large as the window leaves the prompt room.
        let held_back = reply.min(window / 2);
        let usable_input = window
            .saturating_sub(held_back)
            .min(input.unwrap_or(usize::MAX));
        // The shares are of the ceiling a prompt can reach: the window, or a
        // separate input limit below it. Under that limit the limit itself is
        // the ceiling, so shedding and compaction keep their headroom before
        // it as on a plain window, and do not all collapse onto it.
        let prompt_ceiling = window.min(input.unwrap_or(usize::MAX));
        let soft_input =
            ((prompt_ceiling as f64 * POST_HOOK_SOFT_INPUT_FRACTION) as usize).min(usable_input);
        let proactive = ((prompt_ceiling as f64 * PROACTIVE_FRACTION) as usize).min(usable_input);
        let hard_input = window
            .saturating_sub(reply.min(MIN_REPLY_TOKENS))
            .min(input.unwrap_or(usize::MAX))
            .max(usable_input);
        // Compaction fires before a turn would be refused "context full",
        // even on a small window or under a separate input limit.
        let compact_trigger =
            ((prompt_ceiling as f64 * COMPACT_TRIGGER_FRACTION) as usize).min(hard_input);
        let hard_window = window;

        debug_assert!(soft_input <= usable_input);
        debug_assert!(soft_input <= proactive);
        debug_assert!(proactive <= compact_trigger);
        debug_assert!(compact_trigger <= hard_window);
        debug_assert!(usable_input <= hard_input);
        debug_assert!(hard_input <= hard_window);

        Self {
            window,
            reply,
            reasoning_reply,
            reasoning_allowance,
            reasoning_budget_set,
            soft_input,
            proactive,
            compact_trigger,
            usable_input,
            hard_input,
            hard_window,
            guide_bytes,
            offload_chars,
            deliverable_offload_chars,
            recall_entries,
        }
    }

    /// The `max_tokens` for a request whose prompt counts `prompt` tokens:
    /// the whole reply while the prompt leaves room for it, then whatever
    /// the window has left, so a strict engine gets a smaller valid request
    /// instead of a rejection. The caller has checked `prompt` against
    /// `hard_input`, so the answer is never below the minimum reply (or the
    /// whole reply, if that is smaller). With `reasoning`, the reasoning reply.
    pub fn max_tokens_for(self, prompt: usize, reasoning: bool) -> u32 {
        let reply = if reasoning {
            self.reasoning_reply
        } else {
            self.reply
        };
        let room = if self.is_bounded() {
            self.window.saturating_sub(prompt)
        } else {
            usize::MAX
        };
        u32::try_from(reply.min(room)).unwrap_or(u32::MAX)
    }

    /// The most of a request's `max_tokens` thinking may be capped at: what it
    /// has beyond the room the answer keeps (the plain reply, or the least a
    /// request may ask for, whichever is smaller). Near the window's end
    /// `max_tokens` shrinks and the cap must too, or an engine that wants its
    /// cap under `max_tokens` rejects the request. `0` leaves none.
    pub fn thinking_room(self, max_tokens: u32) -> usize {
        (max_tokens as usize).saturating_sub(self.reply.min(MIN_REPLY_TOKENS))
    }

    /// The tokens of thinking after which the run stops a stream whose engine
    /// let it run on: three quarters of the plan's whole reply for the kind of
    /// request, [`Self::reasoning_reply`] when it asks the model to reason and
    /// [`Self::reply`] when it does not. It is a last line behind the repeat
    /// watch, taken from the plan and not from a request's own `max_tokens`,
    /// which shrinks late in a turn (the caller takes the lesser of the two).
    pub fn thinking_backstop(self, reasoning: bool) -> usize {
        let reply = if reasoning {
            self.reasoning_reply
        } else {
            self.reply
        };
        reply.saturating_mul(THINKING_BACKSTOP_SHARE) / THINKING_BACKSTOP_DIVISOR
    }

    pub fn is_bounded(self) -> bool {
        self.window != 0
    }

    /// Whether `tokens` is within `EXACT_COUNT_MARGIN` of `threshold`, on
    /// either side: close enough that the decision there (shed, compact,
    /// refuse) is worth an exact count. Never on an unbounded window.
    #[must_use]
    pub fn near(self, tokens: usize, threshold: usize) -> bool {
        if !self.is_bounded() || threshold == usize::MAX {
            return false;
        }
        let margin = (threshold as f64 * EXACT_COUNT_MARGIN) as usize;
        tokens.abs_diff(threshold) <= margin
    }
}

/// The guide's byte cap for a window (`WindowPlan::guide_bytes`).
fn guide_bytes(window: usize) -> usize {
    if window == 0 {
        return GUIDE_UNKNOWN_BYTES;
    }
    let scaled =
        (window.saturating_mul(estimate::PROSE_BYTES_PER_TOKEN) as f64 * GUIDE_FRACTION) as usize;
    scaled.max(GUIDE_FLOOR_BYTES)
}

/// How many spilled outputs recall lists for a window (`WindowPlan::recall_entries`):
/// one per `RECALL_TOKENS_PER_ENTRY` tokens, clamped. An unknown window gets
/// the cap: unknown is not a near-zero window.
fn recall_entries_for(window: usize) -> usize {
    if window == 0 {
        return RECALL_MAX_ENTRIES;
    }
    (window / RECALL_TOKENS_PER_ENTRY).clamp(RECALL_MIN_ENTRIES, RECALL_MAX_ENTRIES)
}

/// A single tool result's offload budget for a window
/// (`WindowPlan::offload_chars`): a small window offloads far sooner than a
/// big one, so one large result cannot swamp it. An unknown window gets the
/// cap: unknown is not a near-zero window.
fn offload_chars_for(window: usize) -> usize {
    if window == 0 {
        return OFFLOAD_THRESHOLD;
    }
    let share = window.saturating_mul(estimate::BYTES_PER_TOKEN) / OFFLOAD_WINDOW_SHARE;
    share.clamp(MIN_OFFLOAD_THRESHOLD, OFFLOAD_THRESHOLD)
}

pub fn effective_plan(model: &dyn Model) -> WindowPlan {
    WindowPlan::compute(&model.limits(), &model.engine_profile())
}

/// The reply a request holds back room for: a configured `max_tokens`, else
/// `REPLY_SHARE` of the window, never below `DEFAULT_REPLY_TOKENS` (or a
/// quarter of the window, if smaller) nor above `MAX_DEFAULT_REPLY_TOKENS`,
/// then clamped to any output cap the model has. An unknown window gets
/// `DEFAULT_REPLY_TOKENS`.
fn reply_tokens(window: usize, output_cap: Option<Limit>) -> usize {
    if let Some(output_limit) =
        output_cap.filter(|output_limit| output_limit.source == LimitSource::Configured)
    {
        return output_limit.tokens;
    }
    let default = if window == 0 {
        DEFAULT_REPLY_TOKENS
    } else {
        let share = (window as f64 * REPLY_SHARE) as usize;
        share
            .max(DEFAULT_REPLY_TOKENS.min(window / 4))
            .min(MAX_DEFAULT_REPLY_TOKENS)
    };
    output_cap
        .map_or(default, |output_limit| default.min(output_limit.tokens))
        .max(1)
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
    estimate_request_tokens(system_prompt, history, tools) > WindowPlan::new(window).proactive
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
        > WindowPlan::new(window).proactive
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
/// transcript. A body already as small as shedding makes it (a stub, a
/// superseded read, a failure cut to its code and summary) is left as it is:
/// a stub over it would say less, and a cut failure is smaller than one.
/// Returns the results newly shed ([`Shed`]) — empty once the older results are
/// all already stubs (the caller uses this to know whether retrying could help
/// or the overflow is irreducible, and to forget what it kept of those calls:
/// [`SHED_STUB`] invites a re-run). `kind_of` is asked once per result about to
/// be stubbed, and says which stub it gets.
pub fn shed_stale_tool_results(
    mut target: ToolResultShedTarget<'_>,
    keep_recent: usize,
    kind_of: &mut dyn FnMut(&Shed) -> ShedKind,
) -> Vec<Shed> {
    let history = target.messages();
    let positions: Vec<(usize, usize)> = history
        .iter()
        .enumerate()
        .flat_map(|(mi, message)| {
            message
                .parts
                .iter()
                .enumerate()
                .filter(|(_, part)| matches!(part, Part::ToolResult { .. }))
                .map(move |(pi, _)| (mi, pi))
        })
        .collect();

    if positions.len() <= keep_recent {
        return Vec::new();
    }
    let cutoff = positions.len() - keep_recent;
    let mut shed = Vec::new();
    for &(mi, pi) in &positions[..cutoff] {
        let run_id = history[mi].run_id.clone();
        if let Part::ToolResult {
            call_id, content, ..
        } = &mut history[mi].parts[pi]
        {
            if !is_shed_stub(content) {
                let result = Shed {
                    call_id: call_id.clone(),
                    run_id,
                    body: Arc::clone(content),
                };
                *content = shed_stub_for(content, kind_of(&result)).into();
                shed.push(result);
            }
        }
    }
    shed
}

#[cfg(test)]
mod tests;
