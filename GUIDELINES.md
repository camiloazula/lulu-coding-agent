# GUIDELINES.md

`LULU - Local Coding Agent` (`lulu`) is a local, offline-first coding agent
written in Rust. One flat agent runs a tool-using model loop, and functionality
is plugged in as **capabilities**. The core loop must work with no network;
networked features degrade gracefully and never block the offline path.

This file holds only what the code and `cargo`/`clippy` cannot tell you;
**its rules win on any conflict.**

## Commands

Before every push, run the full gate; never push while any step fails:

```
just verify     # = format-check + lint + test  (this is the CI gate)
```

Individually:
- `just format` - format (`cargo fmt --all`); `just format-check` is the CI check.
- `just lint` - the clippy gate (`cargo lint`, the single source of truth for clippy).
- `just test` - `cargo test --workspace --all-features --locked`, exactly as CI runs it.
- The toolchain is pinned in `rust-toolchain.toml` (CI's version, so clippy agrees);
  bump it with `RUSTUP_TOOLCHAIN` in `.github/workflows/{ci,coverage}.yml`.
- `cargo run -p lulu` - run the agent.

**While the repo is private, CI never runs**: ignore its checks and gate locally with `just verify`, `deny`, `coverage`, `msrv`, pasting the results in the PR.

Edition 2021, resolver 2, **MSRV 1.95** (`clippy.toml`) - do not use newer APIs.

## Architecture

Cargo workspace in `clients/` (`cli`, `acp`), `sdk/` (what a client builds on)
and `capabilities/` (features; folders drop the `capability-` prefix).
`clients/cli/tests/architecture.rs` enforces the layers: `sdk/` uses only
`sdk/`, capabilities never use `agent` or `providers`, nothing but `lulu` uses
a client (`acp`), and nothing in `sdk/` implements `Capability`. The seam to understand first is
**agent -> capabilities**:

- `model` - provider-agnostic abstraction (`Model` trait, `Message`/`Part`/`Tool`, streaming). No vendor code.
- `providers` - the **`anthropic`** and **`openai`** HTTP backends, each with a `base_url` override. `InstrumentedModel` adds telemetry at resolve time. Decoders log every stream piece they skip.
- `agent` - the agent, in four layers, outermost first. Frontends import this crate and nothing below it for driving turns.
  - `session.rs` - the session layer and the type frontends talk to: `agent::Agent` takes `AgentOp`s in and emits `AgentEvent`s out: the op queue in front of one bundle (cancel, inline approvals, model switching, shutdown). It holds no session and no conversation: every op that touches a conversation names it by session id, and the bundle derives that session's capability context from the id (`AgentBundle::session_context`) and loads and saves its transcript.
  - `conversation.rs` - the bundle's conversation layer: it loads a session's transcript, runs a turn over it (`AgentBundle::run_turn`), records the durable pair (`record_turn`, `save_turn`), measures the context gauge, and prepares compaction passes.
  - `bundle.rs` - assembles the runner and the capabilities into an `AgentBundle`.
  - `runtime.rs` - the run loop: `Runner`/`RunnerBuilder` + `run_loop` (turn loop, tool dispatch, structured-output repair), streaming `RunEvent`s; `Runner::resume` continues a deferred run.
- `sessions` - `capability-memory`'s transcript file backend; nothing else may use it.
- `capabilities-core` - the `Capability` trait, lifecycle hooks, `Slot` exclusivity, `CapabilityContext`, `LiveSetting`, the `Registry` (per agent, never global). **Must not depend on `agent`.**
- `capability-*` - pluggable features: `permission` (`Slot("approval")`, the gate authority), `io` (`Slot("io")` - local FS/shell backend and the ast-grep/ripgrep `search` module), `code` (thin repo_map/ast_search surface over `io`), `browser`, `web-search-{ddg,exa,tavily}` (`Slot("web-search")`, picked in `/capabilities`), `web-fetch`, `compaction`, `sanitizer` (tidies tool output and, last, answer prose; never file text, call args or code blocks), `redaction`, `workspace-context`, `memory` (Mandatory; owns session identity, transcripts and the on-disk layout; recalls spills and task state per request), `vision`, `skills`, `mcp`, `tool-search`, `grounding`.
- `cli` - the `lulu` TUI and the `lulu acp` entry point; `registration.rs` builds its `Registry`, in `REGISTRATION_ORDER`. `acp` - the Agent Client Protocol frontend for editors. Both drive `agent::Agent`.
- `examples/http-host` - the stateless host and the reference for a new frontend, built with `Agent::builder()`: `POST /turn` carries the history and a message or decisions, one turn runs on `bundle.runner` with a fresh `AgentBundle::stateless_context`, events stream as SSE, and the run ends with text or deferred calls. It imports only `agent`, `io` and `permission`; the `agent` crate docs describe this path.
- `config` - the config schema, `StorageDirs`, and the loader merging `~/.lulu/config.yaml` with a project's `.lulu/config.yaml`. `secure-storage` - owner-only private files (atomic writes, private appends). `web-search-core` - the `web_search` contract the search backends share, plus HTTP plumbing for the keyed ones.
- `tool-macro` - the `#[tool]` proc macro. `telemetry` - private daily logs and opt-in raw model streams in the directory `init` is given, pruned after `logger.retention_days`, and optional OTLP -> MLflow tracing.

## Conventions

- **Add features as capabilities, not as agent edits.** A feature = a `capability-*` crate impl'ing `Capability`; expose tools via the `#[tool]` macro + `Tool::typed`; register it in `registration.rs`. Permission and compaction are themselves capabilities - follow that pattern.
- **The SDK picks no location.** `Agent::builder()` reads no config file and stores only under the `StorageDirs` it is given (a default `MemoryCapability` follows them); `~/.lulu` (`StorageDirs::lulu_home`) is a client's choice.
- **`#[tool]` crates need `serde_json` as a real dependency** - macro expansion uses it even when `machete` sees only test use; never move it to dev-deps.
- **An enum is the single source of truth for its variants.** No parallel `const` arrays of an enum's values - make the enum authoritative (`ALL`, `as_str`) and key tables by the variant, not magic strings.
- **Provider/tool identity variants are canonical.** Use `model::Provider` and `capabilities_core::ToolIdentity`; key logic on variants, never raw strings.
- **Hook order is the dispatcher's, not the capability's.** `agent::CapabilitySet` fires every hook; the table on the `Capability` trait (`capabilities-core`, "Hook ordering") is the authority and tests pin it. In short: `before_turn`, `before_request`, `after_tool`, `before_finish`, `after_finish` run in registration order (`before_request`, `after_tool` and `after_finish` are pipelines; the first `before_turn` error or `before_finish` retry wins); `after_turn` runs in **reverse** registration order, exactly once on every exit path; `reset_session` and `shutdown` run concurrently, each under its own deadline; a slash verb has one target. A panicking hook is caught and counts as its fail-safe value. Never loop over capabilities outside the dispatcher. Registration order in `registration.rs` still decides the ordered pipelines and a slot's default pick; its tests pin what depends on it (`after_tool`: sanitizer, redaction, then grounding; `web-search-ddg` first). A new order dependency gets a pin there.
- **Tool gates run in run-loop phases:** `before_tool` (pure: no prompts, no network) -> `before_tool_interactive` -> `before_tool_egress`. Network-backed checks belong in egress; phase order is control-flow-enforced, not registration order. A gate answers `Allow`, `Deny`, `Proceed` (abstain), or `Defer` (needs a decision this run cannot obtain). The first `Deny` or `Defer` ends the walk.
- **The agent is a pure appender of turn history.** Only mutate the current turn's tail; never mutate the caller-supplied prefix. The system prompt is injected per-request and never stored in history. Every message the run appends is stamped with its `run_id` and, inside a session, its `conversation_id`; the run result returns them as `new_messages`. The bundle's conversation layer records durable cross-turn history as user/final-assistant pairs taken from `new_messages` (ids kept, tool calls/results dropped) and saves them through the memory resource. Between turns the conversation lives only in memory's store; never cache it in the session layer or a frontend, and no session-layer function reads or writes it.
- **Compaction rewrites memory's store.** The `HistoryMaintainer` (the `compaction` capability, a sibling of `memory`) loads the transcript through `SessionMemory`, decides, and saves an accepted rewrite back in one atomic save. The bundle prepares a pass (`AgentBundle::history_maintenance`); the session layer only drives it and relays `Compacted`, and never holds a snapshot or commits a rewrite.
- **Per-session capability state lives in `SessionState` via `CapabilityContext`.** The bundle keeps one per session id (`agent::SessionStates`, kept across rebuilds); a boundary drops only its session's, `NewSession` all. Live settings live there too, never in process statics: `AgentOp::SetSessionSetting` sets one (declared by `Capability::live_settings` or the SDK: `agent::effort` (per provider) and `profile`, which `skills` and `workspace-context` read) at once, even mid-turn, like `ApprovalResponse`, never deferred like `Slash`; it writes no config.
- **Capability lifecycle boundaries are awaited and bounded.** `configure` is synchronous and must never block on network/process startup; it may schedule tracked, generation-guarded background discovery. Use async `reset_session` and `shutdown` for resource teardown, and disarm new work before slow awaits. The bundle's capability dispatcher (`agent::CapabilitySet`, reached through `AgentBundle`) logs and cancels a timed-out hook so one broken capability cannot wedge a session boundary or process exit; frontends and the session layer call the bundle, never a capability's lifecycle hook directly.
- **Typed singleton resources are exclusive.** At most one loaded capability may contribute workspace roots, code intelligence, a history maintainer, or session memory. Put alternative providers in the same `Slot`; bundle assembly rejects ambiguous contributors.
- **A session has one owner: the memory capability.** Session ids, transcripts, and every session path (spills, artifacts, events journal) come from its `capabilities_core::SessionMemory` resource and its `SessionLayout`; never build a `.lulu/sessions` path by hand. The session layer goes through the bundle (`reserve_session_id`, `open_session`, `clear_session`, the turn methods); frontends list, load for replay, and delete through the resource. Deleting a session removes its transcript and the workspace directory of the workspace it last saved from; other workspaces fall to memory's 7-day orphan sweep; logs are bounded by `logger.retention_days`, not scrubbed per session. A frontend never deletes the session it is talking to while a turn runs (the turn's save would bring it back); deleting it when idle moves the frontend to a fresh session id. A frontend owns which session it is talking to and names it on every op; neither the session layer nor the bundle keeps a "current" session. The session layer's headless `/clear` deletes the named session (a frontend like ACP keeps its id across a clear); the TUI's `/clear` instead starts a new id and keeps the old session.
- **Approvals have two routes through one gate.** Inline: the session layer installs an `ApprovalProvider` that asks the user while the run waits (the terminal's fast path). As data: with no provider the context's default channel defers, the run ends `RunEnd::Deferred` listing the calls, and `Runner::resume` takes the caller's `CallDecision`s (approve, approve with edited arguments, deny with reason) plus the unchanged history. A resume runs the unanswered calls at the end of the history against their original ids, through the same gates, with the decision on `CapabilityContext::call_decision`; the permission capability honours it before any mode logic. A batch stops executing at its first deferred call: no later call in it runs or is gated. A later call the caller denied is answered at once (`denied: {reason}`), and every other later call is listed with the deferred one, so `RunEnd::Deferred` is always exactly the calls the history leaves unanswered, which is what a resume answers. Tool handlers see the decision too (the skills trust check honours it). An `ApproveWith` call runs with the edited arguments, while the history keeps the model's original call next to that result. Never mutate the history to record a decision: the resumed run appends the results as a new message. A host that keeps no session runs each run in `AgentBundle::stateless_context`, whose capability state is fresh and never registered, never in `session_context("")`, which keeps state under the empty id for the life of the process.
- **Weak-model guards are structural, and the bad-model suite pins them.** `runtime/tests/bad_model.rs` runs a scripted model against the real `io`, sanitizer, grounding and permission capabilities (repeats, text tool calls, shell reads, count claims, gathering). An unfinished reply gets one retry (announced action, no call: a nudge, call required; cut off: "continue"; stream broke mid-call: re-sent), then the turn ends `RunEnd::Incomplete`. Any next message resumes an unfinished (incomplete, errored, cancelled) turn: the model sees a journal note and the question instead of it, and must call a tool (`conversation/recovery.rs`); a second stall gives up; `/retry` starts over. A gathering call (`ToolIdentity::is_gathering_call`, including `bash` inspection like `cat`) is not a write: it never resets the run's guards. After `GATHERING_BUDGET` of them with no successful write, they are refused and requests stop offering them. Grounding's R10 needs a search's count to be complete (`text_search` and `ast_search` report `truncated`) before it rejects a claim above it. Add a case there when a new guard lands. `just dogfood` (`clients/cli/tests/dogfood.rs`, ignored by default) is the manual end-to-end check on a real model.
- **Every frontend shows a turn the same way.** The TUI, ACP and one-shot mode apply the same rules to the same `AgentEvent`s; a change to one lands in all three in one PR, with a test in each (`events/agent_events.rs`, `acp/src/protocol_tests.rs`, the one-shot tests in `cli/src/main.rs`). A rejected draft (`DraftRejected`) is never shown as the answer: the TUI collapses it to a `↻` row, ACP holds answer text until its segment ends and sends the draft as a thought, one-shot keeps it off stdout. Nor is an incomplete turn's narration: all three show `TurnIncomplete::notice` (TUI `⚠` row, ACP message, one-shot error), and run `/retry` as `AgentOp::Retry`.
- **Context-budget thresholds come from `capabilities_core::BudgetLadder`.** Never introduce a free-standing fraction constant.
- **Capabilities own their config defaults** (`Capability::default_config`); boot materializes the **global** doc only - never write project-scoped keys back.
- **The structured-output path (`Runner<D, O>`, `_return_output`, the repair ladder) is intentional foundation, not dead code** (only tests use it today); do not delete it.
- **Decompose by responsibility, not line count.** The smell is a giant *method*; ~500 *production* lines (tests excluded) is a soft review trigger.

## Boundaries

- **No `unsafe`.** `unsafe_code = "forbid"` workspace-wide.
- **Only `anthropic` and `openai` providers.** Do not reintroduce other vendor names or local-engine shortcut tables - they were deliberately removed. A provider is only worth adding when its transport is genuinely different. Anything that speaks the OpenAI or Anthropic protocol goes through those two with a `base_url`.
- **Do not re-enable the disabled clippy lints.** The per-lint opt-outs in `Cargo.toml` (such as `too_many_lines`) are deliberate; change one only with a reason.
- **Coverage has a floor, and the seams have wire-level tests.** `just coverage` (cargo-llvm-cov) must stay at or above the floor in `.github/workflows/coverage.yml`, which runs on every push to `main`; raise the floor as coverage lands, never lower it to pass. The ACP server is tested over the wire (`clients/acp/src/protocol_tests.rs`: a scripted agent behind the real handlers, an in-memory duplex transport in front) and end to end (`clients/cli/tests/acp_stdio.rs`: the `lulu acp` binary on stdio against a loopback fake OpenAI server), the fetch path against a loopback fixture server (the SSRF gate has a test-only loopback allowance, nothing else is relaxed), and the configuration panels by drawing into a buffer (`panels/render_tests.rs`, `Frame::for_test`). Add to those harnesses before adding a mock of the piece next to them.
- **`dbg!` / `unimplemented!` / `mem::forget` are `deny`.** `unwrap`/`expect`/`panic` are `warn` in production (idiomatic in tests). Prefer `Result` + `?`; gate a deliberate panic behind `#[allow(clippy::expect_used, reason = "...")]`.
- **tokio features are enumerated, not `full`.** Need a new module? Add its feature to `[workspace.dependencies].tokio`; do not switch to `full`.
- **Permission is fail-safe, never fail-open.** With no approval channel installed a writable call defers (it does not run); a gate outcome other than allowed never reaches tool execution. A tool's empty/zero result is never proof of "absence." The CLI's `!cmd` bang-shell is the user's own action - it runs without an approval gate; do not add one.
- **Redaction is mandatory and final.** `sdk/redaction` scrubs each assembled request at the serialization boundary, not in a `before_request` hook; `agent` -> `redaction` is deliberate. `capability-redaction` is only config and `after_tool`.
- **All workspace file traversal goes through `capabilities_core::workspace_fs`.** Never hand-roll symlink handling.

## More Detail

- Agent system prompt + instruction blocks: `sdk/agent/src/prompts/SYSTEM_INSTRUCTIONS.md`.
- When an agent gets a convention wrong, add the correction here.
