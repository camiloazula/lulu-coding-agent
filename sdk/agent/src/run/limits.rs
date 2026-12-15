//! The run loop's limits: how many times each guard and retry may act in one run.

/// Hard ceiling on agent run-loop iterations. A tool-error feedback loop
/// (model keeps calling a tool that keeps failing) would otherwise spin
/// forever, burning tokens and never returning. Generous enough for
/// real multi-step tasks; hitting it ends the turn with an error.
pub const DEFAULT_MAX_ITERATIONS: u32 = 100;

/// How many times an identical tool call (same name + same arguments) may
/// be dispatched before the loop refuses to re-run it. The first call runs;
/// the 2nd (== this limit) and every one after get an error result instead of
/// execution. An identical call yields an identical result, so even one
/// needless re-run is wasted minutes on a slow local model — refuse it on the
/// second attempt rather than letting it repeat.
pub const REPEATED_TOOL_CALL_LIMIT: u32 = 2;

/// How many `edit` or `write` calls of one path may fail in a row, with no
/// `read` of it between, before the next is refused until the model reads
/// the file again (`poison::EditStreaks`). Two: a third try from the same
/// stale lines fails the same way, and a read gives the lines back.
pub const FAILED_EDIT_LIMIT: u32 = 2;

/// How many consecutive iterations may consist solely of tool calls a guard
/// refused (the repeat guard; a gathering call after the stop) before the run
/// stops with
/// [`AgentError::RepeatLoop`](super::AgentError::RepeatLoop). The guard's error result is meant to change
/// the model's next move; a model decoding greedily gets the same context back
/// and emits the same call again, forever. Three refused turns in a row is
/// that loop, not a model thinking — stop there instead of at the iteration
/// cap, which on a slow local model is many minutes away.
pub const REFUSED_CALL_STREAK_LIMIT: u32 = 3;

/// How many times a *byte-identical* tool result body may be delivered to the
/// model before the loop stops re-injecting it and hands back a nudge instead.
/// This complements [`REPEATED_TOOL_CALL_LIMIT`], which keys on the call
/// *signature* (name + args): a weak model can vary its arguments so each call
/// has a fresh signature yet returns the exact same large body, which this
/// catches by keying on the body. The second identical body is proof of
/// re-gathering, so we shed the duplicate context and nudge it to use what it
/// has.
///
/// Scope note: this only fires on genuinely byte-identical bodies above
/// [`REDUNDANT_RESULT_MIN_BYTES`]. It deliberately does NOT try to collapse
/// "same information, different framing" (e.g. `repo_map(.)` vs
/// `repo_map(crates)`, whose bodies differ by their root and their counts
/// even when the symbol set matches) — forcing those equal would be wrong in a repo
/// where the narrower scope is a real subset. That softer "you already learned
/// this" signal is the job of the per-run `WorkLedger`, which surfaces both
/// calls so the model can notice, rather than the agent silently overriding a
/// distinct query.
pub const REDUNDANT_RESULT_LIMIT: u32 = 2;

/// Minimum raw result size (bytes) for the result-equality guard to apply. An
/// empty/near-empty result — most importantly a zero-hit `text_search` /
/// `ast_search` envelope, which encodes its scope but NOT its query — is
/// byte-identical across DISTINCT searches for different patterns over the same
/// scope. Treating that as redundant would replace a real, distinct "absence"
/// fact with an error (zero-trust: an empty result is never proof the model
/// "already has" a different query's answer). Such envelopes are small, so
/// gating on size lets two distinct zero-hit searches both pass through while
/// still catching the large duplicated bodies the guard targets. Small results
/// are also cheap to re-inject, so nothing is lost by never deduping them.
pub const REDUNDANT_RESULT_MIN_BYTES: usize = 512;

/// How many times a capability's [`before_finish`](capabilities_core::FinishHooks::before_finish)
/// may bounce the final answer back for another pass before the run loop accepts it
/// regardless. Bounds the retry so a misbehaving validator can't loop the turn forever
/// (same anti-runaway posture as the structured-output repair budget).
pub(super) const FINISH_RETRY_LIMIT: u32 = 3;

/// How many times a turn may recover a tool call that a weak model emitted as
/// TEXT (a `<tool_call>{…}</tool_call>` or fenced `json` block) instead of via
/// the tool-call API. Bounds it so a model that ONLY ever emits text calls can't
/// loop forever.
pub(super) const RECOVERED_CALL_LIMIT: u32 = 5;

/// How many times a terminal turn whose text LOOKS like a tool call but couldn't
/// be parsed/recovered into one is bounced back with a "malformed call, re-issue
/// it" message before the loop accepts the text as the answer. The format-
/// agnostic fallback behind [`recover_tool_call`](super::tools::tool_recovery::recover_tool_call): catches dialects we don't
/// parse and unknown/typo'd tool names without an endless loop.
pub(super) const MALFORMED_TOOL_RETRY_LIMIT: u32 = 2;

/// How many times a run may send back a reply that announced an action but
/// made no tool call (see [`tool_recovery::announces_action`](super::tools::tool_recovery::announces_action)), or that
/// stopped to call a tool and carried none. A stall is nudged again only when
/// [`STALL_PROGRESS_CALLS`] tool calls have run since the last nudge (the model
/// recovered and stalled anew); a stall with fewer in between ends the turn
/// incomplete, so a model that always stalls cannot loop it. Three in all, so
/// one that recovers and stalls forever cannot either.
pub(super) const STALL_NUDGE_LIMIT: u32 = 3;

/// How many tool calls must run after a stall nudge before the next stall
/// counts as a new one. Two, not one: the nudge's retry requires a call, so
/// the first call that runs after it is the nudge's own doing, and only a
/// second, which the model chose to make, is progress.
pub(super) const STALL_PROGRESS_CALLS: u32 = 2;

/// How many times a run may ask the model to continue a reply that stopped
/// at the length limit (`StopReason::MaxTokens`). Once: a reply cut off again
/// ends the turn [`RunEnd::Incomplete`](super::RunEnd::Incomplete).
pub(super) const MAX_TOKENS_CONTINUE_LIMIT: u32 = 1;

/// How many times a run may send a request again after its stream broke
/// during a tool call (`StreamErrorKind::Truncated`, or the server's `BrokenCall`
/// naming a tool the request offered). Once: a stream that
/// breaks again ends the turn [`RunEnd::Incomplete`](super::RunEnd::Incomplete).
pub(super) const TRUNCATED_RESEND_LIMIT: u32 = 1;

/// How many replies in a row the run may find cut while a call was being
/// written (the server's length limit, a dropped connection, a silent stream,
/// a looping call: [`cut_reply`](super::stream::cut_reply)) and go on from, telling the model each time.
/// A second ends the turn [`RunEnd::Incomplete`](super::RunEnd::Incomplete), with the results of the
/// calls that arrived whole kept.
pub(super) const CUT_REPLY_LIMIT: u32 = 2;

/// How many streams a turn may have stopped for their thinking and gone on
/// from by asking for less (a level down, or no thinking: `thinking_guard`)
/// before it ends [`RunEnd::Incomplete`](super::RunEnd::Incomplete). The third ends it: a model that
/// thinks past its limit at every level it is stepped down to is not helped by
/// a lower one. A stop that only tells the model is bounded by
/// [`CUT_REPLY_LIMIT`] instead, and none is counted while the final report is
/// asked for.
pub(super) const THINKING_STOP_LIMIT: u32 = 3;

/// How long an open stream may deliver no output before the run says so
/// ([`RunEvent::StreamQuiet`](super::RunEvent::StreamQuiet)).
pub const QUIET_NOTICE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// The name a draft notice carries when the run loop itself, not a
/// capability, set the streamed text aside ([`RunEvent::FinishRejected`](super::RunEvent::FinishRejected)).
pub const RUN_LOOP_NAME: &str = "lulu";

/// How many of the most-recent tool results the proactive context-budget
/// shedder keeps verbatim. Older results are stubbed once the request
/// estimate crosses the window, so a deep investigation stays bounded while
/// the model retains its latest grounding. See [`capabilities_core::budget`].
pub(super) const PROACTIVE_KEEP_RECENT: usize = 3;

/// How many gathering (read/search-type) calls may bring nothing new in a row
/// before a call that is known beforehand to bring nothing is refused (see
/// `gathering.rs`). A re-read of lines the turn has returned already is that
/// call, however its arguments are varied. It is not the volume of a turn that
/// is limited (a read-only review may read a hundred files, each once, and the
/// context window bounds that), only a run of calls that got nothing, which
/// is how a weak model loops. Eight: the session this rule came from never had
/// more than three in a row (three missing files), and a model that is only
/// finding its way out of a wrong guess gets that and then some, while the
/// exact repeat is stopped at the second by [`REPEATED_TOOL_CALL_LIMIT`]. The
/// number to tune with the bench; the notice and the stop are fractions of it.
pub(super) const NO_PROGRESS_LIMIT: u32 = 8;

/// The streak at which the model is told how many calls it has made with
/// nothing new and how many more like them will run: two thirds of
/// [`NO_PROGRESS_LIMIT`], once per streak. A model that heeds it meets the
/// limit knowingly; a shorter streak is the ordinary groping for a file and
/// is not remarked on.
pub(super) const NO_PROGRESS_NOTICE_AT: u32 = NO_PROGRESS_LIMIT * 2 / 3;

/// The streak at which requests stop offering the gathering tools and every
/// gathering call is refused until progress or a change: twice
/// [`NO_PROGRESS_LIMIT`]. The tools stay offered up to the limit and beyond
/// it, so the tool list and the prompt cache are kept; a miss or an empty
/// search cannot be known to be one before it runs, so a streak can pass the
/// limit regardless, and this is where it ends.
pub(super) const NO_PROGRESS_STOP: u32 = NO_PROGRESS_LIMIT * 2;

/// Maximum number of distinct prior actions the per-run work ledger keeps (see
/// [`WorkLedger`](super::tools::work_ledger::WorkLedger)). The ledger is injected into every request's transient tail
/// context to remind a weak model what it has already gathered, so it must
/// itself stay small. Oldest entries are dropped once the cap is hit; the most recent
/// actions are the ones most worth surfacing.
pub(super) const WORK_LEDGER_MAX_ENTRIES: usize = 12;

/// Maximum characters of any single ledger line (the per-tool `summary`
/// excerpt). Tool summaries are already short (e.g. "525 symbol(s) across 90
/// file(s)"), but an external tool could return a long one; clamp so a single
/// action can't bloat the injected reminder.
pub(super) const WORK_LEDGER_MAX_LINE: usize = 100;
