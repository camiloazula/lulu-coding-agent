# Capability hooks and lifecycle

How a capability plugs into a run: the order its hooks fire in, the phases of
a tool gate, its per-session state and its lifecycle boundaries. The authority
for hook order is the table on `Hooks` (`capabilities-core`, "Hook
ordering"); tests pin it. This page is the summary.

A capability's hooks are the methods of seven hook traits, grouped by when
they fire: `TurnHooks`, `RequestHooks`, `ToolGates`, `ToolResultHooks`,
`FinishHooks`, `SlashCommands` and `Lifecycle`. A capability implements the
ones it needs and names each in `Capability::hooks`
(`Hooks { results: Some(self), ..Hooks::none() }`); a trait it implements and
does not name is never asked. `lulu-sdk`'s tests pin which traits each
capability names, and the architecture test that every trait a capability
crate implements is named in its `hooks`.

What is left on `Capability` itself describes the capability and wires it
up: its name, description and status rows, its tools (and
`tools_generation`), instructions and settings, what it offers the others
(`provide`, below) and takes from them (`bind_resources`), `configure`, and
`hooks`.

## A hook is handed its context in four scopes

Every hook, tool and slash command is handed a `CapabilityContext`, cheap to
clone, whose fields are grouped by how long they hold:

- `session` (`SessionScope`): the session's id, its `SessionState`, the
  workspace folders (`workspace_dirs`), the session memory and the history
  maintainer when a capability offers them, and the transcript's label.
- `run` (`RunScope`): the run's id, its usage and iteration so far, the stop
  reason, the approval channel, the hook status line and whether it is a dry
  run.
- `model` (`ModelScope`): the model the run sends its requests to: its name,
  provider, handle, limits and engine profile.
- `call` (`CallScope`): what the run loop says of one tool call (its id, the
  caller's decision, the guarded arguments, who owns the tool, the name the
  tool has when nothing displaces it (`home`), the progress sink). Every field
  is empty outside a tool call.

A detached context (`CapabilityContext::detached`, for a handler outside the
agent loop: a slash command, a test) has every scope empty, its session state
a private store of its own and an approval channel that defers every request.

## Resources: what one capability offers the others

A capability that offers something the others use (the workspace folders,
code intelligence, the history maintainer, session memory, the working set,
the shell, the plugins' skill roots, MCP servers and tool claims) does it in
`Capability::provide`, one handle per `Resource`. A resource has at most one
owner in a bundle: bundle assembly refuses a second, with an error that names
both, so registration order never chooses between two providers silently.
`build_bundle` and `AgentBundle::new` (a bundle around a runner the caller
built) check every resource, in the same order.
When a bundle is wrong twice, the collision reported is the first in the
assembly's check order (`agent`'s `CHECK_ORDER`: the workspace folders, code
intelligence, the history maintainer, the plugins' skill roots and MCP
servers, session memory, the working set, the shell, the tool claims), then
any other resource in the order it was first offered.

Each capability then reads what it needs in `bind_resources`, from the
`CapabilityResources` the bundle hands every capability: the folders, the
storage, the credentials, the guide scope and the handle of every resource
offered. A capability names another's resource by its trait, never by the
other's crate, so no capability depends on another.

## Hook order is the dispatcher's, not the capability's

`agent::CapabilitySet` fires every hook. Never loop over capabilities outside
the dispatcher.

- `before_turn`, `before_request`, `after_tool`, `before_finish` and
  `after_finish` run in registration order.
  - `before_request`, `after_tool` and `after_finish` are pipelines.
  - The first `before_turn` error wins; the first `before_finish` retry wins.
    Its feedback reaches the model inside lulu's note, never as the user's
    words ([weak-model-guards.md](weak-model-guards.md#a-sent-back-answer-is-lulus-note)).
- `finish_note` runs in registration order after every `after_finish`, on the
  answer they left. Each note it returns is added under the accepted answer on
  a paragraph of its own, as text the answer streams (the screen, the saved
  answer and the output are the same), so no tidy pass or plugin can rewrite
  it. It cannot veto or change the answer; a structured answer never reaches
  it. A panicking one is no note.
- `tool_hooks_skip` is asked once for a `bash` line that only reads one file,
  before the run loop serves it with `read`: any capability that answers `true`
  (a tool hook of its own that `bash` meets and `read` does not, as a plugin's
  `matcher: "bash"`) leaves the line as the model wrote it. A panic counts as
  `true`. The plugins capability answers it from its active hooks' matchers.
- `after_turn` runs in **reverse** registration order, exactly once on every
  exit path.
- `reset_session` and `shutdown` run concurrently, each under its own deadline.
  `reset_session` is told its source (`new`, or `resume` when a saved session
  loads) and `shutdown` its reason (`bundle rebuild` when a rebuild retires the
  capability, else `agent shutdown`).
- A slash verb has one target.
- A panicking hook is caught and counts as its fail-safe value. For a tool gate
  (`before_tool`, `before_tool_interactive`, `before_tool_egress`) that value is
  a `Deny` that says the gate failed: a gate that panicked has not cleared the
  call, so a read-only call does not run past it either.
- So is a panic in the two plain methods a running agent asks between builds.
  `tools_generation` is read before every turn: a read where any capability's
  call panics is unreadable, and an unreadable generation is not stale, so it
  sets off no rebuild. A build that reads it keeps `0` for a panicked read, so
  the first generation read whole after that differs and rebuilds. `provide`
  is read when a frontend asks for the working set or the shell, in
  registration order, and fails closed: the first capability whose `provide`
  panics ends the search with none, even if a later one offers it. The
  session goes on either way. A panic while a bundle is built (in `provide`,
  `tools`, `bind_resources` or `configure`) fails that build instead: a
  rebuild keeps the bundle it had.

Registration order in `sdk/lulu-sdk/src/capabilities.rs` still decides the ordered pipelines. Its tests pin what depends on it: for `after_tool`,
sanitizer, then redaction, then grounding; and `plugins` last. A new
order dependency gets a pin there.

## Tool gates run in run-loop phases

`before_tool` (pure: no prompts, no network), then `before_tool_interactive`,
then `before_tool_egress`. Network-backed checks belong in egress. Phase order
is enforced by the control flow, not by registration order.

Between the pure phase and the interactive one the dispatcher puts one stop
that is not a gate: it asks the tool whether the arguments the pure phase
settled on decode into the tool's argument type (`Tool::check_args`). A call
that does not ends there with `GateOutcome::Undecodable`, the tool's decode
error, so the interactive phase (where the user is asked) and the egress phase
never run for a call that could not run. The pure gates have already judged it,
so a refusal of theirs wins; the stop never allows anything; and a caller's
`Deny` for the call keeps its reason. The outcome is neither a denial nor a
call that ran: the guards that follow a dispatch treat it as neither
([approvals.md](approvals.md#a-call-that-cannot-decode-is-not-asked-about)).

A gate answers `Allow`, `Deny`, `Proceed` (abstain), or `Defer` (it needs a
decision this run cannot obtain). The first `Deny` or `Defer` ends the walk.
How a deferred call is decided is in [approvals.md](approvals.md). A `Deny`
carries the reason the model reads and, from the permission gate, what a guard
found in the call, which the run's records keep
([approvals.md](approvals.md#what-the-records-keep-of-a-refused-call)).

A `before_tool` gate may rewrite the call's arguments. A gate that ran before
the rewrite judged the old ones, so when any gate changed them the dispatcher
runs the whole `before_tool` phase once more, every capability again, on the
new arguments. A change in that second pass denies the call. The phases after
it see the arguments the second pass settled on.
An `Allow` in the first pass does not carry into the second. When the
arguments changed, the run loop tells the frontend
(`AgentEvent::ToolArgsRewritten`) before the interactive phase asks anyone,
and a call the caller already decided (`Approve`, `ApproveWith`) is denied.

## Per-session state lives in `SessionState`

Per-session capability state lives in `SessionState`, reached through
`CapabilityContext`. The bundle keeps one per session id
(`agent::SessionStates`, kept across rebuilds). A boundary drops only its own
session's; `NewSession` drops all.

A shared singleton resource keeps its process in the capability and each
session's hold on it here: the process is the capability's, a session's
handle is its state's, and `reset_session` closes the handles released and stops the
process only when no session holds one (the last to let go does it even when
no boundary follows). A reset never takes away another session's call. A
frontend that leaves a session without ending it (`/resume`) sends
`ResetSession` for the one it leaves, since a load resets only the session it
opens; teardown that belongs to one session goes through its `SessionState`
dropping, never through the hook, which is told no session.

Live settings live there too, never in process statics.
`AgentOp::SetSessionSetting` sets one even mid-turn, like `ApprovalResponse`
and never deferred like `Slash`. A setting is declared by
`Capability::live_settings` or by the SDK: `agent::effort`, `thinking` (per
provider), and `profile`, which `skills` and `workspace-context` read. Setting
one writes no config; a frontend saves the choice as the default next, so a
new session starts with it. When a rebuild changes a setting's default, every
session that never chose that setting keeps the value it ran at
(`SessionStates::keep_unchosen`) and the agent says so
(`AgentEvent::SessionSettingKept`); a session's boundary drops it again and
says so too (`AgentEvent::SessionReset`), so a saved default reaches new
sessions only.

## Lifecycle boundaries are awaited and bounded

- `configure` is synchronous and must never block on network or process
  startup. It may schedule tracked, generation-guarded background discovery.
- A capability whose tools are found after `configure` returned (an MCP
  server's, discovered in the background) says so with `tools_generation`: a
  value that differs whenever the tools it returns would. The bundle keeps the
  value it read just before it collected the tools. Before each turn starts
  (a chat or a retry, never during one) the session compares the two, and if
  they differ it rebuilds the bundle from the config and model it has, so the
  request of that turn carries the new tools and the tool-search catalog lists
  them. The default is `0`: a tool set that never changes costs nothing.
  The value hashes what the tools are, not how often they were found, so a
  discovery that finds the same tools again rebuilds nothing. A rebuild
  changes the start of the request, so the engine's prompt cache starts again
  once, on the turn that brings the new tools.
- Use async `reset_session` and `shutdown` for resource teardown, and disarm
  new work before slow awaits.
- The dispatcher (`agent::CapabilitySet`) logs and cancels a timed-out hook, so
  one broken capability cannot wedge a boundary or an exit.
- Frontends and the session layer call the bundle, never a lifecycle hook
  directly.
