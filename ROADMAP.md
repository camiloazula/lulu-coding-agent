# Roadmap: loose ends

Status: finished 2026-10-03 (#152–#160).

What this roadmap and the earlier ones left behind is kept in
`docs/backlog.md`, which outlives this file; the next roadmap starts there.

This file is a plan, not a description of the code. `GUIDELINES.md`
remains the authority for how the code works today; `docs/design/engines.md`,
`docs/design/tui.md` and `docs/design/acp.md` for what each part does and
shows. Work through it top to bottom: take the first unchecked PR, do it,
tick it, repeat. It is written so that one agent runs it from the first row
to the last with no one to ask.

It replaces the session limits roadmap (finished 2026-10-03, #145–#150);
that text is in git history. It takes that roadmap's "Left for later", the
items it carried over from the engines and ACP parity roadmaps that can be
built and tested here, and the TUI bug #147's review found. What it does
not take is listed under "Carried over", each with its reason.

## Why

Three roadmaps left a list of small gaps behind them. None stops a session
on its own, but together they are the places where a frontend says
something untrue for a moment, a budget check measures the wrong thing, or
two frontends say the same thing in different words:

1. **A step can read "running" after it stopped.** After a deny or an Esc,
   the TUI leaves the call's row running under "Stopped by you"; ACP now
   settles it (#147).
2. **The budget sometimes measures less than the rule it enforces.** The
   after-turn compaction ignores a learned memory limit; the pre-hook floor
   counts carried tool output that the request would shed; a server
   overflow on a request lulu thought fits never compacts.
3. **Words and checks drift between frontends.** A handful of messages and
   test helpers exist in two places, and a few cases are not tested over
   the wire.

## The goal, as checks

| Check | How it is verified |
|---|---|
| No step reads "running" once its turn has stopped | TUI tests in both event orders; ACP's existing protocol tests |
| A request is refused only when nothing lulu can do (shed, compact) brings it under every limit it knows | Run-loop tests; the 15-turn oMLX dogfood still finishes |
| The same fact or problem reads the same in every frontend | The shared-words tests, extended to each item moved |

## Ground rules

- **The server's own answers over guesses**, and every number with its
  source, as before.
- **Never lower a bar:** the coverage floor, lints, `just debt`, deleting
  or weakening tests, the `GUIDELINES.md` size budget.
- **Rust only.** No Python, bash or JS in the repository.
- **No network in tests.** Loopback servers replay the engine fixtures.
- **Context-budget thresholds live only in `BudgetLadder`.**
- **Every frontend shows a turn the same way**, in one PR.
- **Nothing is released:** no tags, no crates.io, no public packages.

## Decisions

| Decision | Rows |
|---|---|
| A step settles on the answer to its permission request, as ACP's does since #147: denied is failed, a stop settles every running step as stopped. A start or end that arrives later for a settled call changes nothing | PR 1 |
| The in-turn summary shows a notice when it starts, in `present`'s words, in every frontend; the after-turn one keeps its own | PR 2 |
| The capability context carries the model's `ModelLimits`, not a bare window; every budget a capability computes comes from `BudgetLadder::for_limits` | PR 3 |
| Shedding stays the first remedy: the floor measures the request as the working copy would be after shedding, and compaction runs only when that is still over | PR 4, PR 5 |
| An unknown window is read again after at most three turns in a row that learned nothing, then not until the model or its settings change | PR 6 |

## How the roadmap runs

One agent, one PR at a time, in a fresh worktree per PR.

| Step | What |
|---|---|
| 1 | Read this file (all of it the first time), `GUIDELINES.md`, and the design doc the row names. Create the worktree from an up-to-date `main`. Record `just debt`. |
| 2 | Build the row with its tests. Check every *Accept* line against the code before moving on. A test must fail with the change removed. |
| 3 | Run `just verify`, `just deny`, `just msrv`, the visual check on TUI rows, `just debt`, and the dogfood on *Dogfood* rows. Fix until green. |
| 4 | Review: a subagent on `fable` gets the diff, the row, the design doc and `GUIDELINES.md`, and reviews as a reviewer would (correctness, tests that would fail with the change removed, every frontend the same, no bar lowered). Apply what it finds; rerun step 3. At most two rounds, then record what is still open in the PR body and go on. |
| 5 | `just coverage`. Push, open the PR with the gate results, wait for CI, merge it, `git pull --ff-only` on `main`, remove the worktree, tick the row (in the next PR). |

Dogfood runs on the oMLX at `localhost:8000` (Nemotron 3.5 Lightning
30B-A3B 4-bit) in a throwaway home and a throwaway copy of the
repository, one-shot in `bypass`, `context_window: 24576`, one file
explained per turn for 15 turns. If oMLX is busy with other work, wait
for it rather than reading a slow turn as a hang.

Context rules: state between PRs lives only in `main`, this file and the
PRs. Each row says everything it needs.

**When something is not covered here:** do not stop. Pick the option
closest to the ground rules (the server's own answer, the source of every
number shown, the smaller change, every frontend the same). Write the
choice and the reason in the PR body and in an *As built* note on the row.

## Phases and PRs

Size: S under a day, M a few days, each including tests.

### Phase 1. Steps and notices

- [x] **PR 1. A stopped turn leaves no step running.** (M) `fix(tui)`
  - The approval prompt keeps the call's id. A deny settles that call's
    step as failed, in the active block or among the running steps, with
    the words a denied call's end shows (`docs/design/tui.md` §9.6,
    §9.11). A `ToolStart` or `ToolEnd` that arrives later for it changes
    nothing: the start travels apart from the request (through the run's
    relay) and usually lands after it.
  - A stop (Esc, a deny's stop, a cancelled run) settles every step still
    running as stopped, in the TUI and in ACP, in one word from `present`.
  - *Accept:* TUI tests where the start comes before and after the
    permission request, with a deny and with Esc, end with no running
    row; ACP's protocol test for a stop mid-call ends the call settled;
    the golden screens show it.

  *As built* (#152):
  - **Words:** `present::STEP_DENIED` ("Denied by you"), `STEP_STOPPED`
    ("Stopped before it finished") and `unfinished_step(why)`, a failure
    result whose `└` row reads it.
  - **TUI:** the card keeps the call's id and arguments; a deny settles
    the step at once, drawn from the card when its start has not arrived.
    `settled_calls` makes a later start or end change nothing. Every
    `Error` and an agent disconnect settle the running steps as stopped.
  - **ACP:** a deny settles the call with the same words; a stop, a stop
    while a request is open, and the agent gone settle every call still
    running.
  - **Left for later:** after a deny with calls in parallel, rows read in
    the order they settled; ACP's meta for a call announced from its
    request counts from the announcement; `Done` or `TurnIncomplete` with a
    lost `ToolEnd` still prints a frozen `running` row.

- [x] **PR 2. A notice while an in-turn summary runs.** (S) `feat(agent)`
  - When the run starts compacting inside a turn it emits an event
    (`RunEvent::Compacting`), relayed as a notice in every frontend in
    `present`'s words ("Compacting the conversation to make room"): the
    TUI row (§9.9), ACP's thought stream, one-shot's stderr, http-host's
    frame. The `Compacted` notice follows as today.
  - *Accept:* run-loop test for the order (Compacting, then Compacted or
    the refusal); a test in each frontend.

  *As built* (#153):
  - **Event:** `RunEvent::Compacting`, sent right before the pass runs. The
    pass is split into `in_turn_compaction::prepare` (`None` when nothing
    can run) and `Pass::run`, so the notice comes only when a compaction
    will run.
  - **Relay and words:** `AgentEvent::Compacting`, with
    `present::COMPACTING` ("Compacting the conversation to make room").
  - **Frontends:** the TUI's notice row, ACP's thought (the `Compacted`
    message follows it), one-shot's stderr, http-host's `compacting` frame.
  - **Left for later:** a failed or unchanged in-turn pass is only a log
    line, so the person reads "Compacting…" and then a refusal that still
    says "Run /compact".

### Phase 2. The budget measures what it enforces

- [x] **PR 3. Capabilities see the model's limits.** (M) `refactor`
  *Dogfood*
  - `CapabilityContext` carries `ModelLimits` (window, input, output cap,
    each with its source) instead of a bare window; `context_window()`
    stays as a helper. `HistoryMaintenanceContext` does the same.
  - The compaction capability decides on `BudgetLadder::for_limits`, so a
    learned memory limit or an engine's input limit moves its trigger.
  - *Accept:* a maintainer test where an input limit below the window
    trips the after-turn pass; every capability that sized from the
    window still passes its tests; the 15-turn dogfood finishes.

  *As built* (#154):
  - **Contexts:** `CapabilityContext::limits` and
    `HistoryMaintenanceContext::limits`, with a `context_window()` helper on
    each. `hook_ctx` sets the model's current limits.
  - **Compaction:** its trigger and `maintenance_size` use
    `BudgetLadder::for_limits`.
  - **TUI:** the meter's warning and `/context`'s autocompact buffer come
    from the same ladder (`App::budget_ladder`), so the gauge shows
    compaction where it fires (review round 1).
  - **Differs from the row:** memory recall and grounding's offload budget
    size one thing each and stay on the window; the guide budget reads only
    the window.
  - **Dogfood:** 15 turns green; turn 13 showed the new notice and compacted.
  - **Left for later:** under a binding input limit the trigger is the limit
    itself, with no headroom fraction as on a plain window.

- [x] **PR 4. The floor measures the request as it would be sent.** (M)
  `fix(agent)` *Dogfood*
  - The pre-hook floor (`runtime/request_cycle.rs`) counts carried tool
    output in full, though the working copy sheds it: a carried history
    over the limit is refused or compacted where shedding would have been
    enough. The floor measures the request with the working copy's
    shedding applied (the same `shed_stale_tool_results` pass, on a copy)
    before deciding.
  - *Accept:* a run-loop test where a carried history over the limit with
    old tool output is sent after shedding, no refusal and no compaction;
    one that is still over after shedding compacts (PR 1 of the session
    limits roadmap) or refuses as before; the dogfood finishes.

  *As built* (#155):
  - **The floor** measures a copy shed the way the working copy's shedding
    reaches: every body once there are more than the three it keeps, none
    of a few. Many old reads are shed and sent; a few large ones are kept
    and compacted as before.
  - **Differs from the row:** not "every body shed". Shedding down to none
    would also shed the result the model just asked for, so the floor
    mirrors the loop instead (review round 1).
  - **Real sessions:** the memory store spills large results to a file
    before they are carried, so the gap bites mostly on SDK runners without
    the memory capability, or near the limit.
  - **Dogfood:** 15 turns green; turn 12 compacted inside the turn.
  - **Left for later:** "carried is larger" is measured on the unshed
    history, so a turn may spend a summary that frees little (once a turn).

- [x] **PR 5. A server overflow compacts before it gives up.** (M)
  `fix(agent)`
  - The reactive path (`runtime/run_loop.rs`) sheds and retries on a
    `ContextOverflow`; with nothing left to shed it ends the turn. It now
    tries the in-turn compaction once first (same conditions: the carried
    conversation is the larger part, a maintainer and a session), then
    retries; a second overflow ends the turn as today.
  - The window named by the overflow, when there is one, is learned as
    today before the retry.
  - *Accept:* run-loop tests: an overflow with nothing to shed compacts
    and retries once and the turn finishes; a second overflow ends it;
    without a maintainer it ends as today.

  *As built* (#157):
  - **One step:** `Runner::compact_in_turn` holds the in-turn compaction
    (notice, pass, result) for both the request cycle's refusal and the
    reactive path.
  - **Tool choice:** both retries keep the refused request's tool choice; a
    recovering turn's forced choice was lost before on the shed retry too
    (review round 1).
  - **Left for later:** a retry spends an iteration against the cap, as the
    shed and truncation retries do.

- [x] **PR 6. An unknown window stops costing a request per turn.** (S)
  `fix(agent)`
  - The re-read after a turn (#148) stops after three turns in a row that
    learned no window, until the model or its settings change or a prompt
    beyond the window is reported.
  - *Accept:* the loopback test of #148 with an engine that never names a
    window reads three times, then not again; a model switch reads again.

  *As built* (#156):
  - **Why a read:** `AgentBundle::limits_worth_reading_again` returns a
    `RereadWhy` (`Unsettled` or `BeyondWindow`); a prompt beyond the window
    always reads.
  - **The count:** answered turns only. A failed or cancelled turn still
    reads but does not count, since the server may not have been up (review
    round 1).
  - **Reset:** on a model or settings change, by the identity check that
    forgets a learned memory limit (#149).

### Phase 3. Words and wiring

- [x] **PR 7. One set of words for the remaining problems and hints.** (S)
  `refactor`
  - The unknown-value errors of `/mode`, `/effort` and `/profile` come
    from `present` in both clients. One-shot's incomplete error uses the
    shared problem text (`present::Problem::text`), not
    `TurnIncomplete::notice`'s words after the title. `/skills` gets its
    usage hint in both clients.
  - `clients/cli/tests/shared_words.rs` uses `glyph`'s scan helpers
    instead of repeating them.
  - *Accept:* `shared_words.rs` covers each moved message; the client
    tests read them from `present`.

  *As built* (#158):
  - **Unknown values:** `present::unknown_setting` takes a typed `Setting`,
    not a free string.
  - **Differs from the row:** `/skills`'s usage hint is in the TUI only.
    ACP's `/skills` takes no text, so a hint there would promise what it
    does not do (review round 1).
  - **One-shot:** the incomplete error is the problem's title and detail on
    one line.
  - **Scan helpers:** one `source_scan` module, shared by the glyph and
    theme tests and `shared_words.rs`.

- [x] **PR 8. The side agent and resumed sessions are wired once.** (S)
  `refactor`
  - `agent::aside::builder` adds the sanitizer itself; the clients stop
    adding it.
  - On `session/load`, a diff's path is made absolute against the folder
    the session was saved from (its sidecar's cwd), not the load request's.
  - A cancelled `/resume delete` confirmation is exercised over the wire
    (ACP protocol test).
  - *Accept:* a test for each; ACP's load test with a session saved in
    another folder shows the diff under that folder.

  *As built* (#159):
  - **Differs from the row:** `builder` takes the sanitizer as a required
    argument instead of adding it. `sdk/agent` may not depend on a
    capability (architecture test); a required argument is the strongest
    "wired once" within that rule.
  - **The saved folder:** `SessionMemory::session_meta`, which reads the one
    transcript (`SessionStore::meta`, forwarded by the memory handle). A
    saved folder that is not absolute (`"."` when the working directory was
    unknown) falls back to the request's (review round 1).
  - **Left for later:** a loaded session saved again records the folder
    `lulu acp` runs in, so a later load names that one; fixing it needs a
    folder per message.

- [x] **PR 9. A message during a pending /resume runs where it says.** (M)
  `fix(tui)`
  - A message submitted while an idle `/resume` load is pending runs under
    the session being loaded, while the TUI names the old one (for a
    setting) until the load's reply lands. The TUI holds the message until
    the load settles, then sends it under the loaded session, and every
    name the TUI shows follows the session the agent will use.
  - *Accept:* a TUI test that submits during a pending load and checks the
    op's session id and the names shown before and after the reply.

  *As built* (#160):
  - **Routing:** `submit_route` decides where a message goes (`Run`,
    `Queue`, `QueueFull`, `Refuse`). It holds while `pending_reply.loading`
    is set, so a load `/clear` let go of holds nothing; the queue cap
    covers both kinds of queueing.
  - **Names:** `App::session_value` gives the loading session's mode,
    effort and profile until the load lands.
  - **A failed load** sends none of the queued messages: their text, with
    its images, goes back in an empty input, with an error (review rounds
    1 and 2).
  - **Left for later:** with text already in the input, the returned
    messages stay only in its history and their images are dropped (the
    error says so).

### Phase 4. Close

- [x] **PR 10. Close the roadmap.** (S) `docs`
  - Tick PR 9, write its *As built* note.
  - The design docs say what each row changed (`tui.md`, `acp.md`,
    `engines.md`).
  - Mark this file "finished <date>" at the top; list what every row left
    out under "Left for later".
  *Accept:* every box above is ticked; `just verify` green on `main`; the
  15-turn dogfood runs again on `main`.

  *As built*:
  - **`main` at #160:** `just verify` green (2,181 tests). The 15-turn
    oMLX session finished, every turn exit 0; turn 13 showed the
    compacting notice and compacted inside the turn (24 messages → 6).
  - **Docs:** `tui.md` and `acp.md` name `present::unknown_setting` (PR 7
    changed no design doc); the other rows updated theirs in their PRs.

## Left for later

What this roadmap's rows left out, each with its reason. The next roadmap
takes them with the list below.

- **After a deny with calls in parallel, rows read in the order they
  settled** (PR 1), not the order they started.
- **ACP's meta for a call announced from its permission request counts
  from the announcement** (PR 1), not from the call's start.
- **A `Done` or `TurnIncomplete` that lost a `ToolEnd` still prints a
  frozen `running` row** (PR 1). Only an error, a stop or a disconnect
  settles running steps.
- **A failed or unchanged in-turn summary is only a log line** (PR 2). The
  person reads "Compacting…", then a refusal that still says "Run
  /compact".
- **Under a binding input limit the compaction trigger is the limit
  itself** (PR 3), with no headroom fraction as on a plain window.
- **"The carried conversation is the larger part" is measured unshed**
  (PR 4), so a turn may spend its one summary where it frees little.
- **An overflow retry spends an iteration against the cap** (PR 5), as the
  shed and truncation retries do.
- **A loaded session saved again records the folder `lulu acp` runs in**
  (PR 8), so a later load replays its old diffs under that folder. Fixing
  it needs a folder per message.
- **`/resume`'s `ctrl+d` can delete the session being loaded** (PR 9's
  review). Only the current session counts as in use; it was so before.
- **A failed load's queued messages lose their images when the input has
  text** (PR 9). The text stays in the input's history; the error says the
  images were dropped.

## Carried over

Not rows here, each with its reason; a later roadmap takes them:

- **The memory-guard dogfood** (session limits PR 3). Nemotron on this
  machine stays under oMLX's guard up to its window; it needs another
  model or guard tier, which lulu never changes.
- **Esc during an in-turn summary cancels the turn** (session limits
  PR 1). Esc is the turn's abort; ending it "context full" instead would
  need a second cancel path for one case.
- **A creeping cut is named only at the floor** (engines PR 3). A growth
  rule called an honest oMLX server a cut in dogfood and was removed; a
  better rule needs live measurements.
- **The OpenAI cloud's count endpoint is not offered** (engines PR 8,
  PR 10). It takes only the Responses shape, and the cloud cannot be
  checked from here.
- **An OpenRouter variant id with no endpoints list keeps the catalog's
  advertised window** (engines PR 8). Needs live OpenRouter answers.
- **Engines with no version endpoint record `version: unknown`** (engines
  PR 9). By hand, with the live checks.
- **`LiteLLM`'s counts are not offered** (engines PR 8). They are
  cl100k estimates; lulu's own count is as good.
- **oMLX model aliases are not matched** (engines PR 7). Needs oMLX's
  alias answers recorded live.
- **mlx_lm's "generation thread died" stays a plain failure** (engines
  PR 7). Not tied to memory by its source.
- **The compaction count cannot be cancelled** (engines PR 10). Bounded at
  two seconds; a cancel path is more than it saves.
- **`maintenance_size` repeats the breakdown's preview** (engines PR 10).
  Two callers, one shape; left until a third.
- **A named engine with no base URL is not flagged** (engines PR 11), and
  **an open `Engine and limits` sheet keeps its title** after a reload
  (engines PR 11). Small; next to any `/model` work.
- **The knob row cannot say the window is below the training maximum**
  (engines PR 11). No training maximum is carried beside an engine's
  window.
- **Tier 3 adapters** (engines PR 2). Only if someone uses one.
- **A moving gauge is pinned only by tests** (engines PR 3, PR 12).
  One-shot shows no meter.
- **ACP's `/aside` waits for a running turn** (ACP parity). It answers
  after the turn; answering mid-turn needs a second model call beside the
  run, which the side agent's design rules out.

## Live checks (after this roadmap, by hand)

Not rows: Camilo runs them on his machines when he chooses, with
`lulu engine check --record` against each engine's latest release (one at
a time, a tiny model, a small window), and a short lulu session on each. A difference
from the docs-built fixture is a fix PR: the live recording replaces the
fixture, and the adapter changes until its tests pass on it.

| Machine | Engines |
|---|---|
| macOS (this one) | oMLX, Ollama, LM Studio, llama.cpp server, mlx_lm.server, LiteLLM proxy (in front of oMLX) |
| Linux | vLLM, SGLang (both need an NVIDIA GPU or their CPU builds), llama.cpp server, Ollama, TGI if it stayed in Tier 3 |
| Windows | LM Studio, Ollama, KoboldCpp, Jan |

The open questions listed in each engine's section of `engines.md` are
the checklist; an engine is done when its section has none left and its
fixtures are `live`.

### Open questions by engine

Gathered from each engine file's "Open for the live check" (one
question each, shortened; the file has the detail). One question applies to
every engine: whether its reported prompt count includes a cached prefix
(`engines.md`, "Open for the live check").

#### oMLX (`docs/design/engines/omlx.md`)

- [x] Does a Messages request over the window really return the OpenAI-shaped 400 body (not an Anthropic `{"type":"error"}`)? Yes: the live run in #141 recorded it (`omlx/error-overflow.json`).
- [ ] How far does `count_tokens` drift from the prompt count the window check uses, with tools and thinking on (Qwen3.x templates)?
- [ ] Is `tool_choice: "required"` or a named function honoured anywhere on Chat Completions (for example by the grammar or tool-parser path)?
- [ ] When a reply runs past `max_model_len` (prompt near the window plus a large `max_tokens`), does generation fail, degrade, or keep going?
- [ ] Does `max_model_len` change after a per-model `max_context_window` override is set in the admin UI, without a restart?

#### Ollama (`docs/design/engines/ollama.md`)

- [ ] Does `/api/ps` `context_length` equal the slot `n_ctx` llama-server really uses?
- [ ] With the VRAM-tier default and 2+ parallel, does the OOM fallback show in `/api/ps` immediately after load?
- [ ] Is `ErrLoadRequiredFull` ("unable to load full model on GPU") ever returned to an HTTP client, and with what status?
- [ ] Mid-stream error on `/v1/chat/completions`: `ChatWriter.writeResponse` will try to parse `{"error":"..."}` as a ChatResponse once the status is 200. What does the client actually see?
- [ ] Exact OOM text from a real load failure on Metal (the last llama-server stderr line).
- [ ] Confirm `usage.prompt_tokens` < lulu's own count is a reliable sign that silent truncation happened.
- [ ] With the KV cache reused across turns, does `prompt_eval_count` (and so `usage.prompt_tokens`) count the whole prompt, or only the tokens evaluated after the cached prefix?

#### LM Studio (`docs/design/engines/lmstudio.md`)

- [ ] Does `GET /api/v0/models` include `loaded_context_length` for a loaded model on 0.4.25, and does it equal `/api/v1/models` `loaded_instances[].config.context_length`?
- [ ] Default Context Overflow policy on 0.4.25 for a freshly downloaded GGUF model and for MLX.
- [ ] Over-window on `/v1/chat/completions` non-streaming: status code and exact body. Streaming: still 200 + `event: error`?
- [ ] Same for `/v1/messages`: error shape (Anthropic or OpenAI style)?
- [ ] `finish_reason` / `stop_reason` when generation stops with `contextLengthReached`.
- [ ] Default output cap when `max_tokens` is omitted.
- [ ] Does `/v1/models` still report `owned_by: "organization_owner"`, and is `X-Powered-By: Express` still sent?
- [ ] Does `max_completion_tokens` work or is it ignored?
- [ ] With `parallel` > 1 and unified KV, is `loaded_instances[].config.context_length` the whole shared pool or per request?
- [ ] OOM at load through the API: status and body.

#### llama.cpp server (`docs/design/engines/llamacpp.md`)

- [ ] With default auto `-np` (4 slots, unified KV), does a single request near `n_ctx` succeed while the other slots are idle, and does an idle slot's cached prompt get evicted (`try_clear_idle_slots`) before failing?
- [ ] Exact `n_ctx` after `--fit` on a 36 GB Mac for a 30B-A3B Q4 model: how far below `n_ctx_train`?
- [ ] Does `/v1/messages/count_tokens` count `tools` and `system` the same way inference does (it goes through the same converter, so expected yes)?
- [ ] Is `finish_reason: "length"` from a full window distinguishable in any OpenAI-route field (e.g. `timings`)?
- [ ] Confirm the object-form `tool_choice` fallback is silent (200) rather than 400.

#### mlx_lm.server (`docs/design/engines/mlx-lm.md`)

- [ ] Does an MLX/Metal out-of-memory during prefill raise a Python exception (which kills the generation thread, as above) or abort the whole process?
- [ ] Does `max_tokens: 0` really kill the generation thread on a batchable model?
- [ ] Do models whose `make_cache` builds rotating caches for sliding-window layers (for example Gemma or Mistral variants) silently drop old context on a long prompt?
- [ ] Is the `Server: BaseHTTP/0.6 Python/…` header present as expected (no proxy rewriting it)?

#### vLLM (`docs/design/engines/vllm.md`)

- [ ] Does an oversized chat prompt usually produce the "at least N" form (i.e. does the chat path tokenize with `max_length = max_input_tokens + 1`)?
- [ ] Prompt exactly equal to `max_model_len` with no `max_tokens`: passes validation, then default `max_tokens` = 0 — does the request error or return empty?
- [ ] Does `/v1/messages/count_tokens` return the overflow 400 for a prompt over the window (inferred), while `/tokenize` counts it?
- [ ] Is `strict` in tool definitions accepted silently or rejected?
- [ ] Exact `Server` header value on a default `vllm serve`.
- [ ] Rust frontend (`VLLM_USE_RUST_FRONTEND=1`): error envelope and whether `/v1/models` still carries `max_model_len`.

#### SGLang (`docs/design/engines/sglang.md`)

- [ ] Exact JSON layout of `GET /server_info` (flat keys like `context_length`, `allow_auto_truncate`, or nested by arg group)?
- [ ] Is `max_req_input_len` in `/server_info` the per-DP-rank-0 value and stable after startup?
- [ ] Does `GET /` return the JSON-quoted string `"SGLang is running"`, and with what content type?
- [ ] Streaming overflow from the scheduler: confirm the first SSE event is the error (HTTP 200), and whether any chunk sits between it and `data: [DONE]` (the fixture assumes none).
- [ ] Typical gap between `/tokenize` `max_model_len` (tokenizer) and `/v1/models` `max_model_len` on a real model.
- [ ] Real `Server` header.

#### Anthropic cloud (`docs/design/engines/anthropic.md`)

- [ ] Exact current `prompt is too long` message text and whether it still includes `<N> tokens > <limit> maximum`.
- [ ] Exact integer `max_input_tokens` for 1M models (1,000,000?), and does any current model return `null`?
- [ ] Exact 400 message when `max_tokens` exceeds the model's `max_tokens`.
- [ ] Does `count_tokens` itself reject a prompt larger than the window, or count it?

#### OpenAI cloud (`docs/design/engines/openai.md`)

- [ ] Exact Chat Completions 400 body for an over-window request on a current model (`message` wording, `param`).
- [ ] Does Chat Completions reject prompt + `max_completion_tokens` > window, or only prompt > "Maximum input tokens"?
- [ ] Default output cap when `max_completion_tokens` is omitted (model max)?
- [ ] `owned_by` values on current models (`"system"`, `"openai"`)?
- [ ] Rate limit / cost of `/v1/responses/input_tokens`.

#### OpenRouter (`docs/design/engines/openrouter.md`)

- [ ] Does OpenRouter tokenize and pre-filter endpoints by prompt length, or forward and relay the provider's 400? This decides whether the enforced window is the smallest endpoint's or the largest's.
- [ ] What is the exact `error.message` for an over-window request with compression disabled?
- [ ] Is top-level `context_length` always ≥ every endpoint's `context_length`, or does it equal `top_provider.context_length`?
- [ ] What is the default output cap when `max_tokens` is omitted: the endpoint's `max_completion_tokens`, the provider default, or OpenRouter's "fixed per-request cap"?
- [ ] Does Chat Completions ever turn `context_length_exceeded` into a 200 with `finish_reason: "length"`, as the Responses API does?
- [ ] Is `per_request_limits` ever non-null today, and is it enforced (and with what error)?
- [ ] Does every chat response carry `id` = `gen-…`, a top-level `provider`, and the `X-Generation-Id` header?
- [ ] Is mid-stream `error.code` a number (Errors page) or a string like `"server_error"` (Streaming page example)?
- [ ] What does a request with `max_tokens` above every endpoint's `max_completion_tokens` return: 404 "No allowed providers…", 503, or 400?
- [ ] Does `/api/v1/messages` behave like Anthropic for overflow (400 `invalid_request_error` + `error_type`) and accept omitted `max_tokens`?
- [ ] Does `GET /api/v1/models` answer without an `Authorization` header?

#### LiteLLM proxy (`docs/design/engines/litellm.md`)

- [ ] Does `GET /v1/models` carry a `server` header and any `x-litellm-*` headers?
- [ ] For a `hosted_vllm` deployment against vLLM, does `/v1/models` show the discovered `max_input_tokens` right after startup?
- [ ] The exact overflow message tail with default proxy settings: are the `context_window_fallbacks=None…` and `Received Model Group=…` suffixes both present?
- [ ] Does `/v1/messages` to a non-Anthropic upstream produce the same `litellm.ContextWindowExceededError` message chain inside the Anthropic envelope?
- [ ] What does `/v1/messages` return when `max_tokens` is omitted: a 400 or a 500 (`TypeError`)?
- [ ] For an `ollama_chat/<model>` deployment not in the static map, does `/v1/models` advertise the `/api/show` training maximum?
- [ ] Do the lulu native probes (`<root>/api/tags`, `/api/v1/models`, `/api/v0/models`, `/props`) all 404 on the proxy?
- [ ] Is the `/utils/token_counter` count for `"Hello, how are you?"` 13 (cl100k + ChatML overhead), as hand-computed in `count.json`?
- [ ] Is the mid-stream error frame's `type` `null` or the string `"None"` for real upstream failures, and does a `[DONE]` follow in practice?
- [ ] Does `max_completion_tokens` reach vLLM, llama.cpp and Ollama upstreams unchanged, or is it rewritten anywhere for `openai/` deployments?

#### TGI (`docs/design/engines/tgi.md`)

- [ ] Does a v3.3.7 image report `"version": "3.3.6-dev0"` in `/info` and `system_fingerprint` (workspace version not bumped at the tag)?
- [ ] Does an OpenAI-style `response_format` (`json_schema`, or `json_object` with no `value`) give a 422 deserialization error, and with what body?
- [ ] What exact text does a generation-time CUDA OOM produce on a current image, and does the shard really exit afterwards (the `RuntimeError` → `shutdown_callback` path)?
- [ ] Does a request with `max_tokens` larger than the remaining window, which passes validation through the 1024-chunk check, end with `finish_reason: "length"` at the window and no error?
- [ ] Is `owned_by` always the full model id (e.g. a local path when TGI was launched from a directory)?
- [ ] Do the TGI llama.cpp, TRT-LLM, Neuron and Gaudi backends fill `/info` `max_total_tokens` the same way?
- [ ] Is a `Server` response header added by any layer (axum/hyper, or the official image)?

#### KoboldCpp (`docs/design/engines/koboldcpp.md`)

- [ ] Does a real CUDA/Metal out-of-memory during decode reach the `Failed to predict` path (HTTP 500 generic body), or does ggml abort the whole process (connection reset)?
- [ ] In legacy (non-GGUF) mode, `/api/extra/true_max_context_length` reports `maxctx` while the C++ clamps it to 16384.
- [ ] Does `usage.prompt_tokens` on a truncated request equal `n_ctx − max_length` exactly, so it can serve as a reliable truncation signal, including when ContextShift and FastForward reuse the cache?
- [ ] Does a `/api/extra/tokencount` count with `messages` match `usage.prompt_tokens` for the same untruncated chat request (BOS, generation prompt, no tools)?
- [ ] Which `sanitize_string` characters change in the model id?
- [ ] With `--jinja_tools`, can the native parser return more than one tool call in a turn, and are the ids unique (`call_<random 5 digits>`)?

#### LocalAI (`docs/design/engines/localai.md`)

- [ ] Does `POST /api/show` return `general.context_length` for a GGUF model whose YAML sets no `context_size`, meaning the guessed value is stored in the loader's config at startup?
- [ ] Does the guessed `context_size` survive in `/api/models/config-json/<name>` the same way?
- [ ] The exact non-streaming overflow body on a real `llama-cpp` model: confirm "request (N tokens) exceeds the available context size (M tokens), try increasing it" and HTTP 500.
- [ ] With `max_tokens` omitted and a full window, confirm `finish_reason: "stop"`.
- [ ] On Apple Silicon (Metal), what does a too-large `context_size` load failure body say?
- [ ] `GET /version` on the official Docker images: is it `"v4.10.0 (<sha>)"` or something else (Dockerfile build args)?
- [ ] Does a `Server` response header exist?
- [ ] What do the non-llama.cpp LLM backends (vllm, sglang, transformers, mlx, ik-llama-cpp, turboquant, vllm-cpp) return on overflow, and does `context_size` mean anything to them?
- [ ] Is `strict: true` on a tool enforced (grammar), or only parsed?
- [ ] Does `/v1/tokenize` on a `use_tokenizer_template` model ever apply the template, or a BOS?
- [ ] Does Ollama `options.num_ctx` below the configured size change anything for an already-loaded model?

#### Jan (`docs/design/engines/jan.md`)

- [ ] On a default desktop install (parallel=1 + reserved slot, `kv_unified` auto, ctx 8192), does an over-4096-token request get `exceed_context_size_error` with `"n_ctx":4096`?
- [ ] Does a successful proxied response carry `Server: llama.cpp`, and does Jan's own `/v1/models` response carry no `Server` header?
- [ ] Does the 600 s reqwest timeout cut a long SSE stream, or a slow cold autoload, with `502 Proxy request to model failed: ...`?
- [ ] What exact body and status come back when a model OOMs during an autoload through the proxy?
- [ ] For a `/v1/messages` overflow, what does the client finally receive (status, body), and how long does the double attempt take?
- [ ] Is MLX's `code: null` emitted or omitted, what is its 404 body for `/v1/messages/count_tokens`, and does an over-long prompt to MLX fail or degrade?
- [ ] Does `GET /props` with no prefix still 404, and do un-prefixed `/chat/completions` calls route like `/v1/chat/completions`?

#### Others (Docker Model Runner, Lemonade, vllm-mlx, TabbyAPI, llamafile) (`docs/design/engines/others.md`)

- [ ] **DMR:** with neither a runtime nor a packaged context size, DMR passes no `--ctx-size`: what window does the bundled llama-server load with, and do `dmr.context_window` or `/engines/_configure` ever show it?
- [ ] **DMR:** what root will lulu derive from the documented base `http://localhost:12434/engines/v1`?
- [ ] **DMR:** `dmr.context_window` is not read: confirm it is only the packaged default, not the runtime size.
- [ ] **Lemonade:** is there an undocumented `/props` or bare `/tokenize` passthrough at the server root, and does `context_length` change when `/api/v1/load` passes another `ctx_size`?
- [ ] **Lemonade:** for `ryzenai-llm` and `flm`, is `context_length` present and enforced the same way as for `llamacpp`?
- [ ] **vllm-mlx:** is any context limit enforced at all?
- [ ] **TabbyAPI:** does lulu's generic pass recurse into `meta` on `/v1/models` entries?
- [ ] **TabbyAPI:** confirm detection settles it as generic (its `owned_by`) and never as llama.cpp, though it answers `/props`.
- [ ] **llamafile:** confirm `owned_by: "llamacpp"` on a real 0.10.6 binary, and that `/props` answers in combined mode as well as in `--server` mode.


## Not in this roadmap

- **Detecting the memory limit before a refusal.** Engines do not publish
  it in tokens; lulu learns it from the first refusal (#149), and the configured
  `context_window` is the lasting cap.
- **Changing an engine's settings** (Ollama's `num_ctx`, oMLX's memory
  guard). Lulu reports them; the person changes them.
- **A provider per engine**, or Ollama's native `/api/chat`.
- **Bundled tokenizers.**
- **Several endpoints per provider** (two local servers at once). If it is
  ever needed, the fix is named endpoints, each with its protocol, URL and
  engine.
- **ACP usage updates.** ACP keeps ignoring `ContextUsage`.
- Any release: no tags, no crates.io, no public packages.
