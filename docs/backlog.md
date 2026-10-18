# Backlog

What the finished roadmaps left behind, kept in one place so any of it can
be picked up later. A roadmap is a GitHub milestone, its tickets the plan;
this file stays. When an item is done, delete it here in the same PR. When a
milestone closes with something left behind, add it here.

Each item says where it came from, why it was left, where it lives, and how
to know it is fixed. `GUIDELINES.md` and the design docs (`docs/design/`)
remain the authority for how the code works today.

Last updated 2026-10-18, after the Lulu app (epic #449, closed by #464); before it, the review pane (#460); before it, 2026-10-11, after the bash timeout ticket (#397); before it, 2026-10-08, after the prompts roadmap (#165–#188 and its closing PR), the providers epic (#172) and its hardening (#249), and the context window per engine epic (#218).

## 1. Ready to build

Small, testable here with no network. They could make the next roadmap
on their own.

### Sessions

- **A saved session's `cwd` is the folder the process runs in** (`save_turn`,
  rewritten on every save), so `lulu acp`'s `session/list` folder filter and a
  load's path base follow the process, not the editor's folder. *From:* #305.
  *Done when:* a decision is recorded (the thread's folder, or the process's).

### `/model` and the settings sheets

Small; best done next to any `/model` work. *From:* engines PR 11.

- **No training maximum for oMLX, vLLM, SGLang or `mlx_lm.server`.** The knob
  row now says the window is below the model's training maximum where the
  engine's answer names it (LM Studio, llama.cpp, Ollama); these four do not
  serve it over HTTP, except oMLX's `/v1/models/status`, which wants the admin
  key. Their knob row shows as before. *Done when:* a source for one of them
  exists (oMLX with a key it may use) and its adapter carries
  `ModelLimits::training_max`.

### Provider keys (epic #172)

*From:* the named-providers and keyring work (#172).

- **The writer merges the providers, not the other settings.** A provider
  another process added or deleted is kept or kept out (#307), and a mark follows
  the file's; every other setting of the document is last-writer-wins: a model or
  a mode another process changed meanwhile is overwritten by the next save, and
  so is an untouched provider's section (a base URL, a strict-tools switch)
  another process changed, since the stale document's section is written. The
  TUI's watcher does not run while a turn streams, so an outside edit is seen
  after it, and a reload owed because this process saved while one was under way
  waits for it too. None of this can send a key anywhere: the keyring entry
  records the address the key was entered for (#281). *Where:* `save_config_to_path`
  documents what is and is not guaranteed (`sdk/config/src/loader/writer.rs`).
  *Done when:* the writer merges the settings and the untouched sections three
  ways too (against the document it started from), with a two-writer test for a
  setting changed elsewhere.
- **A key write that waits for a prompt keeps the settings it started from:**
  the external-edit watcher is suspended while one waits (the pending slot; the
  reload itself, the rename and the deletion run off the event loop since #308),
  and the finish writes the in-memory global document over the settings an
  external edit made during a long prompt (the writer keeps the providers and
  marks another process saved, not its other settings). *Done when:* the
  three-way writer of the item above lands: a finish then merges against the
  document it started from, with a test of a setting changed during the wait.

### Prompts and requests

*From:* the prompts roadmap. Measure with `just promptbench`.

- **The live stream filter still differs from the sanitizer in a few cases.**
  The sanitizer is the authority; the live filter
  (`sdk/agent/src/stream_filter.rs`, code-aware since B10, #311) follows it for
  the cases `stream_filter/tests/sanitizer_parity.rs` streams. Left: (1) the
  sanitizer also drops `<think>`, `<invoke>` and `<function_calls>` blocks
  and the chat-template tokens (`<|tool_call_start|>`, `[TOOL_CALLS]`), and
  reads `< thinking>` with a space after `<`; the live filter shows them. The
  sanitizer's block needs `</thinking>` with no space after `</`, so
  `<thinking>x</ thinking>y` leaves `xy` there where the live filter, which
  accepts the space, leaves `y`. A tag stub at the end of a reply (`<thi`) is
  dropped live and kept by the sanitizer. (2) The live filter matches the
  reasoning and tool-call tags in any case (`<Thinking>` is hidden), the
  sanitizer in lowercase only: the screen hides what the answer keeps.
  (3) A run of backticks of another length inside a span that has not closed,
  in prose or in a block (a lone backtick, then a double-backtick span with a
  tag in it, in one paragraph): the live filter reads that tag as markup, the
  sanitizer as code. (4) The live filter gives up on an absurd line: a fence indented past
  256 bytes or longer than 4 KiB, a run of more than 256 backticks, a
  whitespace-only line of more than 256 bytes. (5) A mention of a tag that
  never closes holds the rest of the reply until the response ends. *Where:*
  `sdk/agent/src/stream_filter/scan.rs` (`LEAKED_BLOCKS`, `angle`). *Done when:*
  the parity test's corpus holds a case of each and passes, or the case is
  documented as deliberate.
- **A 9B reasoning model is slow at `rename`.** The reply cut-off this item
  was opened for did not happen in 4 runs: on Ornith 1.5 9B at `context_window`
  24576 `edit` passed 2 of 2 and `rename` 1 of 2, none ended cut off
  (2026-10-08, `docs/design/engines.md`, "A reasoning model at a small
  window"), so the reply budget is unchanged. The failed `rename` run hit the
  bench's 15-minute limit after 16 requests; the passing one took 14 minutes,
  one request of it 190 s. Whether thinking is what takes the time was not
  measured. *Where:* the thinking effort setting (`effort`, `thinking`) and
  `WindowPlan::reasoning_allowance` (`sdk/capabilities-core/src/budget.rs`),
  which bounds a stream's thinking at a quarter of the reply (1,536 tokens
  here) only where the engine has an off switch. *Done when:* a bench of
  `rename` on the 9B (`MODEL=openai:Ornith-1.5-9B-MLX-4bit`,
  `PROMPTBENCH_TASKS=rename`, at least 4 runs a side) at a lower effort, or
  with a `reasoning_budget`, finishes in under the bench's limit more often
  than the default does, recorded in the engines doc; otherwise the item is
  dropped.
- **A tool alias goes around grounding's gates.** A weak model's
  `str_replace_editor` (or another alias in `tool_alias`) is resolved to
  `edit` only when the tool runs; the gates and the journal get the name the
  model used. Grounding's `before_tool`
  (`capabilities/grounding/src/hooks.rs`) runs `gate_write` (`lib.rs`) only
  for a canonical `edit` or `write`, so both its checks are skipped: the
  read-before-edit gate and the test-file guard (no edit of a test file after
  a failing test this turn). Seen in the prompt bench: an aliased
  `str_replace_editor` call with a matching `old_str` edited a file with no
  prior `read`, while a plain `edit` of the same file was denied "read
  `a.txt` before editing it". Permission still asks: the alias is an unknown,
  so writable, tool, and only bypass mode (which the bench uses) runs it
  unasked. An aliased `read` or `edit` is not recorded as grounding evidence
  either (`after_tool`, `hooks.rs` lines 70 and 88, keys on the canonical
  `read`): a model that reads through `read_file`, `view` or `cat` and then
  makes a plain `edit` is denied "read … before editing it". The journal
  also records the alias, not `edit`, so a reader of it has to know the
  aliases (the prompt bench keeps a list, pinned to the SDK's table).
  *Where:* `sdk/agent/src/runtime/tool_dispatch.rs` (`dispatch_tool_call`
  passes `name` to the gates and to `finalize_tool_result`; only `call_tool`
  calls `resolve_tool_name`). *Done when:* the alias is resolved before the
  call is gated and journalled, and a test shows an aliased edit denied
  without a read, and journalled as `edit`.

## 2. Needs live answers or the cloud

Each needs an engine running (or a cloud account), so it waits for the live
checks in section 3. Record the answer as a fixture, then build.

- **The memory-guard dogfood.** Nemotron on the 48 GB Mac stays under
  oMLX's memory guard up to its window, so learning the memory limit from a
  refusal (#149) is covered by recorded fixtures, not a live session. It
  needs another model or guard tier, which lulu never changes. *From:*
  session limits PR 3.
- **A creeping cut is named only at the floor.** A cut reached by small
  steps shows only once a report falls under half of what was sent. A
  growth rule called an honest oMLX server a cut in dogfood and was
  removed; a better rule needs live measurements. *From:* engines PR 3.
- **The OpenAI cloud's count endpoint is not offered.** It takes only the
  Responses shape; offering it means translating Chat Completions messages
  to Responses input, and checking it against the cloud. *From:* engines
  PR 8, PR 10.
- **An OpenRouter variant id with no endpoints list keeps the catalog's
  advertised window** (a 404 on `/models/{author}/{slug}/endpoints`).
  Needs live OpenRouter answers. *From:* engines PR 8.
- **Engines with no version endpoint record `version: unknown`** (oMLX, LM
  Studio). By hand, with the live checks. *From:* engines PR 9.
- **oMLX model aliases are not matched.** Needs oMLX's alias answers
  recorded live. *From:* engines PR 7.

## 3. Live checks, by hand

`lulu engine check --record` against each engine's latest release, one at
a time, with a tiny model and a small window, then a short lulu session on
each. A difference from the docs-built fixture is a fix PR: the live
recording replaces the fixture, and the adapter changes until its tests
pass on it. An engine is done when its file has no open question left and
its fixtures are `live`.

| Machine | Engines |
|---|---|
| macOS | oMLX, Ollama, LM Studio, llama.cpp server, mlx_lm.server |
| Linux | vLLM, SGLang (an NVIDIA GPU or their CPU builds), llama.cpp server, Ollama |
| Windows | LM Studio, Ollama |

The questions live in each engine's file, under "Open for the live check"
(`docs/design/engines/<engine>.md`). One applies to every engine: whether
its reported prompt count includes a cached prefix (`engines.md`).

| Engine | File | Open |
|---|---|---|
| oMLX | `omlx.md` | 1 (measured in #225; the in-stream memory abort) |
| Ollama | `ollama.md` | 7 |
| LM Studio | `lmstudio.md` | 10 |
| llama.cpp server | `llamacpp.md` | 5 |
| mlx_lm.server | `mlx-lm.md` | 5 (measured in #226; out-of-memory, `max_tokens: 0`, rotating caches, a second template, one cache miss) |
| vLLM | `vllm.md` | 4 (measured in #223) |
| SGLang | `sglang.md` | 6 |
| Anthropic cloud | `anthropic.md` | 4 |
| OpenAI cloud | `openai.md` | 5 |
| OpenRouter | `openrouter.md` | 11 |
| Others (DMR, Lemonade, vllm-mlx, TabbyAPI, llamafile) | `others.md` | 9 |

## 4. Parked, with the reason

Not planned. Each reopens only if its reason changes.

- **Esc during an in-turn summary cancels the turn**, rather than ending it
  "context full". Esc is the turn's abort; another ending needs a second
  cancel path for one case. *From:* session limits PR 1.
- **ACP's `/aside` waits for a running turn.** Answering mid-turn needs a
  second model call beside the run, which the side agent's design rules
  out. *From:* ACP parity.
- **mlx_lm's "generation thread died" stays a plain failure.** Its source
  does not tie it to memory. *From:* engines PR 7.
- **The compaction count cannot be cancelled.** Bounded at two seconds; a
  cancel path is more than it saves. *From:* engines PR 10.
- **`maintenance_size` repeats the breakdown's preview.** Two callers, one
  shape; left until a third. *From:* engines PR 10.
- **More engines.** None is added until one has been measured; LiteLLM, TGI,
  KoboldCpp, LocalAI and Jan were removed and are generic servers (#219).
  *From:* engines PR 2.
- **A moving gauge is pinned only by tests.** One-shot shows no meter.
  *From:* engines PR 3, PR 12.
- **Saved `!cmd` output is not shed.** It goes in a user message (#439), and
  shedding reaches only old tool results, so a saved run stays in the
  conversation until compaction; the window's tool-output budget bounds its
  size. Reopens if long sessions show saved runs crowding the window.
  *From:* #439.
- **No generation rate on the live line.** OpenAI-compatible engines report
  their tokens only when a reply ends (`stream_options.include_usage`), so a
  rate while it streams would be an estimate, and the live line says only
  what the events prove. Reopens if lulu asks an engine for counts per chunk.
  *From:* #435.

## 5. For the day there is a release

Nothing is released and the repository is private; the docs say so. This is
the text that came out of them, kept so a first release does not start from
nothing. Re-add each piece to its file in the release PR.

- **README, Install:** a Homebrew way beside the Cargo one: `brew install
  camiloazula/lulu/lulu`, a formula that builds the tagged source of the
  latest release (it installs a Rust toolchain for the build if there is
  none), `brew upgrade lulu` to follow releases, the tap at
  `camiloazula/homebrew-lulu` (it does not exist yet). The "One binary, no
  runtime" bullet then says "installed with Cargo or Homebrew".
- **SECURITY, supported versions:** "Fixes go to the latest release only.
  Install with `cargo install --locked` or the Homebrew tap and update by
  running the same command again."
- **CHANGELOG:** the first entry, drafted below, dated on the release day.

  The draft (written 2026-10-08, after the providers hardening; rewrite it
  from `git log` before using it):

  ```markdown
  ## 0.1.0 — <release day>

  First public release.

  - One flat tool-using agent loop with a terminal UI, and every feature a
    pluggable capability: permission gating, workspace IO and shell, code
    maps and AST search, web search (DuckDuckGo, Exa, Tavily, LangSearch)
    and fetch behind an SSRF gate, browser control, thinking and reasoning effort,
    context compaction, secret redaction, vision, session context,
    grounding, Agent Skills, MCP servers and deferred tool loading.
  - Providers are named by you (any number, over the `anthropic-compatible`
    and `openai-compatible` protocols, each with its own `base_url`), so
    local servers such as Ollama, llama.cpp and vLLM are a provider you add
    in `/provider`; a model is `<provider>:<model>`, and `anthropic` and
    `openai` still work with no `protocol`. `Test connection` in the
    provider form asks the server for its models with the typed key before
    anything is saved.
  - Provider keys live in the OS keyring (macOS Keychain, Linux Secret
    Service, Windows Credential Manager), never in `config.yaml`, and each
    key is bound to the address it was entered for: lulu sends it only
    there, so a changed address means entering it again. An `api_key:` line
    in a config file is ignored, with a notice at every start (lulu never
    reads or moves it). `api_key_env: NAME` makes a provider read its key
    from a variable, the headless way to run a custom provider; a machine
    with no keyring takes keys from that variable, or from
    `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` for the providers named
    `anthropic` / `openai`. `ctrl+r` shows a key while it is typed.
  - `--home <PATH>` / `LULU_HOME` move the config, sessions and logs so an
    agent runs in a sandbox. Every home, the default one included, has a
    keyring service of its own, and `lulu keys forget` removes the entries
    of a home that is gone.
  - A project's `.lulu/config.yaml` is a cloned repository's file: it can
    set the model pick, instructions (framed as untrusted content), a
    provider's address and a few harmless settings, and nothing that names
    a program, a credential, a permission, a backend, the logger, telemetry or
    what a request says or costs; a project can move a provider's address, but
    never get your key sent to it. Lulu says what
    it ignored at start (SECURITY.md).
  - Breaking for SDK users: `AgentBuilder::provider` takes a provider's
    name and settings (`ProviderName`, `ProviderConfig`), `model::Provider`
    is now `BackendProtocol`, `ModelRef.provider` and the keys of
    `Config.providers` are `ProviderName`s, `ProviderConfig::api_key` is
    gone (give a key with `.provider_key`, or name a variable with
    `api_key_env`), the builder never reads the OS keyring on its own
    (`.credentials(store)` fetches the keys of the providers the config
    marks, each used only at its recorded address), `KeyringStore::new`
    takes the service it keeps keys under, and `AgentOp::ReloadConfig`
    carries the provider renames.
  - Three modes of one binary: the TUI, `--one-shot`, and `acp` for editors
    that speak the Agent Client Protocol, with saved sessions reopened from
    the editor.
  - Telemetry is inert by default: nothing leaves the machine until an OTLP
    endpoint is configured in your own config, and payloads are exported
    only when `capture_payloads` is on.
  - Everything the agent writes under the home directory and the workspace
    is owner-only.
  ```
- **CONTRIBUTING, release steps:** a version bump pull request, a tag that is
  never moved, release notes on GitHub, and a Homebrew formula bump (already
  stated there as the plan).
- **Signing and notarizing the desktop app.** `just bundle` makes an unsigned
  `Lulu.app` and `bundle-sign`, `bundle-notarize` and `bundle-archive` are there
  for a release, but no Developer ID identity exists, so only the ad hoc
  signature (`bundle-sign -`) and the archive have run. *From:* #494.
  *Where:* `justfile`, CONTRIBUTING's "The app bundle". *Done when:* a signed,
  notarized and stapled bundle opens from a downloaded archive with no
  Gatekeeper prompt.

## Not planned at all

Decided against; listed so they are not proposed again.

- Detecting the memory limit before a refusal. Engines do not publish it in
  tokens; lulu learns it from the first refusal, and `context_window` is
  the lasting cap.
- Changing an engine's settings (Ollama's `num_ctx`, oMLX's memory guard).
  Lulu reports them; the person changes them.
- A provider per engine, or Ollama's native `/api/chat`.
- Bundled tokenizers.
- Several endpoints per provider: one named provider per endpoint, each with
  its protocol, URL and engine (#172).
- ACP usage updates. ACP keeps ignoring `ContextUsage`.
- In-process engines (Foundry, mistral.rs): removed 2026-09-09; local
  models run through an `openai-compatible` provider with a `base_url`.
- Any release: no tags, no crates.io, no public packages.

## Left by the vLLM live check (#223)

- **An effort level the model's template does not list is a 400.** The chat
  template of the model measured lists `none`, `low`, `medium` and `xhigh`
  and refuses `high` and `max`; lulu sends the person's level as it is, and the
  fail-soft retry does not cover it (the level is not a field the adapter
  wrote). Whether to read the list from the refusal ("Supported types are
  …") and offer only those levels needs a second model to see how the wording
  varies. *From:* #223. *Where:* `docs/design/engines/vllm.md` "Thinking".
  *Done when:* an unlisted level is either not offered or answered with the
  list.
- **vLLM facts that need another launch.** `cached_tokens` with
  `--enable-prompt-tokens-details`, the answer to `thinking_token_budget` on
  a server with no reasoning parser, the 500 and 503 bodies, and the Rust
  frontend. *From:* #223. *Done when:* each is recorded or struck from
  `engines/vllm.md` "Open for the live check".

## Left by the mlx_lm live check (#226)

- **`lulu engine check --efforts` prints `refused    none` when nothing was
  refused.** `none` is also the name of the first level, so the line reads as
  if the `none` level had been refused. *From:* #226. *Where:*
  `clients/cli/src/engine_check.rs` (`or_none`, the summary lines).
  *Done when:* an empty list prints as such ("nothing refused"), with a test.
- **A probe that reaches its limit leaves the engine busy.** The prompt over
  mlx_lm's window was abandoned at the 5-minute limit; the server went on
  prefilling it for about 110 s more, and the next request waited behind it.
  Nothing in `engine check` can cancel that (the server has no cancel), but a
  run of several probes should wait for the engine to answer a small request
  before it starts the next. *From:* #226. *Where:* the probes in
  `sdk/providers/src/engine/`. *Done when:* the check says so in its output,
  or waits.
- **On a hybrid (Mamba) model, an edit inside the cached part of a prompt
  reuses nothing.** Measured on Nemotron-H over mlx_lm: the conversation that
  grows by appending is fully reused, a changed last line or first word reuses
  0 of 23k tokens. lulu already keeps a request's start fixed and appends
  (`docs/design/system-prompt.md`); the cost shows only where something
  rewrites the middle (compaction, an edited earlier message), so such a rewrite costs a full
  prefill of the rest on this kind of model (about 13 s at 23k tokens). Not
  acted on. *From:* #226. *Where:* `engines/mlx-lm.md` "Measured".
- **The checklist's rest needs a second chat template and a rotating-cache
  model.** Only Nemotron was installed. *From:* #226. *Where:*
  `engines/mlx-lm.md` "Open for the live check".

## Left by the other engines' thinking rows (#208)

- **Every documented thinking row waits for a live check.** llama.cpp
  and `SGLang` are written from their specs and nothing was run (`mlx_lm` was measured in #226);
  Ollama's `none` turned thinking off on one model (`ornith-1.5:35b`, #220), but
  its row waits for a second model before it is recorded; LM Studio's Chat
  Completions control, and how these engines turn thinking off over Messages
  (Ollama's spec names `thinking` but not its values) are unstated. Epic
  #230 measures them and promotes (or corrects) each row. *From:* #208.
  *Where:* `sdk/providers/src/engine/profile.rs`. *Done when:* each row is
  *measured* or fixed, with the fixture recorded.

## Left by stopping a repeating reply (#207)

- **The one real looping reply is a blind spot (#321).** The watch reads a loop
  on one unbroken line, on short lines, inside a fenced block and across a
  length-limit continuation; those shapes are pinned by fixtures written by
  hand (`sdk/agent/src/runtime/tests/looping_replies/`). A real loop was
  recorded on 2026-10-08 (Nemotron 3.5 Lightning, asked for 400 rare words,
  numbered; `recorded_nemotron_list_restart_req{1,5}.txt` and the README there)
  and the watch reads none of it: the list is restarted from 1 four times with
  prose between the restarts that differs each time (the lists themselves are
  word for word the same from the second restart on), so the copies do not have
  the same lines between them and no block of lines comes round three times,
  and the continuation is two lines taking turns under a rising number, so no
  line is said twice. `tests/recorded_loop.rs` pins this as a known blind spot
  (it fails if the watch starts to cut it, so that someone decides on purpose).
  A rule that read it was written in the PR that kept the recording (numbered
  items compared without their numbers: thirty in a row, said as items at least
  three times already under the same number, in twenty different texts) and
  dropped after four review rounds, each finding a new class of legitimate
  reply it cut: lists drawn from a few texts or going round counted on (answer
  keys, status lists, rotas, plans); a list said three times under other words;
  a checklist said under four headings (the heading exemption was checked only
  where the stale run started, so one differing item in the fourth section
  defeated it); bare-title, italic and rule headings; lazy numbering, `1.` on
  every item, which defeated the same-number guard; and a threshold (the least
  number of different texts in a run) that no test pinned. A false cut drops
  the rest of the answer; a blind watch spends tokens until the length limit.
  The recording is in the fixtures if someone revisits (with a look-alike test
  for each case above). Left on purpose: the watch is still off once a native
  tool call has begun in the stream (the call is the point of the reply, and a
  stream dropped mid-call leaves it half made); a call written as text inside
  inline code is read as a mention; a loop that straddles a continuation
  leaves the
  copies the shape allows in the carried text, ending where the length limit
  did (and the run's own history ends in an empty assistant message; the saved
  answer is the carried text); a fenced tool call that never closes keeps the
  watch off for the stream; and text the person asked to have repeated,
  said in full five times on one line, twelve times as a short line or a line
  and a blank, or three times as a block of prose (fifty times in a fenced
  block, or as a block of short lines with a fence in it), is cut like a loop.
  Missed on purpose for the same reason (a loop that needs fifty copies, or
  more than the length limit holds): short prose around a code block (`Let me
  fix that.` and a fence, over and over); on one unended line inside a fence,
  a unit of more than about 160 bytes; a block of more than a fiftieth of the
  reply budget (160 bytes at 2048 tokens, 2.6 KB at 32,768) looped inside a
  fence; everything after a continuation whose first line is a bare fence
  marker, with the carried text ending inside a fence (it may restart the
  block or close it, which cannot be told); a fence that a shorter run or the
  other character closed (it stays open, as in CommonMark); and a fence opened
  on a list item (it ends with the item in CommonMark; here at its bare
  marker, or the end of the reply). Not handled, so read as prose (a possible
  false cut): code indented four spaces or in a `<pre>` rather than fenced; a
  list item whose fence has an info string of two words (`- ```bash
  title=run.sh`, read as a mention of fences, so no fence opens); a log in a
  blockquote with no fence; a quoted fence whose content lines lack the `>`
  (cut at three copies, as before #340).
  *From:* #207, #321. *Where:*
  `sdk/agent/src/runtime/repetition.rs`. *Done when:* a recorded reply that
  loops one of those ways (an unbroken line, short lines, a fenced block, a
  straddle) exists as a fixture and a test stops it without a false positive on
  the repository's prose. Keep the next one a model loops (the fixtures are the
  shapes; swap in the reply).

## Left by the context window per engine epic (#218)

What the epic left that has no section of its own below (each ticket's
leftovers are in the sections named for them: #203, #206, #207, #208):

- **Per-engine thresholds need measurements.** The plan is still the plan of the limits alone (D9): it differs per engine only where a recorded measurement says it should. Ticket #209 moved to epic #230 with the cost facts it needs (`cached_tokens`, prefill speed). *From:* #218. *Done when:* every per-engine difference in `WindowPlan::compute` cites a recorded measurement.
- **The documented thinking rows are unverified.** See "Left by the other engines' thinking rows (#208)"; the live checks are epic #230.
- **The offload budget is an eighth of the window only for ASCII text.** `WindowPlan::offload_chars` is a character count derived from the estimator's bytes-per-token ratio, so a result of multi-byte characters just under it takes more than an eighth of a small window. *From:* #327 review. *Where:* `sdk/capabilities-core/src/budget.rs` (`offload_chars_for`). *Done when:* the cap follows the estimated tokens of the text, or a measurement says the gap does not matter.

## Left by the thinking cut-off (#206)

- **A nudged announcement is shown as part of the answer but is not in the
  recorded one.** A stall's announcement ("Let me read ...:") is kept in the
  history and stays on screen (and on ACP's and one-shot's text), but the run
  joins only a length-limit continuation to the answer (`continued_text`), so
  `FinalOutput` omits it. Either keep the announcement out of what a frontend
  shows as the answer (a thought/narration) or join it to the answer.
  *From:* #319 review. *Where:* `sdk/agent/src/runtime/finish.rs`. *Done when:*
  what a frontend shows as the answer equals the recorded answer for a stall
  nudge followed by an answer.
- **ACP sends a cut continuation's narration as one thought.** After a
  continuation cut for thinking and then ended `TurnIncomplete`, ACP joins the
  held pieces into one thought, where the TUI keeps the order it streamed them
  in (text, the cut's row, notice, text). Rare. *From:* #319 review. *Where:*
  `clients/acp/src/turn.rs` (`TurnIncomplete`, `Held::take_draft(None)`). *Done
  when:* ACP sends the narration pieces in streamed order.
- **A stream that breaks with an error leaves the request's input out of the
  turn's usage too.** A Chat Completions stream that errors mid-reply (the
  "stream broke mid-call: re-sent" path) never reaches its usage chunk, so that
  request's input is not counted; the fold #320 added for a cut (the corrected
  estimate when nothing reported the input) could cover an error after the
  first frame. *From:* #320 review. *Where:*
  `sdk/agent/src/runtime/iteration.rs`, `stream.rs`. *Done when:* a Chat
  Completions stream broken mid-reply adds the estimated input to the turn's
  usage once, and the re-send's own is counted as before.

## Left by the thinking setting (#203)

- **No way to omit the effort hint on an engine with no recorded off switch.**
  Before, the pseudo level `off` sent no `reasoning_effort` /
  `output_config.effort` on any engine; D5 removed it and `thinking off` is
  refused where the profile records no off switch, so an endpoint that rejects
  the hint (a non-reasoning model, an older Claude, a strict local server) has
  no in-app remedy but the person's own `extra_body` cannot remove it either.
  Revisit when the engine checks of epic #230 fill the profiles (an engine
  with a measured toggle gets the switch) or if a report shows it hurting.

## Left by announcing a detected engine (#325)

- **The startup reading's gauge report carries session `""`.** A TUI `--resume`
  whose `LoadSession` lands before detection finishes has its gauge reset to
  the no-history estimate by the report (`emit_context_usage("")`) until the
  next turn; the report now also comes for an engine that names no window
  (an unloaded Ollama, `mlx_lm`). Republish the gauge for the session last
  opened, not the id captured when the reading was scheduled. *From:* #325.
  *Where:* `sdk/agent/src/session.rs` (`LimitsReading`). *Done when:* a resumed
  session's gauge keeps its history after the report, with a test.

## Left by a provider with no effort levels (#326)

- **`/effort` and the Effort tab still treat such a provider as having a
  default.** ACP's `/effort` with no argument prints `current | low` and an
  empty list of levels; the TUI's validates the default against no levels
  (`Unknown effort ''`); the Effort tab says "no model yet" when a model is
  chosen but its provider has no levels, and hides the thinking group with it.
  Each should say the provider has no effort levels. *From:* #326. *Where:*
  `clients/acp/src/commands/handlers.rs`, `clients/cli/src/slash/permissions.rs`,
  `clients/cli/src/panels/settings.rs`. *Done when:* the three say it, with a
  test each.

## Left by the providers hardening (epic #249)

*From:* the epic's tickets (#250–#261, #265, #275, #278, #281, #284, #285, #287)
and their reviews. The security items stayed small on purpose: each is a
refinement, and none lets a repository or a stale process send a key anywhere.

- **A case-only rename (`Groq` to `groq`) on a real macOS Keychain is unchecked**
  (doubles cover a folding and a case-sensitive store). *From:* #260 review.
  *Done when:* run by hand on a throwaway service and recorded in `docs/design/tui.md`.

## Left by the bash timeout ticket (#397)

*From:* #397 (tool metadata, ticket 6). The timeout message gives the background
advice with `&` and a file that `read` reads, because `bash` has no job tool and
no streaming output. Both are wanted only if a model still gets stuck on a slow
command once the larger `timeout` and the advice are in front of it.

- **Background jobs as a `bash` feature.** A command that keeps running after
  its call returns, and a way to poll its status and output and to stop it,
  both as tool results. Today the shell can only be left to run with `&` and a
  file. *Where:* `capabilities/io/src/tools/bash.rs`, `state.rs` (`Inner::bash`
  waits for the child). *Done when:* a job starts, reports its state and its
  output so far, and is stopped by a call, with a test for each, and the
  timeout message names the job tool instead of `&`.
- **An idle-output timeout.** `bash` reads its output only at the end, so it
  cannot tell a stuck command from a slow one; a command that prints nothing for
  a long time is killed only when its whole timeout passes. *Where:* the same
  wait in `Inner::bash`. *Done when:* output is streamed as it arrives, and a
  command silent for a set time is killed with the output it printed so far.

## Left by the SGLang live check (#224)

- **SGLang's cached tokens are not measured.** The launch config has the radix cache
  off (it crashes on this hybrid model under MLX), so `cached_tokens` is never set.
  *Where:* a run with the cache on, or a CUDA build. *Done when:* `cached_tokens` and
  a whole-prompt count are recorded from a repeated request.

## Left by the review pane (#460, PR #474)

- **A command's output does not stream into the pane.** `capability-io`'s
  `bash` returns its output when the command ends and no agent event carries a
  part of it, so a running `Run` shows its command and says the output arrives
  at the end. *Where:* the same wait in `Inner::bash`, a tool progress event in
  the runtime, and `views/pane/steps.rs`. *Done when:* the pane shows the lines
  a running command has printed, as the Working board draws them, with a test
  that a line printed before the command ends is in the pane.
- **The commit message has no draft.** The dialog's message is a plain field; a
  draft from the aside agent (a second tool-less agent on the stateless path,
  from the turn's words and the diff) would cost a model call each time it opens.
  *Where:* `views/pane/commit.rs`. *Done when:* a draft fills the field once the
  dialog is open, can be edited or ignored, and is never sent without being
  seen.
- **The pane's tab and whether it was open are not kept between launches.**
  Its width is (#458: the left edge is dragged, and `app-state.json` keeps it);
  the tab and whether it was open come back only within the same window.
  *Where:* `views/pane/mod.rs` and `window_state.rs`. *Done when:* the tab and
  whether it was open come back on the next launch.
- **A revert or commit during a model turn is refused**, not queued: the
  buttons are disabled while a turn runs and ⌘⏎ says so. *Where:*
  `Workspace::pane_run_blocked`. *Done when:* the op is applied when the turn
  ends (`AgentOp` already waits for it), with a step that never joins the
  turn's own.

## Left by sessions and workspaces (#458, PR #477)

- **A session or a workspace cannot be closed.** Each open session keeps its
  agent until the app quits. *Where:* `Shell` (`views/shell.rs`) and
  `Fleet` (`fleet.rs`: stopping one agent needs the shared MCP and browser
  capabilities left alone). *Done when:* a session closes, its agent stops, and a
  running turn or a waiting question asks first.
- **A second workspace does not read its own `.lulu/config.yaml`.** An agent
  in a folder other than the one the app started in runs on the user's file
  alone (`Saver::config_in`), so another repository's config does not follow it.
  *Where:* a `config` loader that takes a folder, and `Fleet::start`. *Done
  when:* a session in a folder runs on that folder's project config, with the
  notices the TUI gives for what it refuses.
- **The system's notification buttons are pressed by hand only.** The bundle
  posts a question's notification with Allow once, Deny and Open, and the
  headless tests press the same buttons through gpui's test platform; the
  permission prompt and the banner belong to macOS, which a test reaches only
  through Accessibility access (CONTRIBUTING's manual script). The script
  has not yet been run by a person: the session that built the bundle had no
  screen and no Accessibility access. Seen so far: from a sealed bundle macOS
  shows its permission prompt and takes the question's notification into
  delivery; no button has answered a question. *From:* #494.
  *Where:* `clients/app/tests`. *Done when:* a test posts from the bundle and
  presses a button where macOS allows it.
- **The sidebar's ring does not turn**, and a search match is not marked in its
  quote. *Where:* `views/sidebar.rs`. *Done when:* the ring turns on the window's
  tick and the matched words are in `accent_soft`.

## Left by the Lulu app (epic #449)

What the app's tickets left that is not in the two lists above (the review
pane's and the sessions'). The app is macOS first; its screenshots, its dock
badge and its notifications are written against the Metal path.

- **Linux and Windows builds.** GPUI's Metal path is the mature one and the
  design assumed macOS. The app's `open`, `afplay` and dock-tile calls are
  macOS's, the screenshot tests run on macOS only, and `deny.toml` audits the
  two Apple targets and `x86_64-unknown-linux-gnu`, not Windows. *From:* epic
  #449, #451 (PR #468), #458 (PR #477). *Where:* `clients/app`, `deny.toml`'s
  `[graph]`, `THIRD-PARTY-NOTICES-lulu-app.md` (the union of the three
  audited platforms). *Done when:* `just clippy-app` and `just test-app` pass on
  Linux (the boards compared, or a Linux set of references) and on Windows, and
  the opener, the sound and the badge have a platform each.
- **Re-check the zbus advisories on 2026-11-18.** `deny.toml` ignores
  RUSTSEC-2026-0370 (`zvariant`), -0371 (`zbus_names`) and -0372
  (`zvariant_derive`): unmaintained, merged into zbus 6, reached through
  `secret-service` and `zbus-secret-service-keyring-store` (on zbus 5) from
  `credential-store` on Linux. *From:* #478 (PR #479). *Done when:* either
  crate releases on zbus 6 (bump it, drop the three ignores), or the date has
  come and the ignores are renewed with a reason.
- **The commit message has no draft** and **a command's output does not
  stream** are under the review pane (#460) above; **closing a session or a
  workspace** and **system notifications in an app bundle** are under the
  sessions (#458).
- **Images in the transcript are chips.** A pasted or dropped image is a
  thumbnail in the composer, and `[Image #N]` in the sent message; the
  transcript shows the words, not the picture. *From:* epic #449, #455 (PR
  #472). *Where:* `views/transcript/turn.rs` and the saved message's image
  parts. *Done when:* a sent image shows as a thumbnail in its turn, in a
  saved session too.
- **The `@` file picker is not in the app.** `@` types an `@`, Help marks it
  `not built yet`, and a dropped file becomes an `@path` mention. *From:* #455
  (PR #472). *Where:* the composer and a popover on the shell of
  `views/popover.rs`, with the TUI's rows. *Done when:* `@` opens the picker
  with the TUI's rows and a chosen file lands as a mention.
- **`/status`, `/clear`, `/copy` and `/skills` say they are not available.**
  The sidebar's Skills item is the same. The record of a session's writes is
  shown in the app by a footer and the Changes tab, not in a `/status` row
  (`frontends.md`). *From:* #461 (PR #470), #455 (PR #472). *Where:*
  `Act::built` in `keymap.rs` and `Workspace::run`. *Done when:* each opens a
  view or does its work, with the SDK's words (`agent::status_report`,
  `present`), and Help stops marking them.
- **Help marks keys the app has as `not built yet`.** `!`, `y a n` and `esc` in
  the question's context were built by #457 (PR #475) after #461 (PR #470) set
  `.pending()` on them in `BINDINGS`, and the Help reference shows the marks.
  (The Window › Close row's words and `Act::CloseTop`'s comment named only the
  palette and the window; they now name the real order, which needs no
  re-bless, since that row is below the reference's fold.) *Where:*
  `keymap.rs`, then `-- bless`. *Done when:* the three rows read like any built
  key and the Help references are re-blessed.
- **Settings: `esc` does not close it, and its size is kept only while the app
  runs.** A field has the keyboard, so `esc` leaves a field and `⌘W` closes the
  window; the size is not in `app-state.json`. *From:* #462 (PR #476). *Where:*
  `views/settings/mod.rs`, `window_state.rs`. *Done when:* `esc` closes it when
  no field is being edited and the size comes back on the next launch.
- **A revert is not told to the model, and the pane polls.** The model's next
  `edit` or `write` builds on content that is no longer there; and nothing
  signals that the record changed, so the app asks `AgentOp::WorkingSet`
  (which re-reads and re-diffs each file, up to 4 MiB) each time it needs it. A
  first-read base also makes a revert discard an editor change made between
  the session's `read` and its first write, and the revert's question offers
  "allow for this session". *From:* #459 (PR #465), #460 (PR #474). *Where:*
  `capabilities/io/src/changes.rs`, `AgentBundle::revert_change`. *Done when:*
  a revert adds a note to the next request, a change signal replaces the poll,
  and the pane says what a revert will discard before it asks.
- **Some SDK notice words still name terminal keys.** `ctrl+e to add one` in
  the model list and `/provider` in the key notices are the TUI's own, tested
  strings, shown as they are. *From:* #453 (PR #466). *Where:* `agent::model_ops`,
  `agent::boot_keys`. *Done when:* the words take the frontend's name for the
  action, with the TUI's goldens unchanged.
- **gpui and gpui-kit are held back by two pins.** `gpui-kit =0.6.1` and
  `gpui-component-macros =0.6.1` (0.6.6 does not compile with it), and the
  `tree-sitter` feature that colours diffs holds `capability-io`'s ast-grep at
  0.44 (tree-sitter 0.26) instead of 0.45. `TextView` also draws an inline code
  span in a wrapped paragraph wrongly (the word before it on a phantom line);
  the app styles inline code but does not work around the layout. *From:* #451
  (PR #468), #454 (PR #471). *Where:* the workspace manifest's comments.
  *Done when:* a gpui-kit release agrees with ast-grep on tree-sitter, the pins
  can float, and the inline-code paragraph renders in a board.
- **Not tested: the system appearance observer, and a typed message in a real
  window.** gpui has no way to raise the appearance event in a headless window
  (`follow_system` and `choose` are tested directly), the live-turn still is
  dark only because it chooses the Lulu home once per process, and the first
  turn typed by a person into the opened window was not done: the turn ran
  headless through the same window code against oMLX. *From:* #463 (PR #481),
  #451 (PR #468). *Done when:* a person has opened `just run-app` on a local
  provider, typed a turn, dropped a file, answered a question from the other
  session's notification and seen the badge.
- **A session opened from disk shows its turns as saved, without steps.** A
  session saves each turn as your message and its final answer only
  ([sessions.md](design/sessions.md)), so a replayed turn has no steps, thoughts
  or diffs, and its Changes come from the io record, not the transcript. *From:*
  #458 (PR #477). *Where:* `conversation.rs` (the replay) and what a session
  saves. *Done when:* a session saves what a turn did, or the app says a
  replayed turn is the saved words only.
- **The sidebar does not collapse to glyphs under 1180 px.** The first design
  drew it; the window can be 1100 px wide and keeps its 260 px sidebar (`⌘B`
  hides it). *From:* #451 (PR #468), #458 (PR #477). *Where:* `views/shell.rs`,
  `views/sidebar.rs`. *Done when:* a window under 1180 px shows the sidebar as
  its state icons, or the design drops the collapse.
- **Not built in the sidebar:** reordering, an unread count per workspace and
  a branch for a worktree (`.git` is a file there, which the workspace-context
  capability does not read either). *From:* #458 (PR #477). *Where:*
  `views/sidebar.rs`, `capability_workspace_context::git_branch`.

