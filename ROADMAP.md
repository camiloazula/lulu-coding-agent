# Architecture roadmap

Agreed 2026-09-24 after a review of the crate structure, the capability
lifecycle, session ownership, and a comparison with Pydantic AI v2. This file
is a plan, not a description of the code; `GUIDELINES.md` remains the
authority for how the code works today. Update the status boxes as PRs land,
and delete a section once its acceptance test is part of CI.

The interactive crate map that motivated this plan is `docs/crates-tree.html`
(three views: Cargo dependencies, runtime channels, one turn step by step).

## The goal, as tests

The target is not a rating but seven checks that can be run or observed.

1. **Third frontend.** A new client (for example a web UI over server-sent
   events) is written against the `agent` crate alone. It never imports
   `engine`.
2. **New capability.** A capability with tools, hooks, per-session state, and
   persistence adds code in its own crate plus one registration line in
   `crates/cli/src/registration.rs`. Nothing else changes, except that a
   capability with a live control (a mode, a level, a profile) also gets its
   panel or setting in the frontends that expose it.
3. **Model swap.** Changing provider or model touches nothing above
   `providers`. A scripted bad-model suite (repeated calls, text-shaped tool
   calls, whitespace-varied arguments, fabricated counts) passes in CI.
4. **Session.** One owner. Deleting a session removes its transcript and
   workspace state, and a frontend cannot resurrect the session it is using;
   logs are not per-session and are bounded by `logger.retention_days`. Any
   host can resume a session by ID with no in-process state.
5. **Ordering.** The order in which capabilities receive each hook is written
   on the `Capability` trait and pinned by a test. Where registration order
   still matters (redaction before grounding in `after_tool`, the default
   pick of a slot), the dependency is pinned by a test in
   `crates/cli/src/registration.rs`.
6. **Naming.** Every crate description is one true sentence, and a newcomer
   can place each crate on the map (`docs/crates-tree.html`) from its name and
   description. Names are kept even where they undersell a crate (`sessions`
   is memory's file backend, `secure-storage` is private files).
7. **Dogfood.** Lulu, running the local 3B-active model on this repository,
   answers "which crates keep a long conversation within the model's context
   window" correctly, naming the context budget in `capabilities-core` and
   the compaction capability. (Reworded from "what is the crate for memory
   management", which since PR 4 is rightly answered `capability-memory`.)

## Ground rules

- `main` is PR-only. One PR per row below, each leaving `just verify` green
  and the coverage floor intact.
- Phases run in order. Phase 4 (merging engine into agent) is deliberately
  last: done earlier it would move the leaks inside one crate where they
  hide. Done after phases 1 to 3 it is mechanical renaming.
- Prefer harness mechanisms (guards, result shapes, injected context) over
  prompt wording. The target model ignores prompt rules; it cannot ignore
  structure.

## Findings this plan answers

Each is verified against the code as of 2026-09-24. File references point
at the code that exhibits the finding.

- **Hook dispatch is scattered.** Eleven `for cap in capabilities` loops in
  `crates/agent/src/runtime/` (turn_start, request_cycle, context x2,
  tool_gate x3, tool_result, lifecycle x2) plus three in `bundle.rs`, plus
  the engine's own fan-out. Each loop carries its own policy: gates
  short-circuit on first deny, `before_request` is an ordered pipeline,
  `after_turn` runs in registration order (not reverse), `reset_session` and
  `shutdown` fan out concurrently. None of this is written down.
  `CapabilitySet` (`runtime.rs:265`) is a bare type alias.
- **The engine speaks the `Capability` trait directly.** `reset_session` and
  `shutdown` fan-out (`crates/engine/src/engine.rs:234`, `:270`), slash
  routing (`engine/slash.rs:182`), and a `capability-thinking` import for one
  `/status` row (`status_report.rs:10`). The cli also calls `shutdown` on
  browser and mcp directly (`crates/cli/src/main.rs:664`).
- **A session has no owner.** Transcript in `~/.lulu/sessions/<id>.json`
  (crate `sessions`); spills, artifacts, and the events journal in
  `<workspace>/.lulu/sessions/<id>/` (laid out by `capabilities-core::spill`
  and `::history`); cross-turn history and `SessionState` held in the engine;
  recall injected by `capability-session-context`. Delete removes only the
  transcript.
- **`capability-session-context` is misnamed.** Five of its seven injected
  blocks (date, cwd, git branch, languages, project guide) are workspace
  facts. Only spills and task state are session facts.
- **Approvals are in-process.** The permission gate awaits a oneshot parked
  in `crates/engine/src/approval.rs`. A run cannot be resumed by a client
  that is not co-located.
- **The project guide never reaches the model.** Session-context injects
  `CLAUDE.md` or `AGENTS.md`, both of which are pointers to `GUIDELINES.md`,
  and the guide cap is 4 KB (`capability-session-context/src/context.rs:11`)
  while the guidelines are about 8 KB.
- **Stale descriptions.** `engine`'s Cargo description says "between the TUI
  and agent runtime"; it also serves `acp` and owns sessions, approvals, and
  control operations.
- **One flaky test.** `acp::protocol_tests::a_saved_session_is_listed_and_reopens_with_its_transcript`
  failed once in a full run and passed on rerun and in isolation.

## Phases and PRs

Size: S under a day, M a few days, L about a week, each including tests.

### Phase 1. One seam for capabilities

- [x] **PR 1. Capability dispatcher.** (M)
  Turn `CapabilitySet` into a struct in `crates/agent/src/runtime/` with one
  method per hook and the policy written into each: `before_request` ordered
  pipeline; `gate` three phases, first deny wins, no opinion on a writable
  tool is a deny; `after_tool`, `before_finish`, `before_turn` ordered;
  `after_turn` reverse order, panic-isolated, exactly once; `reset_session`
  and `shutdown` concurrent with the per-capability timeout that currently
  lives in the engine; `slash` verb lookup to one target. Remove the raw
  slice accessor so no new loop can appear. Document the ordering on the
  trait in `capabilities-core`.
  *Accept:* the eleven runtime loops are gone; a test builds two capabilities
  that both edit the request and asserts the order; a test asserts
  `after_turn` reverse order. Check 5 passes.

- [x] **PR 2. Lifecycle behind the bundle.** (M)
  `AgentBundle` exposes `reset_session`, `shutdown`, `slash_commands`,
  `handle_slash`, and `status_rows` (a new hook with a default; the thinking
  capability contributes its effort row). The engine calls those and nothing
  else. Delete the engine's `capability-thinking` import and the cli's
  second `shutdown` path. Update `GUIDELINES.md` where it says the engine
  cancels a timed-out hook (it becomes the bundle).
  *Accept:* `crates/engine/Cargo.toml` lists no `capability-*` dependency;
  `cargo metadata` shows `engine -> agent, capabilities-core (value types
  only), config, model, sessions`.
  *As built:* the cli's second shutdown path was kept on purpose and moved
  onto the dispatcher (`agent::CapabilitySet::from(..).shutdown`): the
  browser and MCP panel handles are live even when those capabilities are
  disabled and absent from the bundle, so the bundle alone cannot tear them
  down. The shutdown hooks are idempotent.

### Phase 2. Memory owns the session

- [x] **PR 3. Rename to workspace-context.** (S)
  `capability-session-context` becomes `capability-workspace-context` and
  keeps date, cwd, branch, languages, and guide. The spill manifest and task
  state blocks move out (into PR 4). Update the crate description and
  `GUIDELINES.md`. The `history_lookup` tool read the same session journal,
  so it was removed with the two blocks; PR 4 rebuilds all three in memory.
  *Accept:* the crate has no reference to session IDs or spill paths.

- [x] **PR 4. `capability-memory`.** (L)
  A mandatory-kind capability with a selectable backend that owns: session
  identity (minting and reservation, moved from `sessions`); the transcript
  store (`sessions` becomes the file backend behind it); the on-disk layout
  for both roots (spill, artifacts, events journal take their paths from
  memory's resource, not from constants in `capabilities-core`); recall
  injection of spills and task state in `before_request`; persistence in
  `after_turn`; new-episode handling in `reset_session`. Frontends list,
  load, and delete through the bundle. Delete removes both roots. The engine
  loses `session_store`, `session_reservation`, and the save-after-turn
  code; it keeps only the in-flight turn.
  *Accept:* check 4 passes; `grep -rn "sessions::" crates/cli crates/acp
  crates/engine` returns nothing; deleting a session in the picker leaves no
  directory under `.lulu/sessions/` for that ID.
  *As built:* persistence goes through memory's resource but is still invoked
  by the engine's record step (`persist_transcript`), because `after_turn`
  sees no messages and runs before the durable pair exists. PR 6 gave the
  turn result `new_messages` but left the call in place; moving it out of the
  engine is PR 8's (no engine function reads or writes history).

- [x] **PR 5. Compaction on memory's store.** (M)
  `capability-compaction` reads and writes history through memory's resource
  instead of the engine's message vector. Decide then whether it folds into
  memory as its consolidation strategy or stays a sibling; either way there
  is one store.
  *Accept:* the engine no longer holds cross-turn history at all.
  *As built:* compaction stays a sibling crate. `HistoryMaintainer::maintain`
  takes only a context that carries the `SessionMemory` handle; the maintainer
  loads the transcript, compacts, and saves the rewrite itself, returning
  `Replaced { before, after }`. `Engine.messages` is gone: each turn loads the
  prefix from the store, and the record step saves the extended conversation
  (still invoked by the engine until PR 6). `/context` and the gauge also read
  the store. Without a memory capability no conversation carries across
  turns.

### Phase 3. Request-shaped runs

- [x] **PR 6. IDs and new messages on every turn.** (M)
  Every message carries `run_id` and `conversation_id`. The turn result
  carries `new_messages`. `EngineOp::Chat` carries the session ID; the
  engine's `session_id` and `session_state` fields go, and the bundle
  derives per-turn context from the ID on the op.
  *Accept:* the engine struct has no session fields; a test resumes a
  conversation by sending a second op with the same ID after a fresh engine
  is constructed.
  *As built:* both ids are optional on `model::Message` and skipped when
  absent, so old transcripts load and unstamped messages keep their shape.
  `TurnHistory` stamps every appended message; `AgentResult::new_messages`
  is the tail. Besides `Chat`, the ops that read or rewrite a conversation
  (`Compact`, `ContextReport`, `Slash`) and the ones that republish its gauge
  (`SetModel`, `ReloadConfig`, `RefreshConfig`) name the session; an empty id
  is a conversation that is neither loaded nor saved. `AdoptSessionId` is
  gone and `ReserveSessionId` only mints. Per-session state is
  `agent::SessionStates` in the bundle, keyed by id, inherited across
  rebuilds, cleared at every session boundary; `AgentBundle::session_context`
  derives the context. The record step still saves in the engine, now taking
  the durable pair from `new_messages` (see PR 4's note). The TUI reserves an
  id through memory before its first turn; ACP keeps a per-thread
  conversation id so `/session load` still redirects the thread. Because an
  editor thread keeps its id, the engine's headless `/clear` now deletes the
  named session; before, the next turn reloaded the pre-clear transcript
  (a regression from PR 5).
  `a_fresh_engine_resumes_a_conversation_from_the_id_on_the_op` is the
  acceptance test.

- [x] **PR 7. Approvals as data.** (L)
  A run may end with a deferred-requests result listing the tool calls that
  need decisions. A follow-up run accepts decisions (approve, approve with
  edited arguments, deny with reason) alongside the history and re-executes
  against the original call IDs. The inline oneshot channel stays as the
  terminal's fast path; both routes go through the same permission gate.
  *Accept:* a test drives an approval round trip with no `ApprovalProvider`
  installed, purely through two runs.
  *As built:* `ToolGate::Defer` and `ApprovalDecision::Defer` are the new
  verdicts, and `DeferredApproval` (defer every request) replaced
  `DeniedApproval` as the detached context's default channel. `AgentResult`
  carries `end: RunEnd<O>` (`Output` or `Deferred(Vec<DeferredCall>)`);
  `Agent::resume` takes `CallDecision`s plus the unchanged history, runs the
  unanswered tool calls at its end, appends their results as a new message,
  and continues the loop. A batch stops executing at its first deferred call;
  the calls after it are only gated, so every call that needs a decision is
  collected in one round. The permission capability honours a decision
  (`CapabilityContext::call_decision`) before read-only and mode logic, so a
  deny holds even in bypass mode. `ApproveWith` arguments replace the model's
  before the pure gates. The engine stays inline-only: it maps a deferred end
  to a turn error, and no engine or ACP op carries decisions (PR 12's host
  uses `agent` directly). `an_approval_round_trips_through_two_runs_with_no_provider`
  is the acceptance test.
  *Revised (#36):* gating the later calls dropped a caller's decision when an
  earlier call deferred again. Now no call behind the first deferred one is
  gated: a caller's `Deny` is answered at once, and every other later call is
  listed, so `RunEnd::Deferred` is always exactly the unanswered calls.

### Phase 4. Engine becomes the adapter base

- [x] **PR 8. Slim the engine.** (M)
  What remains: the operation queue, cancellation, event encoding, approval
  mapping for the inline route, model and config switching, shutdown
  ordering. Rewrite the crate description to say exactly that.
  *Accept:* `crates/engine/src` production lines drop by at least a third
  from 3,938; no function in it reads or writes conversation history.
  *As built:* the record step lives in `agent::conversation`, a conversation
  layer on `AgentBundle`, not in memory's `after_turn` (that hook sees no
  messages and would need a trait change). `run_turn` loads the session's
  transcript and runs the agent; it yields an opaque `SettledTurn`.
  `record_turn` builds the durable pair (with the spill) and measures the
  gauge; `save_turn` saves it separately, so `Done` still precedes
  `SessionSaved`. `record_cancelled_turn`, `context_breakdown`,
  `history_maintenance` (a prepared pass the engine drives and can cancel),
  `reserve_session_id`, `open_session`, `clear_session`, `expand_input`, and
  `status_report` complete the surface. `at_expand`, `stream_filter`,
  `status_report`, and `context_report` moved to `agent`; the engine
  re-exports the three types frontends name, so `cli` and `acp` are
  unchanged. Engine production lines: 2,090 counted as 3,938 was (files
  under `crates/engine/src` minus `tests.rs` files and `tests/`
  directories), 2,086 without inline test modules.

- [x] **PR 9. Merge and rename.** (L)
  Fold the slimmed engine into the `agent` crate as its session layer. The
  public type frontends talk to is `agent::Agent` (ops in, events out). The
  inner turn loop's `Agent<D, O>` becomes `Runner<D, O>`; `AgentEvent`
  becomes `RunEvent`; `EngineOp` and `EngineEvent` become `AgentOp` and
  `AgentEvent`. Purely mechanical after PRs 1 to 8. Rename the io
  capability's internal `engine` module to `search` at the same time.
  *Accept:* `cargo metadata` shows `lulu -> agent` and `acp -> agent` with no
  `engine` crate; `GUIDELINES.md` architecture section rewritten; check 6
  passes.
  *As built:* the session layer is `agent::session` (`session.rs` plus
  `session/`), moved with `git mv`. The rest of the engine's surface was
  renamed with it: `EngineTask` to `AgentTask`, and `EngineErrorSource` to
  `AgentErrorSource`, whose variants are remapped by meaning (run-loop error
  `Agent` to `Run`, load or panic `Engine` to `Agent`, `Cancel` kept). Names
  that said "Agent" but meant the runner follow it: `AgentBuilder` to
  `RunnerBuilder`, `AgentBuildError` to `RunnerBuildError`, `AgentStream` to
  `RunStream`, and the bundle's `agent` field to `runner`. `AgentError`,
  `AgentResult`, `AgentBundle`, and `build_agent` keep their names. The
  engine's tests run as `agent::session::tests` (the old `tests/session.rs`
  is `tests/turns.rs`); test names say "agent" except PR 6's acceptance
  test, which keeps the name its note cites. Frontend vocabulary follows: the cli's
  `events/engine.rs` is `events/agent_events.rs`, and helpers, test names,
  and user-visible messages in `cli` and `acp` say "agent". `agent` and
  `acp` got new one-sentence descriptions; the other crates' descriptions
  are the alongside row's. `docs/crates-tree.html` has no `engine` node and
  its dependency data was regenerated from `cargo metadata`.

### Phase 5. The harness for weak models

- [x] **PR 10. Guide injection that works.** (S)
  When the guide file is short and names another markdown file in the
  workspace root, follow one hop and inject that file. Scale the cap with the
  model's context window, floor 4 KB. Add a ten-line architecture summary to
  this repository's `CLAUDE.md` and `AGENTS.md` above the pointer.
  *Accept:* a test with a pointer guide sees the target's content; on this
  repo the injected block contains the word "compaction".
  *As built:* a guide of at most 2 KB is a pointer; the first bare `*.md`
  name it mentions (other than itself) that reads from the workspace root,
  through `workspace_fs`, is followed. Both are injected, each in its own
  framed section: the pointer keeps the summary, the target follows. The cap
  is `BudgetLadder::guide_bytes` (1/16 of the window at the estimator's
  4 chars per token, floor 4 KB, no ceiling), applied per request from
  `CapabilityContext::context_window`; `configure` now stores guides whole.
  The pointer is capped first and the target gets the rest. `model`'s
  `CHARS_PER_TOKEN` became public for the conversion.
  `a_pointer_guide_injects_the_file_it_names` and
  `this_repository_injects_its_guidelines` are the acceptance tests.
  *Revised (#33):* `GUIDELINES.md` had grown to about 16 KB and was cut at
  the floor. The cap is now 15% of the window (floor 4 KB) and 32 KB when the
  window is unknown, the marker counts inside it, and the repository test
  checks the GUIDELINES section itself at windows 0 and 32k.

- [x] **PR 11. Bad-model suite and dogfood gate.** (M)
  A scripted-model test suite covering: identical calls with varied
  whitespace, text-shaped tool calls in the XML and fenced dialects, reading
  through `bash` instead of `read`, a claimed count that contradicts a tool
  result, thirty gathering calls. A dogfood script that runs the
  memory-management question against a configured local model and checks
  the answer names both crates; run manually and recorded in the PR, not in
  CI (needs a model).
  *Accept:* checks 3 and 7 pass.
  *As built:* the suite is `agent::runtime::tests::bad_model`: a scripted
  model against the real `io`, grounding, and permission capabilities over a
  temporary workspace. Three guards were missing and landed with it:
  - A gathering call (`bash` inspection included) no longer counts as a
    write, so a `cat` stops resetting the repeat guard.
  - `GATHERING_BUDGET` (24, three times the nudge threshold) caps gathering
    calls between successful writes. Past it, gathering calls are refused
    (not counted toward the refused streak), requests drop the gathering
    tools, and a forced `ToolChoice::Required` becomes `Auto`.
  - Grounding R10 now rejects any count claim ("12 matches", "appears 4
    times", "5 `unwrap(` calls") that no search for the pattern supports.
    "10 matches" is no longer read as a zero claim. `text_search` reports
    `truncated`, and a capped count is a floor.

  Left out on purpose: key-order normalisation of the repeat signature,
  whitespace inside string arguments (it would break `edit` retries that fix
  whitespace), recovery of the `<invoke>` dialect (still nudged), and
  `sed`/`awk` as inspection. The dogfood gate is `just dogfood` (a bash
  script, `scripts/dogfood/run.sh`, until #56 made it the ignored test
  `crates/cli/tests/dogfood.rs`). Check 3 passes. Check 7 did not at first: on 2026-09-25
  against Nemotron 3.5 Lightning 30B-A3B 4-bit it passed 1 of 3 runs, every
  run answering `capability-memory`, which since PR 4 is literally the memory
  crate. The question was reworded (see *Alongside*) and now passes 3 of 3.

### Phase 6. Proof

- [x] **PR 12. A stateless example host.** (M)
  `examples/http-host/`: a minimal server that accepts a message plus
  history, runs one turn through `agent` alone, streams events, ends with
  either text or deferred approvals, and resumes on the next request. No
  `engine` import (no such crate by then), no session state in the process.
  *Accept:* check 1 passes, built by reading only the `agent` crate docs.
  *As built:* `http-host` is a workspace member with no new third-party
  dependencies: hand-written HTTP/1.1 and SSE on a tokio `TcpListener`.
  `POST /turn` takes `{history, message}` or `{history, decisions}`. It
  streams progress frames and ends with exactly one `output`, `deferred`, or
  `error` frame; `output` and `deferred` carry `AgentResult::messages` as
  the history to send back.
  - **Dependencies.** The host imports only `agent` plus the capabilities it
    registers (`capability-io` and `capability-permission`), just as `cli`'s
    `main.rs` registers its own.
  - **What `agent` gained.**
    - `//!` crate docs that describe the three ways in, with a compiled
      `no_run` example of the stateless path.
    - Re-exports of `Message`, `Part`, `Role`, `Usage`, `ModelRef`, and
      `Registry`, so the host needs no `model` or `capabilities-core`
      import.
    - `AgentBundle::stateless_context`, whose capability state is fresh and
      never registered. `session_context("")` would have kept state under
      the empty id for the life of the process.
  - **Acceptance test.**
    `tests::a_deferred_write_resumes_on_a_freshly_started_host` defers a real
    `write` on one host and resumes it with an approval on a second,
    separately built host.
  - **Not updated.** `docs/crates-tree.html` does not show the example.

### Alongside, any time

- [x] Fix the flaky ACP session-listing test (race between save and list in
  the harness).
  *As built:* not a save/list race. The harness's `TempDir` was named by pid
  and clock only, and macOS reports microseconds, so two tests starting
  together shared a directory and the first to finish deleted it (`io: No
  such file or directory`). A per-process sequence number fixes it, as
  `capability-io`'s state tests already did; `read.rs`'s tests had the same
  helper and got the same fix. Under parallel load the test failed 3 of 40
  runs before and 0 of 120 after.
- [x] Refresh every crate's Cargo description to one true sentence.
  *As built:* every description now says what the crate does, checked
  against its code; the "for LULU - Local Coding Agent" tails and the stale
  `Slot("web")` (the slot is `web-search`) are gone.
- [x] Add the hook-ordering rules to `GUIDELINES.md` once PR 1 defines them.
  *As built:* a convention that summarizes the table on the `Capability`
  trait and names it as the authority, so the two cannot disagree for long.
- [x] Decide check 7: since PR 4 the model answers `capability-memory` for
  "memory management". Either reword the question (memory as context) or
  steer the model to the budget and compaction crates. Rerun
  `scripts/dogfood/run.sh 3` either way.
  *As built:* reworded (see check 7); steering the model to one phrasing
  would have been a prompt rule. On 2026-09-25 against Nemotron 3.5
  Lightning 30B-A3B 4-bit, `scripts/dogfood/run.sh 3` passed 3 of 3: check 7
  passes.

## Review follow-up (2026-09-25)

A review of the finished plan against the code found bugs and checks that
did not hold as worded. Each finding became an issue; all are closed.

| Issue | Finding | Fixed in |
|---|---|---|
| #31 | http-host: any web page could make it run shell commands | #35 |
| #17 | http-host: no read timeouts, 8 MB pre-allocation, chunked ignored, unbounded connections | #35 |
| #18 | Resume dropped a decision when an earlier call deferred again | #36 |
| #19 | `/status` kept state under the empty session id | #36 |
| #20 | Slash hooks not panic-isolated; raw capability escape hatches | #36 |
| #21 | A cancelled turn lost its `run_id` | #36 |
| #22 | `status_report` copied provider defaults | #36 |
| #23 | Bad-model suite: weak assertion, permission mode reset by hand | #36 |
| #24 | Deleting the active session did not stick (TUI and ACP) | #34 |
| #25 | Logs kept forever; stale `.reserve` sidecars | #34 |
| #26 | `session-context` config key not migrated | #34 |
| #27 | Guide cut short below ~69k tokens; PR 10's test passed on `CLAUDE.md` alone | #33 |
| #28 | R10 could not catch inflated `ast_search` counts | #33 |
| #29 | Registration-order dependencies unpinned (check 5) | #33 |
| #30 | Wrong crate descriptions, stale crate map and notes; checks 2 and 6 | this PR |

Checks 2, 4, 5, and 6 were reworded to what the code guarantees (see *The
goal, as tests*). After #33, `scripts/dogfood/run.sh 3` passed 3 of 3.

## What is deliberately not in this plan

- Multi-agent orchestration. Lulu is one agent; the turn module says so and
  Pydantic's guidance agrees for this class of tool.
- Long-term memory (facts across conversations). `capability-memory` is the
  natural home later, but nothing here depends on it.
- A pydantic-graph style explicit node graph inside a run. `agent.iter()`
  is the one feature worth borrowing if a frontend ever needs to pause
  between the model step and the tool step; it is a change to the run loop,
  not to this plan.
