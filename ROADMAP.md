# Roadmap

**Status: finished on 2026-09-27.** All 16 PRs are merged (#62–#79) and
issues #3, #38, #58, #59 and #60 are closed. Nothing was released. The
follow-up #71 (run `just dogfood` in a throwaway copy) is open. New work needs
a new plan.

Agreed 2026-09-26 after a review of reliability (a stalled turn on the local
model), per-session settings, and the path to an SDK. This file is a plan, not
a description of the code; `GUIDELINES.md` remains the authority for how the
code works today. It is written to be worked through top to bottom: take the
first unchecked PR, do it, tick it, repeat.

It replaces the architecture roadmap agreed on 2026-09-24, which was finished
on 2026-09-26 (roadmap PRs #2–#16 and the review follow-ups #33–#37); that
text is in git history.

Issues: #3 (SDK and layout), #38 (stalls), #58 (recovery), #59 (sanitizer),
#60 (per-session settings). Each issue holds the long-form reasoning and the
evidence; this file holds the order and the acceptance checks.

## The goal, as checks

When the roadmap is done, each of these can be run or observed.

1. **Layout.** The workspace has three root folders: `clients/`, `sdk/`,
   `capabilities/`. A test fails the build if a crate breaks the folder
   rules, or if anything in `sdk/` implements `Capability`.
2. **No fake answers.** A reply that promises an action but makes no tool
   call is never accepted as the answer. The bad-model suite pins every
   form of it.
3. **Recovery.** A turn that didn't finish is marked incomplete, and the next
   message resumes it, whatever its words.
4. **Per-session settings.** Two sessions in one process keep their own
   permission mode, effort and profile. A change mid-turn applies to the next
   tool call or model request.
5. **Clean context.** Noisy tool output (colour codes, progress bars, passing
   tests, repeated lines) is folded before it reaches the model; anything
   that must match exactly is untouched.
6. **SDK.** A small example agent in the private repository builds against
   `lulu-sdk` alone.
7. **Dogfood.** `just dogfood` still passes on the local 3B-active model,
   and the #38 incident question no longer stalls it.

## Ground rules

**Workflow**
- `main` is PR-only. One PR per row below, in order. Branch from an
  up-to-date `main`, named `<type>/<short-name>` (`feat/`, `fix/`,
  `refactor/`, `test/`, `docs/`, `chore/`).
- The PR title is a conventional commit naming its issue, for example
  `refactor: move crates into clients/sdk/capabilities (#3)`. The body says
  `Part of #N`, or `Closes #N` on the last PR of that issue.
- **Claude merges its own PRs**, as a squash merge, once every gate passes
  and an independent reviewer approves (see "How the roadmap runs"). Camilo
  reviews merged work afterwards.
- After merging: tick the box here, add an *As built* note wherever the
  result differs from the plan, and comment on the issue. Commit this file's
  update on the next PR's branch, or as a small `docs:` PR at the end of a
  phase.

**Gates.** GitHub CI doesn't run while the repo is private (see "Verify
locally" in `GUIDELINES.md`). Every gate runs locally, and its result goes in
the PR body:
- `just verify`: must pass before every push.
- `just deny`, `just coverage` (floor 70%, never lowered), `just msrv`.
- **Known flaky test, until PR 4 lands:**
  `status_permission_label_reads_live_capability_state` can fail in a full
  run because tests share the global permission mode. If it's the only
  failure, rerun `just test` once. A second failure, or any other failing
  test, is real.
- `just debt` must not go up. Record the count before starting the PR and
  compare after; new `unwrap`/`expect` warnings in production code are
  fixed, not deferred.
- `just dogfood`, on PRs that touch the run loop, prompts or guards, and the
  live checks in PRs 5, 6 and 8. They need the local model server on
  `localhost:8000`, which Camilo keeps running; if it isn't reachable, stop
  and say so rather than skipping the check.

**Code rules**
- **Rust only.** No Python, bash or JS; checks and tools are Rust tests or
  binaries.
- **Guards are structural, not prompt wording.** Every new weak-model guard
  gets a case in `runtime/tests/bad_model.rs`.
- **Every frontend shows a turn the same way.** A new or changed
  `AgentEvent` lands in the TUI, ACP and one-shot in the same PR, with a test
  in each (`events/agent_events.rs`, `acp/src/protocol_tests.rs`, the
  one-shot tests in `cli/src/main.rs`).
- **When a rule changes, `GUIDELINES.md` changes in the same PR.** The
  known ones are listed on each PR below.
- **`GUIDELINES.md` is at its size budget.** Together with `CLAUDE.md`, it
  must fit the guide share of a 32K-token window (about 19.6 KB). The test
  `this_repository_injects_its_guidelines` fails the build if it doesn't.
  Every addition has to be paid for by tightening or removing existing text:
  rewrite a rule rather than appending, and never raise the budget to make
  room.

**Decisions already made.** Don't reopen these:

| Decision | Where |
|---|---|
| `bypass` stays in the Shift+Tab cycle (`default → auto → bypass`); it is not opt-in | #60 |
| Changing a setting during a session applies to that session only; saving a new default is a separate action | #60 |
| A resumed session starts at the configured default | #60 |
| Nothing is released: the repository stays private, with no tags, no crates.io and no public packages. The SDK is for building agents inside this repository. | #3 |
| Package names stay the same; only the folder paths change | #3 |
| `profile` and `thinking` stop being capabilities and become SDK-owned settings | #3, #60 |
| The model is not a per-session setting (out of scope) | #60 |
| Claude merges its own PRs when every gate passes and the reviewer approves | this file |
| One workflow run per phase; live checks run against Camilo's local server | this file |

**Stop and ask Camilo when:**
- a decision isn't covered in this file;
- PR 5's investigation shows the cause of the missing tool call is in the
  model server, not in Lulu;
- the plan and the code disagree in a way that changes behaviour users see;
- a gate can only be made green by lowering a bar: the coverage floor, a
  lint, the `debt` count, or deleting or weakening a test;
- the reviewer and the implementer still disagree after two rounds;
- the local model server is unreachable when a live check or `dogfood` is due.

Stopping means: leave the branch and any open PR as they are, write what
happened and what is needed on the issue, and end the run. The next run
resumes from the first unchecked PR.

## How the roadmap runs

Each phase is one workflow run, started by Camilo ("run phase N of
ROADMAP.md"). A run takes the phase's unchecked PRs in order, one at a time.

For each PR:

| Step | Who | What |
|---|---|---|
| 1 | Implementer (a fresh agent in its own git worktree) | Reads `ROADMAP.md`, `GUIDELINES.md`, its PR's row and its issue, and nothing from earlier PRs beyond what's merged on `main`. Records `just debt`. Builds the PR with its tests. |
| 2 | Implementer | Runs every gate for the PR and fixes failures until all pass. |
| 3 | Reviewer (a separate fresh agent) | Reviews the diff against `GUIDELINES.md` and the PR's *Accept* line: correctness, conventions, tests that really check the behaviour, no bar lowered. Approves or lists findings. |
| 4 | Implementer | Fixes the findings, reruns the gates, goes back to step 3. At most two rounds, then stop and ask. |
| 5 | Run, then the main session | The run opens the PR with the gate results and checks its description; the implementer already ticked the box and wrote any *As built* note. The main session (which holds Camilo's authorization) squash-merges it, comments on the issue, and starts the next run. Sub-agents are blocked from merging. |

Context rules:
- **Each agent starts fresh.** State between PRs lives only in `main`, this
  file, and the issues, never in a conversation.
- **The run keeps only summaries** of each PR: its number, gate results and
  *As built* notes.
- **Agents search with search tools** and read only the files they need.

A run that stops can be resumed; finished PRs aren't redone.

## Phases and PRs

Size: S is under a day, M a few days, L about a week, each including tests.
Paths use the new layout from PR 1 onward.

### Phase 1. Layout and dependency rules (#3, phases 0–1)

- [x] **PR 1. Move crates into `clients/`, `sdk/`, `capabilities/`.** (M)
  A pure move with `git mv`; no Rust logic changes. Folder names drop the
  `capability-` prefix; package names stay the same.

  | New path | Package |
  |---|---|
  | `clients/cli`, `clients/acp` | `lulu`, `acp` |
  | `sdk/agent`, `sdk/model`, `sdk/providers`, `sdk/capabilities-core`, `sdk/config`, `sdk/secure-storage`, `sdk/telemetry`, `sdk/tool-macro` | same names |
  | `sdk/profile`, `sdk/thinking` | `capability-profile`, `capability-thinking` (not real capabilities; turned into settings in PRs 9–10) |
  | `capabilities/<name>` | `capability-<name>`, for io, permission, memory, redaction, grounding, compaction, workspace-context, skills, code, browser, mcp, tool-search, vision, web-fetch, web-search-ddg, web-search-exa, web-search-tavily |
  | `capabilities/sessions`, `capabilities/web-search-core` | `sessions`, `web-search-core` |

  Update:
  - the workspace `members` and `default-members = ["clients/cli"]`;
  - every `path =` dependency, and `examples/http-host`;
  - `justfile`, `.github/workflows/*`, the coverage config;
  - `GUIDELINES.md`, `CLAUDE.md`, `AGENTS.md`, `README.md`,
    `CONTRIBUTING.md`, `docs/crates-tree.html`;
  - path strings in tests and fixtures;
  - the "roadmap check 7" wording in `justfile` and `clients/cli/tests/dogfood.rs`,
    which becomes "the dogfood gate" because the old roadmap is gone.

  *Accept:* `git grep -n 'crates/'` shows only history (`CHANGELOG.md`);
  `cargo metadata` lists the same packages as before; the diff contains no
  Rust changes other than path strings; every gate passes.
  *As built:* `git grep -n 'crates/'` also matches this file's own plan text
  and the crates.io API URL in `capabilities/grounding` (`/api/v1/crates/`),
  which is not a path. Test fixtures that used `crates/` as a sample path
  (`crates/foo/tests/it.rs`, `grep -rn memory crates/`) now say `sdk/`. To
  stay inside the guide budget, `GUIDELINES.md` pays for its new folder
  sentence by tightening two sentences in its introduction and "Commands".

- [x] **PR 2. Split the redaction engine into `sdk/redaction`.** (M)
  A new library crate, `sdk/redaction` (package `redaction`), takes the
  patterns, `scrub_text`, `scrub_messages`, `scrub_messages_for_session` and
  `RedactingModel`. `capability-redaction` keeps only its controls, status
  and config, and depends on the library. `agent` and `capability-compaction`
  depend on `redaction` instead of `capability-redaction`.
  *GUIDELINES:* rewrite "Redaction is mandatory and final". The guarantee
  stays; the deliberate dependency becomes `agent -> redaction`.
  *Accept:* `sdk/agent/Cargo.toml` lists no `capability-*` crate under
  `[dependencies]`; the registration pin "redaction before grounding in
  `after_tool`" and `runtime/tests/redaction_order.rs` still pass.
  *As built:* the opt-in entropy and phone passes are engine state, so the
  library also owns `Options`, `set_options` and `options`; the capability's
  `configure` seeds them from config and its `after_tool` calls
  `scrub_text`. `agent` keeps `capability-redaction` as a dev-dependency,
  for `redaction_order.rs`. `docs/crates-tree.html` gains the `redaction`
  node.

- [x] **PR 3. Architecture rule test.** (S)
  `clients/cli/tests/architecture.rs` runs `cargo metadata --format-version 1`
  through `std::process::Command`, parses it with `serde_json` (no new
  dependency), and assigns every package to a folder by its manifest path.
  It checks only `[dependencies]`; test-only dependencies are ignored.

  | Folder | May depend on | Must not depend on |
  |---|---|---|
  | `clients/` | `sdk/`, `capabilities/` | (nothing may depend on a client) |
  | `sdk/` | `sdk/` | `capabilities/`, `clients/` |
  | `capabilities/` | `sdk/` except `agent` and `providers`; other capabilities | `agent`, `providers`, `clients/` |

  A second check scans `sdk/**/*.rs` for `impl Capability for`, with an
  allowlist of `capability-profile` and `capability-thinking`. The test also
  fails if an allowlisted crate no longer exists, so the list can't go stale.
  PRs 9 and 10 empty it.
  *Accept:* the test passes; breaking any rule, or adding a Capability impl
  under `sdk/`, fails it with a message naming the crate and the rule.
  *As built:* `cargo metadata` runs with `--no-deps` (only workspace members
  matter). `examples/http-host` follows the `clients/` rules, and a package
  outside the four folders fails. `lulu -> acp` breaks "nothing may depend
  on a client" (`lulu acp` serves ACP from the one binary), so it is the one
  pinned edge in `CLIENT_EDGES`, which fails if the edge disappears. `sdk/agent`
  and `capabilities-core` have many test doubles that implement
  `Capability`, so the scan walks each crate's module tree from its lib and
  bin roots and skips `#[cfg(test)]` items, comments and strings. An
  allowlisted crate that no longer implements `Capability` fails too.
  `GUIDELINES.md` names the test and its rules, paid for by tightening its
  introduction, the toolchain note and the clippy-lints boundary.

### Phase 2. Per-session permission mode (#60, phase 1)

- [x] **PR 4. Live-setting mechanism and the permission mode.** (L)
  - **Declaration.** In `capabilities-core`: a live setting has a name,
    allowed values and a default from config. `Capability::live_settings()`
    defaults to empty. Values live in the session's `SessionState`.
  - **Op and event.** `AgentOp::SetSessionSetting { session_id, name, value }`
    is handled **immediately, including mid-turn** in `handle_busy_op`, like
    `ApprovalResponse`; never deferred to the idle boundary like `Slash`. It
    writes the session's state (the running turn shares it) and emits
    `AgentEvent::SessionSettingChanged { session_id, name, value }`. An
    unknown name or value is rejected with a reason.
  - **Permission.** It declares `mode` and reads it from `ctx.session_state`.
    Delete `CURRENT_MODE`, `get_mode` and `set_mode`.
  - **Frontends.** TUI: Shift+Tab, `/permissions`, the status bar (from the
    event). ACP: new session, set session mode, the `mode` config option, the
    `/mode` command. `examples/http-host` uses the config default each turn.
  - **No silent defaults.** A change no longer writes the config. Saving is
    explicit: `/permissions <mode> --save` in the TUI, and the settings panel.
  - **A prompt already on screen stays** until answered; the new mode applies
    from the next tool call.
  - **Test locks.** Delete `MODE_LOCK` and `CAPABILITY_STATE_LOCK` wherever
    they only guarded the mode.
  *GUIDELINES:* "process statics are only for live-switch UI knobs" becomes
  "live settings are per session and live in `SessionState`; no process
  statics for settings". Document the op's immediate handling next to
  `ApprovalResponse`.
  *Accept:*
  - two sessions stay independent (one in `bypass`, the other still asks);
  - an ACP wire test: `bypass` on session A leaves session B at `default`;
  - a running turn in `bypass` switched to `default` asks on its very next
    write;
  - a waiting prompt survives a mode change;
  - a change doesn't rewrite the config, and `--save` does;
  - a loaded session starts at the default;
  - the previously flaky `status_permission_label_reads_live_capability_state`
    passes in 10 full `just test` runs in a row.
  *As built:* `capabilities_core::LiveSetting` (name, values, default) sits
  in `live_setting.rs`, with `SessionState::live_setting` and
  `set_live_setting`; the dispatcher's `CapabilitySet::live_settings` keeps
  the first declaration of a name, and `AgentBundle::set_session_setting`
  validates and writes. The op also carries a `reply`
  (`Result<String, String>`: the canonical value, or why it was rejected),
  since the three planned fields gave a rejection nowhere to go. ACP has no
  `/mode`; its mode command is `/permissions`, which now also sends
  `current_mode_update` and `config_option_update`, and
  `session/set_config_option` for `mode` no longer waits for the prompt
  lock. ACP keeps each session's mode from the agent's reply and
  `SessionSettingChanged` (`acp/src/modes.rs`, which orders the two per
  conversation so a boundary is never undone by a late event). A boundary
  resets only the session it names: `LoadSession`, the agent's `/clear` and
  a new `AgentOp::ResetSession { session_id }` (an ACP thread reopened
  under an unsaved id, or moved off a deleted conversation) drop that
  session's state; only the TUI's `NewSession` drops every session's. ACP
  `session/new` runs no boundary, since a fresh id has no state, so opening
  or loading a thread never resets another one; `/session load`,
  `/session delete` and `/clear` tell the editor the thread's reset mode. The
  TUI's explicit saves are `--save` and `s` in the `/permissions` picker;
  both write the default and send `RefreshConfig` so the agent's default
  follows. Shift+Tab no longer adds a transcript row, and a change before
  the first turn reserves the session id so it lands on that turn's
  session. `CAPABILITY_STATE_LOCK` stays for the thinking-level tests only.
  `GUIDELINES.md` pays for the new rule by tightening the `providers`,
  lifecycle, structured-output and decomposition bullets.

### Phase 3. Detect stalls (#38)

- [x] **PR 5. Make the stream visible, then find the missing tool call.** (M)
  - **No silent skips.** Both stream decoders (`providers/src/anthropic/stream_decoder.rs`,
    `providers/src/openai/stream_decoder.rs`) log a warning for each piece
    they can't parse or don't recognise, with its kind and a count per
    response.
  - **Stop reason.** Record it on the provider span, as the raw string the
    server sent next to the mapped `StopReason`.
  - **Raw capture.** An opt-in setting, off by default, saves each response's
    raw stream to a private, owner-only file under `~/.lulu/logs` (through
    `secure-storage`), pruned by `logger.retention_days`.
  - **Investigate.** Turn capture on, replay the #38 incident question
    against the local Nemotron server, and explain the 28 to 38 blank lines
    in a comment on #38. If the cause is in Lulu, fix it here. If it's in
    the server, stop and ask.
  *Accept:*
  - a stream with an unknown piece still decodes, and the warning is logged;
  - the stop reason appears in the span;
  - capture is off by default, owner-only when on, and pruned by retention;
  - the #38 comment explains the gap.
  *As built:* the skip tally is `providers::http::Skipped` (one warning per
  piece: provider, kind, running count for that kind in the response); the
  shared SSE reader counts lines that are not SSE fields too, and now reads
  `data:` with or without the space. The span fields are
  `gen_ai.response.finish_reasons` (raw, recorded by the decoder inside the
  span) and `gen_ai.response.stop_reason` (mapped, or `unreported`); a raw
  value with no exact mapping also logs a warning. Capture is
  `logger.capture_raw_streams`, read at start-up (config only, no panel
  row): `providers::set_raw_stream_sink` hands each response's bytes to
  `telemetry::append_raw_stream`, one framed record per response in
  `~/.lulu/logs/lulu.raw.YYYY-MM-DD`, pruned with the logs. The Anthropic
  decoder also keeps text or tool input carried in `content_block_start`,
  and the recorded answer logs when `StreamFilter` strips markup from it.
  Investigation: the incident did not reproduce in 35 captured
  replays (old and new binary, the question and both follow-ups); the
  server log shows no dropped tool-call envelope, and the first stalled
  reply (65 output tokens, 39 of them visible text) has no room for one,
  so the gap is newline tokens the model wrote itself. PR 6's guard is the
  fix; nothing in the server or the decoders lost a call.

- [x] **PR 6. Guard against announced actions with no tool call.** (M)
  - **Refactor.** Fold `repair_left`, `malformed_tool_retries`,
    `empty_turn_nudges` and `finish_retries` into one budgets struct in
    `RunState`, passed as a single argument.
  - **Detector.** `announces_action(text)` in `runtime/tool_recovery.rs`
    fires on any of:
    1. the trimmed text ends with `:`;
    2. a short last line starts with an intent ("Let me", "I'll", "I will",
       "Now I'll"), excluding "let me know";
    3. a run of 10 or more blank lines inside a reply that has no tool call.
  - **Guard.** In `handle_terminal_text`, run it after the malformed-call
    check and before the empty-turn nudge. It also fires when the stop reason
    is `ToolUse` but no call arrived. Keep the text, add one short nudge, and
    set `ToolChoice::Required`. At most once per turn; after that the text is
    accepted as it is today.
  - **Record it.** Log each nudge, and journal it as a new
    `HistoryKind::StallNudged` (task-state derivation ignores it, and old
    readers skip unknown kinds).
  *Accept:*
  - `bad_model.rs` cases:
    - stall then real call → recovered, and the retry sends `Required`;
    - stalls every time → one nudge, then the turn ends;
    - "Here are the options:" followed by a list → not nudged;
    - "Let me know if…" → not nudged;
    - a blank-line gap → nudged;
    - `ToolUse` with no call → nudged;
  - live, on Nemotron: the server honours `Required` over the Anthropic
    protocol, and the incident question makes the model read files;
  - `just dogfood` passes.
  *As built:* the budgets struct is `RetryBudgets` (`RunState::budgets`,
  with a fifth counter, `stall_nudges`, bounded by `STALL_NUDGE_LIMIT = 1`).
  `announces_action` returns `Option<StallSignal>` (`ends_with_colon`,
  `intent_line`, `blank_run`; the guard adds `tool_use_without_call`) so
  the log and the journal name the rule; a "short" last line is at most
  160 characters, and any line containing "let me know" is excluded. No
  `AgentEvent` changes: the kept text streams like any text before a tool
  call. The two live *Accept* items (the server honours `Required`, and
  the incident question makes the model read files) were replaced by the
  replay evidence, by Camilo's decision on 2026-09-26: oMLX 0.6.4 on
  `localhost:8000` ignores `tool_choice` `any`/`required` on both
  protocols (only `none` is read), so `Required` takes effect only on
  servers that honour it; the nudge alone made the model call a tool in 5
  of 5 raw replays of the stalled incident state; the stall itself did not
  reproduce (two replays of the incident question through `lulu` answered
  from context). The README's local-model section notes the oMLX gap.

### Phase 4. Recover from unfinished turns (#58)

- [x] **PR 7. Retry inside the turn, and mark incomplete turns.** (L)
  - **Layer 1: retry inside the turn.**
    - A `MaxTokens` reply gets one "continue from where you stopped" request
      and isn't accepted as the answer. Today the stop reason only reaches
      validators.
    - A stream that breaks during a tool call (`StreamErrorKind::Truncated`,
      currently not retryable) is re-sent once.
  - **Layer 2: an honest end.**
    - A turn that still ends without finishing ends as **incomplete**:
      `AgentEvent::TurnIncomplete { reason, promised }`, and
      `HistoryKind::TurnIncomplete` in the journal.
    - Saved history marks the turn incomplete instead of storing the
      narration as a final answer.
    - The TUI, ACP and one-shot each show it clearly, with a test in each.
  *Accept:* bad-model cases for `MaxTokens`, a truncated tool call, and a
  stall after its nudge ending as incomplete; the frontend tests pass.
  *As built:* the third ending is `RunEnd::Incomplete(TurnIncomplete {
  reason, promised })`, with `IncompleteReason` `stalled`, `max_tokens` or
  `truncated`; `RunEvent::TurnIncomplete` precedes `Done` (no
  `FinalOutput`), and `IncompleteReason::notice(promised)` is the one line
  every frontend shows. `promised` is the reply's last line for a stall
  (empty for a length cut-off) and the tool name(s) for a broken stream.
  Limits: `MAX_TOKENS_CONTINUE_LIMIT` and `TRUNCATED_RESEND_LIMIT` are 1
  each, beside `STALL_NUDGE_LIMIT`. A continued reply's answer is the
  cut-off text followed by the continuation; the cut-off text is used by
  that one reply only, so a rewrite after a veto or nudge stands alone.
  A stall is marked incomplete
  whenever its nudge is already spent in the turn, not only right after
  it. A truncated stream is re-sent with the same tool choice and its
  broken reply is never recorded; the text it streamed before the call is
  marked a draft with the existing `FinishRejected`/`DraftRejected` event
  (`capability` = `lulu`, `agent::RUN_LOOP_NAME`), so no new event was
  needed for the retry. The saved pair holds a `<turn_incomplete
  reason="…">` marker instead of the narration; the journal kind is
  `turn_incomplete` (summary `"<reason>: <promised>"`), ignored by task
  state. Frontends: the TUI keeps the narration and adds a `⚠` row (and
  `/copy` has no answer); ACP sends the narration as a thought, the notice
  as the message, and ends `max_tokens` for a length cut-off; one-shot
  keeps the narration off stdout and fails with the notice; http-host ends
  with an `incomplete` frame. MaxTokens no longer reaches `before_finish`
  on the text path, so grounding's R8 only guards the structured path.

- [x] **PR 8. Resume from any message, `/retry`, and a clear give-up.** (L)
  - **Check first** whether the deferred-run path (`Runner::resume`) can
    carry the resume. Write the decision as an *As built* note.
  - **The next message resumes it,** whatever its words. When the session's
    last turn is incomplete, errored or cancelled, the first request of the
    next turn:
    1. replaces the stalled text with a short factual note built from the
       journal's task state (the question, what was promised, the files
       already read);
    2. restates the original question;
    3. sets `ToolChoice::Required`.
  - **`/retry`** re-runs the last question from scratch, in every frontend.
  - **Give up clearly.** A second stall in a row stops automatic recovery and
    tells the user plainly: retry, rephrase, or switch model. It never loops.
  *Accept:* the #58 test list passes; live, after a stall, one message of any
  wording gets Nemotron reading files again.
  *As built:* `Runner::resume` does not carry it: it answers the deferred
  calls an unchanged history ends on, and an unfinished turn leaves none
  (its saved pair drops tool calls), so the resume is a prompt run,
  `RunInput::Prompt { recovery }`, with the crate-private `Recovery` built
  by `conversation/recovery.rs`. How the last turn ended comes from the
  journal (`history::last_turn`: the runs that tried the question, how the
  latest ended, the files they read); the question's full text and images
  from the transcript. A failed run is now saved like a cancelled one (the
  request and a `<turn_errored>` marker). The resuming request leaves every
  message of those runs out, and its user message is an
  `<unfinished_turn>` note (how it ended, the files read), "The question
  you were answering: …", then the user's words; `ToolChoice::Required` on
  that request only. The saved pair keeps the user's own words; the
  journal gets `turn_recovered` (the question, `target` = the resumed
  run), which task state reads as the latest request. Give-up: a resumed
  run that ends incomplete has `TurnIncomplete::recovery_spent` and shows
  `IncompleteReason::give_up_notice`; the next message is a plain turn. A
  resumed run that errors or is cancelled is resumed again.
  `AgentEvent::TurnIncomplete` now carries `ending: TurnIncomplete`.
  `/retry` is `AgentOp::Retry { session_id }`: the question again (from
  `AgentBundle::retry_question`), none of its attempts in view, no note; a
  TUI built-in, an ACP command, and `lulu -s <id> -1 /retry`. Live:
  `clients/cli/tests/live_resume.rs` (ignored, run by hand) replays the
  #38 stall in a throwaway copy of the crates the question is about (in
  `bypass` the model may edit files); "continue", "?" and "go on" each got
  Nemotron reading files (3/3, on oMLX, which ignores `Required`).

### Phase 5. Effort and profile become SDK settings (#60, phases 2–3)

- [x] **PR 9. SDK-owned live settings; effort; remove `capability-thinking`.** (M)
  - Let the SDK itself declare live settings, not only capabilities.
  - Effort becomes a per-session setting with one value per provider. It
    folds into the agent's model settings, and `before_request` stops being
    the path. Valid values keep coming from `providers::effort_level_names`.
  - Delete `CURRENT`, the thinking registration, and `sdk/thinking`.
  - Update TUI `/thinking`, the status bar, and ACP's `effort` option.
  - Remove `capability-thinking` from PR 3's allowlist.
  *Docs:* `CLAUDE.md`, `README.md` (the capability table), `GUIDELINES.md`
  (the capability list).
  *Accept:* per-session and mid-turn effort tests pass (the next request
  carries the new level); `LEVEL_TEST_LOCK` is gone; the architecture test
  passes with a shorter allowlist.
  *As built:* `LiveSetting` gains a `key` (with `new`, `keyed` and `set`):
  the session-state slot, which is the name except for effort, kept under
  `effort.<provider>` so a model switch never carries a level across. The
  SDK's declaration is `agent::effort_setting`, handed to the runner with
  `RunnerBuilder::effort`; the run loop sets each request's effort from the
  session's state, so `RequestEdit::thinking` is gone, and
  `AgentBundle::live_settings` lists `effort` first (a capability can't take
  the name) and `status_rows` shows its `reasoning` row. `/status` names a
  session (`AgentOp::StatusSnapshot { session_id }`,
  `AgentBundle::status_report(session_id)`), so the TUI and ACP show that
  session's level; only the empty id reads a stateless context. The default stays
  where configs already keep it, `capabilities.thinking.configurations.<provider>`
  (`Config::effort`, `set_effort`), but is no longer materialized at boot,
  and `capabilities.thinking.enabled: false` no longer turns effort off
  (`off` does). The TUI's `/thinking` changes the session only, mid-turn
  included (the old "finish the turn first" guard is gone: it protected the
  retired `thinking` switch, and effort is `output_config.effort` now), and
  `--save` or `s` in the picker saves the default. ACP's `modes.rs` became
  `session_settings.rs`, which also mirrors each conversation's effort per
  provider from the agent's reply; the
  `effort` option and `/thinking` apply mid-turn without the prompt lock,
  write no config, and `/thinking` sends `config_option_update`. Both
  frontends wait out a rebuild in flight (never a turn), since the valid
  levels and the `effort.<provider>` slot follow the model: the TUI refuses
  the change while `config_change_blocker` names one, and ACP's
  `apply_effort` validates, sends and records under the `settings` lock that
  model and profile changes hold.
  `CAPABILITY_STATE_LOCK` is gone too. `GUIDELINES.md` pays for the SDK
  declaration by dropping "(Actions budget exhausted)" and tightening the
  `#[tool]` and `capabilities-core` bullets; `AGENTS.md` follows `CLAUDE.md`.

- [x] **PR 10. Profile; remove `capability-profile`.** (M)
  - Profile becomes a per-session, SDK-owned setting, and the `Profile` enum
    folds into `config`.
  - `skills` and `workspace-context` read the session's profile instead of
    `profile_from_config`.
  - Remove the second copy in `capability-skills`, the registration, and
    `sdk/profile`.
  - Update TUI `/profile` and ACP's `profile` option.
  - Empty PR 3's allowlist.
  *Docs:* as PR 9.
  *Accept:* two sessions with different profiles get their own instruction
  files and skill folders; the architecture test passes with no allowlist,
  so nothing in `sdk/` implements `Capability` (check 1).
  *As built:* `config::Profile` (read with `Config::profile`, saved with
  `set_profile`) replaces the crate. The SDK's declaration is
  `capabilities_core::profile_setting`, re-exported by `agent`, because the
  capabilities that read it can't depend on `agent`;
  `SessionState::profile(default)` reads a session's. `AgentBundle::live_settings`
  lists it after `effort`, and `/status` shows the session's `profile` row
  (moved out of the checks). `workspace-context` reads every profile's guides
  at configure and injects the session's. `skills` discovers every profile's
  folders, and its Skills index moved from `instructions()`, built once per
  bundle, to the system suffix in `before_request`, so it follows the
  session. Skill commands are per session too:
  `Capability::dynamic_slash_commands` takes the context,
  `AgentOp::SlashCommands` names a session, and a rebuild's
  `SlashCommandsUpdated` lists the session the rebuild named. The TUI's
  `/profile` became a catalog builtin like `/thinking` (this session only;
  `--save` or `s` in the picker saves the default; a pending rebuild blocks
  it); it refreshes the palette, as do `/clear` and a load after a change,
  and the staged `ProfileChange` rebuild is gone. ACP's `profile` option and
  `/profile`, now a local command, change one conversation, mid-turn, write no
  config, and refresh that thread's commands. The architecture test has no
  allowlist left, so its staleness test went with it.

### Phase 6. Sanitizer (#59)

- [x] **PR 11. Clean tool output going into the model.** (M)
  - **Decide first** where bash clean-up lives, and write it as an *As built*
    note. The default is a split: `capability-io` handles what only it knows
    (test-runner detection, using the command and exit code), and a new
    `capabilities/sanitizer` does generic clean-up for every tool as an
    `after_tool` step.
  - **Clean-up:** strip colour codes, collapse carriage-return progress bars,
    fold passing tests into a count (keeping every failure, panic, trace and
    the summary), and fold repeated lines.
  - **Never touch** `read` output or tool call arguments.
  - Pin the sanitizer's `after_tool` position relative to redaction and
    grounding in `clients/cli/src/registration.rs`.
  - Log every clean-up with a count.
  *Accept:* the input-half tests from #59, plus the order pin.
  *As built:* the default split. `capability-io`'s `bash` folds a test run's
  passing tests into counts: only when the command runs a test suite, and on
  a failed run only when a failing test is visible (otherwise the output
  stays whole). The new `capabilities/sanitizer` (`capability-sanitizer`, an
  open capability, so `/capabilities` can switch it off) strips escape
  sequences, collapses carriage-return redraws and folds runs of 3 or more
  identical lines in every tool's result, a JSON envelope string by string.
  Besides `read`, it skips every result that carries file text: `write`,
  `edit`, `text_search`, `ast_search`, and a `bash` command whose first
  program prints file text: an inspection command such as `cat`, a
  sanitizer-local list (`sed`, `awk`, `nl`, `diff`, …), or `git`
  `show`/`diff`/`blame`/`cat-file`/`log -p`. It is registered before `redaction`, not only before
  `grounding`: stripping a colour code can join a split secret, so redaction
  must scrub the cleaned text (`runtime/tests/sanitizer.rs` shows the
  counterfactual). Each clean-up is logged at `info` with its counts.
  `docs/crates-tree.html` gains the node, and its stale crate count is fixed.

- [x] **PR 12. Clean the model's final answer.** (S)
  - Runs on the final text after `before_finish` and after PR 6's stall
    checks, never before.
  - Collapses runs of 3 or more blank lines, trims trailing spaces, removes
    control and zero-width characters, and drops leftover tool markup.
  - Never inside fenced code blocks.
  - PR 5's raw capture keeps the original. Each clean-up is logged with a
    count.
  *Accept:* a code block with blank lines comes out byte for byte identical;
  the stall checks still see the raw text (a bad-model case).
  *As built:* a new `Capability::after_finish` hook, a pipeline in
  registration order (a panic is a no-op), which the run loop fires on the
  accepted text answer once the stall checks and every `before_finish` are
  done, also when the retry budget accepts it unchecked; a structured
  `_return_output` answer is data and never reaches it. The sanitizer
  implements it (`answer.rs`), so switching the sanitizer off in
  `/capabilities` switches both halves off. What it changes is the run's
  output and so the answer a session saves; the run's own messages and the
  provider's raw capture keep the reply as the model wrote it, and the screen
  still shows the stream through the stream filter (no `AgentEvent`
  changed). Code fences are recognised at any indentation (a fence in a list
  item), and an unclosed block runs to the end. Inline code spans are code
  too: their characters stay (`` `Vec<Parameter>` ``), and a span never
  crosses a blank line. Markup matches case-sensitively. The markup dropped is the
  kind the stream filter hides (`<tool_call>`, `<function=…>`, `<think>`
  blocks and stray tags, `[Calling tool …]`) plus `<function_calls>`,
  `<invoke>` and chat-template tool tokens. Whole blocks are matched on the
  prose with its code spans masked, so a block holding `` `foo` `` goes
  whole, while a tag inside a span neither opens nor closes one. A zero-width joiner or
  non-joiner is kept between non-ASCII characters (emoji, Persian). No
  registration pin was needed: `after_finish` runs after every
  `before_finish`, grounding's included, whatever the order. The bad-model
  suite now registers the sanitizer too.

### Phase 7. SDK readiness (#3, phase 2)

- [x] **PR 13. No global capability registry by default.** (M)
  Each agent gets its own `Registry` unless the caller passes one. The
  process-global `REGISTRY` in `capabilities-core/src/registry.rs` is removed,
  or kept only as the CLI's explicit choice.
  *Accept:* a test builds two agents with different capability sets in one
  process, and neither sees the other's capabilities.
  *As built:* the global is removed outright, not kept for the CLI. The
  registry functions take a `&Registry` and lose their `_with_registry`
  twins (`register_capability`, `discover_external`, `capability_statuses`,
  `instantiate_all`, `materialize_defaults`). `build_agent` with no registry
  gives the agent its own empty one, and `AgentBundle::registry` is always
  set, so a rebuild discovers from the same one. The CLI builds its registry
  in `registration::capability_registry` and hands it to the agent, the TUI
  panels (`CapabilityHandles`) and ACP (`acp::serve`), so `/capabilities`
  lists exactly that agent's set. The test is
  `agent/src/session/tests/registries.rs`: two agents, a rebuild of one, and
  an agent given no registry.

- [x] **PR 14. Code-first builder.** (L)
  Something like `Agent::builder().model(..).capability(io()).tool(my_tool).build()`.
  It works with no `~/.lulu/config.yaml`. Storage and log locations are
  parameters, defaulting to `~/.lulu` only when a client asks for Lulu's
  defaults.
  *Accept:* `examples/http-host` builds through the builder, with no config
  file and a temporary directory for storage.
  *As built:* `Agent::builder()` returns `agent::AgentBuilder`, whose
  `build()` gives the `AgentBundle` (drive its runner, or wrap it in
  `Agent::new`). It takes `model` or `model_impl` (the caller's own
  `Model`), `provider`, `config`, `capability`/`capability_arc`,
  `registry`, `tool` and `storage`/`storage_dir`; `lulu_defaults()` loads
  the config files and sets storage to `~/.lulu`. `build_agent` with no
  config now uses `Config::default()` instead of reading the files. Storage
  is `config::StorageDirs` (config file, `sessions`, `logs` under one root;
  `StorageDirs::lulu_home()` is Lulu's), handed to capabilities as
  `CapabilityResources::storage` and kept, with the own tools and model,
  across a rebuild. `MemoryCapability::default()` now follows the agent's
  storage and, with none, stores nothing and says why; `in_storage` and
  `with_file_backend` fix a directory, and `register()` and the CLI use
  `~/.lulu`. `telemetry::init` takes the log directory, and `SessionStore`
  lost its home default. `agent` re-exports what the builder takes
  (`Config`, `StorageDirs`, `ProviderConfig`, `Model`, `Provider`, `Tool`,
  `ToolDef`). `http-host` takes `--model`, `--base-url` and `--storage`
  (default: a temporary directory) and reads no config; its tests build
  through the builder. Left as is: `capability-mcp`'s `configure` still
  reads the global config file instead of the agent's config.

- [x] **PR 15. Clients import only the front door.** (M)
  `agent` re-exports what a client needs (messages, model references, config
  types, events). `cli` and `acp` stop importing `config::`, `model::` and
  `capabilities_core::` directly.
  *Accept:* `clients/cli` and `clients/acp` depend only on `agent` plus the
  capabilities they register (extend the architecture test to check it).
  *As built:* besides the named re-exports (`agent::Config`, `ModelRef`,
  `Message`, `Part`, `Registry`, `Capability`, ...), `agent` re-exports the
  crates beneath it whole, as `agent::config`, `agent::model`,
  `agent::capabilities_core`, `agent::providers` and `agent::telemetry`, for
  the long tail a full frontend reads (config schema and saving, history and
  workspace helpers, model listing, logging); `agent` now depends on
  `telemetry` for that. The curated surface is PR 16's `lulu-sdk`. The rule
  in `architecture.rs` covers every client, `examples/` included:
  `http-host` dropped its `model` dev-dependency too. `acp` keeps
  `capability-permission` (it reads and sets the permission mode).
  `docs/crates-tree.html`'s dependency data follows the new edges.

### Phase 8. Package the SDK (#3, phase 3)

- [x] **PR 16. `lulu-sdk` umbrella crate and example.** (M)
  - `sdk/lulu-sdk` re-exports the curated API.
  - Default features: the capabilities that need nothing external.
    Opt-in flags: `browser`, `mcp`, `vision`, `web-fetch`, `web-search-ddg`,
    `web-search-exa`, `web-search-tavily`.
  - An example agent of about 50 lines, with a custom `#[tool]`, in
    `examples/`.
  - `lulu-sdk` is the one crate an agent in this repository depends on; the
    internal crates behind it stay free to change.
  *Accept:* the example builds and runs a turn against a loopback fake
  model; the SDK's README lists its features (check 6).
  *As built:* the defaults are `io`, `code` (turns `io` on), `permission`,
  `compaction`, `sanitizer`, `redaction`, `workspace-context`, `memory`,
  `grounding`, `tool-search` and `skills`. `lulu_sdk::builder()` is
  `Agent::builder()` with `capabilities::enabled()`, every enabled
  capability in the CLI's registration order (a test pins it), and each
  enabled crate is re-exported under `lulu_sdk::capabilities`. `#[tool]` is
  unchanged: `lulu_sdk::prelude` brings in the paths it expands to, through
  hidden modules that hold only those names. The example is
  `examples/sdk-agent`, whose own tool is a running tally kept across calls;
  `tests/turn.rs` runs the binary against a loopback fake OpenAI server that
  calls the tool twice. Besides `lulu-sdk` it uses `serde` and `tokio` from
  crates.io, for `#[derive(Deserialize)]` and `#[tokio::main]`. In
  `architecture.rs`, `lulu-sdk` is the one `sdk/` crate that may use
  `capabilities/`, only clients may use it, a client on it uses no other
  crate here, and `sdk-agent` is pinned to it alone. `lulu`, `acp` and
  `http-host` stay on `agent`, the full front door. `mcp` still reads
  `~/.lulu/config.yaml` (PR 14's gap); it is opt-in. `docs/crates-tree.html`
  leaves `lulu-sdk` out, like the examples.

## Not in this roadmap

- **The model as a per-session setting.** The model is part of the bundle,
  and changing it rebuilds the bundle. It needs its own design.
- **Any release.** No tags, no crates.io, no public packages: the repository
  stays private.
