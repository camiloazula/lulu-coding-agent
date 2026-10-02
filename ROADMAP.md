# Roadmap: engines, limits and token counts

Status: proposed 2026-10-02.

This file is a plan, not a description of the code; `GUIDELINES.md` remains
the authority for how the code works today, and `docs/design/tui.md` and
`docs/design/acp.md` for what each client shows. Work through it top to
bottom: take the first unchecked PR, do it, tick it, repeat. It is written
so that one agent runs it from the first row to the last with no one to ask.

It replaces the ACP parity roadmap (finished 2026-10-02, PRs #123–#131);
that text is in git history, and its "Left for later" list is carried over
at the end of this file.

## Why

On 2026-10-02 a two-search turn on a local model (Ornith 35B-A3B on oMLX,
`anthropic` provider, `base_url: http://localhost:8000`) ended with
`✗ The turn failed · Model: context overflow` while the gauge read 3%.
Nothing overflowed:

- oMLX answered `400: oMLX prefill memory guard rejected this prompt …
  Close other apps to free RAM … or reduce context length`. The machine was
  out of RAM at about 15k prompt tokens of a 262k window.
- `is_context_overflow` (`sdk/providers/src/http/error.rs`) matches the bare
  phrase `context length`, so the server's *advice* became
  `ModelError::ContextOverflow`. The run loop shed tool results and retried
  (useless against RAM), then showed "context overflow" and hid the
  server's message, which said exactly what to do.
- The gauge (`ContextUsage`) is measured only at turn boundaries, from the
  carried history (user/final-assistant pairs, no tool calls or results),
  with a 4-characters-per-token guess. It cannot see a turn grow.

Looking further found the same family of gaps everywhere lulu reasons about
size:

1. **One number for three things.** A model's training maximum, the limit
   the engine enforces right now, and what the hardware can serve are
   different numbers. `context_window.rs` sniffs ~15 key names and takes
   the first match, mixing training maxima (`max_position_embeddings`,
   `n_ctx_train`, LM Studio's `max_context_length`, Ollama's
   `<arch>.context_length`) with enforced ones.
2. **No engine knowledge.** oMLX, Ollama, LM Studio, llama.cpp, vLLM,
   SGLang, mlx_lm.server and others each publish their enforced limit in a
   different place, enforce it differently (reject up front, stop
   generating, or silently cut the prompt) and word their errors
   differently. Lulu treats them all as one generic server.
3. **Output is not budgeted.** The window is shared by input and output on
   almost every engine. `BudgetLadder` holds back a fixed 20% for output,
   while requests send `max_tokens: 8192` (a hard-coded floor for
   Anthropic, `LOCAL_DEFAULT_MAX_TOKENS` for local OpenAI). On a small
   window a strict engine rejects every request; on a large one tens of
   thousands of tokens of input space go unused; at `effort max` reasoning
   can use the whole 8192 before the answer starts.
4. **No real token counts.** `model::estimate` (4 chars/token, called
   "generous") is the only counter. Code and JSON run nearer 3 chars/token,
   so on a tool-heavy turn it underestimates and every threshold fires
   late. The provider's reported `input_tokens` arrive on every response
   and are only summed as usage.

## The goal, as checks

1. **A server's real problem reaches the person.** A memory or capacity
   error (oMLX's prefill guard, a `507`, an engine's "out of memory") is
   `ModelError::ServerOutOfMemory`, never `ContextOverflow`; it is not
   shed-and-retried; every frontend shows its own problem title with the
   server's message as the cause. Any provider error lulu cannot classify
   shows the server's message too.
2. **Each engine is known by name.** `model::Engine` is the canonical
   identity of the server behind a `base_url`. Each provider section has
   `engine: auto | <engine>` (default `auto`); `auto` detects it from the
   server's own responses. `docs/design/engines.md` records, per engine,
   how it is detected and where its limits and token counts live, built
   from each engine's specs, docs and source; each engine's responses are
   test fixtures that say where they came from (`docs`, `source` or
   `live`), and `lulu engine check` re-records them from a real server.
3. **Limits are three numbers with a source.** `Model::limits()` returns
   `ModelLimits { window, input, output_cap }`, each a `Limit { tokens,
   source }` or `None` when unknown, in place of `context_window_tokens() ->
   usize` and its `0` sentinel. An engine
   adapter reports the limit the engine enforces; a training maximum is
   never reported as an enforced window without saying so. A configured
   `context_window` (and `max_tokens`) still wins over everything.
4. **Lulu holds back what it asks for.** The output reserve is the
   `max_tokens` the next request will actually send, clamped to the output
   cap; the input budget is the window minus that. Near the end of the
   window `max_tokens` shrinks (`min(configured, output cap, window −
   prompt)`) so a strict engine gets a smaller valid request instead of a
   rejection, and compaction fires before replies get too short.
5. **Counts are real after the first request.** The count of a request is
   the last reported `input_tokens` plus an estimate of only what was
   appended since, with a per-model ratio correcting the estimate. Where
   the engine can count (`/v1/messages/count_tokens`, `/tokenize`), lulu
   asks it for an exact number whenever an estimate lands near a threshold.
   No tokenizer is bundled.
6. **The gauge follows the turn.** `ContextUsage` is sent after every model
   response in a turn, from the counted request, not only at turn
   boundaries.
7. **The person can see and override all of it.** `/model` settings show
   the detected engine (with an override picker), each limit with its
   source, and the current input budget; ACP's `/settings` prints the same
   facts.

## Ground rules

**Workflow**
- `main` is PR-only. One PR per row below, in order. Branch from an
  up-to-date `main`, named `<type>/<short-name>` (`feat/`, `fix/`,
  `refactor/`, `test/`, `docs/`, `chore/`).
- Work in a git worktree under `.claude/worktrees/<short-name>`:
  `git pull --ff-only` on `main` in the main checkout, then
  `git worktree add .claude/worktrees/<short-name> -b <type>/<short-name> main`.
- The PR title is a conventional commit, for example
  `fix(providers): a server out of memory is not a context overflow`. The
  body links the PR's row here and names the design-doc sections it
  touches.
- **Merging:** the agent running this file merges its own PR (squash) with
  `gh pr merge --squash --delete-branch` once every gate passes, CI is green
  and the review step (below) is done. Then `git pull --ff-only` on `main`
  and remove the worktree if `gh` left it.
- After merging: tick the box here and add an *As built* note wherever the
  result differs from the plan (commit it with the next PR; the last PR
  ticks itself).

**Gates.** Every gate runs locally and its result goes in the PR body
(copy the last lines of each). CI runs on the PR; a red CI check is real
and is fixed before merging.
- Run cargo with the pinned toolchain: `PATH="$HOME/.cargo/bin:$PATH"`.
- Before gating a new worktree with a shared target dir, run
  `cargo clean -p capability-io -p capability-workspace-context -p lulu`.
- `just verify` must pass before every push. Run `cargo lint` first.
- `just deny`, `just msrv` (MSRV 1.95).
- `just coverage` (floor in `.github/workflows/coverage.yml`, never
  lowered). Run it once per PR, after the review step.
- `just debt` must not go up (0 today).
- **Visual check** for any PR that changes what the TUI draws: read the
  diff of every changed golden against the spec section it draws, and bless
  only the change the row asks for (`cargo test -p lulu --all-features --
  --ignored bless_the_golden_screens`). The PR body lists the changed
  goldens and why.
- **`just dogfood`** on the local oMLX models for every row marked
  *Dogfood*: those rows change the run loop's budget, counts or requests.
  The PR body says which model ran and what the turn did.

**Code rules**
- **Rust only.** No Python, bash or JS added to the repository. Fixtures
  are recorded JSON/text files, never scripts.
- **No network in tests.** Every engine is tested against a loopback fake
  server replaying its recorded responses (the pattern of
  `clients/cli/tests/acp_stdio.rs`'s fake OpenAI server). No row installs
  an engine; the only live server is the oMLX already running, used for
  dogfood. Live checks of the other engines come after this roadmap
  ("Live checks" below).
- **The layers hold** (`clients/cli/tests/architecture.rs`). `model` owns
  the vocabulary (`Engine`, `ModelLimits`, `ModelError`); `providers` owns
  every engine's endpoints, fields and error wording; `capabilities-core`
  owns budget thresholds (`BudgetLadder`; no free-standing fraction
  constant); `agent` owns counting a request and the gauge. Capabilities
  never use `providers`.
- **Engine knowledge lives only in `sdk/providers/src/engine/`**, keyed by
  `model::Engine`. Nothing outside it names an engine's endpoint, field or
  error phrase. An engine is detected from what the server answers, never
  from a port number or a model name.
- **Offline-first.** Detection and limit probes run as tracked background
  work with a short timeout (the `preload_model_metadata` pattern); a probe
  that fails leaves the limit unknown or configured, and never blocks a
  turn or bundle construction. Native-endpoint probes go only to a
  loopback or private-network `base_url`, or to an engine named
  explicitly in config.
- **Every frontend shows a turn the same way.** A new problem or a changed
  `AgentEvent` lands in the TUI, ACP and one-shot in the same PR, with a
  test in each (`events/agent_events.rs`,
  `clients/acp/src/protocol_tests.rs`, the one-shot tests in
  `clients/cli/src/main.rs`). Problem titles and hints live in
  `agent::present`.
- **The spec, the code and the goldens change together.**
  `docs/design/engines.md` (PR 2) is the spec for engines, limits and
  counts; every later row updates the sections it changes, plus `tui.md` /
  `acp.md` where a client changes.
- **`GUIDELINES.md` is at its size budget.** Any addition is paid for by
  tightening existing text; never raise the budget. When a rule changes,
  `GUIDELINES.md` changes in the same PR.

**Decisions already made.** Don't reopen these.

| Decision | Applied in |
|---|---|
| The earlier roadmaps' decisions (inline viewport, one sheet, the key grammar, canonical command names, `bypass` in the Shift+Tab cycle, nothing released, no in-process engines) | all |
| A server memory/capacity error is its own `ModelError::ServerOutOfMemory { status, message }`. It is not retried automatically (RAM may free up or may not; the person decides). Its problem shows the server's message, with `/compact` (a smaller prompt needs less memory) and `/retry` as hints | PR 1 |
| The two providers stay: a provider is the wire protocol (Anthropic Messages, OpenAI Chat Completions). An engine is a property of the server at `base_url`, so both provider sections get `engine`. A new provider only for a request format neither protocol can carry; Ollama's native `/api/chat` is not added | PR 6 |
| `engine: auto` is the default and detects from the server's answers; naming an engine skips detection. Picking an engine in `/model` settings fills its usual `base_url` only when none is set (presets), and never changes a configured one | PR 6, PR 11 |
| Precedence for every limit: configured value > engine-enforced value > official-cloud facts > advertised (a gateway's catalog) > the generic adapter's guess > unknown | PR 4, PR 6 |
| The generic adapter (an engine lulu does not know) keeps today's key sniffing so its guards stay on, but a training-maximum field is reported with `LimitSource::TrainingMax`, which `/model` shows as unverified | PR 6 |
| No tokenizer is bundled (no `tokenizers`, no `tiktoken-rs`). Counts come from reported usage plus an estimate, and from the engine's own count endpoint where it has one | PR 3, PR 10 |
| The output reserve is the `max_tokens` the next request sends. With none configured, the default comes from `BudgetLadder` (a share of the window, clamped to the output cap, never below today's 8192 when the window allows); `OUTPUT_RESERVE_FRACTION` and the fixed Anthropic `8192` fallback go | PR 5 |
| An engine whose runtime window is far below the model's training max (Ollama's `num_ctx`, LM Studio's loaded length) is reported as it is; `/model` names the engine's own knob as the way to raise it. Lulu does not change an engine's settings | PR 7, PR 8, PR 11 |
| Build from specs first: every engine is researched from its published API docs and its source at its latest stable release; nothing is installed. A fixture built from docs or source says so, and is replaced by a live recording later without changing the adapter's tests | PR 2, PR 7, PR 8 |
| Latest version only. Each engine is supported at its latest stable release when its row is built, and `engines.md` names that version. An adapter has no version checks and no branches for older releases; where an older server answers differently it gets the generic adapter's handling. When an engine changes its API, the adapter moves to the new release in a fix PR and the old behaviour goes | PR 2, PR 7, PR 8, PR 9 |
| Three tiers. Tier 1, full adapter: oMLX, Ollama, LM Studio, llama.cpp server, mlx_lm.server. Tier 2, full adapter: vLLM, SGLang, Anthropic cloud, OpenAI cloud. Tier 3, researched, then a small adapter or the generic one: LiteLLM proxy, OpenRouter (likely adapters), TGI, KoboldCpp, LocalAI, Jan (likely generic). Every other engine is generic until someone uses it | PR 2, PR 7, PR 8 |
| The practical limit (RAM) is not detected; the configured `context_window` is how a person caps it, and the out-of-memory problem's hint points there | PR 1, PR 11 |

**When something is not covered here or in the design doc:** do not stop.
Pick the option closest to the principles above (the server's own answer
over a guess, the person sees the source of every number, offline-first,
the smaller change, every frontend the same). Write the choice and the
reason in the PR body and in an *As built* note on the row. If a gate can
only go green by lowering a bar (coverage, a lint, `debt`, deleting or
weakening a test, raising the guide budget), leave that one change out,
finish the rest of the row, and record what was left out and why. If an
engine's behaviour cannot be settled from its docs or its source, record
it in `engines.md` as an open question for the live checks, and give that
behaviour the generic adapter's handling. Never leave a row half-merged.

## How the roadmap runs

One agent, one PR at a time, in a fresh worktree per PR.

| Step | What |
|---|---|
| 1 | Read this file (all of it the first time), `GUIDELINES.md`, and `docs/design/engines.md` once it exists. Create the worktree from an up-to-date `main`. Record `just debt`. |
| 2 | Build the row with its tests. Check every *Accept* line against the code before moving on. |
| 3 | Run `just verify`, `just deny`, `just msrv`, the visual check, `just debt`, and `just dogfood` on *Dogfood* rows. Fix until green. |
| 4 | Review: a subagent on `fable` gets the diff, the row, `engines.md` and `GUIDELINES.md`, and reviews as a reviewer would (correctness, wire tests that really check the behaviour, engine knowledge only in `engine/`, every frontend the same, no bar lowered). Apply what it finds; rerun step 3. At most two rounds, then record what is still open in the PR body and go on. |
| 5 | `just coverage`. Push, open the PR with the gate results, wait for CI, merge it, `git pull --ff-only` on `main`, remove the worktree, tick the row (in the next PR). |

Models: the session runs on whatever model it was started with. Step 4
runs in a subagent on `fable`. PR 2's research runs as parallel subagents
(one per tier) that read each engine's docs and source and return
findings with citations and draft fixtures; the session writes the doc. If a model is not available, do the step in
the session and say so in the PR body.

Context rules: state between PRs lives only in `main`, this file and the
PRs. Each row says everything it needs.

## Phases and PRs

Size: S under a day, M a few days, each including tests. Paths are as of
`1b0122a`; find the code by the names if they have moved.

### Phase 1. Stop the bleeding

- [x] **PR 1. A server out of memory is not a context overflow.** (S)
  `fix(providers)`
  - `model::ModelError::ServerOutOfMemory { status, message }`.
  - `sdk/providers/src/http/error.rs`: check for memory/capacity first
    (status `507`; phrases such as `memory guard`, `out of memory`,
    `does not fit under`, `insufficient memory`), then overflow. Overflow
    needs an overflow statement (`exceeds`, `too long`, `maximum context
    length`, `context_length_exceeded`, …), never advice alone: the bare
    `context length` match goes. Same for SSE error events.
  - The run loop's reactive shed stays on `ContextOverflow` only.
  - `agent::present`: the problem's title, the server's message as its
    cause, hints `/compact` and `/retry`. TUI, ACP and one-shot show it;
    a test in each.
  - Any `Http` / `InvalidRequest` problem shows the server's message
    (trimmed) as its cause, if it does not already.
  *Accept:* classifier tests with the two oMLX bodies from the incident
  (the prefill-guard `400` and the `507`), each classified
  `ServerOutOfMemory`; a vLLM-, llama.cpp- and OpenAI-shaped overflow body
  each still `ContextOverflow`; a run-loop test shows no shed-and-retry on
  `ServerOutOfMemory`; the three frontend tests show the server's words.
  *As built* (#133): as planned, plus four things the review asked for.
  An overflow is judged field by field in a JSON body (words from
  different fields never add up), and LM Studio's, vLLM's prompt-only and
  TGI's wordings are caught. Every `Http` / `Auth` / `InvalidRequest` cause
  is the server's message, trimmed (not its JSON). `present::sentence`
  keeps a mixed-case first word (`oMLX`). `Problem::of_error` is the one
  source-to-problem mapping. TGI's prompt-only "`inputs` must have less
  than N tokens" is still not matched: PR 6 adds it to the generic rule.

### Phase 2. Know the engines

- [x] **PR 2. The engines, researched from their specs.** (M)
  `docs(design)`
  - `docs/design/engines.md`, one section per engine in the three tiers
    of the decisions table. Add any engine of comparable use the research
    turns up (to Tier 3); drop one with no stable API and say why.
  - For each, from its published API docs and its source at its latest
    stable release, named in the section (oMLX's source is installed at
    `/opt/homebrew/Cellar/omlx/<version>`; read its repository instead if a
    newer release is out): protocols it serves; how to
    recognise it (`owned_by`, `Server` header, a distinctive endpoint);
    where its **enforced** window lives and whether it is per model, per
    load or per slot; where a training maximum lives (so adapters avoid
    it); the output cap and its default; whether it checks prompt +
    `max_tokens` up front, stops generating, or silently cuts the prompt;
    its token count endpoint, if any; the exact bodies of its overflow
    and out-of-memory errors as the source builds them; known request
    quirks (for example oMLX ignores `tool_choice: required`). What the
    docs and source cannot settle goes in the section's **Open for the
    live check** list.
  - Fixtures for each engine's model list, limit endpoint, count endpoint
    and error bodies under `sdk/providers/tests/fixtures/engines/<engine>/`,
    built from the docs' examples and the source's response models. Each
    file's sidecar names its provenance (`docs`, `source`, `live`), the
    engine version and the doc URL or source path.
  - Measure chars-per-token on lulu's own request shapes (system prompt,
    tool schemas, a code-heavy tool result, prose) with the running oMLX's
    `/v1/messages/count_tokens`, and record it: PR 3 sets the estimate
    from it.
  - A short design section: the `Engine` enum, `ModelLimits`,
    `LimitSource`, the adapter trait, detection order, and the count
    pipeline, as the rows below build them.
  *Accept:* every engine in the tiers has a section or a reason it was
  dropped; every claim cites a doc URL or a source path at a version;
  every Tier 1 and Tier 2 engine has fixtures; every section has its open
  questions listed (or "none").
  *As built* (#134): `engines.md` holds the summary, the design and one
  row per engine; each engine's research is its own file under
  `docs/design/engines/` (about 2,000 lines in all). 15 engines plus five
  "others"; 130 fixtures, checked by `engine_fixtures.rs`. Tier 3 as decided
  there: OpenRouter and LiteLLM get adapters; TGI (archived), KoboldCpp,
  LocalAI and Jan are detected and generic, covered by two generic fixes
  (discovery prefers an entry with a window; the window is learned from an
  overflow error). New `LimitSource::Advertised` for a gateway's numbers.
  Silent truncation is handled in the run, not in adapters. Measured: 3.1–5.1
  bytes a token, ~8 tokens a message.

### Phase 3. Counting

- [x] **PR 3. Counts from reported usage, and a gauge that follows the
  turn.** (M) `feat(agent)` *Dogfood*
  - A request counter in `agent` (beside `model::estimate`): after each
    model response it keeps the request's estimate and the reported
    `input_tokens`; the next request's count is the reported number plus
    the estimate of what was appended since. A per-model ratio (reported
    ÷ estimated, clamped) corrects the estimate of a request with no
    reported base, such as a turn's first, and is kept in the session's
    state.
  - The proactive shed, the compaction trigger and the pre-flight check
    read the counter; the ladder's thresholds stay in `BudgetLadder`.
  - The estimate takes the measured values from PR 2 (`engines.md`,
    "Measurements"): 3 bytes a token (it counts bytes, so the constant is
    renamed for what it counts) and 8 tokens of framing a message, so a
    first request with no base overestimates on tool-heavy input.
  - The cut check (`engines.md`, "Silent truncation"): a reported prompt
    count well below the counted request means the engine dropped part of
    it; the run says so and compacts, for any engine.
  - `ContextUsage` goes out after every model response in a turn, from the
    counted request, and at boundaries as today. The TUI meter moves with
    it; ACP and one-shot keep ignoring it (tests pin that).
  *Accept:* a run-loop test with a scripted model reporting usage shows
  the count equal to reported + appended estimate, and the shed firing on
  the counted number where the bare estimate would not; a gauge test shows
  a `ContextUsage` per response; dogfood: a tool-heavy turn on oMLX shows
  the meter rising during the turn.
  *As built* (#135): the counter is `capabilities_core::budget::RequestCount`
  (one ratio per model in the session's state), so the conversation layer
  scales the between-turns breakdown too and the gauge, `/context` and the
  compaction trigger agree. A cut is a report under half of what was sent,
  even the first one, and is never learned. A second rule (a report that does
  not grow while the request does) was built on review and removed after
  dogfood named an honest oMLX server a cut: a template that drops earlier
  reasoning makes a request grow far more in the estimate than in the
  server's count. So a fixed-size cut reached by small steps is named only
  at the floor; the budget runs at no less than half strength until then. A
  cut sheds the turn's tool output rather than compacting; a cut inside the
  carried history waits for the engine's window (PR 7, PR 8). One-shot puts
  the notice on stderr. The two fake OpenAI servers report no prompt count.
  Guides keep the prose rate (`PROSE_BYTES_PER_TOKEN`, 4), so the injected
  guide is unchanged. Dogfood: 2/2 on Nemotron; one-shot shows no meter, so
  the moving meter is pinned by the relay and TUI tests.

### Phase 4. Limits

- [x] **PR 4. `ModelLimits` replaces the single window.** (M)
  `refactor(model)`
  - `model::ModelLimits { window, input, output_cap, source }` (each an
    `Option`) and `model::LimitSource` (`Configured`, `Engine`,
    `CloudFacts`, `Advertised`, `TrainingMax`, `Unknown`; what each means
    is in `engines.md`, "`ModelLimits` and `LimitSource`"). `Model::limits()` replaces
    `context_window_tokens()`; the `0` sentinel goes.
  - The context-window cache in `sdk/providers/src/context_window.rs`
    becomes a limits cache, keyed by endpoint and model as today.
  - Configured `context_window` and `max_tokens` fill `Configured` and
    keep winning. The official-cloud facts move unchanged.
  - Every reader (`BudgetLadder::new`, the bundle's `ctx.context_window`,
    `/context`, the gauge, `/status`) takes the limits; behaviour does not
    change in this row.
  *Accept:* no behaviour change: every existing budget, compaction and
  gauge test passes unchanged; new tests pin the precedence order from the
  decisions table.
  *As built* (#136): each limit is an `Option<Limit { tokens, source }>`
  rather than one `source` for the struct (PR 11 shows each with its own),
  so there is no `Unknown` source: unknown is `None`. Providers resolve
  through `providers::context_window::resolve_limits`; a configured
  `max_tokens` above 0 is the output cap. The budget ladder and the
  capability context kept the window as a token count
  (`ModelLimits::window_tokens`) for PR 5 to change; the capability context
  still does, since only the window matters to capabilities.

- [x] **PR 5. Hold back what we ask for.** (M) `feat(agent)` *Dogfood*
  - `BudgetLadder` takes the limits and the output reserve: the reserve is
    the `max_tokens` the next request sends (configured, else the ladder's
    default, clamped to the output cap); the input budget is the window
    (or the input limit, whichever is smaller) minus the reserve.
    `OUTPUT_RESERVE_FRACTION` and the Anthropic `8192` fallback go;
    `LOCAL_DEFAULT_MAX_TOKENS` becomes the ladder's floor.
  - Each request's `max_tokens` is `min(reserve, output cap, window −
    counted prompt)`. Below a floor the run compacts first (the existing
    trigger), and if it still cannot fit, the turn ends with a "context
    full" problem instead of a request the engine will reject.
  *Accept:* ladder tests for an 8k, a 32k and a 262k window (the reserve
  equals what is sent; the input budget is the rest); a run-loop test
  where the counted prompt nears the window shows `max_tokens` shrinking,
  then compaction, then the problem; a wire test against a fake strict
  server (rejects prompt + `max_tokens` > window, vLLM-style) never sees
  a rejected request; dogfood on oMLX at `effort max`.
  *As built* (#137): the default reply is a fifth of the window, at least
  8192 (`DEFAULT_REPLY_TOKENS`, the ladder's floor; a quarter of a small
  window) and at most 32,768; a reasoning request asks for the model's whole
  output cap, at most half the window, because reasoning counts against
  `max_tokens`. "Compaction" in the Accept line is the between-turns
  maintainer: within a turn the run sheds, then shrinks `max_tokens`, then
  ends "context full", and `compact_trigger` is now at most `hard_input`
  so compaction always fires first. `UNSET_MAX_TOKENS` (8192) stays as the
  wire value for a request that names none, Anthropic's included; the agent's
  own requests always name one. The official OpenAI cloud gets
  `max_completion_tokens`, and both cloud tables now carry the documented
  windows, OpenAI's input limit and output caps (the windows moved to the
  documented 1,050,000 / 1,047,576). The meter's warn threshold is 80% or
  the input budget, whichever is lower (75% at 32k). Dogfood: 2/2.

### Phase 5. Engines

- [x] **PR 6. `Engine`, detection and the generic adapter.** (M)
  `feat(providers)`
  - `model::Engine` (canonical identity, `ALL`, `as_str`), with `Generic`
    for an engine lulu does not know. Config: `engine` in each provider
    section, `auto` by default (`sdk/config/src/schema/provider.rs`).
  - `sdk/providers/src/engine/`: the adapter trait (recognise from a
    response, limits for a model, optional exact count, error
    classification ahead of the shared one, request quirks) and detection
    (the model list lulu already fetches, then each adapter's cheap
    check, cached per endpoint).
  - The generic adapter is today's key sniffing, moved, with training-max
    fields reported as `TrainingMax`. The shared overflow rule gains TGI's
    prompt-only "`inputs` must have less than N tokens" (left over from
    PR 1). Discovery prefers an entry that carries a window over one that
    does not: today `merge_context_windows` takes the first id match, so a
    window-less `/api/tags` item (KoboldCpp's Ollama emulation) hides the
    `/props` `n_ctx` found after it. TGI's `/info` joins the generic
    probes, and the key list puts `max_total_tokens` ahead of
    `max_input_tokens`. `openai.rs`'s native probes
    (`api/tags`, `api/v0/models`, `props`, …) move into the adapters that
    own them in PR 7 and PR 8; until then the generic adapter keeps them.
  - `GUIDELINES.md` Boundaries: "Only `anthropic` and `openai` providers"
    stays; the "local-engine shortcut tables" sentence becomes the
    engine rule (knowledge only in `providers::engine`, keyed by
    `model::Engine`, detected from the server's answers, never from a port
    or model name).
  *Accept:* detection tests replay the PR 2 fixtures for every engine and
  name it correctly (engines without an adapter yet detect as `Generic`
  until their row); a configured `engine` skips detection; a probe failure
  leaves the limits as before; no request blocks on detection.
  *As built* (#138): every engine is recognised now (the model list's
  `owned_by` and headers, then shape-checked probes on a local or private
  host), though behaviour stays generic until PR 7 and PR 8; TabbyAPI,
  Docker Model Runner, Lemonade and vllm-mlx settle as `Generic` with no
  probe. Detection runs after the window preload in the same tracked task,
  and a server that did not answer is not cached. `ModelError::ContextOverflow`
  carries the window its wording names, and the providers learn it. The
  overflow and out-of-memory wordings, the overflow codes and the native
  probe paths moved into `engine::generic`. `GUIDELINES.md`'s rule got
  shorter, paid for by tightening the structured-output line.

- [x] **PR 7. Adapters: Tier 1, the local servers.** (M) `feat(providers)`
  oMLX (`/v1/models/status` → `max_context_window`, its count endpoint),
  Ollama (`/api/ps` runtime window; its silent prompt cut noted, so lulu
  keeps a margin), LM Studio (the loaded length, not
  `max_context_length`), llama.cpp server (`/props` per-slot `n_ctx`,
  `/tokenize`), mlx_lm.server (no enforced limit: unknown, `None`, unless
  configured). Each with its error bodies and quirks from `engines.md`.
  *Accept:* per engine, a loopback fake server replaying its fixtures:
  detected, limits with `LimitSource::Engine` and the enforced value
  (never the training max), its overflow and out-of-memory bodies
  classified, count endpoint used where it has one.
  *As built* (#139): an adapter is two functions per engine (`limits` and
  `count_path`) in `providers::engine::adapter`, not a trait object. oMLX
  is read from `/v1/models` `max_model_len`, the same number as
  `/v1/models/status`, which wants the admin key. Ollama matches an
  untagged model to its `:latest`. LM Studio reads the instance the model
  id names, and only `max_context_length` (labelled `TrainingMax`) while
  nothing is loaded. llama.cpp reads `/props?model=` first, then the bare
  `/props`. Beyond the model list, reads go only to hosts detection may
  probe. Two things wait for PR 10. `count_request_tokens` has no caller
  until `Model::count_tokens` wires it. Ollama's margin is PR 3's
  comparison of what was sent with `usage.prompt_tokens`, not a fixed
  fraction. A full llama.cpp KV pool ("Context size has been exceeded.")
  and Metal's "failed to allocate" are out of memory. mlx_lm's dead
  generation thread stays a plain failure.

- [x] **PR 8. Adapters: Tier 2 and Tier 3.** (M) `feat(providers)`
  vLLM (`max_model_len`, `/tokenize`) and SGLang; Anthropic cloud (model
  list's `max_input_tokens`, `/v1/messages/count_tokens`) and OpenAI
  cloud (the facts table, moved here). Tier 3 as PR 2 decided: LiteLLM
  proxy and OpenRouter get small adapters if PR 2 kept them; the rest
  stay generic, with a detection test each so they are named in `/model`
  even without an adapter.
  *Accept:* as PR 7, per engine; the official-cloud behaviour is unchanged
  for every existing cloud test.
  *As built* (#140): vLLM and `SGLang` read `max_model_len` (a `LoRA`
  item serves its parent's), and `SGLang`'s `/server_info`
  `max_req_input_len` becomes the prompt limit on a local server. Both
  count through `/tokenize` (`count`) and the Anthropic path;
  `count_endpoint` names each answer's field. Anthropic's model list
  (paginated) gives `max_input_tokens` as the window, the cautious reading,
  and `max_tokens` as the output cap, both `Engine`, so Opus 5.5 reads 1M.
  Both clouds' facts tables moved into `engine::cloud`; the `OpenAI` cloud
  reads nothing and offers no count (its endpoint takes the Responses shape
  only). OpenRouter takes the smallest limits among its live endpoints,
  turns its compression off on every request (`engine::adjust_request`)
  and has `metadata.error_type` read as an overflow code. `LiteLLM`'s
  numbers are `Advertised`; its counts are not offered; its
  `ContextWindowExceededError` is an overflow. A gateway's listed windows
  are relabelled `Advertised` once the endpoint is known, detected or named
  in config, keeping any window an overflow measured; adapter readings
  merge by authority. Tier 3 engines are named by a wire test each.

- [x] **PR 9. `lulu engine check`.** (S) `feat(cli)`
  A command that points lulu at a server and reports what it found: the
  detected engine, each limit with its source, whether the count endpoint
  answers, and the server's answer to a deliberate overflow (a prompt one
  token over the reported window, with `max_tokens: 1`). With `--record
  <dir>` it saves every response in the fixture layout with `live`
  provenance and the engine's version. It reads the same config as `lulu`
  (`--base-url`, `--provider`, `--model` override it), runs one engine at
  a time, and never changes the server. This is what the live checks run
  on the other machines.
  *Accept:* an end-to-end test runs it against a loopback fake server
  replaying one Tier 1 engine's fixtures and checks the report and the
  recorded files; `--record` into a fixture directory reproduces files
  the adapter's tests accept.
  *As built* (#141): `providers::engine::check` and `lulu engine check
  [--base-url URL] [--record DIR]`; the model comes from the global
  `-m provider:model` (lulu's ids carry their provider), so there is no
  `--provider` or `--model`. The oversized request is `window + 1` short
  words, about a token each, sent only to a local server that is not a
  gateway and over a window it enforces itself. Recordings use the
  adapters' fixture names (`-anthropic` for an `OpenAI`-shaped engine's
  answers under the Anthropic protocol; vLLM's and `SGLang`'s Anthropic
  count fixtures were renamed to match) and a sidecar naming the request,
  the model and the day. Detection goes through the adapter's `Server`
  now, authenticating per protocol. A live run against this machine's oMLX
  recorded its overflow refusal, which replaced the source-built fixture;
  its first run showed a cold model's count needs more than the turn's two
  seconds, so the check waits up to two minutes.

### Phase 6. Exact counts and the settings panel

- [x] **PR 10. Exact counts near a threshold.** (S) `feat(agent)` *Dogfood*
  When the counted request lands within a margin of a `BudgetLadder`
  threshold (shed, compaction, pre-flight), the run asks the engine's
  count endpoint through the model (`Model::count_tokens`, `None` where
  the adapter has none) and decides on the exact number; the result
  rebases the counter. Bounded by a short timeout; a failure falls back to
  the count.
  *Accept:* a run-loop test where the estimate says "compact" and the exact
  count says "fits" does not compact, and the reverse compacts; no count
  call is made far from a threshold; dogfood on oMLX.
  *As built* (#142): `Model::count_tokens` (default `None`; both providers
  build the prompt as sent, the decorators forward it, redaction scrubs
  first). The run asks within 10% of a threshold (`BudgetLadder::near`):
  the assembled request near the shed or refusal threshold, the history
  when its estimate would refuse it, and the next request near the
  compaction trigger the maintainer uses (the window-only ladder). The
  answer rebases the counter outright (`RequestCount::rebase`); a count
  waits two seconds, and two failures in a row stop the asking for that
  model until a response reports its size again. The Anthropic cloud's
  count is used, against the design: its own estimate errs high, the safe
  side. Dogfood: one run met oMLX's memory guard (shown as the server out
  of memory) and the retry passed 2/2.

- [ ] **PR 11. `/model` shows the engine and its limits.** (M)
  `feat(tui)`
  - `/model` settings: the detected engine with an override picker
    (`auto` plus each `Engine`; presets fill an empty `base_url`), the
    window, input limit and output cap each with its source, the current
    input budget, and, for an engine whose runtime window is below the
    model's training maximum, the engine's own knob to raise it.
  - ACP's `/settings` and one-shot `/status` print the same facts in the
    same words (`agent::present`).
  - `tui.md`, `acp.md` and the goldens change with it.
  *Accept:* goldens for a detected engine, a configured override and an
  unknown limit; the ACP wire test and the one-shot test show the same
  rows; changing the picker writes `engine` to the global config only.

### Phase 7. Close

- [ ] **PR 12. Close the roadmap.** (S) `docs`
  - Tick PR 11, write its *As built* note.
  - `README.md`: a short "Local engines" section (which engines are known,
    what `auto` does, how to cap the window by hand, `lulu engine check`).
  - Mark this file "finished <date>" at the top and leave it in place for
    the next roadmap to replace; list what every row left out under
    "Left for later", and collect every engine's open questions from
    `engines.md` into the live-check list below.
  *Accept:* every box above is ticked; `just verify` green on `main`; a
  dogfood session on oMLX runs a long tool-heavy turn to compaction with
  no overflow error and the gauge moving throughout.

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

- **Detecting the practical (RAM) limit.** Engines do not publish it; the
  configured `context_window` is the cap, and the out-of-memory problem
  says so.
- **Changing an engine's settings** (Ollama's `num_ctx`, oMLX's memory
  guard). Lulu reports them; the person changes them.
- **A provider per engine**, or Ollama's native `/api/chat`.
- **Bundled tokenizers.**
- **Several endpoints per provider** (two local servers at once). If it is
  ever needed, the fix is named endpoints, each with its protocol, URL and
  engine.
- **ACP usage updates.** ACP keeps ignoring `ContextUsage`.
- Any release: no tags, no crates.io, no public packages.
