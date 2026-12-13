//! Where a capability acts on a run: [`Hooks`], which names the hook traits a capability
//! implements, and five of those traits. The other two are [`SlashCommands`] and [`Lifecycle`].

use async_trait::async_trait;
use serde_json::Value;

use crate::{CapabilityContext, Lifecycle, OutputVerdict, RequestEdit, SlashCommands, ToolGate};

// The agent run loop fires hooks at fixed points in a turn, in the order
// documented under "Hook ordering" below, through the hook traits a
// capability names in `Capability::hooks`. Each trait method is defaulted, so
// a capability implements only those it cares about. The naming is a strict
// `before_`/`after_` convention keyed to the three nested scopes
// (turn → request → tool), so a hook's position in the turn is unambiguous.

/// The hook traits a capability implements, each named so the dispatcher
/// asks it ([`Capability::hooks`](crate::Capability::hooks)). A group left
/// `None` is not asked: its trait's defaults stand. A capability names its own:
/// `Hooks { results: Some(self), finish: Some(self), ..Hooks::none() }`.
///
/// # Hook ordering
///
/// Every hook is fired by one dispatcher (`agent::CapabilitySet`), which
/// owns the policy below. Registration order (the order capabilities are
/// discovered and handed to the agent) is the only order in which hooks run
/// one after another; no capability can reorder itself or its peers. Every
/// hook in the table is panic-isolated: a panic is caught, logged, and
/// treated as the fail-safe value in the last column.
///
/// | Hook | Order | How results combine | A panic counts as |
/// |---|---|---|---|
/// | [`before_turn`](TurnHooks::before_turn) | registration | first `Err` aborts the turn; later capabilities are not started | `Err` |
/// | [`before_request`](RequestHooks::before_request) | registration | pipeline: each edits the same working copy and sees earlier edits | no-op |
/// | [`before_tool`](ToolGates::before_tool), [`before_tool_interactive`](ToolGates::before_tool_interactive), [`before_tool_egress`](ToolGates::before_tool_egress) | phase, then registration | all capabilities finish one phase before the next starts; the first `Deny` or `Defer` wins and stops every phase (`Defer` ends the run with the call deferred; nothing after it in the batch runs or is gated, and each later call is listed with it, except one the caller denied, which gets its refusal); `Allow` authorizes; egress runs only for read-only or authorized calls; if nobody decides, read-only runs and writable is denied; when any `before_tool` gate changed the arguments, the whole `before_tool` phase runs once more on the new ones, and a change in that second pass denies the call | `Deny` (the gate failed; the call does not run) |
/// | [`after_tool`](ToolResultHooks::after_tool) | registration | pipeline over the same result | no-op |
/// | [`tool_hooks_skip`](ToolGates::tool_hooks_skip) | registration | any `true` leaves a `bash` line that only reads a file as the model made it; asked once per such call, before it is rerouted to `read` | `true` (not rerouted) |
/// | [`before_finish`](FinishHooks::before_finish) | registration | first `Retry` wins; later validators are not asked | `Accept` |
/// | [`after_finish`](FinishHooks::after_finish) | registration | pipeline over the accepted text answer, after every `before_finish` | no-op |
/// | [`finish_note`](FinishHooks::finish_note) | registration | each note is added under the accepted text answer, after every `after_finish`, as text the answer streams | no note |
/// | [`after_turn`](TurnHooks::after_turn) | **reverse** registration | every capability runs exactly once, on every exit path | no-op |
/// | [`reset_session`](Lifecycle::reset_session), [`shutdown`](Lifecycle::shutdown) | concurrent | each bounded by a 20 s deadline; a timeout cancels that hook only; `reset_session` is told its [`SessionSource`](crate::SessionSource), `shutdown` its [`SessionEndReason`](crate::SessionEndReason) | no-op |
/// | [`slash_commands`](SlashCommands::slash_commands), [`dynamic_slash_commands`](SlashCommands::dynamic_slash_commands) | registration | concatenated, every static listing before every dynamic one; also consulted to route a verb | no commands |
/// | [`handle_slash`](SlashCommands::handle_slash) | one target | a static verb on any capability beats every dynamic verb; otherwise first registered wins | an error naming the capability and verb |
/// | [`status_rows`](crate::Capability::status_rows) | registration | concatenated into one `/status` section | no rows |
/// | [`live_settings`](crate::Capability::live_settings) | registration | concatenated; the first declaration of a name owns it | no settings |
#[derive(Clone, Copy)]
pub struct Hooks<'a> {
    /// [`TurnHooks`]: `before_turn`, `after_turn`.
    pub turn: Option<&'a dyn TurnHooks>,
    /// [`RequestHooks`]: `before_request`.
    pub request: Option<&'a dyn RequestHooks>,
    /// [`ToolGates`]: `before_tool`, `before_tool_interactive`,
    /// `before_tool_egress`, `tool_hooks_skip`.
    pub gates: Option<&'a dyn ToolGates>,
    /// [`ToolResultHooks`]: `after_tool`.
    pub results: Option<&'a dyn ToolResultHooks>,
    /// [`FinishHooks`]: `before_finish`, `after_finish`, `finish_note`.
    pub finish: Option<&'a dyn FinishHooks>,
    /// [`SlashCommands`]: `slash_commands`, `dynamic_slash_commands`,
    /// `handle_slash`.
    pub slash: Option<&'a dyn SlashCommands>,
    /// [`Lifecycle`]: `reset_session`, `shutdown`.
    pub lifecycle: Option<&'a dyn Lifecycle>,
}

impl Hooks<'_> {
    /// No hook trait named.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            turn: None,
            request: None,
            gates: None,
            results: None,
            finish: None,
            slash: None,
            lifecycle: None,
        }
    }

    /// The names of the groups named, in field order.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        [
            ("turn", self.turn.is_some()),
            ("request", self.request.is_some()),
            ("gates", self.gates.is_some()),
            ("results", self.results.is_some()),
            ("finish", self.finish.is_some()),
            ("slash", self.slash.is_some()),
            ("lifecycle", self.lifecycle.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, named)| named.then_some(name))
        .collect()
    }
}

/// Why a [`TurnHooks::before_turn`] aborted the turn, in the words the turn's
/// error carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnAbort {
    /// What went wrong.
    pub reason: String,
}

impl From<String> for TurnAbort {
    fn from(reason: String) -> Self {
        Self { reason }
    }
}

impl From<&str> for TurnAbort {
    fn from(reason: &str) -> Self {
        Self {
            reason: reason.to_string(),
        }
    }
}

/// The turn's two ends: what a capability opens before the turn's first model
/// request and tears down when the turn ends.
#[async_trait]
pub trait TurnHooks: Send + Sync {
    /// Open per-turn resources before the first model request of the turn
    /// (a network/MCP/sandbox session, an HTTP pool). Returning `Err` aborts
    /// the turn cleanly instead of letting every tool error lazily. Paired with
    /// [`Self::after_turn`]. Default: no-op.
    async fn before_turn(&self, _ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        Ok(())
    }

    /// Tear down what [`Self::before_turn`] opened. Capabilities are torn
    /// down in reverse registration order, mirroring `before_turn`. Runs on EVERY
    /// turn-exit path — normal completion, error, and task cancellation —
    /// exactly once per turn, including a turn whose `before_turn` failed
    /// partway, so it must tolerate finding nothing to tear down. Cancellation registers
    /// the hook with the run's cleanup tracker; the agent awaits that boundary
    /// before starting another turn or shutting capabilities down. Scope
    /// per-turn resources by the supplied turn/session identity. Default:
    /// no-op.
    async fn after_turn(&self, _ctx: &CapabilityContext) {}
}

/// What is sent to the model on each request.
#[async_trait]
pub trait RequestHooks: Send + Sync {
    /// Edit the messages / system text / tool list sent to the model for THIS
    /// request, through the bounded [`RequestEdit`] facade — a throwaway
    /// per-request working copy, never the durable history. Runs before every
    /// model request, so it is re-evaluated each iteration: the home for
    /// per-turn prompt injection, per-step tool filtering, transient
    /// request-copy trimming, and outgoing redaction.
    ///
    /// Durable compaction — rewriting the *stored* conversation — is NOT done
    /// here (edits to the working copy are discarded after the request). It goes
    /// through the capability-owned [`HistoryMaintainer`](crate::HistoryMaintainer)
    /// resource, which rewrites the session-memory store. Keeping this hook request-only
    /// is also what makes a dry run (e.g. `/context`) safe. Default: no-op.
    async fn before_request(&self, _ctx: &CapabilityContext, _edit: &mut RequestEdit<'_>) {}
}

/// The gates a tool call passes before it runs.
#[async_trait]
pub trait ToolGates: Send + Sync {
    /// Pure gate phase for a tool call before it is dispatched: inspect it,
    /// rewrite its `args` in place, or veto it without prompting or making
    /// network calls. Every capability sees every call (it self-filters by
    /// `name`); the run loop combines the [`ToolGate`] verdicts. Receives the
    /// tool's `read_only` bit so a gate can decide without its own tool registry.
    /// Default: [`ToolGate::Proceed`] (abstain).
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut Value,
    ) -> ToolGate {
        ToolGate::Proceed
    }

    /// Interactive approval gate phase. Runs only after every pure gate has
    /// abstained or allowed, so deterministic denies can block a call before
    /// the user is prompted. A gate that needs the user and finds no channel
    /// to reach them answers [`ToolGate::Defer`]; in a resumed run the
    /// caller's answer arrives as [`CallScope::decision`](crate::CallScope::decision).
    /// Default: [`ToolGate::Proceed`] (abstain).
    async fn before_tool_interactive(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut Value,
    ) -> ToolGate {
        ToolGate::Proceed
    }

    /// Egress gate phase. Runs after a read-only call has passed pure gates, or
    /// after a writable call has been authorized by the interactive phase.
    /// Network-backed checks that should never preempt deterministic local
    /// denies belong here. Default: [`ToolGate::Proceed`] (abstain).
    async fn before_tool_egress(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        _args: &mut Value,
    ) -> ToolGate {
        ToolGate::Proceed
    }

    /// Whether a call the harness would send to the tool `to` in place of the
    /// tool `from` (a `bash` line that only reads one file, served by `read`)
    /// would miss a tool hook of this capability that the call as the model
    /// made it would meet: a hook that is asked about `from` and not about
    /// `to` (a plugin's `matcher: "bash"` guarding shell lines). The harness
    /// then leaves the call as the model made it. Default: `false`, no tool
    /// hook of this capability tells the two apart.
    async fn tool_hooks_skip(&self, _ctx: &CapabilityContext, _from: &str, _to: &str) -> bool {
        false
    }
}

/// What a tool's result says before the model reads it.
#[async_trait]
pub trait ToolResultHooks: Send + Sync {
    /// Transform or observe a tool's result before it enters history and the
    /// model's next turn (redact secrets, attach provenance, summarize a large
    /// body, or accumulate an evidence ledger of what the run has observed).
    /// Receives the *effective* `args` the tool ran with (after any
    /// `before_tool` rewrite) so a grounding/observation hook can correlate the
    /// call's inputs with its result without re-parsing the envelope. Mutate
    /// `result` in place to annotate it; this hook cannot veto (use
    /// [`ToolGates::before_tool`] to block, [`FinishHooks::before_finish`] to
    /// bounce the final answer). Default: no-op.
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _args: &Value,
        _result: &mut String,
    ) {
    }
}

/// The final answer: whether it stands, how it is tidied, and what is noted
/// under it.
#[async_trait]
pub trait FinishHooks: Send + Sync {
    /// Validate the final answer before the turn is allowed to finish.
    /// [`OutputVerdict::Retry`] sends the model back for another pass (bounded
    /// by a per-run budget in the loop). Default: [`OutputVerdict::Accept`].
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        OutputVerdict::Accept
    }

    /// Tidy the final text answer once it is accepted: after every
    /// [`Self::before_finish`] (and the run loop's stall checks) has
    /// judged the raw reply, never before. Mutate `answer` in place; what it
    /// leaves is the run's output and the answer a session saves. It cannot
    /// veto. A structured (`_return_output`) answer is data and never reaches
    /// it. Default: no-op.
    async fn after_finish(&self, _ctx: &CapabilityContext, _answer: &mut String) {}

    /// A note the harness adds under the accepted text answer, in its own
    /// words: `answer` is the answer as [`Self::after_finish`] left it,
    /// and what this returns goes after it, on a paragraph of its own, in the
    /// streamed text and in the output the session saves, so the person reads
    /// it where the answer ends. It runs after every `after_finish`, so no
    /// tidy pass or plugin can rewrite it, and it cannot veto or change the
    /// answer. For what the answer should not be left saying and that the
    /// model has already been asked about (a check that bounces once and then
    /// lets the answer stand). A structured answer never reaches it. Default:
    /// no note.
    async fn finish_note(&self, _ctx: &CapabilityContext, _answer: &str) -> Option<String> {
        None
    }
}
