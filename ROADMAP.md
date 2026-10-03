# Roadmap: limits that follow the session

Status: finished 2026-10-03 (#146, #148, #149; #147 fixed a race CI met on the way).

This file is a plan, not a description of the code. `GUIDELINES.md`
remains the authority for how the code works today; `docs/design/engines.md`,
`docs/design/tui.md` and `docs/design/acp.md` for what each part does and
shows. Work through it top to bottom: take the first unchecked PR, do it,
tick it, repeat. It is written so that one agent runs it from the first row
to the last with no one to ask.

It replaces the engines roadmap (finished 2026-10-02, PRs #133–#144); that
text is in git history. Its "Left for later" list, its live checks and its
carried-over ACP items are kept at the end of this file.

## Why

The engines roadmap made lulu learn a model's limits from the server and
count tokens the way the server does. Its own dogfood found three places
where the strategy still lets a session hit a wall:

1. **Compaction runs only between turns.** On oMLX with a 24,576-token
   window, twelve file-explaining turns ran clean. The thirteenth read one
   large file and the request jumped from under the compaction trigger
   (22,118) past the refusal limit (23,552). lulu refused it "context full"
   before sending, so there was no server overflow, but the turn died.
   Compaction would have run only after a turn that never finished.
2. **The window is read only when a model loads.** Ollama and LM Studio
   load a model on its first request, so at load time the window is
   unknown or only the training maximum. It stays that way until the next
   model switch. A server restarted with another window goes unnoticed
   too.
3. **The machine's memory limit is never learned.** The bug that started
   the engines roadmap was oMLX's prefill memory guard refusing a 15k-token
   prompt on a 262k window. lulu now names it ("The server ran out of
   memory") and shows oMLX's advice, but the next request is sized the
   same way and meets the same refusal.

## The goal, as checks

| Check | How it is verified |
|---|---|
| A long session does not end "context full" while its saved history could be compacted | Run-loop test; the 13-turn dogfood session from PR 12 of the engines roadmap finishes its thirteenth turn |
| A window unknown at load is learned within one turn | Loopback test with Ollama's `/api/ps` empty at load and loaded after the first chat |
| After an out-of-memory refusal, the next requests stay under the size that was refused | Run-loop test; `/model` shows the learned limit and where it came from |
| Every frontend shows the same facts in the same words | The TUI, ACP and one-shot tests of PR 11 of the engines roadmap, extended |

## Ground rules

- **The server's own answers over guesses**, and every number with its
  source, as before. A learned limit is labelled as learned.
- **Never lower a bar:** the coverage floor, lints, `just debt`, deleting
  or weakening tests, the `GUIDELINES.md` size budget.
- **Rust only.** No Python, bash or JS in the repository.
- **No network in tests.** Loopback servers replay the engine fixtures.
- **Context-budget thresholds live only in `BudgetLadder`.** A learned
  limit enters the ladder as an input limit; no second set of thresholds.
- **lulu never changes an engine's or the person's settings.** A learned
  memory limit is for the session; the person caps the window for good
  with `context_window`, and lulu says so.
- **Nothing is released:** no tags, no crates.io, no public packages.

## Decisions

| Decision | Rows |
|---|---|
| Compaction inside a turn reuses the compaction capability and its store contract: the saved conversation is compacted in the store, then the run reloads it as its carried history. No second summariser | PR 1 |
| It runs at most once per turn, only when the request is still over the refusal limit after shedding and the carried history is the larger part of it. Otherwise the turn ends "context full" as today | PR 1 |
| A limit read after a response replaces one from the same source, as reads at load do; it never replaces a configured value | PR 2 |
| A re-read happens only while the window is unknown, a training maximum or advertised, and at most once per turn. As built: advertised only on a prompt beyond it (PR 2 note) | PR 2 |
| A learned memory limit is a new `LimitSource` (`Memory`), kept in the session's state, never written to config. It is an input limit set a margin below the counted size of the refused request. As built: kept per endpoint and model in the process (PR 3 note) | PR 3 |
| It is forgotten on a model switch, a config change, and when a larger request succeeds. As built: on a change of the model or its settings (PR 3 note) | PR 3 |

## How the roadmap runs

One agent, one PR at a time, in a fresh worktree per PR.

| Step | What |
|---|---|
| 1 | Read this file (all of it the first time), `GUIDELINES.md`, and `docs/design/engines.md`. Create the worktree from an up-to-date `main`. Record `just debt`. |
| 2 | Build the row with its tests. Check every *Accept* line against the code before moving on. |
| 3 | Run `just verify`, `just deny`, `just msrv`, the visual check, `just debt`, and `just dogfood` on *Dogfood* rows. Fix until green. |
| 4 | Review: a subagent on `fable` gets the diff, the row, `engines.md` and `GUIDELINES.md`, and reviews as a reviewer would (correctness, tests that would fail with the change removed, every frontend the same, no bar lowered). Apply what it finds; rerun step 3. At most two rounds, then record what is still open in the PR body and go on. |
| 5 | `just coverage`. Push, open the PR with the gate results, wait for CI, merge it, `git pull --ff-only` on `main`, remove the worktree, tick the row (in the next PR). |

Dogfood runs on the oMLX at `localhost:8000` (Nemotron 3.5 Lightning
30B-A3B 4-bit) in a throwaway home and a throwaway copy of the
repository, with `context_window` capped where the row says. One-shot
refuses every approval in `default` mode, so the copy runs in `bypass`.
If oMLX's memory guard refuses, record it and retry once.

Context rules: state between PRs lives only in `main`, this file and the
PRs. Each row says everything it needs.

**When something is not covered here:** do not stop. Pick the option
closest to the ground rules (the server's own answer, the source of every
number shown, the smaller change, every frontend the same). Write the
choice and the reason in the PR body and in an *As built* note on the row.

## Phases and PRs

Size: S under a day, M a few days, each including tests.

### Phase 1. Compaction inside a turn

- [x] **PR 1. Compact the history before refusing a turn.** (M)
  `feat(agent)` *Dogfood*
  - Where the request cycle would refuse "context full" after shedding
    (`runtime/request_cycle.rs`, the pre-hook floor and the post-hook
    check), and the carried history (`TurnHistory`'s prefix) is the larger
    part of the request, the run asks for compaction once.
  - The session's history maintainer compacts the saved conversation with
    a new trigger (`HistoryMaintenanceTrigger::InTurn`), atomically as
    today. The run reloads its prefix from the store, rebuilds the
    request, and counts it again. The turn's own messages (its tail) are
    kept as they are.
  - The frontends say it the way they say an after-turn compaction
    (`present::compacted`), in all three, with a test in each.
  - Esc during the summary cancels it as it does after a turn; the turn
    then ends "context full".
  *Accept:* a run-loop test where carried history plus a large tool result
  is over the refusal limit compacts once and sends; a second refusal in
  the same turn ends "context full" with no second compaction; with no
  compaction capability loaded the turn ends "context full" as today;
  dogfood: the 13-turn session (24,576-token window, one file explained
  per turn) finishes its thirteenth turn.

  *As built* (#146):
  - **The pass:** `runtime/in_turn_compaction.rs`. The request cycle
    returns `compact_first` instead of refusing; the iteration compacts
    once (`compacted_in_turn`) and rebuilds with compaction off.
  - **Context:** `CapabilityContext` carries the bundle's
    `history_maintainer` and `transcript_label`, so an in-turn save writes
    the same model label as every other save.
  - **Resumed turns:** a resumed or retried turn carries a view with the
    unfinished runs left out. It compacts too, and carries the compacted
    conversation with the same runs left out.
  - **Saving:** `AgentBundle::run_turn` records the turn onto the
    conversation saved after the run. Without this the save wrote the old
    conversation back (review round 1).
  - **Frontends:** `AgentEvent::Compacted` gains `in_turn`. ACP shows it
    before `Done` only then; one-shot prints it on stderr; http-host gets a
    `compacted` frame.
  - **Differs from the row:**
    - Esc during the summary cancels the turn (Esc is the turn's abort and
      the summary runs inside it). The store holds either conversation
      whole.
    - Nothing is shown while the summary runs.
  - **Dogfood:** 15 turns, all green. Turn 9 compacted inside the turn
    (16 messages → 6), and later turns grew from the compacted size.
  - **Left for later:** a server `ContextOverflow` on a request lulu's
    estimate said fits still ends the turn without a compaction.
  - **CI:** a flaky ACP test it ran into was a real ordering race,
    fixed in #147.

### Phase 2. Limits that follow the server

- [x] **PR 2. Read the limits again after the first response.** (S)
  `feat(agent)`
  - After a response, while the model's window is unknown, a training
    maximum or advertised, the session runs the engine adapter's read
    again (`read_model_engine_limits`), at most once per turn, in the
    background as at load.
  - A window that changes this way refreshes the gauge, and `/model` ›
    `Engine and limits` shows it.
  - A response whose reported prompt size is above the known window also
    triggers a re-read: the server is serving more than lulu thought.
  *Accept:* a loopback Ollama whose `/api/ps` is empty at load and lists
  the model after the first chat: the window is `Engine` after turn one
  and the gauge shows it; a window already read from the engine is not
  read again; a configured window is never replaced.

  *As built* (#148):
  - **Where:** `Session::reread_limits_after_turn` runs after every turn
    that reached the server. It is skipped while the load's own reading
    runs, and spawned in the metadata-task slot under the current
    generation, so a model switch aborts it.
  - **Shared reading:** the load and the re-read share `LimitsReading`:
    detect, read, then report (`ModelMetadataReady` refreshes the gauge).
  - **When:** `AgentBundle::limits_worth_reading_again`. A prompt beyond
    the window is noted on `RequestCount` (reported sizes only, never a
    cut).
  - **Detection:** a server that answers its model list with a 5xx is no
    longer remembered as `Generic`, so one that was not up at load is
    found by a later reading.
  - **Differs from the row:**
    - An advertised window is read again only on a prompt beyond it: only
      gateways label one, and re-reading their list each turn would change
      nothing.
    - Failed and cancelled turns re-read too: the request may still have
      loaded the model.
  - **Left for later:** an endpoint whose window stays unknown for good (a
    generic server with no window anywhere) costs one model-list GET per
    turn.

- [x] **PR 3. Learn the memory limit from a refusal.** (M) `feat(agent)`
  *Dogfood*
  - A `ServerOutOfMemory` refusal of a request counted at N tokens leaves
    a learned input limit for the session, a margin below N
    (`LimitSource::Memory`, its words in `present`: "learned from an
    out-of-memory refusal"). It sits in the session's state beside
    `RequestCount` and enters `BudgetLadder` as an input limit, so
    shedding and compaction keep the next requests under it.
  - It is forgotten on a model switch, a config change, and when a
    request larger than it succeeds (the machine had room after all).
  - The out-of-memory problem's hint says what lulu did and how to make
    it last: "lulu will keep requests under about N tokens this session;
    set context_window in /model settings to keep it".
  - `/model` › `Engine and limits`, `/status` and ACP's `/settings` show
    it as the input limit with its source.
  *Accept:* a run-loop test where the server refuses at 15k for memory and
  the next request is sent under the learned limit; the limit is gone
  after a model switch and after a larger request succeeds; the three
  frontends show it in the same words; dogfood on oMLX with a session
  that met the memory guard continues instead of failing again.

  *As built* (#149):
  - **The model's limit:** `LimitSource::Memory` and
    `Model::memory_limit(Option<usize>)`. The OpenAI and Anthropic models
    keep the limit in a providers map beside the limits cache, and
    `resolve_limits` caps the input with it by size. So `limits()`, the
    budget, `/model`, `/status` and ACP's `/settings` all see it.
  - **The run** learns `N - N/10` from the refused request's counted size,
    never above a limit already learned. It forgets the limit when a
    request the server reads whole succeeds and is larger than the refused
    size; a cut or an unreported size never forgets.
  - **Words:** the out-of-memory cause adds "lulu will keep requests under
    about N tokens for this model; set context_window in /model settings
    to keep it", only while the window is known. "context full" names the
    limit when it binds.
  - **Differs from the row:**
    - The limit is kept per endpoint and model in the process, not in the
      session's state: the memory is the machine's, and ACP's sessions on
      one model share it. The words say "for this model".
    - It is forgotten when the model or its settings change, not on any
      config change: a mode or effort change must not undo it.
    - It does nothing while the window is unknown.
  - **Dogfood:** the memory guard could not be met. Nemotron (hybrid, small
    KV) on this 48 GB machine prefilled a 216,017-token prompt in 332 s,
    and past its 262,144 window oMLX refuses for length. In its place:
    - a 3-turn session on the build;
    - oMLX's two recorded mid-prefill aborts through both stream decoders;
    - run-loop and session tests.
  - **Left for later:**
    - The after-turn compaction measures against the window alone, not the
      learned limit.
    - The pre-hook floor counts a carried history's old tool output in
      full, so a carried history over the limit is refused or compacted,
      never shed.

### Phase 3. Close

- [x] **PR 4. Close the roadmap.** (S) `docs`
  - Tick PR 3, write its *As built* note.
  - `docs/design/engines.md`: a section "Limits during a session" with
    what each row built.
  - Mark this file "finished <date>" at the top; list what every row left
    out under "Left for later".
  *Accept:* every box above is ticked; `just verify` green on `main`; the
  dogfood sessions of PR 1 and PR 3 run again on `main`.

## Left for later

What this roadmap's rows left out, each with its reason. The next roadmap
takes them with the lists below.

- **Nothing is shown while an in-turn summary runs** (PR 1). The notice
  comes when the compaction ends; on a slow local model the turn sits
  quiet meanwhile.
- **A server overflow on a request lulu thought fits does not compact**
  (PR 1). The reactive path sheds and retries, then ends the turn; only
  lulu's own refusals compact first.
- **Esc during an in-turn summary cancels the turn** (PR 1), as Esc cancels
  any request, rather than ending it "context full" as the row said.
- **A window that stays unknown costs a model-list GET per turn** (PR 2):
  a generic server that names no window anywhere is read again after every
  turn.
- **The memory-guard dogfood could not be met** (PR 3). Nemotron on this
  48 GB machine stays under oMLX's guard up to its window. The PR 3 path
  is covered by recorded fixtures and tests, not a live session.
- **The after-turn compaction ignores a learned memory limit** (PR 3). It
  measures against the window alone; shedding and the in-turn pass keep
  requests under the limit.
- **The pre-hook floor counts carried tool output in full** (PR 3). A
  carried history over the limit is refused or compacted, never shed,
  though the request's working copy could shed it.
- **The TUI leaves a denied or stopped step "running"** (#147's review).
  ACP now announces a gated call with its permission request and settles
  it from the answer; the TUI keeps a running row under "Stopped by you".
  Filed as its own task.

## Carried over from the engines roadmap

What its rows left out, each with its reason. Not rows here; the next
roadmap takes them, except where a row above says so:

- **A creeping cut is named only at the floor** (PR 3). A cut reached by
  small steps shows only once a report falls under half of what was sent.
  A growth rule called an honest oMLX server a cut in dogfood and was
  removed. Until the floor, the budget runs at no less than half strength.
- **The capability context still carries the window as a bare count** (PR 4).
  Only the window matters to capabilities; a capability that needs a
  limit's source would need `ModelLimits` there.
- **The OpenAI cloud's count endpoint is not offered** (PR 8, PR 10). It
  takes only the Responses shape; offering it means translating Chat
  Completions messages to Responses input.
- **An OpenRouter variant id with no endpoints list keeps the catalog's
  advertised window** (PR 8). A 404 on `/models/{author}/{slug}/endpoints`
  (some routing variants) leaves the `Advertised` number.
- **Engines with no version endpoint record `version: unknown`** (PR 9).
  oMLX and LM Studio name none that lulu reads; their sidecars need the
  version added by hand.
- **`LiteLLM`'s counts are not offered** (PR 8). They are cl100k estimates
  without the upstream's template; lulu's own count is as good.
- **oMLX model aliases are not matched** (PR 7). Its model list names a
  model by id; an alias is read by the generic reading, not the adapter.
- **mlx_lm's "generation thread died" stays a plain failure** (PR 7). The
  research could not tie it to memory, so it is not read as out of memory.
- **The compaction count cannot be cancelled** (PR 10). It runs before the
  session's busy loop, bounded at two seconds, so Esc waits for it.
- **`maintenance_size` repeats the breakdown's preview** (PR 10) rather than
  sharing it with `breakdown_for`.
- **A named engine with no base URL is not flagged** (PR 11). Naming an
  engine that has no usual address for the protocol leaves the official
  endpoint in place, and `/model` says so only through its base URL.
- **An open `Engine and limits` sheet keeps its title** (PR 11) after a
  reload that changes the model; its facts reread on each key.
- **The knob row cannot say the window is below the training maximum**
  (PR 11). No training maximum is carried beside an engine's window, so the
  knob shows beside any window the engine reports.
- **Tier 3 adapters** (PR 2). TGI, KoboldCpp, LocalAI and Jan are named and
  read generically; an adapter follows only if someone uses one. TabbyAPI
  is not named at all: it is a rolling release with no tags.

- **A moving gauge is pinned only by tests** (PR 3, PR 12). One-shot shows
  no meter, so dogfood cannot watch it move; the relay and TUI tests pin it.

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

## Carried over from the ACP parity roadmap

Not in any row here; the next roadmap takes them:

- A message submitted while an idle `/resume` load is pending runs under
  the session being loaded, while the TUI names the old one for a setting
  until the load's reply lands.
- `/skills` has no usage hint (in ACP it is the skills capability's
  command, in the TUI its argument fills the sheet's filter).
- ACP's `/aside` waits for a running turn; its answering test is end to
  end in `acp_stdio.rs`.
- A cancelled `/resume delete` confirmation is not exercised over the
  wire; the unknown-value errors of `/mode`, `/effort`, `/profile` still
  say it in each client's own words.
- On `session/load` a diff's path is made absolute against the load
  request's folder, not the one the session was saved from.
- One-shot's incomplete error keeps `TurnIncomplete::notice`'s words after
  the shared title.
- `clients/cli/tests/shared_words.rs` repeats two scan helpers of
  `glyph/tests.rs`.
- Each client adds the sanitizer to `agent::aside::builder` itself.

## Not in this roadmap

- **Detecting the memory limit before a refusal.** Engines do not publish
  it in tokens; PR 3 learns it from the first refusal, and the configured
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
