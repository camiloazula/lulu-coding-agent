# GUIDELINES.md

`LULU - Local Coding Agent` (`lulu`) is a local, offline-first coding agent
written in Rust. One flat agent runs a tool-using model loop, and functionality
is plugged in as **capabilities**. The core loop must work with no network;
networked features degrade gracefully and never block the offline path.

This file captures only what the code and `cargo`/`clippy` cannot tell you.
For generic Rust idioms, defer to standard references or whatever Rust guidance
your tooling provides; **the rules here win on any conflict.**

## Commands

Before every push, run the full gate and require it to exit successfully. Do
not push code while any verification step is failing:

```
just verify     # = format-check + lint + test  (this is the CI gate)
```

Individually:
- `just format` - format (`cargo fmt --all`); `just format-check` is the CI check.
- `just lint` - the clippy gate (`cargo lint`, the single source of truth for clippy).
- `just test` - `cargo test --workspace --all-features --locked`, exactly as CI runs it.
- The toolchain is pinned in `rust-toolchain.toml` to the version CI uses, so clippy
  verdicts match. Bump it together with the `RUSTUP_TOOLCHAIN` values in
  `.github/workflows/ci.yml` and `.github/workflows/coverage.yml`.
- `cargo run -p lulu` - run the agent (the `lulu` binary lives in `crates/cli`).

**Verify locally: GitHub CI does not run while the repository is private.**
The GitHub Actions budget is exhausted, so CI jobs never start and their checks
stay failed or pending. Those checks say nothing about the code: ignore them,
and never wait on them or retry them. Before opening or updating a PR, run
every gate locally and paste the results into the PR description:

```
just verify     # format, lint, test
just deny       # licences, bans, sources, RustSec advisories
just coverage   # line coverage, floor 70% (never lower it)
just msrv       # cargo check on MSRV 1.95
```

This applies until the repository is public or the budget is restored; then
CI becomes the gate again.

Edition 2021, resolver 2, **MSRV 1.95** (`clippy.toml`) - do not use newer APIs.

## Architecture

Cargo workspace under `crates/`. The seam to understand first is
**agent -> capabilities**:

- `model` - provider-agnostic abstraction (`Model` trait, `Message`/`Part`/`Tool`, streaming). No vendor code.
- `providers` - two backends, **`anthropic`** and **`openai`**, each speaking HTTP with a `base_url` override, so local servers such as Ollama, llama.cpp, and vLLM run through the OpenAI-compatible endpoint. `InstrumentedModel` adds telemetry at resolve time.
- `agent` - the agent, in four layers, outermost first. Frontends import this crate and nothing below it for driving turns.
  - `session.rs` - the session layer and the type frontends talk to: `agent::Agent` takes `AgentOp`s in and emits `AgentEvent`s out (`Agent::new(bundle).start()` returns the op sender, the event receiver, and an `AgentTask` with an out-of-band shutdown lane). It is the operation queue in front of one bundle: cancellation, event encoding, the inline approval route, model and config switching, shutdown ordering. It holds no session and no conversation: every op that touches a conversation (`Chat`, `Compact`, `ContextReport`, `Slash`) names it by session id, and the bundle derives that session's capability context from the id (`AgentBundle::session_context`) and loads and saves its transcript.
  - `conversation.rs` - the bundle's conversation layer: it loads a session's transcript, runs a turn over it (`AgentBundle::run_turn`), records the durable pair (`record_turn`, `save_turn`), measures the context gauge, and prepares compaction passes.
  - `bundle.rs` - assembles the runner and the capabilities into an `AgentBundle`.
  - `runtime.rs` - the run loop: `Runner`/`RunnerBuilder` + `run_loop` (turn loop, tool dispatch, structured-output repair), streaming `RunEvent`s; `Runner::resume` continues a deferred run.
- `sessions` - the file backend of `capability-memory` (transcript JSON under `~/.lulu/sessions`). Nothing else may depend on it.
- `capabilities-core` - the `Capability` trait, lifecycle hooks, the `Slot` exclusivity mechanism, `CapabilityContext`, the global registry. **Must not depend on `agent`.**
- `capability-*` - pluggable features: `permission` (`Slot("approval")`, the gate authority), `profile` (agent convention selection for instructions + skills), `io` (`Slot("io")` - local FS/shell backend; its `search` module hosts the local ast-grep and ripgrep search), `code` (thin repo_map/ast_search surface over `io`), `browser`, `web-search-{ddg,exa,tavily}` (`Slot("web-search")` - one search backend active; pick in `/capabilities`), `web-fetch`, `thinking`, `compaction`, `redaction`, `workspace-context`, `memory` (Mandatory; owns session identity, the transcript store, and the on-disk session layout, and recalls spills and task state per request), `vision`, `skills`, `mcp`, `tool-search`, `grounding`.
- `cli` - the `lulu` TUI (ratatui/crossterm) and the `lulu acp` entry point; `registration.rs` registers every capability, in `REGISTRATION_ORDER`. `acp` - the Agent Client Protocol frontend for editors. Both drive `agent::Agent`.
- `examples/http-host` - the stateless host and the reference for a new frontend: `POST /turn` carries the history and a message or decisions, one turn runs on `bundle.runner` with a fresh `AgentBundle::stateless_context`, events stream as SSE, and the run ends with text or deferred calls. It imports only `agent` plus the capabilities it registers (`io`, `permission`). The `agent` crate docs describe this path.
- `config` - the configuration schema and the loader that merges `~/.lulu/config.yaml` with a project's `.lulu/config.yaml`. `secure-storage` - owner-only private files (atomic writes, private appends) under config, transcripts, and logs. `web-search-core` - the `web_search` contract every search backend shares, plus HTTP plumbing for the keyed ones.
- `tool-macro` - the `#[tool]` proc macro. `telemetry` - daily-rolling private log files under `~/.lulu/logs` (pruned after `logger.retention_days`, default 14) and optional OTLP -> MLflow tracing.

## Conventions

- **Add features as capabilities, not as agent edits.** A feature = a `capability-*` crate impl'ing `Capability`; expose tools via the `#[tool]` macro + `Tool::typed`; register it in `crates/cli/src/main.rs`. Permission and compaction are themselves capabilities - follow that pattern.
- **`#[tool]` crates need `serde_json` as a real dependency** - macro expansion uses it even when grep/`machete` only sees test use. Never move it to dev-deps.
- **An enum is the single source of truth for its variants.** No parallel `const` arrays of an enum's values - make the enum authoritative (`ALL`, `as_str`) and key tables by the variant, not magic strings.
- **Provider/tool identity variants are canonical.** Use `model::Provider` and `capabilities_core::ToolIdentity`; key logic on variants, never raw strings.
- **Hook order is the dispatcher's, not the capability's.** `agent::CapabilitySet` fires every hook; the table on the `Capability` trait (`capabilities-core`, "Hook ordering") is the authority and tests pin it. In short: `before_turn`, `before_request`, `after_tool`, and `before_finish` run in registration order (`before_request` and `after_tool` are pipelines over one working copy; the first `before_turn` error or `before_finish` retry wins); `after_turn` runs in **reverse** registration order, exactly once on every exit path; `reset_session` and `shutdown` run concurrently, each under its own deadline; a slash verb has one target. A panicking hook is caught and counts as its fail-safe value. Never loop over capabilities outside the dispatcher. Registration order in `crates/cli/src/registration.rs` still decides the ordered pipelines and a slot's default pick; its tests pin the two dependencies on it (redaction before grounding in `after_tool`, `web-search-ddg` as the default `web-search` pick). A new order dependency gets a pin there.
- **Tool gates run in run-loop phases:** `before_tool` (pure: no prompts, no network) -> `before_tool_interactive` -> `before_tool_egress`. Network-backed checks belong in egress; phase order is control-flow-enforced, not registration order. A gate answers `Allow`, `Deny`, `Proceed` (abstain), or `Defer` (needs a decision this run cannot obtain). The first `Deny` or `Defer` ends the walk.
- **The agent is a pure appender of turn history.** Only mutate the current turn's tail; never mutate the caller-supplied prefix. The system prompt is injected per-request and never stored in history. Every message the run appends is stamped with its `run_id` and, inside a session, its `conversation_id`; the run result returns them as `new_messages`. The bundle's conversation layer records durable cross-turn history as user/final-assistant pairs taken from `new_messages` (ids kept, tool calls/results dropped) and saves them through the memory resource. Between turns the conversation lives only in memory's store; never cache it in the session layer or a frontend, and no session-layer function reads or writes it.
- **Compaction rewrites memory's store.** The `HistoryMaintainer` (the `compaction` capability, a sibling of `memory`) loads the transcript through `SessionMemory`, decides, and saves an accepted rewrite back in one atomic save. The bundle prepares a pass (`AgentBundle::history_maintenance`); the session layer only drives it and relays `Compacted`, and never holds a snapshot or commits a rewrite.
- **Per-session capability state lives in `SessionState` via `CapabilityContext`.** The bundle keeps one per session id (`agent::SessionStates`, carried across rebuilds) and drops them all on `NewSession` and `LoadSession`; process statics are only for live-switch UI knobs (permission mode, thinking level).
- **Capability lifecycle boundaries are awaited and bounded.** `configure` is synchronous and must never block on network/process startup; it may schedule tracked, generation-guarded background discovery. Use async `reset_session` and `shutdown` for resource teardown, and disarm new work before slow awaits. The bundle's capability dispatcher (`agent::CapabilitySet`, reached through `AgentBundle`) logs and cancels a timed-out hook so one broken capability cannot wedge a session boundary or process exit; frontends and the session layer call the bundle, never a capability's lifecycle hook directly. Optional network discovery runs in the background or lazily and must not delay agent construction.
- **Typed singleton resources are exclusive.** At most one loaded capability may contribute workspace roots, code intelligence, a history maintainer, or session memory. Put alternative providers in the same `Slot`; bundle assembly rejects ambiguous contributors.
- **A session has one owner: the memory capability.** Session ids, transcripts, and every session path (spills, artifacts, events journal) come from its `capabilities_core::SessionMemory` resource and its `SessionLayout`; never build a `.lulu/sessions` path by hand. The session layer goes through the bundle (`reserve_session_id`, `open_session`, `clear_session`, the turn methods); frontends list, load for replay, and delete through the resource. Deleting a session removes its transcript and the workspace directory of the workspace it last saved from; another workspace it ran in is cleared by memory's 7-day orphan sweep, and logs are bounded by `logger.retention_days`, not scrubbed per session. A frontend never deletes the session it is talking to while a turn runs (the turn's save would bring it back); deleting it when idle moves the frontend to a fresh session id. A frontend owns which session it is talking to and names it on every op; neither the session layer nor the bundle keeps a "current" session. The session layer's headless `/clear` deletes the named session (a frontend like ACP keeps its id across a clear); the TUI's `/clear` instead starts a new id and keeps the old session.
- **Approvals have two routes through one gate.** Inline: the session layer installs an `ApprovalProvider` that asks the user while the run waits (the terminal's fast path). As data: with no provider the context's default channel defers, the run ends `RunEnd::Deferred` listing the calls, and `Runner::resume` takes the caller's `CallDecision`s (approve, approve with edited arguments, deny with reason) plus the unchanged history. A resume runs the unanswered calls at the end of the history against their original ids, through the same gates, with the decision on `CapabilityContext::call_decision`; the permission capability honours it before any mode logic. A batch stops executing at its first deferred call: no later call in it runs or is gated. A later call the caller denied is answered at once (`denied: {reason}`), and every other later call is listed with the deferred one, so `RunEnd::Deferred` is always exactly the calls the history leaves unanswered, which is what a resume answers. Tool handlers see the decision too (the skills trust check honours it). An `ApproveWith` call runs with the edited arguments, while the history keeps the model's original call next to that result. Never mutate the history to record a decision: the resumed run appends the results as a new message. A host that keeps no session (the caller sends the history on every request) runs each run in `AgentBundle::stateless_context`, whose capability state is fresh and never registered, never in `session_context("")`, which keeps state under the empty id for the life of the process.
- **Weak-model guards are structural, and the bad-model suite pins them.** `runtime/tests/bad_model.rs` runs a scripted model against the real `io`, grounding, and permission capabilities: repeats refused whatever their JSON whitespace, tool calls written as text recovered, shell reads redirected, count claims checked against the search that produced them, gathering bounded. A gathering call (`ToolIdentity::is_gathering_call`, which includes `bash` inspection like `cat` and `grep`) is not a write: it never resets the run's guards. At most `GATHERING_BUDGET` of them run between successful writes. After that, gathering calls are refused and requests stop offering the gathering tools. Grounding's R10 needs a search's count to be complete (`text_search` and `ast_search` report `truncated`) before it rejects a claim above it. Add a case there when a new guard lands. `just dogfood` (`crates/cli/tests/dogfood.rs`, ignored by default) is the manual end-to-end check against a real model.
- **Every frontend shows a turn the same way.** The TUI, ACP and one-shot mode apply the same rules to the same `AgentEvent`s; a change to one lands in all three in one PR, with a test in each (`events/agent_events.rs`, `acp/src/protocol_tests.rs`, the one-shot tests in `cli/src/main.rs`). A rejected draft (`DraftRejected`) is never shown as the answer: the TUI collapses it to a `↻` row, ACP holds answer text until its segment ends and sends the draft as a thought, one-shot keeps it off stdout. The log and journal (`finish_rejected`) record it; http-host forwards it as a frame.
- **Context-budget thresholds come from `capabilities_core::BudgetLadder`.** Never introduce a free-standing fraction constant.
- **Capabilities own their config defaults** (`Capability::default_config`); boot materializes the **global** doc only - never write project-scoped keys back.
- **The structured-output path (`Runner<D, O>`, `_return_output`, the repair ladder) is intentional foundation, not dead code** - exercised only by tests today. Do not delete it as "unused."
- **Decompose by responsibility, not by line count.** The smell is a giant *method* (we split the ~985-line `run_loop`), not a long file. Treat ~500 *production* lines as a soft review trigger; co-located `#[cfg(test)]` modules do not count against it.

## Boundaries

- **No `unsafe`.** `unsafe_code = "forbid"` workspace-wide; there is zero `unsafe` today. Generic unsafe/FFI guidance does not apply to this repo.
- **Only `anthropic` and `openai` providers.** Do not reintroduce other vendor names or local-engine shortcut tables - they were deliberately removed. A provider is only worth adding when its transport is genuinely different. Anything that speaks the OpenAI or Anthropic protocol goes through those two with a `base_url`.
- **Do not re-enable the disabled clippy lints.** `too_many_lines` is intentionally `allow`ed in `Cargo.toml` (large render/handler fns are clearer in one place), as are the other documented per-lint opt-outs. Change them only with a reason.
- **Coverage has a floor, and the seams have wire-level tests.** `just coverage` (cargo-llvm-cov) must stay at or above the floor in `.github/workflows/coverage.yml`, which runs on every push to `main`; raise the floor as coverage lands, never lower it to pass. The ACP server is tested over the wire (`crates/acp/src/protocol_tests.rs`: a scripted agent behind the real handlers, an in-memory duplex transport in front) and end to end (`crates/cli/tests/acp_stdio.rs`: the `lulu acp` binary on stdio against a loopback fake OpenAI server), the fetch path against a loopback fixture server (the SSRF gate has a test-only loopback allowance, nothing else is relaxed), and the configuration panels by drawing into a buffer (`panels/render_tests.rs`, `Frame::for_test`). Add to those harnesses before adding a mock of the piece next to them.
- **`dbg!` / `unimplemented!` / `mem::forget` are `deny`.** `unwrap`/`expect`/`panic` are `warn` in production (idiomatic in tests). Prefer `Result` + `?`; gate a deliberate panic behind `#[allow(clippy::expect_used, reason = "...")]`.
- **tokio features are enumerated, not `full`.** Need a new module? Add its feature to `[workspace.dependencies].tokio`; do not switch to `full`.
- **Permission is fail-safe, never fail-open.** With no approval channel installed a writable call defers (it does not run); a gate outcome other than allowed never reaches tool execution. A tool's empty/zero result is never proof of "absence." The CLI's `!cmd` bang-shell is the user's own action - it runs without an approval gate; do not add one.
- **Redaction is mandatory and final.** `capability-redaction` runs as a serialization-boundary pass over fully assembled requests; never move it back into a peer `before_request` hook. The `agent` -> `capability-redaction` dependency is deliberate.
- **All workspace file traversal goes through `capabilities_core::workspace_fs`.** Never hand-roll symlink handling.

## More Detail

- Agent system prompt + instruction blocks: `crates/agent/src/prompts/SYSTEM_INSTRUCTIONS.md`.
- When an agent gets a convention wrong, add the correction here.
