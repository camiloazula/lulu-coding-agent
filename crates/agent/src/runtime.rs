//! The agent run-loop: turn execution, tool dispatch, streaming, retry
//! on refusal/empty, approval gating, telemetry.
//!
//! Builds on [`model::Model`] for inference and emits the higher-level
//! [`AgentEvent`] stream that callers consume. See [`super::bundle`] for
//! how this gets wired with capabilities + sandbox + permissions.
//!
//! ## Structured output (`O != String`) — intentional foundation, not dead code
//!
//! [`Agent`] is generic over an output type `O`. Production builds only ever
//! instantiate `Agent<CapabilityContext, String>` (free text), so the
//! structured-output machinery — the synthetic `_return_output` finish tool
//! ([`AgentBuilder::return_output_tool`]), the `use_structured` branch in the
//! run loop, the terminal decode + [`model::coerce_loose_args`] coercion, and
//! the repair ladder ([`AgentBuilder::max_repair_attempts`]) — is exercised
//! today only by this module's unit tests. It is **kept deliberately** as the
//! runtime foundation for typed model output (the project's structured-I/O
//! direction): when a caller wants `Agent<_, MyType>`, the path is already in
//! place. Do not remove it as "unused" without that context.

use opentelemetry::trace::Status;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::{marker::PhantomData, sync::Arc};
use tokio::sync::mpsc;
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use capabilities_core::{
    history, Capability, CapabilityContext, OutputVerdict, RequestEdit, ToolGate, ToolIdentity,
};
use model::{
    CompletionRequest, Message, Model, Part, Role, StopReason, StreamEvent, Tool, ToolChoice,
    ToolDef, Usage,
};
use thiserror::Error;

/// Errors raised by the agent run-loop. Variants preserve the layer that failed
/// while their display strings remain the user-facing messages the UI already
/// rendered.
#[derive(Debug, Error)]
pub enum AgentError {
    #[error("model: {0}")]
    Model(#[from] model::ModelError),
    #[error("{0}")]
    Capability(String),
    #[error("{0}")]
    Budget(String),
    #[error("agent stopped: exceeded {max_iterations} iterations without completing")]
    IterationCap { max_iterations: u32 },
    #[error("{0}")]
    OutputParse(String),
    #[error("{0}")]
    TaskJoin(String),
}

/// High-level event the agent run-loop emits over its streaming channel.
/// `O` is the structured output type (typically `String` for free-form
/// responses).
#[derive(Debug)]
pub enum AgentEvent<O> {
    TextDelta(String),
    ThinkingDelta(String),
    ToolStart {
        name: String,
        args: serde_json::Value,
        call_id: String,
    },
    ToolEnd {
        call_id: String,
        result: String,
    },
    FinalOutput(O),
    /// Mid-stream usage update — forwarded from the provider so the UI
    /// can display live token counts in the "Working" indicator. Not
    /// every provider sends these per-chunk; if absent, the live count
    /// stays at 0 until `Done` arrives.
    UsageUpdate {
        input: u32,
        output: u32,
    },
    Done {
        usage: Usage,
    },
    Error(AgentError),
}

pub struct AgentBuilder<D, O> {
    model: Option<Arc<dyn Model>>,
    system_prompt: String,
    tools: Vec<Tool<D>>,
    capabilities: Vec<Arc<dyn Capability>>,
    max_iterations: u32,
    max_repair_attempts: u32,
    finish_tool_name: &'static str,
    _phantom: PhantomData<(D, O)>,
}

/// Hard ceiling on agent run-loop iterations. A tool-error feedback loop
/// (model keeps calling a tool that keeps failing) would otherwise spin
/// forever, burning tokens and never returning (C5). Generous enough for
/// real multi-step tasks; hitting it ends the turn with an error.
pub const DEFAULT_MAX_ITERATIONS: u32 = 100;

/// How many times an identical tool call (same name + same arguments) may
/// be dispatched before the loop refuses to re-run it. The first call runs;
/// the 2nd (== this limit) and every one after get an error result instead of
/// execution. An identical call yields an identical result, so even one
/// needless re-run is wasted minutes on a slow local model — refuse it on the
/// second attempt rather than letting it repeat.
pub const REPEATED_TOOL_CALL_LIMIT: u32 = 2;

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
/// `repo_map(crates)`, whose bodies differ by root and relative paths even
/// when the symbol set matches) — forcing those equal would be wrong in a repo
/// where the narrower scope is a real subset. That softer "you already learned
/// this" signal is the job of the per-run [`WorkLedger`], which surfaces both
/// calls so the model can notice, rather than the engine silently overriding a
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

/// How many times a capability's [`Capability::before_finish`] may bounce the
/// final answer back for another pass before the run loop accepts it regardless.
/// Bounds the retry so a misbehaving validator can't loop the turn forever
/// (same anti-runaway posture as the structured-output repair budget).
const FINISH_RETRY_LIMIT: u32 = 3;

/// How many times a turn may recover a tool call that a weak model emitted as
/// TEXT (a `<tool_call>{…}</tool_call>` or fenced `json` block) instead of via
/// the tool-call API. Bounds it so a model that ONLY ever emits text calls can't
/// loop forever.
const RECOVERED_CALL_LIMIT: u32 = 5;

/// How many times a terminal turn whose text LOOKS like a tool call but couldn't
/// be parsed/recovered into one is bounced back with a "malformed call, re-issue
/// it" message before the loop accepts the text as the answer. The format-
/// agnostic fallback behind [`recover_tool_call`]: catches dialects we don't
/// parse and unknown/typo'd tool names without an endless loop.
const MALFORMED_TOOL_RETRY_LIMIT: u32 = 2;

/// How many of the most-recent tool results the proactive context-budget
/// shedder keeps verbatim. Older results are stubbed once the request
/// estimate crosses the window, so a deep investigation stays bounded while
/// the model retains its latest grounding. See [`capabilities_core::budget`].
const PROACTIVE_KEEP_RECENT: usize = 3;

/// How many gathering (read/search-type) tool calls a single run may execute
/// before the loop injects a one-time CONVERGENCE NUDGE telling the agent to
/// synthesize what it has and return rather than gather more. Unlike
/// [`REPEATED_TOOL_CALL_LIMIT`], which keys on the exact (name, args)
/// signature and is trivially evaded by varying args, this counts gathering
/// VOLUME regardless of signature — so a model that re-reads the same files
/// under cosmetically different args still trips the bound. Tuned above a
/// focused investigation's needs but below the runaway-loop volume observed on
/// a slow local model.
const CONVERGENCE_NUDGE_THRESHOLD: u32 = 8;

/// Whether `name` is a gathering (read/search-type) tool for convergence
/// accounting.
fn is_gathering_tool(name: &str) -> bool {
    ToolIdentity::parse(name).is_some_and(ToolIdentity::is_gathering)
}

/// Maximum number of distinct prior actions the per-run work ledger keeps (see
/// [`WorkLedger`]). The ledger is injected into every request's transient tail
/// context to remind a weak model what it has already gathered, so it must
/// itself stay small. Oldest entries are dropped once the cap is hit; the most recent
/// actions are the ones most worth surfacing.
const WORK_LEDGER_MAX_ENTRIES: usize = 12;

/// Maximum characters of any single ledger line (the per-tool `summary`
/// excerpt). Tool summaries are already short (e.g. "525 symbol(s) across 90
/// file(s)"), but an external tool could return a long one; clamp so a single
/// action can't bloat the injected reminder.
const WORK_LEDGER_MAX_LINE: usize = 100;

impl<
        D: Clone + Send + Sync + 'static,
        O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
    > AgentBuilder<D, O>
{
    pub fn new() -> Self {
        Self {
            model: None,
            system_prompt: String::new(),
            tools: Vec::new(),
            capabilities: Vec::new(),
            max_iterations: DEFAULT_MAX_ITERATIONS,
            max_repair_attempts: 0,
            finish_tool_name: "_return_output",
            _phantom: PhantomData,
        }
    }

    pub fn model(mut self, m: impl Model) -> Self {
        self.model = Some(Arc::new(m));
        self
    }

    pub fn model_arc(mut self, m: Arc<dyn Model>) -> Self {
        self.model = Some(m);
        self
    }

    pub fn system_prompt(mut self, s: impl Into<String>) -> Self {
        self.system_prompt = s.into();
        self
    }

    pub fn tool(mut self, t: Tool<D>) -> Self {
        self.tools.push(t);
        self
    }

    /// Install the loaded capabilities so the run loop can fire their lifecycle
    /// hooks. Only meaningful for the production `Agent<CapabilityContext, _>`
    /// (hooks fire only when the run's deps downcast to `CapabilityContext`);
    /// test agents over other deps types leave this empty and stay hook-free.
    pub fn capabilities(mut self, caps: Vec<Arc<dyn Capability>>) -> Self {
        self.capabilities = caps;
        self
    }

    /// Override the run-loop iteration ceiling (default
    /// [`DEFAULT_MAX_ITERATIONS`]).
    pub fn max_iterations(mut self, n: u32) -> Self {
        self.max_iterations = n;
        self
    }

    /// How many times a structured-output run (`O != String`) may re-prompt
    /// a weak model that produced an *invalid* final output before giving up.
    /// Default `0` keeps the legacy behavior: the first `_return_output` parse
    /// failure — or the first terminal turn with no `_return_output` call —
    /// aborts the run. Each repair feeds the exact schema error back as a user
    /// message and lets the model try again; the transcript stays valid
    /// (every tool call gets a matching result) so the retry is replayable.
    pub fn max_repair_attempts(mut self, n: u32) -> Self {
        self.max_repair_attempts = n;
        self
    }

    pub fn build(self) -> Agent<D, O> {
        Agent {
            #[allow(
                clippy::expect_used,
                reason = "builder invariant: model is required before build()"
            )]
            model: self.model.expect("model is required"),
            system_prompt: self.system_prompt,
            tools: self.tools,
            capabilities: Arc::from(self.capabilities.into_boxed_slice()),
            max_iterations: self.max_iterations,
            max_repair_attempts: self.max_repair_attempts,
            finish_tool_name: self.finish_tool_name,
            _phantom: PhantomData,
        }
    }
}

impl<D, O> Default for AgentBuilder<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new()
    }
}

pub struct AgentResult<O> {
    pub output: O,
    pub messages: Vec<Message>,
    pub usage: Usage,
}

/// Run-loop history with an immutable caller-supplied prefix and a mutable
/// current-turn tail.
struct TurnHistory {
    prefix: Arc<[Message]>,
    tail: Vec<Message>,
}

impl TurnHistory {
    fn new(prefix: Vec<Message>) -> Self {
        Self {
            prefix: Arc::from(prefix),
            tail: Vec::new(),
        }
    }

    fn push(&mut self, message: Message) {
        self.tail.push(message);
    }

    fn last(&self) -> Option<&Message> {
        self.tail.last().or_else(|| self.prefix.last())
    }

    fn last_mut(&mut self) -> Option<&mut Message> {
        self.tail.last_mut()
    }

    fn len(&self) -> usize {
        self.prefix.len() + self.tail.len()
    }

    fn to_vec(&self) -> Vec<Message> {
        let mut out = Vec::with_capacity(self.len());
        out.extend_from_slice(&self.prefix);
        out.extend_from_slice(&self.tail);
        out
    }

    fn request_messages(&self, system_prompt: &str) -> Vec<Message> {
        request_messages(system_prompt, &self.prefix, &self.tail)
    }

    fn shed_tail_tool_results(&mut self, keep_recent: usize) -> bool {
        capabilities_core::budget::shed_stale_tool_results(
            capabilities_core::budget::ToolResultShedTarget::TurnTail(&mut self.tail),
            keep_recent,
        )
    }
}

// Telemetry lives in `providers::instrumented`: the
// `InstrumentedModel<M>` decorator wraps every `Model` at resolve
// time (see `providers::resolver::wrap`), so `self.model.stream()`
// here automatically produces a `gen_ai.call` child span — no
// hand-rolled span construction needed in the runtime.

pub type AgentStream<O> = (
    mpsc::Receiver<AgentEvent<O>>,
    tokio::task::JoinHandle<Result<Vec<Message>, AgentError>>,
);

pub type CapabilitySet = Arc<[Arc<dyn Capability>]>;

/// A [`JoinHandle`](tokio::task::JoinHandle) wrapper that aborts its task on
/// drop. A bare `JoinHandle` detaches on drop and keeps running, so a caller
/// that abandons [`Agent::run`] leaves the background `run_loop` task making
/// model calls (and billing) long after the caller gave up. Aborting a task
/// that already finished is a no-op, so the happy path needs no explicit
/// disarm: just await via [`AbortOnDrop::join`] and let the guard drop (H10).
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> AbortOnDrop<T> {
    fn new(handle: tokio::task::JoinHandle<T>) -> Self {
        Self(handle)
    }

    /// Await the guarded task to completion.
    async fn join(&mut self) -> Result<T, tokio::task::JoinError> {
        (&mut self.0).await
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs every capability's [`Capability::after_turn`] exactly once, on whatever
/// path the turn ends. Normal exits call [`AfterTurnGuard::run`] (awaited, so
/// teardown completes deterministically before the turn returns); if the run
/// loop's task is dropped mid-await (cancellation via [`AbortOnDrop`]), `Drop`
/// spawns the teardown detached — best-effort, hence the trait's
/// idempotent/abort-safe contract. Disarmed (empty) when the run's deps are not
/// [`CapabilityContext`], so test agents incur nothing.
///
/// CANCEL-PATH ORDERING CAVEAT: on cancellation the detached teardown is NOT
/// awaited by the engine before it dequeues the next turn, so `after_turn(N)`
/// may still be running when `before_turn(N+1)` starts. A capability that opens
/// per-turn resources must therefore tolerate that overlap (scope resources by
/// turn/session id, or don't share mutable state across the bracket) rather than
/// assume strict teardown-before-next-open. This is acceptable while no shipped
/// capability uses the bracket; a stateful sandbox/network cap that needs strict
/// ordering should drive an awaited teardown from the engine's cancel branch.
struct AfterTurnGuard {
    state: Option<(CapabilitySet, CapabilityContext)>,
}

impl AfterTurnGuard {
    fn new(caps: CapabilitySet, ctx: CapabilityContext) -> Self {
        let state = (!caps.is_empty()).then_some((caps, ctx));
        Self { state }
    }

    fn disarmed() -> Self {
        Self { state: None }
    }

    /// Fire `after_turn` for every capability and disarm, so a later `Drop`
    /// does nothing. A no-op if already run or disarmed. A panicking teardown is
    /// isolated (logged) so one bad capability can't unwind the run-loop task.
    async fn run(&mut self) {
        if let Some((caps, ctx)) = self.state.take() {
            for cap in caps.iter() {
                catch_hook(cap.after_turn(&ctx), cap.name(), "after_turn").await;
            }
        }
    }
}

impl Drop for AfterTurnGuard {
    fn drop(&mut self) {
        // Only reached on the cancellation path (normal paths call `run` first,
        // which disarms). `Drop` can't await, so spawn the teardown detached.
        if let Some((caps, ctx)) = self.state.take() {
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                history::HistoryKind::TurnCancelled,
            );
            event.summary = Some("turn cancelled before completion".to_string());
            spawn_history_append(event);
            // Each capability's teardown is panic-isolated so one bad cap can't
            // skip the others' cleanup; `catch_hook` also warn-logs the panic.
            tokio::spawn(async move {
                for cap in caps.iter() {
                    catch_hook(cap.after_turn(&ctx), cap.name(), "after_turn (cancel)").await;
                }
            });
        }
    }
}

/// Append a capability-contributed `before_request` system suffix to the working
/// copy's system message (always at index 0; see [`request_messages`]). The
/// durable history is never touched. A no-op if there is no leading system
/// message.
fn fold_system_suffix(messages: &mut [Message], suffix: &str) {
    let Some(first) = messages.first_mut() else {
        return;
    };
    if first.role != Role::System {
        return;
    }
    for part in &mut first.parts {
        if let Part::Text { content } = part {
            *content = format!("{content}\n\n{suffix}").into();
            return;
        }
    }
    first.parts.push(Part::Text {
        content: suffix.into(),
    });
}

fn append_transient_user_context(messages: &mut Vec<Message>, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if let Some(last) = messages.last_mut() {
        if last.role == Role::User {
            last.parts.push(Part::Text {
                content: format!("\n\n{text}").into(),
            });
            return;
        }
    }
    messages.push(Message::user(text));
}

fn post_hook_request_tokens(messages: &[Message], tools: &[ToolDef]) -> usize {
    model::estimate::history_tokens(messages) + model::estimate::tooldefs_tokens(tools)
}

#[derive(Debug, Default)]
struct RequestRepair {
    dropped_tool_calls: usize,
    dropped_tool_results: usize,
    dropped_empty_messages: usize,
}

impl RequestRepair {
    fn changed(&self) -> bool {
        self.dropped_tool_calls > 0
            || self.dropped_tool_results > 0
            || self.dropped_empty_messages > 0
    }
}

fn validate_and_repair_request_working_copy(
    messages: &mut Vec<Message>,
) -> Result<RequestRepair, String> {
    if messages.is_empty() {
        return Err("before_request hooks removed every request message".to_string());
    }

    let mut repair = RequestRepair::default();
    let mut pending_calls = std::collections::HashMap::<String, (usize, usize)>::new();
    let mut drop_positions = std::collections::HashSet::<(usize, usize)>::new();

    for (message_index, message) in messages.iter().enumerate() {
        for (part_index, part) in message.parts.iter().enumerate() {
            match part {
                Part::ToolCall { id, name, .. } => {
                    if message.role != Role::Assistant
                        || id.trim().is_empty()
                        || name.trim().is_empty()
                    {
                        drop_positions.insert((message_index, part_index));
                        repair.dropped_tool_calls += 1;
                        continue;
                    }
                    if pending_calls
                        .insert(id.clone(), (message_index, part_index))
                        .is_some()
                    {
                        return Err(format!("duplicate ToolCall id `{id}`"));
                    }
                }
                Part::ToolResult { call_id, .. } => {
                    if message.role != Role::User || call_id.trim().is_empty() {
                        drop_positions.insert((message_index, part_index));
                        repair.dropped_tool_results += 1;
                        continue;
                    }
                    if pending_calls.remove(call_id).is_none() {
                        drop_positions.insert((message_index, part_index));
                        repair.dropped_tool_results += 1;
                    }
                }
                Part::Thinking { .. } if message.role != Role::Assistant => {
                    return Err("Thinking part appeared outside an assistant message".to_string());
                }
                _ => {}
            }
        }
    }

    for position in pending_calls.into_values() {
        if drop_positions.insert(position) {
            repair.dropped_tool_calls += 1;
        }
    }

    if !drop_positions.is_empty() {
        for (message_index, message) in messages.iter_mut().enumerate() {
            let mut part_index = 0;
            message.parts.retain(|_| {
                let keep = !drop_positions.contains(&(message_index, part_index));
                part_index += 1;
                keep
            });
        }
    }

    let before_len = messages.len();
    messages.retain(|message| !message.parts.is_empty());
    repair.dropped_empty_messages = before_len.saturating_sub(messages.len());

    if messages.is_empty() {
        return Err("before_request hooks left no serializable request messages".to_string());
    }

    Ok(repair)
}

/// Assemble the assistant message for one completed model turn from the
/// accumulated stream state. Thinking blocks come first (Anthropic requires
/// them ahead of text / `tool_use`), each preserving its own signature; then
/// any text; then the tool calls in arrival order. A tool call whose
/// argument fragments don't parse as JSON falls back to an empty object
/// here — the per-tool dispatch path surfaces the real parse error to the
/// model.
fn build_assistant_message(
    think_blocks: Vec<(String, String)>,
    text_buf: String,
    tc_order: &[String],
    tc_starts: &std::collections::HashMap<String, String>,
    tc_args: &std::collections::HashMap<String, String>,
) -> Message {
    let mut asst_parts: Vec<Part> = Vec::new();
    for (content, signature) in think_blocks {
        if content.is_empty() {
            continue;
        }
        asst_parts.push(Part::Thinking {
            content: content.into(),
            signature,
        });
    }
    if !text_buf.is_empty() {
        asst_parts.push(Part::Text {
            content: text_buf.into(),
        });
    }
    for id in tc_order {
        let name = tc_starts[id].clone();
        let args_str = &tc_args[id];
        let args = serde_json::from_str(args_str)
            .unwrap_or(serde_json::Value::Object(serde_json::Map::new()));
        asst_parts.push(Part::ToolCall {
            id: id.clone(),
            name,
            args,
        });
    }
    Message {
        role: Role::Assistant,
        parts: asst_parts,
    }
}

/// Backfill a placeholder into the last message when its parts are empty. An
/// empty-parts assistant message immediately followed by a user message breaks
/// role alternation on some providers (400); a single `(no output)` text part
/// keeps the transcript replayable. A no-op when the message already carries
/// content, so the normal terminal turn (which has answer text) is untouched.
/// Shared by every terminal-retry path (structured-no-call repair, empty-turn
/// nudge, `before_finish` veto).
fn backfill_placeholder(history: &mut TurnHistory) {
    if let Some(last) = history.last_mut() {
        if last.parts.is_empty() {
            last.parts.push(Part::Text {
                content: "(no output)".into(),
            });
        }
    }
}

/// Build the user message that pairs EVERY just-pushed `_return_output`-turn
/// `ToolCall` with a `ToolResult` before a structured-repair `continue`: the
/// finish call carries `ret_reason`, sibling real-tool calls are
/// short-circuited as superseded. Without this pairing the assistant turn
/// carries orphaned `tool_use` parts and the next request 400s. Shared by both
/// `_return_output` repair branches (the `before_finish` veto and the
/// invalid-output retry).
fn pair_superseded(
    tc_order: &[String],
    ret_id: &str,
    ret_reason: &str,
    finish_tool: &str,
) -> Message {
    let parts: Vec<Part> = tc_order
        .iter()
        .map(|id| {
            let content = if id == ret_id {
                ret_reason.to_string()
            } else {
                format!("skipped: superseded by {finish_tool}")
            };
            Part::ToolResult {
                call_id: id.clone(),
                content: content.into(),
            }
        })
        .collect();
    Message {
        role: Role::User,
        parts,
    }
}

/// Recover a tool call a weak model emitted as TEXT instead of via the tool-call
/// API. Recognizes the `<function=NAME><parameter=KEY>VALUE</parameter></function>`
/// XML dialect (Nemotron and others), a `<tool_call>…</tool_call>` block, a
/// fenced code block, or the first balanced `{…}` object. Returns `(name,
/// args_json)` ONLY when the parsed name is a KNOWN tool — a strong signal it's a
/// real call, not prose — so it won't hijack a legitimate answer. `args_json` is
/// a JSON string the normal dispatch path parses (`"{}"` if none).
fn recover_tool_call(
    text: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    if let Some(hit) = parse_function_xml(text, valid) {
        return Some(hit);
    }
    tool_call_candidates(text)
        .into_iter()
        .find_map(|cand| parse_tool_call_json(cand, valid))
}

/// Curated aliases for tool names weak models hallucinate from training priors,
/// mapped to lulu's real tools. Only well-known, unambiguous names — the caller
/// applies a mapping only when the target tool actually exists.
fn tool_alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "str_replace_editor"
        | "str_replace"
        | "str_replace_based_edit_tool"
        | "text_editor"
        | "edit_file"
        | "apply_patch" => "edit",
        "write_file" | "create_file" | "new_file" => "write",
        "read_file" | "view" | "view_file" | "open_file" | "cat" => "read",
        "list_files" | "list_dir" | "list_directory" => "read",
        "grep" | "ripgrep" | "search_text" | "find_in_files" | "search_files" => "text_search",
        "shell" | "run_command" | "execute_bash" | "run_shell" | "terminal" => "bash",
        _ => return None,
    })
}

/// Parse the `<function=NAME> <parameter=KEY> VALUE </parameter> … </function>`
/// XML tool-call dialect some local models emit as text. Parameter values are
/// typed best-effort (bool/number/else string) so the call decodes against the
/// tool's typed args. `None` unless NAME is a known tool.
fn parse_function_xml(
    text: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    let lower = text.to_ascii_lowercase();
    let open = lower.find("<function=")?;
    let name_start = open + "<function=".len();
    let name_end = text[name_start..].find('>')? + name_start;
    let raw_name = text[name_start..name_end].trim().trim_matches('"');
    let name = canon_recovered_name(raw_name, valid)?;
    let mut obj = serde_json::Map::new();
    let mut cursor = name_end;
    while let Some(rel) = lower[cursor..].find("<parameter=") {
        let p_open = cursor + rel + "<parameter=".len();
        let Some(gt_rel) = text[p_open..].find('>') else {
            break;
        };
        let key_end = p_open + gt_rel;
        let key = text[p_open..key_end].trim().trim_matches('"');
        let val_start = key_end + 1;
        let Some(close_rel) = lower[val_start..].find("</parameter>") else {
            break;
        };
        let val_end = val_start + close_rel;
        let value = text[val_start..val_end].trim();
        if !key.is_empty() {
            obj.insert(key.to_string(), infer_json_value(value));
        }
        cursor = val_end + "</parameter>".len();
    }
    serde_json::to_string(&obj).ok().map(|args| (name, args))
}

/// Resolve a recovered tool name to a real one: the name itself if valid, else a
/// curated alias (e.g. `str_replace_editor` → `edit`) if THAT is valid. `None`
/// when neither is a real tool — so recovery won't synthesize a call to a tool
/// that doesn't exist.
fn canon_recovered_name(name: &str, valid: &std::collections::HashSet<String>) -> Option<String> {
    if valid.contains(name) {
        return Some(name.to_string());
    }
    let canon = tool_alias(name)?;
    valid.contains(canon).then(|| canon.to_string())
}

/// Whether a terminal answer LOOKS like an attempted tool call (used only after
/// [`recover_tool_call`] failed to extract a real one): the tool-call markup tags
/// (strong signal), or a message that is essentially a bare JSON tool-call object.
fn looks_like_tool_call(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("<function")
        || lower.contains("<tool_call")
        || lower.contains("<parameter")
        || lower.contains("<invoke")
    {
        return true;
    }
    let trimmed = text.trim();
    trimmed.starts_with('{')
        && (trimmed.contains("\"name\"") || trimmed.contains("\"tool\""))
        && (trimmed.contains("\"arguments\"")
            || trimmed.contains("\"parameters\"")
            || trimmed.contains("\"args\""))
}

/// Best-effort typing of a stringy parameter value so a text-emitted call decodes
/// against typed tool args: bool, integer, float, or (stripping surrounding
/// quotes) the string.
fn infer_json_value(s: &str) -> serde_json::Value {
    let t = s.trim();
    match t.to_ascii_lowercase().as_str() {
        "true" => return serde_json::Value::Bool(true),
        "false" => return serde_json::Value::Bool(false),
        _ => {}
    }
    if let Ok(i) = t.parse::<i64>() {
        return serde_json::Value::from(i);
    }
    if let Ok(f) = t.parse::<f64>() {
        if let Some(n) = serde_json::Number::from_f64(f) {
            return serde_json::Value::Number(n);
        }
    }
    let unquoted = t
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(t);
    serde_json::Value::String(unquoted.to_string())
}

/// Candidate JSON substrings that might hold a text-emitted tool call, in
/// priority order: an explicit `<tool_call>` block, a fenced code block, then the
/// first balanced object.
fn tool_call_candidates(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    if let Some(inner) = between_ci(text, "<tool_call", "</tool_call>") {
        out.push(inner);
    }
    if let Some(inner) = fenced_block(text) {
        out.push(inner);
    }
    if let Some(obj) = balanced_object(text) {
        out.push(obj);
    }
    out
}

/// Parse one candidate into `(name, args_json)` if it names a known tool. Handles
/// the common shapes: `{name, arguments}`, `{tool, parameters}`, and the
/// OpenAI-style `{function: {name, arguments}}` (where `arguments` is a string).
fn parse_tool_call_json(
    candidate: &str,
    valid: &std::collections::HashSet<String>,
) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(candidate.trim())
        .ok()
        .or_else(|| balanced_object(candidate).and_then(|o| serde_json::from_str(o).ok()))?;
    let raw_name = v
        .get("name")
        .and_then(serde_json::Value::as_str)
        .or_else(|| v.get("tool").and_then(serde_json::Value::as_str))
        .or_else(|| {
            v.get("function")
                .and_then(|f| f.get("name"))
                .and_then(serde_json::Value::as_str)
        })?;
    let name = canon_recovered_name(raw_name, valid)?;
    let args_val = v
        .get("arguments")
        .or_else(|| v.get("parameters"))
        .or_else(|| v.get("args"))
        .or_else(|| v.get("input"))
        .or_else(|| v.get("function").and_then(|f| f.get("arguments")));
    let args = match args_val {
        // `arguments` is often already a JSON STRING (OpenAI tool-call shape).
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => "{}".to_string(),
    };
    Some((name, args))
}

/// The text between an opening `<tag…>` and its `</tag>` (ASCII case-insensitive),
/// trimmed. `open` is the tag prefix (e.g. `"<tool_call"`); the opener's own `>`
/// is skipped so attributes are tolerated.
fn between_ci<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let open_at = lower.find(&open.to_ascii_lowercase())?;
    let gt = text[open_at..].find('>')? + open_at;
    let start = gt + 1;
    let close_at = lower[start..].find(&close.to_ascii_lowercase())? + start;
    Some(text[start..close_at].trim())
}

/// The body of the first triple-backtick fenced block, with an optional
/// language-tag line skipped. Trimmed.
fn fenced_block(text: &str) -> Option<&str> {
    let open = text.find("```")?;
    let after = open + 3;
    let body_start = text[after..].find('\n').map_or(after, |nl| after + nl + 1);
    let close = text[body_start..].find("```")? + body_start;
    Some(text[body_start..close].trim())
}

/// The first balanced `{…}` object substring (string-aware brace matching), or
/// `None` if there isn't a complete one.
fn balanced_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (i, &c) in bytes.iter().enumerate().skip(start) {
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// The accumulated state of one consumed model-completion stream, returned by
/// [`Agent::consume_stream`] so the run loop can assemble the assistant message
/// and decide how the turn ends. Holds the stream's text/thinking/tool-call
/// buffers plus the usage and stop bookkeeping the loop folds into the turn
/// total.
struct StreamOutcome {
    /// Result of consuming the stream. `Err` propagates a model/stream error
    /// (after the loop's reactive-overflow retry check).
    result: Result<(), AgentError>,
    /// Accumulated free-text deltas (the assistant's prose answer).
    text_buf: String,
    /// Completed `(content, signature)` thinking blocks, in order.
    think_blocks: Vec<(String, String)>,
    /// Tool-call accumulators: id→name, id→args, and insertion order.
    tc_starts: std::collections::HashMap<String, String>,
    tc_args: std::collections::HashMap<String, String>,
    tc_order: Vec<String>,
    /// Whether a terminal `Done` frame arrived; if not, the loop folds
    /// `last_stream_usage` into the turn total instead (M2).
    saw_done: bool,
    /// The last cumulative `UsageUpdate` seen (input, output), used as the
    /// usage fallback when no `Done` frame closes the stream.
    last_stream_usage: Option<(u32, u32)>,
    /// Why this generation stopped, threaded to `before_finish`.
    last_stop: Option<StopReason>,
    /// This iteration's token usage, to be added to the run total by the
    /// caller. Folded from `Done` (or the `UsageUpdate` fallback).
    usage_delta: Usage,
}

/// What [`Agent::handle_terminal_text`] decided for a turn that ended with no
/// tool calls. The loop dispatches on this small enum: `Continue` re-enters the
/// loop (a repair/nudge/veto already pushed its messages), `Finish` breaks out
/// after a final answer, and `Abort` breaks out after surfacing an error.
enum TerminalAction {
    /// Re-enter the loop: a repair message / nudge / veto was pushed.
    Continue,
    /// End the turn successfully: `FinalOutput` + `Done` were already sent.
    Finish,
    /// End the turn with an error event already sent.
    Abort(AgentError),
}

/// What [`Agent::handle_return_output`] decided for an assistant turn that
/// called the terminal `_return_output` tool. The loop dispatches on it:
/// `Continue` re-enters the loop (a repair/veto pairing was pushed), `Finish`
/// ends the run successfully (the `FinalOutput`/`Done` events were already
/// sent), `Abort` ends it with an `OutputParse` error (the `Error` event was
/// already sent). Both terminal arms still need the loop to run the `after_turn`
/// teardown guard before returning.
enum ReturnAction {
    /// Re-enter the loop: a repair/veto message pair was pushed.
    Continue,
    /// Success terminal: `FinalOutput` + `Done` already sent; return `Ok`.
    Finish,
    /// Error terminal: `Error` already sent; return `Err` with this error.
    Abort(AgentError),
}

pub struct Agent<D, O> {
    model: Arc<dyn Model>,
    system_prompt: String,
    tools: Vec<Tool<D>>,
    /// The loaded capabilities, kept so the run loop can fire their lifecycle
    /// hooks. Empty for non-production agents (tests). Hooks only fire when the
    /// run's `deps: D` downcasts to [`CapabilityContext`].
    capabilities: CapabilitySet,
    max_iterations: u32,
    /// Structured-output repair budget. `0` (the default) preserves the
    /// legacy abort-on-first-invalid-output behavior; `> 0` lets a weak model
    /// retry after an invalid `_return_output` (or a missing `_return_output`
    /// call). See [`AgentBuilder::max_repair_attempts`].
    max_repair_attempts: u32,
    /// Name of the synthetic structured-output finish tool (always
    /// `_return_output`). Only meaningful for a structured (`O != String`) run.
    finish_tool_name: &'static str,
    _phantom: PhantomData<(D, O)>,
}

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    pub fn builder() -> AgentBuilder<D, O> {
        AgentBuilder::new()
    }

    pub fn model(&self) -> &Arc<dyn Model> {
        &self.model
    }

    pub fn system_prompt(&self) -> &str {
        &self.system_prompt
    }

    pub fn capabilities(&self) -> &[Arc<dyn Capability>] {
        &self.capabilities
    }

    pub fn capability_set(&self) -> CapabilitySet {
        self.capabilities.clone()
    }

    fn return_output_tool(&self) -> ToolDef {
        let schema = schemars::schema_for!(O);
        let params = serde_json::to_value(schema).unwrap_or(serde_json::json!({"type":"object"}));
        ToolDef::new(
            self.finish_tool_name,
            "Return your final structured output. Call this tool to finish the task.",
            params,
        )
    }

    pub(crate) fn all_tool_defs(&self, include_return: bool) -> Vec<ToolDef> {
        let mut defs: Vec<ToolDef> = self.tools.iter().map(|t| t.def.clone()).collect();
        if include_return {
            defs.push(self.return_output_tool());
        }
        defs
    }

    /// The tool schemas shipped with every request (the registered tools),
    /// excluding the synthetic `_return_output` tool that only exists for
    /// structured-output runs. Used by the `/context` report to account for the
    /// per-request tool-schema overhead.
    pub fn tool_defs(&self) -> Vec<ToolDef> {
        self.all_tool_defs(false)
    }

    /// Build a per-fire [`CapabilityContext`] for a lifecycle hook from the
    /// run's deps, refreshing the live `step` + `usage`. Returns `None` only
    /// when the deps are not `CapabilityContext` (test agents over other deps
    /// types), so lifecycle hooks fire only for the production agent and every
    /// writable tool without a capability context falls to the fail-safe deny
    /// branch.
    ///
    /// Deliberately does NOT early-return `None` when `self.capabilities` is
    /// empty: that used to short-circuit `before_tool`'s gate loop straight to
    /// the no-gate branch (`gate_ran == false`), which means an empty
    /// capability list in production — not just a non-`CapabilityContext` test
    /// agent — would silently allow every writable tool with no sandbox, no
    /// approval prompt. Permission must be fail-safe, never fail-open
    /// (CLAUDE.md): an empty `self.capabilities` now still produces a real
    /// `CapabilityContext`, so `before_tool`'s all-abstained branch (deny
    /// writable tools) is reached instead. `AfterTurnGuard::new` and the
    /// `before_tool`/`after_tool` hook loops already no-op correctly on an
    /// empty capability list, so this changes no other behavior.
    fn hook_ctx(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        run_id: &str,
    ) -> Option<CapabilityContext> {
        self.hook_ctx_with_window(
            deps,
            step,
            usage,
            run_id,
            capabilities_core::budget::effective_window(self.model.as_ref()),
        )
    }

    fn hook_ctx_with_window(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        run_id: &str,
        context_window: usize,
    ) -> Option<CapabilityContext> {
        let any: &dyn std::any::Any = deps;
        let mut ctx = any.downcast_ref::<CapabilityContext>()?.clone();
        ctx.run_id = Arc::from(run_id);
        ctx.step = step;
        ctx.usage = usage.clone();
        ctx.model_name = Arc::from(self.model.name().to_string());
        ctx.context_window = context_window;
        Some(ctx)
    }

    /// Stable conversation identity carried by production capability deps.
    /// Generic test agents use the empty scope.
    fn session_id<'a>(&self, deps: &'a D) -> &'a str {
        let any: &dyn std::any::Any = deps;
        any.downcast_ref::<CapabilityContext>()
            .map_or("", |ctx| ctx.session_id.as_ref())
    }

    /// Fire `before_finish` over every capability for a terminal answer and
    /// return the first [`OutputVerdict::Retry`] feedback (or `None` to accept).
    /// Threads the generation's `stop` reason onto the context so a
    /// grounding/abstention validator can tell a `MaxTokens`-truncated answer
    /// from a natural stop before trusting it. Shared by BOTH terminal paths —
    /// the free-text path and the structured `_return_output` ladder — so a
    /// capability's finish-time verdict can't silently vanish depending on
    /// whether the run emits free text or a typed output. A panicking validator
    /// falls back to Accept (the turn completes).
    async fn run_before_finish(
        &self,
        deps: &D,
        step: u32,
        usage: &Usage,
        stop: Option<StopReason>,
        output: &str,
        run_id: &str,
    ) -> Option<String> {
        let mut ctx = self.hook_ctx(deps, step, usage, run_id)?;
        ctx.stop_reason = stop;
        for cap in self.capabilities.iter() {
            let verdict = catch_hook(cap.before_finish(&ctx, output), cap.name(), "before_finish")
                .await
                .unwrap_or(OutputVerdict::Accept);
            if let OutputVerdict::Retry(msg) = verdict {
                return Some(msg);
            }
        }
        None
    }

    /// Find and run a tool by name. Returns `Ok(result_string)` or `Err(error_string)`.
    ///
    /// The handler runs inside `catch_unwind`: a panic in one tool would
    /// otherwise unwind out of the spawned run-loop task, drop the event
    /// `tx`, and the engine would read the closed channel as a *clean* end
    /// of turn — no error surfaced (C6). Catching it turns the panic into
    /// an ordinary tool-error result the model (and UI) can see.
    /// Map a (possibly hallucinated) tool name to a real one. An exact match is
    /// returned unchanged; otherwise a curated alias (e.g. `str_replace_editor`
    /// → `edit`) is used ONLY if that target tool actually exists. Unknown names
    /// pass through so the unknown-tool error still fires.
    fn resolve_tool_name<'a>(&self, name: &'a str) -> &'a str {
        if self.tools.iter().any(|t| t.def.name == name) {
            return name;
        }
        match tool_alias(name) {
            Some(canon) if self.tools.iter().any(|t| t.def.name == canon) => canon,
            _ => name,
        }
    }

    async fn call_tool(
        &self,
        deps: &D,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<String, String> {
        use futures::FutureExt;
        // Resolve a hallucinated tool name to a real one (a weak model often
        // emits a name from its training priors — `str_replace_editor` instead of
        // `edit`, `grep` instead of `text_search`). Only remaps to a tool that
        // actually exists; exact matches are untouched.
        let name = self.resolve_tool_name(name);
        for tool in &self.tools {
            if tool.def.name == name {
                let fut = (tool.handler)(deps.clone(), args.clone());
                return match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
                    Ok(result) => result,
                    Err(payload) => Err(format!(
                        "tool '{name}' panicked: {}",
                        panic_message(&*payload)
                    )),
                };
            }
        }
        // List the real tool names so a weak model that hallucinated a tool can
        // correct itself instead of getting a bare, unactionable error.
        let available = self
            .tools
            .iter()
            .map(|t| t.def.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Err(format!(
            "unknown tool: {name}. Available tools: {available}. \
             Call one of these exactly, or stop and answer if you already have enough."
        ))
    }

    /// Full streaming run. Returns a channel receiver + background task handle.
    pub fn run_stream(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: Vec<Message>,
    ) -> AgentStream<O> {
        self.run_stream_with_images(deps, user_prompt, Vec::new(), history)
    }

    /// Like [`Self::run_stream`], but the user message also carries `images`
    /// (already-encoded [`Part::Image`] values) so a vision-capable provider
    /// receives the pixels. The text-only `run_stream` delegates here with no
    /// images.
    pub fn run_stream_with_images(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        images: Vec<Part>,
        history: Vec<Message>,
    ) -> AgentStream<O> {
        let (tx, rx) = mpsc::channel::<AgentEvent<O>>(256);
        let agent = self.clone();
        let user_prompt = user_prompt.to_string();

        // Propagate the caller's span (typically engine's `session.turn`)
        // into the spawned task so trace context survives `tokio::spawn`.
        // Without this, run_loop and every model/tool span underneath would
        // be orphaned roots in the trace tree.
        let parent_span = tracing::Span::current();
        let handle = tokio::spawn(
            async move {
                agent
                    .run_loop(deps, &user_prompt, images, history, tx)
                    .await
            }
            .instrument(parent_span),
        );

        (rx, handle)
    }

    /// Non-streaming run.
    pub async fn run(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: &[Message],
    ) -> Result<AgentResult<O>, AgentError> {
        self.run_with_events(deps, user_prompt, history, None).await
    }

    /// Like [`Self::run`], but when `events` is supplied every intermediate
    /// [`AgentEvent`] is forwarded to it as it happens, so a caller can
    /// render the run live while still receiving the assembled final
    /// result. A closed sink is not fatal — the run keeps draining so it
    /// completes and reports its usage.
    pub async fn run_with_events(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        history: &[Message],
        events: Option<mpsc::Sender<AgentEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        self.run_with_events_images(deps, user_prompt, Vec::new(), history, events)
            .await
    }

    /// Like [`Self::run_with_events`], but the user message also carries
    /// `images` (already-encoded [`Part::Image`]) for vision-capable providers.
    /// The text-only `run_with_events` delegates here with no images.
    pub async fn run_with_events_images(
        self: &Arc<Self>,
        deps: D,
        user_prompt: &str,
        images: Vec<Part>,
        history: &[Message],
        events: Option<mpsc::Sender<AgentEvent<O>>>,
    ) -> Result<AgentResult<O>, AgentError> {
        let (mut rx, handle) =
            self.run_stream_with_images(deps, user_prompt, images, history.to_vec());
        // Tie the spawned `run_loop` task's lifetime to this future. A bare
        // `JoinHandle` does NOT abort on drop, so abandoning this future —
        // for example by dropping a timed-out caller future — would leave the
        // task running and billing model calls. The guard aborts it on drop
        // (H10).
        let mut guard = AbortOnDrop::new(handle);
        let mut output: Option<O> = None;
        let mut usage = Usage::default();
        let mut error: Option<AgentError> = None;

        while let Some(event) = rx.recv().await {
            match event {
                AgentEvent::FinalOutput(o) => {
                    output = Some(o.clone());
                    if let Some(sink) = &events {
                        sink.send(AgentEvent::FinalOutput(o)).await.ok();
                    }
                }
                AgentEvent::Done { usage: u, .. } => {
                    usage = u.clone();
                    if let Some(sink) = &events {
                        sink.send(AgentEvent::Done { usage: u }).await.ok();
                    }
                }
                AgentEvent::Error(e) => {
                    error.get_or_insert(e);
                    continue;
                }
                other => {
                    if let Some(sink) = &events {
                        sink.send(other).await.ok();
                    }
                }
            }
        }

        let joined = guard
            .join()
            .await
            .map_err(|e| AgentError::TaskJoin(e.to_string()))?;
        if let Some(e) = error {
            return Err(e);
        }
        let messages = joined?;
        let output = output
            .ok_or_else(|| AgentError::OutputParse("output parse: no output produced".into()))?;

        Ok(AgentResult {
            output,
            messages,
            usage,
        })
    }

    /// Dispatch one tool call end-to-end and return the body that enters
    /// history paired with the hash of the RAW (pre-offload,
    /// whitespace-normalized) result used by the result-equality guard.
    ///
    /// Steps, in order: phased capability gates (pure gates first and may
    /// rewrite `args`; then interactive approval; then egress checks only after
    /// read-only or approved writable calls; any Deny wins, else any Allow
    /// authorizes, else a read-only tool runs and a writable one is denied —
    /// fail-safe), panic-isolated execution, `after_tool` transforms, UI emit
    /// (`ToolStart` fires first so its scrollback line is up during any
    /// interactive approval), and oversized-result offload. Telemetry is
    /// recorded on whatever `tool.call` span the caller instruments this
    /// call with (see the `tool_span` at the call site).
    #[allow(
        clippy::too_many_arguments,
        reason = "per-call run-loop state threaded explicitly; run_loop is the sole caller"
    )]
    async fn dispatch_tool_call(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        id: &str,
        name: &str,
        args: &mut serde_json::Value,
        tx: &mpsc::Sender<AgentEvent<O>>,
        run_id: &str,
    ) -> (String, u64) {
        // Show the tool call immediately, so its scrollback line is
        // present while any interactive approval prompt is up.
        let _ = tx
            .send(AgentEvent::ToolStart {
                name: name.to_string(),
                args: args.clone(),
                call_id: id.to_string(),
            })
            .await;

        // Capability gate: every capability adjudicates the call in explicit
        // phases. Pure gates run before any prompt/network side effect and may
        // rewrite `args`; interactive gates run only after pure gates pass;
        // egress gates run only once the call is otherwise allowed (read-only
        // or approved writable). Verdicts combine as: any Deny wins (first);
        // else any explicit Allow authorizes; else (all abstain) read-only
        // tools run and writable tools are denied for lack of an authorizing
        // gate — fail-safe, never fail-open. The owning permission capability
        // (a mandatory `Slot("approval")`) is the authority; the all-abstain
        // branch only bites if it is somehow absent.
        let read_only = self
            .tools
            .iter()
            .find(|t| t.def.name.as_str() == name)
            .is_some_and(|t| t.read_only);
        let mut gate_ran = false;
        let mut verdict: Option<bool> = None; // Some(true)=allow, Some(false)=deny
        let mut deny_reason = String::new();
        if let Some(ctx) = self.hook_ctx(deps, iteration_n, total_usage, run_id) {
            gate_ran = true;
            for cap in self.capabilities.iter() {
                let gate = catch_hook(
                    cap.before_tool(&ctx, name, read_only, args),
                    cap.name(),
                    "before_tool",
                )
                .await
                .unwrap_or(ToolGate::Proceed);
                match gate {
                    ToolGate::Deny(reason) => {
                        verdict = Some(false);
                        deny_reason = reason;
                        break;
                    }
                    ToolGate::Allow => verdict = Some(true),
                    ToolGate::Proceed => {}
                }
            }
            if verdict != Some(false) {
                for cap in self.capabilities.iter() {
                    // A panicking gate abstains (Proceed): it grants no
                    // authorization, so a writable tool falls to the
                    // fail-safe backstop below (deny) rather than running.
                    let gate = catch_hook(
                        cap.before_tool_interactive(&ctx, name, read_only, args),
                        cap.name(),
                        "before_tool_interactive",
                    )
                    .await
                    .unwrap_or(ToolGate::Proceed);
                    match gate {
                        ToolGate::Deny(reason) => {
                            verdict = Some(false);
                            deny_reason = reason;
                            break;
                        }
                        ToolGate::Allow => verdict = Some(true),
                        ToolGate::Proceed => {}
                    }
                }
            }
            if verdict != Some(false) && (read_only || verdict == Some(true)) {
                for cap in self.capabilities.iter() {
                    let gate = catch_hook(
                        cap.before_tool_egress(&ctx, name, read_only, args),
                        cap.name(),
                        "before_tool_egress",
                    )
                    .await
                    .unwrap_or(ToolGate::Proceed);
                    match gate {
                        ToolGate::Deny(reason) => {
                            verdict = Some(false);
                            deny_reason = reason;
                            break;
                        }
                        ToolGate::Allow => verdict = Some(true),
                        ToolGate::Proceed => {}
                    }
                }
            }
        }
        let denial: Option<String> = match verdict {
            Some(false) => {
                tracing::Span::current().record("approval.decision", "deny");
                Some(deny_reason)
            }
            Some(true) => {
                tracing::Span::current().record("approval.decision", "allow");
                None
            }
            None if read_only => {
                tracing::Span::current().record("approval.decision", "allow");
                None
            }
            // All capabilities abstained.
            None if !gate_ran => {
                tracing::Span::current().record("approval.decision", "deny");
                Some(
                    "no capability context available to authorize this writable tool \
                     (fail-safe deny)"
                        .to_string(),
                )
            }
            None => {
                tracing::Span::current().record("approval.decision", "deny");
                Some("no approval gate authorized this writable tool (fail-safe deny)".to_string())
            }
        };

        let mut result = if let Some(reason) = denial {
            error_result(format!("denied: {reason}"))
        } else {
            match self.call_tool(deps, name, &*args).await {
                Ok(r) => r,
                Err(e) => {
                    // A tool that failed — mark the span errored
                    // so the trace shows it, then feed the error
                    // back to the model as JSON so it can adapt.
                    tracing::Span::current().set_status(Status::error(e.clone()));
                    error_result(e)
                }
            }
        };

        // Capability after_tool: transform/observe the result before
        // it is shown, recorded, offloaded, or enters history.
        if let Some(ctx) = self.hook_ctx(deps, iteration_n, total_usage, run_id) {
            for cap in self.capabilities.iter() {
                catch_hook(
                    cap.after_tool(&ctx, name, &*args, &mut result),
                    cap.name(),
                    "after_tool",
                )
                .await;
            }
            let event = history::tool_event_from_result(
                &ctx.session_id,
                &ctx.run_id,
                ctx.step,
                name,
                args,
                &result,
            );
            append_history_event(event).await;
        }

        tracing::Span::current().record("tool.result_size_bytes", result.len());
        tracing::Span::current().record("tool.result", result.as_str());

        // The UI sees the envelope's display fields — `code`,
        // `summary`, `error` — plus `data`, which the CLI's rich
        // renderers (the diff frame for `edit`/`write`) read. The
        // raw `result` still goes to the model's next turn and the
        // telemetry span above. Building this clean object beats
        // truncating the *raw* JSON (the previous approach), which
        // often sliced mid-string and left the UI with un-parseable
        // JSON — the "raw JSON in scrollback" symptom.
        let ui_result = display_envelope(&result);

        let _ = tx
            .send(AgentEvent::ToolEnd {
                call_id: id.to_string(),
                result: ui_result,
            })
            .await;

        // Offload oversized tool results to disk before
        // they enter the message history. Within-turn
        // relief — keeps each subsequent iteration's
        // prompt bounded even when this turn does many
        // tool calls. The model can re-read the spill
        // file via the `read` tool if it needs the
        // omitted middle. Full result has already been
        // recorded in the tool span above (telemetry sees
        // the un-truncated bytes).
        // `read` is exempt: it already self-bounds (1 MB guard,
        // head/tail for long files, a char cap) and offloading it
        // would spill a file we just read into another cache file
        // for the model to re-read — the loop that made recovering
        // an offloaded result impossible (read spill → re-offload).
        // Hash the RAW result (pre-offload) for the result-equality
        // guard. Offload below rewrites a large result into a
        // spill-pointer that embeds this call's id, so hashing the
        // post-offload string would make two identical underlying
        // results (offloaded under different ids) look different.
        // Normalize whitespace so cosmetic reflow doesn't dodge the
        // guard.
        let result_hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            result
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .hash(&mut h);
            h.finish()
        };

        let body = if name == "read" {
            result
        } else {
            // Use the same window the budget shedder uses — the
            // model's `context_window_tokens()` (which already folds
            // in the per-model `context_window` config) — so
            // offloading and shedding agree on one window source.
            let window = capabilities_core::budget::effective_window(self.model.as_ref());
            let threshold = crate::tool_offload::offload_budget(window);
            crate::tool_offload::offload_if_large(
                id,
                name,
                result,
                threshold,
                self.session_id(deps),
                run_id,
            )
            .await
        };
        (body, result_hash)
    }

    /// Emit a synthetic tool-result error for a call that never reached
    /// dispatch (malformed args, or a repeated/no-op call short-circuited
    /// before approval). Mirrors the `ToolStart`/`ToolEnd` event shape
    /// [`dispatch_tool_call`] uses so the UI still shows the call and its
    /// (error) result, then records the pairing in `tool_results`.
    async fn emit_synthetic_error(
        &self,
        tx: &mpsc::Sender<AgentEvent<O>>,
        tool_results: &mut Vec<(String, String)>,
        id: &str,
        name: &str,
        args: serde_json::Value,
        err_result: String,
    ) {
        let _ = tx
            .send(AgentEvent::ToolStart {
                name: name.to_string(),
                args,
                call_id: id.to_string(),
            })
            .await;
        let _ = tx
            .send(AgentEvent::ToolEnd {
                call_id: id.to_string(),
                result: err_result.clone(),
            })
            .await;
        tool_results.push((id.to_string(), err_result));
    }

    /// Consume one model-completion stream end to end, accumulating the
    /// text/thinking/tool-call buffers and the usage/stop bookkeeping into a
    /// [`StreamOutcome`]. Forwards `TextDelta`/`ThinkingDelta`/`UsageUpdate`
    /// events to the UI as they arrive. The work runs inside `iter_span` so the
    /// `gen_ai.call` child span attaches via task-context propagation. The
    /// returned `result` carries any stream error for the loop's
    /// reactive-overflow retry; usage and the final/only thinking block are
    /// already folded in here.
    async fn consume_stream(
        &self,
        req: CompletionRequest,
        iter_span: &tracing::Span,
        tx: &mpsc::Sender<AgentEvent<O>>,
    ) -> StreamOutcome {
        use futures::StreamExt;

        let mut text_buf = String::new();
        // Extended thinking arrives as one or more blocks, each ending
        // with its own signature. Concatenating every delta into one
        // buffer and joining the signatures yields a block whose signature
        // fails to validate when replayed next turn — keep each block's
        // content paired with its signature instead (M7). `cur_*` holds the
        // block in progress; a thinking delta that arrives after the
        // current block's signature closed begins a new block.
        let mut think_blocks: Vec<(String, String)> = Vec::new();
        let mut cur_think = String::new();
        let mut cur_sig = String::new();
        let mut tc_starts: std::collections::HashMap<String, String> =
            std::collections::HashMap::new(); // id→name
        let mut tc_args: std::collections::HashMap<String, String> =
            std::collections::HashMap::new(); // id→args
        let mut tc_order: Vec<String> = Vec::new(); // insertion order
                                                    // Usage bookkeeping for this iteration. Built-in providers emit a
                                                    // terminal `Done`; the fallback below remains a defensive guard for
                                                    // custom/out-of-tree streams so the turn total doesn't silently lose
                                                    // this iteration's tokens (M2).
        let mut saw_done = false;
        let mut last_stream_usage: Option<(u32, u32)> = None;
        // Why this iteration's generation stopped, threaded to before_finish
        // so a validator can tell a MaxTokens-truncated answer from a
        // natural stop. Previously discarded at the `Done` arm.
        let mut last_stop: Option<StopReason> = None;
        let mut usage_delta = Usage::default();

        let result: Result<(), AgentError> = async {
            let mut stream = self.model.stream(req);
            while let Some(event) = stream.next().await {
                match event.map_err(AgentError::Model)? {
                    StreamEvent::TextDelta(d) => {
                        let _ = tx.send(AgentEvent::TextDelta(d.clone())).await;
                        text_buf.push_str(&d);
                    }
                    StreamEvent::ThinkingDelta(d) => {
                        // A delta after the current block's signature
                        // closed signals the next thinking block — flush
                        // the completed one first so signatures stay paired.
                        if !cur_sig.is_empty() {
                            think_blocks.push((
                                std::mem::take(&mut cur_think),
                                std::mem::take(&mut cur_sig),
                            ));
                        }
                        let _ = tx.send(AgentEvent::ThinkingDelta(d.clone())).await;
                        cur_think.push_str(&d);
                    }
                    StreamEvent::SignatureDelta(d) => {
                        cur_sig.push_str(&d);
                    }
                    StreamEvent::ToolCallStart { id, name } => {
                        // A provider may repeat `ToolCallStart` for the
                        // same id (e.g. the function name lands in more
                        // than one chunk). Record each id once: re-inserting
                        // would clear the args accumulated so far and push a
                        // duplicate into `tc_order`, emitting two
                        // `ToolStart`s and dispatching the call twice (M4).
                        if !tc_starts.contains_key(&id) {
                            tc_starts.insert(id.clone(), name);
                            tc_args.insert(id.clone(), String::new());
                            tc_order.push(id);
                        }
                    }
                    StreamEvent::ToolCallArgsDelta { id, fragment } => {
                        tc_args.entry(id).and_modify(|s| s.push_str(&fragment));
                    }
                    StreamEvent::ToolCallEnd { .. } => {}
                    StreamEvent::UsageUpdate { input, output } => {
                        last_stream_usage = Some((input, output));
                        let _ = tx.send(AgentEvent::UsageUpdate { input, output }).await;
                    }
                    StreamEvent::Done { usage, stop } => {
                        usage_delta.input_tokens += usage.input_tokens;
                        usage_delta.output_tokens += usage.output_tokens;
                        last_stop = stop;
                        saw_done = true;
                    }
                }
            }
            Ok(())
        }
        .instrument(iter_span.clone())
        .await;

        // Defensive fallback for custom streams that close cleanly without a
        // terminal `Done`: fold the last cumulative `UsageUpdate` so this
        // iteration's tokens still land in the turn total (M2).
        if !saw_done {
            if let Some((input, output)) = last_stream_usage {
                usage_delta.input_tokens += input;
                usage_delta.output_tokens += output;
            }
        }

        // Close out the final (or only) thinking block.
        if !cur_think.is_empty() || !cur_sig.is_empty() {
            think_blocks.push((cur_think, cur_sig));
        }

        StreamOutcome {
            result,
            text_buf,
            think_blocks,
            tc_starts,
            tc_args,
            tc_order,
            saw_done,
            last_stream_usage,
            last_stop,
            usage_delta,
        }
    }

    /// Handle a terminal turn that ended with NO tool calls — the four
    /// free-text terminal-end policies, collapsed onto a small returned enum:
    /// structured-no-call repair, malformed-tool retry, empty-turn nudge,
    /// `before_finish` veto, then the final decode. Each retry path backfills a
    /// placeholder and pushes its nudge before signalling
    /// [`TerminalAction::Continue`]; the accept/error paths emit their events
    /// and return [`TerminalAction::Finish`] or [`TerminalAction::Abort`].
    /// PRESERVES every `history.push` and the role-alternation invariants from
    /// the inline version.
    #[allow(
        clippy::too_many_arguments,
        reason = "terminal-turn state threaded explicitly; run_loop is the sole caller"
    )]
    async fn handle_terminal_text(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        last_stop: Option<StopReason>,
        history: &mut TurnHistory,
        tx: &mpsc::Sender<AgentEvent<O>>,
        use_structured: bool,
        finish_tool: &str,
        repair_left: &mut u32,
        malformed_tool_retries: &mut u32,
        empty_turn_nudges: &mut u32,
        finish_retries: &mut u32,
        next_tool_choice: &mut ToolChoice,
        run_id: &str,
    ) -> TerminalAction {
        if use_structured {
            // Structured output expected but the model didn't call
            // `_return_output`. With repair budget left, nudge it to
            // call the tool and retry; otherwise keep legacy behavior
            // (surface the error and end the turn).
            if *repair_left > 0 {
                *repair_left -= 1;
                // An empty assistant turn breaks role alternation on
                // some providers (400). Give the just-pushed message a
                // placeholder so the transcript replays cleanly.
                backfill_placeholder(history);
                history.push(Message::user(format!(
                    "You must call the `{finish_tool}` tool with your final \
                     structured output."
                )));
                return TerminalAction::Continue;
            }
            let err = AgentError::OutputParse(format!("model did not call {finish_tool}"));
            let _ = tx.send(AgentEvent::Error(err)).await;
            return TerminalAction::Abort(AgentError::OutputParse(format!(
                "model did not call {finish_tool}"
            )));
        }
        // O = String: wrap accumulated text as a JSON string value
        let text = history
            .last()
            .map(Message::text_content)
            .unwrap_or_default();

        // The text LOOKS like a tool call but recovery couldn't turn it
        // into one (a dialect we don't parse, or an unknown/typo'd tool
        // name): tell the model its call was malformed and have it
        // re-issue a real one — rather than accepting the markup as the
        // answer. The format-agnostic backstop behind `recover_tool_call`;
        // bounded, and forces a tool call on the retry.
        if *malformed_tool_retries < MALFORMED_TOOL_RETRY_LIMIT && looks_like_tool_call(&text) {
            *malformed_tool_retries += 1;
            *next_tool_choice = ToolChoice::Required;
            let available = self
                .tools
                .iter()
                .map(|t| t.def.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            history.push(Message::user(format!(
                "Your last message looks like a tool call but was not issued through \
                 the tool interface (wrong format or unknown tool), so nothing ran. \
                 Re-issue it as a real tool call — not as plain text — using one of \
                 these exact tools: {available}."
            )));
            return TerminalAction::Continue;
        }

        // Terminal turn with nothing in it: nudge once for a real
        // answer rather than accepting an empty output that would abort
        // the workflow node downstream.
        if text.trim().is_empty() && *empty_turn_nudges < 1 {
            *empty_turn_nudges += 1;
            // Force a tool call on the retry so a stalled weak model
            // acts. The provider omits the constraint if no tools are
            // advertised, so this is safe even with an empty tool set.
            *next_tool_choice = ToolChoice::Required;
            // The assistant turn we just pushed has empty parts, which
            // some providers reject (breaks role alternation / 400).
            // Give it a placeholder so the transcript stays valid.
            backfill_placeholder(history);
            history.push(Message::user(
                "You ended your turn without producing any output. Provide your \
                 complete final answer now, as plain text.",
            ));
            return TerminalAction::Continue;
        }

        // Capability before_finish: let a capability veto the final
        // answer and send the model back for another pass. Bounded by
        // FINISH_RETRY_LIMIT so a validator can't loop the turn forever.
        if *finish_retries < FINISH_RETRY_LIMIT {
            if let Some(msg) = self
                .run_before_finish(deps, iteration_n, total_usage, last_stop, &text, run_id)
                .await
            {
                *finish_retries += 1;
                // Same guard as the empty-turn-nudge and structured
                // repair paths: on a 2nd+ empty terminal turn the
                // just-pushed assistant message has empty parts, and an
                // empty-parts assistant immediately followed by a user
                // message breaks role alternation on some providers
                // (400). Backfill a placeholder before the nudge. (A
                // normal terminal turn carries answer text, so this is a
                // no-op there.)
                backfill_placeholder(history);
                history.push(Message::user(msg));
                return TerminalAction::Continue;
            }
        }

        match serde_json::from_value::<O>(serde_json::Value::String(text)) {
            Ok(output) => {
                let _ = tx.send(AgentEvent::FinalOutput(output)).await;
                let _ = tx
                    .send(AgentEvent::Done {
                        usage: total_usage.clone(),
                    })
                    .await;
                TerminalAction::Finish
            }
            Err(e) => {
                let err = AgentError::OutputParse(format!("output parse: {e}"));
                let _ = tx
                    .send(AgentEvent::Error(AgentError::OutputParse(format!(
                        "output parse: {e}"
                    ))))
                    .await;
                TerminalAction::Abort(err)
            }
        }
    }

    /// Handle an assistant turn that called the terminal `_return_output` tool
    /// (possibly alongside real tools): the decode + repair ladder. Coerces the
    /// finish args to the schema, decodes to `O`, fires the shared
    /// `before_finish` veto, and on success emits `FinalOutput`/`Done`. On an
    /// invalid output (or a veto) with repair budget left, it pairs EVERY
    /// just-pushed `ToolCall` (the finish call carries the reason; siblings are
    /// superseded) so the transcript stays valid, pushes the retry nudge, and
    /// returns [`ReturnAction::Continue`]. `ret_id` is the id of the
    /// `_return_output` call located by the caller.
    #[allow(
        clippy::too_many_arguments,
        reason = "terminal _return_output state threaded explicitly; run_loop is the sole caller"
    )]
    async fn handle_return_output(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        last_stop: Option<StopReason>,
        history: &mut TurnHistory,
        tx: &mpsc::Sender<AgentEvent<O>>,
        finish_tool: &str,
        finish_schema: Option<&serde_json::Value>,
        ret_id: &str,
        tc_order: &[String],
        tc_args: &std::collections::HashMap<String, String>,
        repair_left: &mut u32,
        finish_retries: &mut u32,
        run_id: &str,
    ) -> ReturnAction {
        let args_str = &tc_args[ret_id];
        let trimmed = args_str.trim();
        let mut value = if trimmed.is_empty() {
            serde_json::Value::Object(serde_json::Map::new())
        } else {
            // Malformed args collapse to an empty object so the schema
            // mismatch surfaces through the same parse path below.
            serde_json::from_str(trimmed)
                .unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::new()))
        };
        // Coerce weak-model-style loose values (a stringified array/
        // object, `"false"`, `"None"`, …) to the schema's declared types
        // before the strict decode, so a model that emits valid content
        // in a loose encoding isn't bounced into a needless repair.
        if let Some(schema) = finish_schema {
            value = model::coerce_loose_args(value, schema);
        }
        // A string view of the (coerced) structured output for the
        // finish-time validators, captured before `from_value` consumes
        // `value`.
        let value_str = value.to_string();
        match serde_json::from_value::<O>(value) {
            Ok(output) => {
                // before_finish gates the structured terminal path too
                // (the free-text path fires it above), so a grounding /
                // abstention validator's verdict applies whatever the
                // output type. Bounded by the same FINISH_RETRY_LIMIT.
                // Pair EVERY just-pushed ToolCall before the retry or the
                // assistant turn carries orphaned tool_use parts (400) —
                // mirroring the schema-repair branch below.
                if *finish_retries < FINISH_RETRY_LIMIT {
                    if let Some(msg) = self
                        .run_before_finish(
                            deps,
                            iteration_n,
                            total_usage,
                            last_stop,
                            &value_str,
                            run_id,
                        )
                        .await
                    {
                        *finish_retries += 1;
                        history.push(pair_superseded(
                            tc_order,
                            ret_id,
                            &format!("output rejected: {msg}"),
                            finish_tool,
                        ));
                        history.push(Message::user(msg));
                        return ReturnAction::Continue;
                    }
                }
                // SUCCESS is terminal — we return and end the run, so
                // sibling tool_use parts left unpaired are harmless.
                let _ = tx.send(AgentEvent::FinalOutput(output)).await;
                let _ = tx
                    .send(AgentEvent::Done {
                        usage: total_usage.clone(),
                    })
                    .await;
                ReturnAction::Finish
            }
            Err(e) => {
                // Invalid final output. With repair budget left, feed
                // the exact serde error back and let the model retry.
                if *repair_left > 0 {
                    *repair_left -= 1;
                    // Pair EVERY ToolCall in the just-pushed assistant
                    // turn so the transcript stays valid for the retry:
                    // the `_return_output` call carries the serde error;
                    // siblings are short-circuited as superseded.
                    history.push(pair_superseded(
                        tc_order,
                        ret_id,
                        &format!("invalid structured output: {e}"),
                        finish_tool,
                    ));
                    history.push(Message::user(format!(
                        "Your `{finish_tool}` call did not match the required JSON \
                         schema. The exact error was: {e}. Call `{finish_tool}` ONE more \
                         time with ALL fields in a SINGLE call: include every REQUIRED \
                         field (e.g. `summary`), put array/object fields as real JSON \
                         arrays/objects (not strings), and match the `{finish_tool}` JSON \
                         schema exactly."
                    )));
                    return ReturnAction::Continue;
                }
                // No budget → legacy behavior: surface the parse error
                // and abort with OutputParse, no retry.
                let err = AgentError::OutputParse(format!("output parse: {e}"));
                let _ = tx
                    .send(AgentEvent::Error(AgentError::OutputParse(format!(
                        "output parse: {e}"
                    ))))
                    .await;
                ReturnAction::Abort(err)
            }
        }
    }

    /// Dispatch every tool call in a non-terminal assistant turn, returning the
    /// `(call_id, result_body)` pairs the loop appends as the tool-results user
    /// message. Owns the two dedup guards (the repeated-call signature guard and
    /// the redundant-result body guard), the work-ledger record, and the
    /// convergence-nudge accounting. The malformed-args and repeated-call paths
    /// emit a synthetic error and skip dispatch; everything else runs through
    /// [`dispatch_tool_call`] under a `tool.call` span parented at `iter_span`.
    #[allow(
        clippy::too_many_arguments,
        reason = "per-turn dispatch state threaded explicitly; run_loop is the sole caller"
    )]
    async fn run_tool_calls(
        &self,
        deps: &D,
        iteration_n: u32,
        total_usage: &Usage,
        iter_span: &tracing::Span,
        tx: &mpsc::Sender<AgentEvent<O>>,
        tc_order: &[String],
        tc_starts: &std::collections::HashMap<String, String>,
        tc_args: &std::collections::HashMap<String, String>,
        call_counts: &mut std::collections::HashMap<String, u32>,
        result_seen: &mut std::collections::HashMap<u64, (String, u32)>,
        work_ledger: &mut WorkLedger,
        gathering_calls: &mut u32,
        run_id: &str,
    ) -> Vec<(String, String)> {
        let mut tool_results: Vec<(String, String)> = Vec::new(); // (call_id, result)

        for id in tc_order {
            let name = &tc_starts[id];
            let args_str = &tc_args[id];
            // Empty/whitespace args are a legitimate no-arg call → `{}`.
            // Malformed non-empty JSON is handled per-tool below: the
            // model gets an error result and can retry, rather than us
            // silently coercing to `{}` and dispatching a tool with
            // missing arguments.
            let trimmed = args_str.trim();
            let parsed: Result<serde_json::Value, serde_json::Error> = if trimmed.is_empty() {
                Ok(serde_json::Value::Object(serde_json::Map::new()))
            } else {
                serde_json::from_str(trimmed)
            };

            let mut args = match parsed {
                Ok(v) => v,
                Err(e) => {
                    // Malformed arguments for a real tool. Surface the
                    // parse error to the model (and the UI) and move on
                    // without dispatching.
                    let err_result = error_result(format!("invalid tool arguments: {e}"));
                    self.emit_synthetic_error(
                        tx,
                        &mut tool_results,
                        id,
                        name,
                        serde_json::Value::Object(serde_json::Map::new()),
                        err_result,
                    )
                    .await;
                    continue;
                }
            };

            // No-op guard: an identical call (same tool, same args)
            // yields an identical result, so re-running it can't make
            // progress. Once it's been issued too many times, skip the
            // approval + dispatch and feed back an error telling the
            // model to stop repeating and try something else.
            let call_sig = format!("{name}\u{0}{}", args_str.trim());
            let seen = call_counts.entry(call_sig).or_insert(0);
            *seen += 1;
            if *seen >= REPEATED_TOOL_CALL_LIMIT {
                let err_result = error_result(format!(
                    "repeated tool call: this identical `{name}` call has already \
                     been made {seen} times and the result will not change. Stop \
                     repeating it — use the previous result, try different \
                     arguments, or take a different step."
                ));
                self.emit_synthetic_error(
                    tx,
                    &mut tool_results,
                    id,
                    name,
                    args.clone(),
                    err_result,
                )
                .await;
                continue;
            }

            let tool_span = tracing::info_span!(
                parent: iter_span,
                "tool.call",
                tool.name = %name,
                tool.call_id = %id,
                tool.arg_size_bytes = args_str.len(),
                tool.arguments = %args_str,
                tool.result_size_bytes = tracing::field::Empty,
                tool.result = tracing::field::Empty,
                approval.decision = tracing::field::Empty,
                mlflow.spanType = "TOOL",
            );

            let (result, result_hash) = self
                .dispatch_tool_call(
                    deps,
                    iteration_n,
                    total_usage,
                    id,
                    name,
                    &mut args,
                    tx,
                    run_id,
                )
                .instrument(tool_span)
                .await;

            // Result-equality guard (Fix A). The signature guard above keys
            // on (name, args); a weak model can vary args while the body is
            // byte-identical, which this catches by keying on the body:
            // once the same body recurs REDUNDANT_RESULT_LIMIT times, stop
            // re-injecting it and hand back a nudge instead — shedding
            // context and telling the model to use what it already has. The
            // real ToolStart/ToolEnd already fired inside the dispatch
            // block, so the UI still shows the genuine result; only the body
            // the model sees on its next turn changes.
            //
            // Gated on size: a small body — notably a zero-hit text_search /
            // ast_search envelope, which encodes its scope but NOT its query
            // — is byte-identical across DISTINCT searches for different
            // patterns, so deduping it would turn a real "absence" fact into
            // a false "you already have this". Small results are cheap to
            // re-inject anyway, so the guard only applies above the floor.
            let body = if result.len() >= REDUNDANT_RESULT_MIN_BYTES {
                let entry = result_seen
                    .entry(result_hash)
                    .or_insert_with(|| (name.clone(), 0));
                entry.1 += 1;
                if entry.1 >= REDUNDANT_RESULT_LIMIT {
                    let first = entry.0.clone();
                    error_result(format!(
                        "redundant result: this `{name}` result is identical to your \
                         earlier `{first}` result — you already have this information. \
                         Stop re-gathering it; use what you have or take a different step."
                    ))
                } else {
                    result
                }
            } else {
                result
            };

            // Log this completed action so later iterations can see it was
            // already done (Fix D). Records from the real result on the
            // first occurrence; a deduped occurrence's `body` is an error
            // envelope, which `record` skips. Skips errors / `_return_output`
            // / dups internally.
            work_ledger.record(name, args_str, &body);

            tool_results.push((id.clone(), body));

            // Count gathering work for the convergence nudge (Fix B). Only
            // reached for a call that was actually dispatched (the
            // malformed-args and repeated-call short-circuits `continue`
            // before here), so this reflects real read/search volume.
            if is_gathering_tool(name) {
                *gathering_calls += 1;
            }
        }

        tool_results
    }

    async fn run_loop(
        &self,
        deps: D,
        user_prompt: &str,
        user_images: Vec<Part>,
        history: Vec<Message>,
        tx: mpsc::Sender<AgentEvent<O>>,
    ) -> Result<Vec<Message>, AgentError> {
        let run_id = crate::tool_offload::new_run_id();
        let mut history = TurnHistory::new(history);
        // Append the user message. The caller-supplied prefix is frozen inside
        // `TurnHistory`; this turn can only append to or rewrite its own tail.
        // The base system prompt is injected per-request (see
        // [`TurnHistory::request_messages`]) and deliberately NOT stored in
        // history.
        // `user_with_images` is byte-identical to `Message::user` when there
        // are no images, so the text-only path is unchanged.
        history.push(Message::user_with_images(user_prompt, user_images));
        if let Some(ctx) = self.hook_ctx(&deps, 0, &Usage::default(), &run_id) {
            let mut event = history::HistoryEvent::new(
                &ctx.session_id,
                &ctx.run_id,
                0,
                history::HistoryKind::UserRequest,
            );
            event.summary = Some(truncate_for_history(user_prompt, 260));
            append_history_event(event).await;
        }

        // Arm the after_turn teardown guard FIRST (before before_turn), so a
        // before_turn failure still tears down any capability that opened
        // resources — after_turn is contracted idempotent/safe-to-run-without-
        // enter. Disarmed for non-CapabilityContext deps (test agents).
        let mut after_turn_guard = match self.hook_ctx(&deps, 0, &Usage::default(), &run_id) {
            Some(ctx) => AfterTurnGuard::new(self.capabilities.clone(), ctx),
            None => AfterTurnGuard::disarmed(),
        };

        // Capability before_turn: open per-turn resources. An Err — or a panic
        // (treated as a failed start, fail-safe) — aborts the turn cleanly (the
        // Error event makes the caller surface it).
        if let Some(ctx) = self.hook_ctx(&deps, 0, &Usage::default(), &run_id) {
            for cap in self.capabilities.iter() {
                let started = catch_hook(cap.before_turn(&ctx), cap.name(), "before_turn").await;
                let abort = match started {
                    Some(Ok(())) => None,
                    Some(Err(e)) => Some(e),
                    None => Some("hook panicked".to_string()),
                };
                if let Some(e) = abort {
                    let err = AgentError::Capability(format!(
                        "capability '{}' could not start the turn: {e}",
                        cap.name()
                    ));
                    let _ = tx.send(AgentEvent::Error(err)).await;
                    if let Some(ctx) = self.hook_ctx(&deps, 0, &Usage::default(), &run_id) {
                        let mut event = history::HistoryEvent::new(
                            &ctx.session_id,
                            &ctx.run_id,
                            ctx.step,
                            history::HistoryKind::TurnErrored,
                        );
                        event.summary =
                            Some(format!("capability '{}' could not start: {e}", cap.name()));
                        append_history_event(event).await;
                    }
                    after_turn_guard.run().await;
                    return Ok(history.to_vec());
                }
            }
        }

        // How many times before_finish may bounce the final answer back for a
        // retry before the loop accepts it anyway (anti-runaway bound, mirrors
        // the structured-output repair budget).
        let mut finish_retries: u32 = 0;

        // Determine if O is String (no structured output tool needed). This is
        // the single source of truth for "this run emits free text, not a typed
        // `_return_output`": it gates both the `_return_output` tool schema and
        // (below) the repair budget. `TypeId` is exact and stable, unlike the
        // private `type_name` path string. `O: 'static` holds (see impl bound).
        let use_structured = std::any::TypeId::of::<O>() != std::any::TypeId::of::<String>();
        let tool_defs = self.all_tool_defs(use_structured);
        // Fixed for the whole run, so compute once: the proactive budget
        // check below re-estimates the request on every loop iteration (and
        // potentially several times per iteration while shedding), and
        // re-serializing every tool's JSON schema each time was the dominant
        // cost of that check.
        let tool_defs_tokens = model::estimate::tooldefs_tokens(&tool_defs);
        // The structured-output finish tool's name (`_return_output`). Used for
        // terminal detection, the repair messages, and the work-ledger skip
        // below.
        let finish_tool = self.finish_tool_name;
        // The finish tool's JSON schema (same one advertised to the model), used
        // to coerce a weak model's loose finish-call args — e.g. a JSON-encoded
        // STRING `"[{...}]"` for a declared array field — to the declared types
        // before the strict decode, instead of forcing a wasted repair. Only
        // meaningful for a structured run.
        let finish_schema: Option<serde_json::Value> = use_structured
            .then(|| serde_json::to_value(schemars::schema_for!(O)).ok())
            .flatten();
        let mut total_usage = Usage::default();

        let mut iteration_n: u32 = 0;
        let mut terminal_history_event: Option<(history::HistoryKind, String)> = None;

        // Identical tool call (name + args) → how many times it's been
        // dispatched. A weak model can get stuck re-issuing the same call
        // (same args ⇒ same result) and burn the whole iteration budget
        // making no progress. After REPEATED_TOOL_CALL_LIMIT identical
        // calls we stop re-executing and feed back an error so it adapts.
        let mut call_counts: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();

        // Identical tool *result body* → (first tool name that produced it,
        // how many times we've delivered it). Complements `call_counts`: that
        // guard keys on the call signature, which a weak model defeats by
        // varying args while the result stays identical. Once the same result
        // recurs REDUNDANT_RESULT_LIMIT times we stop re-injecting the full
        // body and hand back a pointer + nudge instead (saves context and tells
        // the model to use what it already has).
        let mut result_seen: std::collections::HashMap<u64, (String, u32)> =
            std::collections::HashMap::new();

        // A weak model sometimes ends its turn with no tool calls and no text
        // — giving up mid-task. For a workflow node that empty result surfaces
        // downstream as the opaque "node produced no output" and aborts the
        // whole workflow. We nudge once for a real answer before accepting the
        // emptiness; this counter caps the nudge so a model that stays silent
        // can't loop forever.
        let mut empty_turn_nudges: u32 = 0;

        // Tool-choice for the NEXT request. Normally `Auto`; flipped to
        // `Required` for exactly one request after an empty/no-op terminal turn,
        // to force a stalled weak model to act instead of emitting nothing again.
        // Consumed (and reset to `Auto`) where the request is built.
        let mut next_tool_choice = ToolChoice::Auto;

        // How many text-embedded tool calls we've recovered this run (bounded by
        // RECOVERED_CALL_LIMIT). Tool names the model may legitimately reference.
        let mut recovered_calls: u32 = 0;
        let valid_tool_names: std::collections::HashSet<String> =
            self.tools.iter().map(|t| t.def.name.clone()).collect();

        // How many times we've bounced a terminal answer that LOOKS like a tool
        // call but couldn't be recovered (bounded by MALFORMED_TOOL_RETRY_LIMIT).
        let mut malformed_tool_retries: u32 = 0;

        // Structured-output repair budget for THIS run. A weak model often
        // emits a final `_return_output` whose args don't match the schema, or
        // ends the turn without calling `_return_output` at all. With a budget
        // we feed the exact failure back and let it retry instead of aborting.
        // `0` (the default) means no retries → byte-for-byte legacy behavior.
        // The `_return_output` repair ladder only exists for structured runs;
        // a free-text (`O = String`) run has no schema to repair against, so its
        // budget is forced to 0 here from the single `use_structured` source.
        // The bundle layer therefore no longer needs to zero it out of band.
        let mut repair_left = if use_structured {
            self.max_repair_attempts
        } else {
            0
        };

        // CONVERGENCE NUDGE bookkeeping for THIS run. `gathering_calls` counts
        // every read/search-type tool call that ACTUALLY executes (not the ones
        // short-circuited as repeated). Once it reaches
        // CONVERGENCE_NUDGE_THRESHOLD we inject a single reminder to stop
        // gathering and synthesize; `convergence_nudged` latches so the nudge
        // fires at most once and can't itself become a loop.
        let mut gathering_calls: u32 = 0;
        let mut convergence_nudged = false;

        // Per-run work ledger: a bounded log of actions already taken this run
        // (tool + arg-digest + result summary). Surfaced in every request's
        // transient tail context so a weak model can see that re-gathering the
        // same file/search is pointless (Fix D). Lives only for this run; never
        // stored in `history`.
        let mut work_ledger = WorkLedger::default();

        loop {
            iteration_n += 1;
            let budget_ladder = capabilities_core::budget::effective_ladder(self.model.as_ref());

            // Hard ceiling: a model that keeps calling a failing tool would
            // otherwise loop forever (C5). End the turn with an error event
            // so the caller/UI sees why it stopped.
            if iteration_n > self.max_iterations {
                let _ = tx
                    .send(AgentEvent::Error(AgentError::IterationCap {
                        max_iterations: self.max_iterations,
                    }))
                    .await;
                terminal_history_event = Some((
                    history::HistoryKind::TurnErrored,
                    format!(
                        "exceeded {} iterations without completing",
                        self.max_iterations
                    ),
                ));
                break;
            }

            // Keep this subagent turn under its context window. A deep
            // investigation accumulates tool results that are re-sent every
            // iteration; shed the oldest bodies (stubbed, tool-call pairing
            // preserved) once the request estimate crosses the budget, so the
            // turn can't blow the window mid-run. `keep` shrinks each pass so
            // an already-oversized history is driven down rather than looping.
            {
                let mut keep = PROACTIVE_KEEP_RECENT;
                while {
                    let messages = history.to_vec();
                    model::estimate::request_tokens_with_tools_cost(
                        &self.system_prompt,
                        &messages,
                        tool_defs_tokens,
                    ) > budget_ladder.proactive
                } && history.shed_tail_tool_results(keep)
                {
                    keep = keep.saturating_sub(1);
                }

                // Floor: if even after shedding every stale tool-result body the
                // request still exceeds the *hard* window, the model cannot
                // service it. Calling anyway makes a weak model thrash — it
                // re-reads the very files whose results we just stubbed, blows
                // the budget again, and eventually gives up with empty output
                // (surfacing as the opaque "node produced no output"). Fail fast
                // with an actionable message instead of spinning to nothing.
                if budget_ladder.is_bounded() {
                    let messages = history.to_vec();
                    let needed = model::estimate::request_tokens_with_tools_cost(
                        &self.system_prompt,
                        &messages,
                        tool_defs_tokens,
                    );
                    if needed > budget_ladder.hard_window {
                        let window = budget_ladder.hard_window;
                        let message = format!(
                            "context window too small: this turn needs ~{needed} tokens but \
                             the window is {window}. Raise context_window from /model settings \
                             or use a model with a larger context window."
                        );
                        let _ = tx
                            .send(AgentEvent::Error(AgentError::Budget(message)))
                            .await;
                        break;
                    }
                }
            }

            // Per-iteration root span. The inner `gen_ai.call` and any
            // `tool.call` sub-spans below attach here via tokio task
            // context propagation — no `parent: &iter_span` needed
            // because `.instrument(iter_span)` enters the span around
            // the work that produces the children.
            //
            // gen_ai.call telemetry is owned by the `InstrumentedModel`
            // decorator at the model-resolver layer, not built here:
            // every call to `self.model.stream(req)` produces its own
            // child gen_ai.call span automatically. Same applies to any
            // future caller — no risk of forgotten instrumentation.
            let iter_span = tracing::info_span!(
                "agent.iteration",
                iteration.n = iteration_n,
                history.messages = history.len(),
                mlflow.spanType = "AGENT",
            );

            // Build this request's messages + tool list as a WORKING COPY, then
            // let each capability's before_request edit it (compaction shed,
            // per-turn prompt injection, tool filtering). Durable history is
            // never touched, so the prefix/tail contract and tool-call/result
            // pairing both hold.
            let mut req_messages = history.request_messages(&self.system_prompt);
            if let Some(ledger) = work_ledger.render() {
                append_transient_user_context(&mut req_messages, &ledger);
            }
            let mut req_tools = tool_defs.clone();
            // Reasoning depth for this request: defaults to none and is set by the
            // `thinking` capability's `before_request` hook. There is no
            // agent-level thinking field — thinking is a capability now.
            let mut req_thinking: Option<String> = None;
            if let Some(ctx) = self.hook_ctx_with_window(
                &deps,
                iteration_n,
                &total_usage,
                &run_id,
                budget_ladder.window,
            ) {
                let mut system_suffix = String::new();
                {
                    let mut edit = RequestEdit {
                        messages: &mut req_messages,
                        system_suffix: &mut system_suffix,
                        tool_defs: &mut req_tools,
                        thinking: &mut req_thinking,
                    };
                    for cap in self.capabilities.iter() {
                        catch_hook(
                            cap.before_request(&ctx, &mut edit),
                            cap.name(),
                            "before_request",
                        )
                        .await;
                    }
                }
                if !system_suffix.is_empty() {
                    fold_system_suffix(&mut req_messages, &system_suffix);
                }
            }

            match validate_and_repair_request_working_copy(&mut req_messages) {
                Ok(repair) if repair.changed() => {
                    tracing::warn!(
                        dropped_tool_calls = repair.dropped_tool_calls,
                        dropped_tool_results = repair.dropped_tool_results,
                        dropped_empty_messages = repair.dropped_empty_messages,
                        "repaired invalid before_request working copy"
                    );
                }
                Ok(_) => {}
                Err(reason) => {
                    let err = AgentError::Capability(format!(
                        "before_request hooks produced an invalid request: {reason}"
                    ));
                    let summary = err.to_string();
                    let _ = tx.send(AgentEvent::Error(err)).await;
                    terminal_history_event = Some((history::HistoryKind::TurnErrored, summary));
                    break;
                }
            }

            {
                let mut keep = PROACTIVE_KEEP_RECENT;
                while post_hook_request_tokens(&req_messages, &req_tools) > budget_ladder.soft_input
                    && capabilities_core::budget::shed_stale_tool_results(
                        capabilities_core::budget::ToolResultShedTarget::RequestWorkingCopy(
                            &mut req_messages,
                        ),
                        keep,
                    )
                {
                    keep = keep.saturating_sub(1);
                }
                let needed = post_hook_request_tokens(&req_messages, &req_tools);
                if needed > budget_ladder.usable_input {
                    let hard_budget = budget_ladder.usable_input;
                    let message = format!(
                        "context window too small after request assembly: this request needs \
                         ~{needed} input tokens plus output reserve, but the usable input \
                         budget is {hard_budget}. Raise context_window from /model settings \
                         or use a model with a larger effective context."
                    );
                    let _ = tx
                        .send(AgentEvent::Error(AgentError::Budget(message)))
                        .await;
                    terminal_history_event = Some((
                        history::HistoryKind::TurnErrored,
                        "context window too small after request assembly".to_string(),
                    ));
                    break;
                }
            }

            let redaction_hits = capability_redaction::scrub_messages(&mut req_messages);
            if redaction_hits > 0 {
                tracing::debug!(
                    pattern_kinds = redaction_hits,
                    "redacted secrets from outgoing request"
                );
            }

            let req = CompletionRequest {
                messages: req_messages,
                tools: req_tools,
                thinking: req_thinking,
                max_tokens: None,
                // `Required` for one request after an empty terminal turn, else
                // `Auto`. `take` resets to `Auto` so the force never persists.
                tool_choice: std::mem::take(&mut next_tool_choice),
            };

            // Phase 1 — consume the model-completion stream into its
            // accumulated buffers + usage/stop bookkeeping (see
            // [`consume_stream`]).
            let StreamOutcome {
                result: stream_result,
                text_buf,
                think_blocks,
                mut tc_starts,
                mut tc_args,
                mut tc_order,
                saw_done: _saw_done,
                last_stream_usage: _last_stream_usage,
                last_stop,
                usage_delta,
            } = self.consume_stream(req, &iter_span, &tx).await;
            // Fold this iteration's tokens into the run total (the
            // no-terminal-`Done` fallback is already applied inside
            // `consume_stream`).
            total_usage.input_tokens += usage_delta.input_tokens;
            total_usage.output_tokens += usage_delta.output_tokens;

            // A failed model call (HTTP error, stream error, …) must
            // show as an error on the iteration span. The underlying
            // gen_ai.call span is owned by the InstrumentedModel
            // decorator, which records its own error status from the
            // stream's Err variant.
            if let Err(ref e) = stream_result {
                iter_span.set_status(Status::error(e.to_string()));
            }

            // Reactive overflow recovery: the server rejected the request for
            // length (our window estimate was too high, or proactive shedding
            // didn't fire). Shed every stale tool-result body and retry this
            // iteration. If there's nothing left to shed, the overflow is
            // irreducible — propagate it rather than spin.
            if matches!(
                &stream_result,
                Err(AgentError::Model(model::ModelError::ContextOverflow))
            ) && history.shed_tail_tool_results(0)
            {
                tracing::warn!(
                    "subagent context overflow; shed stale tool results and retrying iteration"
                );
                continue;
            }

            // Await teardown before propagating: a plain `?` here would return
            // before `after_turn_guard.run()` runs, leaving cleanup to the
            // unawaited `Drop` path (best-effort, detached, cancellation-only
            // by design) for what is usually a routine HTTP/rate-limit/stream
            // error rather than a cancellation. Matches the awaited-guard
            // pattern used at every other exit point in this loop.
            if let Err(e) = stream_result {
                if let Some(ctx) = self.hook_ctx(&deps, iteration_n, &total_usage, &run_id) {
                    let mut event = history::HistoryEvent::new(
                        &ctx.session_id,
                        &ctx.run_id,
                        ctx.step,
                        history::HistoryKind::TurnErrored,
                    );
                    event.summary = Some(e.to_string());
                    append_history_event(event).await;
                }
                after_turn_guard.run().await;
                return Err(e);
            }

            // Tolerant text-tool-call recovery: a weak model sometimes emits a
            // tool call as TEXT (`<tool_call>{…}</tool_call>` or a fenced `json`
            // block) instead of via the tool-call API, which would otherwise
            // dead-end the turn. If this terminal turn has no real tool calls but
            // its text carries a call to a KNOWN tool, synthesize it into the
            // stream state so `build_assistant_message` records a proper ToolCall
            // part (kept paired with its result) and the normal dispatch path
            // runs. Bounded by RECOVERED_CALL_LIMIT.
            if tc_order.is_empty() && recovered_calls < RECOVERED_CALL_LIMIT {
                if let Some((name, args)) = recover_tool_call(&text_buf, &valid_tool_names) {
                    recovered_calls += 1;
                    let id = format!("recovered-{recovered_calls}");
                    tc_starts.insert(id.clone(), name);
                    tc_args.insert(id.clone(), args);
                    tc_order.push(id);
                }
            }

            // Assemble the assistant message for this completed turn from
            // the accumulated thinking/text/tool-call stream state (see
            // [`build_assistant_message`]).
            history.push(build_assistant_message(
                think_blocks,
                text_buf,
                &tc_order,
                &tc_starts,
                &tc_args,
            ));

            // No tool calls → end turn. Phase 2 — the four free-text
            // terminal-end policies, collapsed onto a returned action enum
            // (see [`handle_terminal_text`]).
            if tc_order.is_empty() {
                match self
                    .handle_terminal_text(
                        &deps,
                        iteration_n,
                        &total_usage,
                        last_stop.clone(),
                        &mut history,
                        &tx,
                        use_structured,
                        finish_tool,
                        &mut repair_left,
                        &mut malformed_tool_retries,
                        &mut empty_turn_nudges,
                        &mut finish_retries,
                        &mut next_tool_choice,
                        &run_id,
                    )
                    .await
                {
                    TerminalAction::Continue => continue,
                    TerminalAction::Finish => {
                        terminal_history_event = Some((
                            history::HistoryKind::TurnCompleted,
                            "turn completed".to_string(),
                        ));
                        break;
                    }
                    TerminalAction::Abort(err) => {
                        terminal_history_event =
                            Some((history::HistoryKind::TurnErrored, err.to_string()));
                        break;
                    }
                }
            }

            // `_return_output` is terminal: when the model calls it (possibly
            // alongside real tools in the same assistant turn), the structured
            // output supersedes everything else this turn. Detect it up front
            // so we (a) honor it as terminal on success and (b) keep the
            // transcript valid on the repair path — every just-pushed ToolCall
            // must get a matching ToolResult before any `continue`, or the
            // assistant turn carries orphaned tool_use parts and the next
            // request 400s. Sibling real-tool calls are not executed; they're
            // marked superseded so their pairing is satisfied without running
            // side effects we'd then have to reconcile with the final output.
            if let Some(ret_id) = tc_order
                .iter()
                .find(|id| tc_starts[*id] == finish_tool)
                .cloned()
            {
                match self
                    .handle_return_output(
                        &deps,
                        iteration_n,
                        &total_usage,
                        last_stop.clone(),
                        &mut history,
                        &tx,
                        finish_tool,
                        finish_schema.as_ref(),
                        &ret_id,
                        &tc_order,
                        &tc_args,
                        &mut repair_left,
                        &mut finish_retries,
                        &run_id,
                    )
                    .await
                {
                    ReturnAction::Continue => continue,
                    ReturnAction::Finish => {
                        if let Some(ctx) = self.hook_ctx(&deps, iteration_n, &total_usage, &run_id)
                        {
                            let mut event = history::HistoryEvent::new(
                                &ctx.session_id,
                                &ctx.run_id,
                                ctx.step,
                                history::HistoryKind::TurnCompleted,
                            );
                            event.summary = Some("structured output accepted".to_string());
                            append_history_event(event).await;
                        }
                        after_turn_guard.run().await;
                        return Ok(history.to_vec());
                    }
                    ReturnAction::Abort(e) => {
                        if let Some(ctx) = self.hook_ctx(&deps, iteration_n, &total_usage, &run_id)
                        {
                            let mut event = history::HistoryEvent::new(
                                &ctx.session_id,
                                &ctx.run_id,
                                ctx.step,
                                history::HistoryKind::TurnErrored,
                            );
                            event.summary = Some(e.to_string());
                            append_history_event(event).await;
                        }
                        after_turn_guard.run().await;
                        return Err(e);
                    }
                }
            }

            // Phase 4 — dispatch this turn's tool calls (the two dedup guards,
            // the work-ledger record, and the convergence-nudge accounting all
            // live in [`run_tool_calls`]).
            let tool_results = self
                .run_tool_calls(
                    &deps,
                    iteration_n,
                    &total_usage,
                    &iter_span,
                    &tx,
                    &tc_order,
                    &tc_starts,
                    &tc_args,
                    &mut call_counts,
                    &mut result_seen,
                    &mut work_ledger,
                    &mut gathering_calls,
                    &run_id,
                )
                .await;

            // Append tool results as user message
            if !tool_results.is_empty() {
                let parts: Vec<Part> = tool_results
                    .into_iter()
                    .map(|(call_id, content)| Part::ToolResult {
                        call_id,
                        content: content.into(),
                    })
                    .collect();
                history.push(Message {
                    role: Role::User,
                    parts,
                });
            }

            // CONVERGENCE NUDGE (once per run, Fix B). A weak local model can
            // loop on redundant gathering — re-reading the same files /
            // re-running the same search under cosmetically varied args, which
            // the signature-keyed repeat guard never dedupes. Once it has
            // gathered enough, push a single reminder to synthesize and return.
            // Injected here, after this iteration's tool-results user message is
            // pushed, so every ToolCall is already paired with a ToolResult.
            // It lands as a trailing user message; providers that disallow two
            // consecutive user turns merge it into the tool-results turn, which
            // is fine — the reminder text still reaches the model. The wording
            // is output-mechanism-neutral ("finish your task", not "write your
            // answer") so the agent that must finish via `_return_output` isn't
            // pushed into a prose-only turn.
            if !convergence_nudged && gathering_calls >= CONVERGENCE_NUDGE_THRESHOLD {
                convergence_nudged = true;
                history.push(Message::user(
                    "You have already gathered a lot of context with read/search \
                     tools. Stop gathering now: synthesize what you have and \
                     finish your task. Only run another tool if it is strictly \
                     required — do not re-read or re-search what you have already \
                     seen.",
                ));
            }
        }

        // Normal end of turn (every `break` above falls through to here): run
        // teardown before returning so it completes deterministically.
        if let (Some(ctx), Some((kind, summary))) = (
            self.hook_ctx(&deps, iteration_n, &total_usage, &run_id),
            terminal_history_event,
        ) {
            let mut event =
                history::HistoryEvent::new(&ctx.session_id, &ctx.run_id, ctx.step, kind);
            event.summary = Some(summary);
            append_history_event(event).await;
        }
        after_turn_guard.run().await;
        Ok(history.to_vec())
    }
}

async fn append_history_event(event: history::HistoryEvent) {
    if event.session_id.is_empty() {
        return;
    }
    let Some(workspace) = capabilities_core::workspace_dirs().into_iter().next() else {
        return;
    };
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) = history::append_event_nofollow(&workspace, &event) {
            tracing::warn!(error = %error, "failed to append session history event");
        }
    })
    .await;
}

fn spawn_history_append(event: history::HistoryEvent) {
    if event.session_id.is_empty() {
        return;
    }
    let Some(workspace) = capabilities_core::workspace_dirs().into_iter().next() else {
        return;
    };
    tokio::spawn(async move {
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(error) = history::append_event_nofollow(&workspace, &event) {
                tracing::warn!(error = %error, "failed to append cancelled history event");
            }
        })
        .await;
    });
}

fn truncate_for_history(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

/// A compact, bounded log of the ACTIONS a single run has already taken —
/// which tools were dispatched with which (digested) arguments and what each
/// returned, summarized. It exists so a weak model, on each iteration, can see
/// that re-reading a file or re-running a search it already ran would produce
/// nothing new (Fix D). It records only what the run-loop already knows from
/// dispatched tool calls and their result envelopes — it holds NO semantic
/// facts, only a manifest of work done.
///
/// Bounded by construction: at most [`WORK_LEDGER_MAX_ENTRIES`] lines, each at
/// most [`WORK_LEDGER_MAX_LINE`] chars, deduplicated on the normalized
/// (tool, arg-digest) key so trivially-varied arguments that returned the same
/// summary collapse to one line. Lives only for the duration of one
/// [`Agent::run_loop`]; it is injected into each request's transient tail
/// context and is never stored in `history`.
#[derive(Default)]
struct WorkLedger {
    /// Insertion-ordered (key, line) pairs. `key` is the dedup signature
    /// (`name\0<arg-digest>`); `line` is the human-readable action summary the
    /// model sees. A `Vec` (not a map) keeps recency order for the cap and for
    /// rendering — the ledger is tiny, so linear lookup is fine.
    entries: Vec<(String, String)>,
}

impl WorkLedger {
    /// Record one completed tool call. `name` is the tool, `args_digest` is the
    /// raw args string (reused from the dispatch loop; `normalize_arg_digest`
    /// trims and canonicalizes it internally), and `result` is the tool's JSON
    /// envelope. Error envelopes are skipped (a
    /// failed call is not "work done" worth deduping against), as is
    /// `_return_output` (never a gather action). Re-recording the same
    /// normalized (name, digest) key is a no-op, so repeated/near-repeated
    /// calls don't grow the ledger.
    fn record(&mut self, name: &str, args_digest: &str, result: &str) {
        // The structured-output finish tool is terminal (handled before tool
        // dispatch), so it never reaches here in practice; skip defensively.
        if name == "_return_output" {
            return;
        }
        // Skip error envelopes: a failed call is not work worth deduping.
        let Some(summary) = envelope_summary(result) else {
            return;
        };
        let digest = normalize_arg_digest(args_digest);
        let key = format!("{name}\u{0}{digest}");
        if self.entries.iter().any(|(k, _)| k == &key) {
            return;
        }
        let mut line = if digest.is_empty() {
            format!("{name} -> {summary}")
        } else {
            format!("{name}({digest}) -> {summary}")
        };
        if line.chars().count() > WORK_LEDGER_MAX_LINE {
            line = line.chars().take(WORK_LEDGER_MAX_LINE).collect::<String>() + "…";
        }
        self.entries.push((key, line));
        // Drop the oldest once over the cap so the injected reminder stays small.
        if self.entries.len() > WORK_LEDGER_MAX_ENTRIES {
            self.entries.remove(0);
        }
    }

    /// Render the ledger as a transient context fragment, or `None` when empty. The
    /// phrasing is deliberately blunt for a weak model: these actions are done,
    /// reuse the results rather than re-running.
    fn render(&self) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        let mut out = String::from(
            "Already done this run (do NOT repeat these — the results will not change; \
             reuse them or take a different step):",
        );
        for (_, line) in &self.entries {
            out.push_str("\n- ");
            out.push_str(line);
        }
        Some(out)
    }
}

/// Compact a raw args string for the ledger: canonicalize and clamp so the
/// dedup key and the rendered line stay small. This is the arg-variation
/// defense — `repo_map(.)` and `repo_map( . )` differ only in JSON formatting,
/// so re-serializing the parsed value collapses them to the same digest and
/// they share one ledger line. Non-JSON args fall back to whitespace-collapse.
fn normalize_arg_digest(args: &str) -> String {
    let trimmed = args.trim();
    // `{}` / empty object => no-arg call; show nothing.
    if trimmed.is_empty() || trimmed == "{}" {
        return String::new();
    }
    let canonical = serde_json::from_str::<serde_json::Value>(trimmed).map_or_else(
        |_| trimmed.split_whitespace().collect::<Vec<_>>().join(" "),
        |v| v.to_string(),
    );
    let max = 48;
    if canonical.chars().count() > max {
        canonical.chars().take(max).collect::<String>() + "…"
    } else {
        canonical
    }
}

/// Pull the short human summary from a tool-result envelope for the ledger.
/// Returns `None` for error envelopes (an `error` field present, or no
/// `summary`/`code` at all) so failed or non-envelope calls aren't logged as
/// completed work.
fn envelope_summary(result: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(result).ok()?;
    if v.get("error").is_some() {
        return None;
    }
    if let Some(s) = v.get("summary").and_then(|s| s.as_str()) {
        return Some(s.to_string());
    }
    // No `summary` but a non-error envelope (e.g. a bare code/ok): record a
    // minimal marker so the action still shows as done.
    if v.get("code").is_some() {
        return Some("ok".to_string());
    }
    None
}

/// Build the message list for a single model request: the base system prompt
/// (when set), followed by the frozen prefix and current-turn tail.
///
/// The system prompt is injected only into this disposable request copy and is
/// never stored in either part of [`TurnHistory`].
fn request_messages(system_prompt: &str, prefix: &[Message], tail: &[Message]) -> Vec<Message> {
    let include_system = !system_prompt.is_empty();
    let mut out = Vec::with_capacity(prefix.len() + tail.len() + usize::from(include_system));
    if include_system {
        out.push(Message::system(system_prompt.to_string()));
    }
    out.extend_from_slice(prefix);
    out.extend_from_slice(tail);
    out
}

/// Run a capability lifecycle-hook future, isolating a panic. The hooks run
/// outside [`Agent::call_tool`]'s `catch_unwind`, so without this a panicking
/// hook would unwind the run-loop task, drop the event channel, and surface as
/// a *clean* end-of-turn with no error (the C6 hazard `call_tool` already
/// guards against). Here a panic is warn-logged and the hook treated as a
/// no-op: `Some(output)` on success, `None` on panic. Callers pick a fail-safe
/// default for `None` (a gate abstains → the writable-tool backstop denies; a
/// validator accepts; a `before_turn` aborts the turn).
async fn catch_hook<T>(
    fut: impl std::future::Future<Output = T>,
    cap_name: &str,
    hook: &str,
) -> Option<T> {
    use futures::FutureExt;
    match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
        Ok(v) => Some(v),
        Err(p) => {
            tracing::warn!(
                capability = cap_name,
                hook,
                panic = %panic_message(&*p),
                "capability lifecycle hook panicked; treating as no-op"
            );
            None
        }
    }
}

/// Best-effort extraction of a human-readable message from a caught panic
/// payload. `panic!("…")` and `assert!`/`unwrap` produce either `&str` or
/// `String`; anything else we can't render, so report the type opaquely.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// Serialize an error message as the `{"error": "<msg>"}` JSON envelope the
/// model receives in place of a tool result, so a failure/refusal feeds back
/// as structured data it can adapt to.
fn error_result(msg: impl Into<String>) -> String {
    serde_json::json!({ "error": msg.into() }).to_string()
}

/// Reduce a tool-result envelope to the fields the UI renders — `code`,
/// `summary`, `error`, plus `data` (the CLI's rich renderers, e.g. the diff
/// frame for `edit`/`write`, read the structured payload) — and re-serialize
/// as JSON.
///
/// Tool handlers return a JSON envelope of the shape
/// `{"code": ..., "summary": ..., "data": {…}, "error": "…"?}`. Re-building a
/// clean object — rather than truncating the *raw* JSON (the previous
/// approach, which often sliced mid-string into un-parseable JSON) — keeps the
/// `AgentEvent::ToolEnd` payload always parseable on the UI side. Falls back to
/// the raw string (lossy truncated) when the envelope isn't well-formed JSON —
/// e.g. an external tool that returns plain text.
fn display_envelope(result: &str) -> String {
    use serde_json::{json, Value};
    let Ok(v) = serde_json::from_str::<Value>(result) else {
        return result.chars().take(500).collect();
    };
    let mut out = serde_json::Map::new();
    if let Some(code) = v.get("code").cloned() {
        out.insert("code".into(), code);
    }
    if let Some(summary) = v.get("summary").cloned() {
        out.insert("summary".into(), summary);
    }
    if let Some(error) = v.get("error").cloned() {
        out.insert("error".into(), error);
    }
    // Pass through `data` too — the CLI's rich renderers (currently the
    // diff frame for `edit`/`write`) need the structured payload, not
    // just the summary line. Other tools' summary rendering only reads
    // `summary`/`error`, so they're unaffected. The `data` payload can
    // be large (a few hundred KiB for big edits) but the event channel
    // handles that fine — the previous "ChannelEvents shouldn't carry
    // that much weight" guard was over-cautious and broke any UI
    // feature that needed to look beyond the summary line.
    if let Some(data) = v.get("data").cloned() {
        out.insert("data".into(), data);
    }
    if out.is_empty() {
        // Envelope didn't carry any of our display fields — pass the
        // original through (still truncated, like before) so the UI
        // can fall back to its raw-text path.
        return result.chars().take(500).collect();
    }
    serde_json::to_string(&Value::Object(out)).unwrap_or_else(|_| json!({}).to_string())
}

#[cfg(test)]
mod tests;
