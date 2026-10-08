# Backlog

What the finished roadmaps left behind, kept in one place so any of it can
be picked up later. A roadmap is a GitHub milestone, its tickets the plan;
this file stays. When an item is done, delete it here in the same PR. When a
milestone closes with something left behind, add it here.

Each item says where it came from, why it was left, where it lives, and how
to know it is fixed. `GUIDELINES.md` and the design docs (`docs/design/`)
remain the authority for how the code works today.

Last updated 2026-10-08, after the prompts roadmap (#165–#188 and its closing PR), the providers epic (#172) and its hardening (#249), and the context window per engine epic (#218).

## 1. Ready to build

Small, testable here with no network. They could make the next roadmap
on their own.

### Steps and their rows

- **After a deny with calls in parallel, rows read in the order they
  settled**, not the order they started. *From:* loose ends PR 1 (#152).
  *Where:* the TUI's step settling (`clients/cli/src/app/state/stream.rs`,
  `settled_calls`). *Done when:* a TUI test with two parallel calls and a
  deny draws them in start order.
- **ACP's meta for a call announced from its permission request counts
  from the announcement**, not from the call's start. *From:* loose ends
  PR 1 (#152). *Where:* `clients/acp/src/step.rs`. *Done when:* a protocol
  test shows the elapsed time from the `ToolStart`.
- **A `Done` or `TurnIncomplete` that lost a `ToolEnd` leaves a frozen
  `running` row.** Only an error, a stop or a disconnect settles running
  steps today. *From:* loose ends PR 1 (#152). *Where:*
  `clients/cli/src/events/agent_events.rs`; ACP's turn end in
  `clients/acp/src/turn.rs`. *Done when:* a test ending a turn with a step
  still running shows it settled, in both frontends.

### Compaction and the budget

- **A failed or unchanged in-turn summary is only a log line.** The person
  reads "Compacting the conversation to make room", then a refusal that
  still says "Run /compact". *From:* loose ends PR 2 (#153). *Where:*
  `sdk/agent/src/runtime/in_turn_compaction.rs` (the `warn!` on failure)
  and the refusal words in `sdk/agent/src/runtime/request_cycle.rs`.
  *Done when:* the refusal after a failed pass says it was tried, in
  `present`'s words, in every frontend.
- **Under a binding input limit the compaction trigger is the limit
  itself**, with no headroom fraction as on a plain window. *From:* loose
  ends PR 3 (#154). *Where:* `WindowPlan::compute`
  (`sdk/capabilities-core/src/budget.rs`), used by
  `capabilities/compaction/src/maintainer.rs`. *Done when:* a maintainer
  test with an input limit below the window trips before the limit.
- **"The carried conversation is the larger part" is measured unshed**, so
  a turn may spend its one in-turn summary where shedding alone would have
  freed most of the room. *From:* loose ends PR 4 (#155). *Where:*
  `carried_is_larger` in `sdk/agent/src/runtime/turn_history.rs`.
  *Done when:* it measures the shed copy the floor already builds, with a
  run-loop test.
- **An overflow retry spends an iteration against the turn's cap**, as the
  shed and truncation retries do. *From:* loose ends PR 5 (#157). *Where:*
  `sdk/agent/src/runtime/run_loop.rs`. *Done when:* a decision is recorded
  (count it or not) and every retry follows it.

### Sessions

- **A loaded session saved again records the folder `lulu acp` runs in**,
  so a later `session/load` replays its old diffs under that folder.
  *From:* loose ends PR 8 (#159). *Where:* `save_turn`
  (`sdk/agent/src/conversation.rs`) saves one `cwd` per session. *Done
  when:* each saved turn keeps the folder it ran in (a folder per message),
  and the ACP load test with two folders shows each diff under its own.
- **`/resume`'s `ctrl+d` can delete the session being loaded.** Only the
  current session counts as in use. It was so before #160. *From:* loose
  ends PR 9's review. *Where:* `delete_session` in
  `clients/cli/src/slash/session.rs` and `App::session_in_use`. *Done
  when:* deleting the loading session is refused like the active one, with
  a TUI test.
- **A failed load's queued messages lose their images when the input has
  text.** The text stays in the input's history (`↑`); the error says the
  images were dropped. *From:* loose ends PR 9 (#160). *Where:*
  `return_queued_messages` in `clients/cli/src/events/pending_reply/complete.rs`.
  *Done when:* the images survive, for example by keeping them with the
  history entry.

### `/model` and the settings sheets

Small; best done next to any `/model` work. *From:* engines PR 11.

- **A named engine with no base URL is not flagged** in the provider's
  details.
- **An open `Engine and limits` sheet keeps its title** after a config
  reload.
- **The knob row cannot say the window is below the training maximum.**
  No training maximum is carried beside an engine's window, so this needs
  that carried first.

### Provider keys (epic #172)

*From:* the named-providers and keyring work (#172).

- **A stale writer puts back another process's deletion.** A provider another
  process deleted or renamed away comes back (with its `base_url`, and no mark)
  when the saving document still holds it, most likely in a long-running `lulu
  acp`: additions are not recorded, so a deletion elsewhere cannot be told from
  a provider this process simply has. Every other setting is last-writer-wins (a
  model or a mode another process changed meanwhile is overwritten by the next
  save), and the TUI's watcher does not run while a turn streams, so an outside
  edit is seen after it. None of this can send a key anywhere: the keyring entry
  records the address the key was entered for (#281), so what is left costs a key
  that is not used until it is entered again. *From:* the writer's review rounds
  (#254, #275). *Where:* `save_config_to_path` documents what is and is not
  guaranteed (`sdk/config/src/loader/writer.rs`). *Done when:* the writer
  records additions too (or merges three ways, against the document it started
  from) and a two-writer test shows a deletion elsewhere stay deleted.
- **The external-edit reload reads the keyring on the event loop's await:**
  `events/config_reload.rs` hydrates keys (`hydrate_pair`) in `spawn_blocking`
  and awaits it, the freeze and the quit-hang the off-loop key write avoids.
  While a key write waits for a Keychain prompt the watcher is suspended, and
  the finish writes the in-memory global document over the settings an external
  edit made during a long prompt (the writer keeps the providers and marks
  another process saved, not its other settings).
- **A caught keyring panic restores the terminal:** the TUI's panic hook runs
  `restore_terminal()` before unwinding even for a panic a `catch_unwind` then
  handles (a key store that panics counts as a refusal, but raw mode goes off
  while the TUI keeps running). The tool-dispatch catch behaves the same.
- **Renaming and deleting a provider still call the OS keyring on the event
  loop** (the rename copies the key and reads it back, the deletion removes
  it): a Keychain prompt can block the UI there as it used to for a typed key.
  The key write and a creation's are off the loop (`KeyJob`); the same shape
  would carry these two.
- **Deleting a provider named `anthropic` or `openai`** removes its section,
  but the name still resolves afterwards (`anthropic` and `openai` keep working
  with no section), and a provider a project's `.lulu/config.yaml` declares comes
  back after it is deleted from the global file. Both follow from the
  "configured providers" rule; the delete question could say so.
- **A session's effort and thinking switch for a deleted provider** are not cleared: a provider
  added or renamed later under that name inherits the level the session chose for the
  old one (on the agent's side and the status bar's alike). A rename done in
  the providers form moves it (`ReloadConfig { renames }`); one done by editing
  the YAML by hand resets it to the saved default.
- **A reload skipped for a pending reply** ("Still waiting for…") leaves the
  TUI's config ahead of the agent's until the next reload; for a session that
  never chose an effort the status bar can show a default that differs from
  what the agent still sends. The same gap exists for any skipped config edit;
  re-queueing the skipped reload would close it.

### Prompts and requests

*From:* the prompts roadmap. Measure with `just promptbench`.

- **A code-aware live stream filter.** `StreamFilter` matches raw text, so it
  drops a tag quoted in a code block and swallows the rest of a reply at an
  unclosed `<thinking>`, `<tool_call>` or `<function` mention; lulu's own turn
  markers (`TURN_MARKER_TAGS`) were left out of it for that reason. *From:* PR 7
  (#188). *Where:* `sdk/agent/src/stream_filter.rs`, used by
  `session/turn.rs` and `conversation.rs`'s `filter_text`. *Done when:* a
  marker or tag inside inline code or a fence passes through the stream, an
  unclosed mention takes nothing with it, and the markers are hidden on screen
  as the sanitizer removes them from the final answer.
- **The system suffix still changes mid-turn when a tool is loaded or a skill
  is added** (tool-search's discovery note, the skills index). *From:* PR 3
  (#168). *Where:* `capabilities/tool-search/src/lib.rs`,
  `capabilities/skills/src/capability.rs`. *Done when:* a run-loop test loads a
  tool mid-turn and the system message before the note is unchanged (the notes
  already come last, so only their own bytes move).
- **llama.cpp's own cache count is not read.** Its `timings.cache_n` is the
  count the OpenAI-standard field may not carry on every build. *From:* PR 1
  (#166). *Where:* `sdk/providers/src/openai/request.rs`
  (`cached_prompt_tokens`). *Done when:* a recorded llama.cpp stream
  (`docs/design/engines/llamacpp.md`) fills `Usage::cache_read_tokens`.
- **A prompt trial cannot see a small effect.** Two runs a task cannot tell
  whether a worked `edit` example helps (PR 6, #171). Counting failed `edit`
  calls per run from the session journal would be a far steadier signal than
  pass rate. *Where:* `clients/cli/tests/promptbench/`. *Done when:* the table
  has a column for failed edit calls, and the example is tried again on it.
- **A 9B reasoning model is cut off at the reply limit.** On Ornith 1.5 9B at
  `context_window` 24576, 8 of the 9 failed runs (3 of 4 on the pre-roadmap
  build, 5 of 5 on the final one) ended "the reply was cut off at the length
  limit twice": its reasoning outruns the reply budget
  (`WindowPlan::reply`, a fifth of the window; the reasoning reply is that
  reply plus a thinking allowance, #205). Nemotron, a 30B-A3B, hits it rarely.
  *From:* PR 8. *Where:* `sdk/capabilities-core/src/budget.rs`
  (`reasoning_reply`), the thinking effort setting. *Done when:* the bench's
  `edit` and `rename` tasks finish on the 9B at a stated window, by a larger
  reply, a lower reasoning effort, or a documented minimum window.
- **`text_search` has nine parameters**, the widest core schema. There is no
  evidence of malformed calls; the bench's per-request log would show them.
  *Where:* `capabilities/io/src/lib.rs` (`TextSearchArgs`). *Done when:* a
  bench shows bad calls, and a smaller core schema with the rest deferred
  beats it on the same bench.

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
| oMLX | `omlx.md` | 4 (1 answered in #141) |
| Ollama | `ollama.md` | 7 |
| LM Studio | `lmstudio.md` | 10 |
| llama.cpp server | `llamacpp.md` | 5 |
| mlx_lm.server | `mlx-lm.md` | 4 |
| vLLM | `vllm.md` | 6 |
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
    maps and AST search, web search (DuckDuckGo, Exa, Tavily) and fetch
    behind an SSRF gate, browser control, thinking and reasoning effort,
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

## Left by the other engines' thinking rows (#208)

- **Every documented thinking row waits for a live check.** llama.cpp,
  `mlx_lm` and `SGLang` are written from their specs and nothing was run;
  vLLM's and Ollama's `none`, LM Studio's Chat Completions control, and how
  these engines turn thinking off over Messages (Ollama's spec names `thinking`
  but not its values) are unstated. Epic
  #230 measures them and promotes (or corrects) each row. *From:* #208.
  *Where:* `sdk/providers/src/engine/profile.rs`. *Done when:* each row is
  *measured* or fixed, with the fixture recorded.

## Left by stopping a repeating reply (#207)

- **No real looping reply is kept (#321).** The watch reads a loop on one
  unbroken line, on short lines, inside a fenced block and across a
  length-limit continuation, but the tests pin those shapes with fixtures
  written by hand (`sdk/agent/src/runtime/tests/looping_replies/`), not with a
  reply a model produced; `~/.lulu/sessions` and the logs hold none (checked
  2026-10-08). Left on purpose: the watch is still off once a native tool call
  has begun in the stream (the call is the point of the reply, and a stream
  dropped mid-call leaves it half made); a call written as text inside inline
  code is read as a mention; a loop that straddles a continuation leaves the
  copies the shape allows in the carried text, ending where the length limit
  did (and the run's own history ends in an empty assistant message; the saved
  answer is the carried text); a fenced tool call that never closes keeps the
  watch off for the stream; and text the person asked to have repeated,
  said in full five times on one line, twelve times as a short line or a line
  and a blank, or three times as a block of prose, is cut like a loop. *From:* #207, #321. *Where:*
  `sdk/agent/src/runtime/repetition.rs`. *Done when:* a recorded reply that
  loops one of those ways exists as a fixture and a test stops it without a
  false positive on the repository's prose. Keep the next one a model loops
  (the fixtures are the shapes; swap in the reply).
- **The TUI's screen keeps the loop it showed.** The copies already drawn stay
  (the saved reply, `/copy`, one-shot's stdout and ACP's message end before the
  loop). *From:* #207. *Where:* `RepeatCut` in
  `clients/cli/src/events/agent_events.rs`. *Done when:* the TUI collapses the
  loop it showed into the notice, as it does a rejected draft.

## Left by the context window per engine epic (#218)

What the epic left that has no section of its own below (each ticket's
leftovers are in the sections named for them: #203, #206, #207, #208):

- **Per-engine thresholds need measurements.** The plan is still the plan of the limits alone (D9): it differs per engine only where a recorded measurement says it should. Ticket #209 moved to epic #230 with the cost facts it needs (`cached_tokens`, prefill speed). *From:* #218. *Done when:* every per-engine difference in `WindowPlan::compute` cites a recorded measurement.
- **The documented thinking rows are unverified.** See "Left by the other engines' thinking rows (#208)"; the live checks are epic #230.
- **The offload budget is an eighth of the window only for ASCII text.** `WindowPlan::offload_chars` is a character count derived from the estimator's bytes-per-token ratio, so a result of multi-byte characters just under it takes more than an eighth of a small window. *From:* #327 review. *Where:* `sdk/capabilities-core/src/budget.rs` (`offload_chars_for`). *Done when:* the cap follows the estimated tokens of the text, or a measurement says the gap does not matter.

## Left by the thinking cut-off (#206)

- **A draft split by a thought still shows its first piece as the answer.**
  (Landed with #319: ACP holds text, thoughts and notices as an ordered list and
  does not release text on a later thought or notice, the TUI's `reject_draft`
  looks past a live thought or notice to the printed text before it, and each
  has a test for text, thought, text, rejection. Left: the one-shot test, and
  the repeat-cut notice shape in the TUI and ACP.)
  Text, a thought, more text, then a rejection (a gate's, or a cut): ACP sends
  the first piece as a message once the second arrives, and the TUI leaves it
  when the first text is printed but the thought and the second text are still
  live (a reply with all of it printed, or none, is taken back whole);
  one-shot drops both. Hold an ordered list of segments in ACP and let the TUI
  see past a live thought to the printed text before it. The same goes for a
  repeat-cut notice with new text after it (a stall nudge after a cut reply)
  and then a rejection: ACP sends the first text as the answer, the TUI may
  take it back with the draft. *From:* #206 review. *Where:*
  `clients/acp/src/turn.rs` (`Held`), `clients/cli/src/app/state/stream.rs`
  (`reject_draft`). *Done when:* a test in each frontend scripts text, thought
  (or a repeat-cut notice), text, rejection and shows no message from the
  draft.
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

- **A project cannot forbid web search for itself.** The `enabled` switch of the
  three search backends is yours alone, in either value, so a repository whose
  owner does not want search gets a notice and search stays on. Keeping a
  project's `enabled: false` only when it switches off EVERY candidate of the
  slot would empty the slot and never select another. *From:* #287 review.
  *Where:* `keep_project_settings` and `SLOT_BACKENDS`
  (`sdk/config/src/loader/project_overrides.rs`), which needs the candidates
  grouped by slot. *Done when:* a project that switches off all three gets no
  search, one that switches off two is ignored with the notice, and the
  registration audit still keeps the grouping equal to the slots'.
- **The Exa client follows a redirect to any host.** `post_json` builds its own
  client with reqwest's default redirect policy and sends `x-api-key`, which
  reqwest keeps across hosts. It asks one fixed official URL, so the risk is
  low; the provider client refuses every redirect off the host (#283). *From:*
  #258 review. *Where:* `capabilities/web-search-core/src/lib.rs` (`post_json`),
  `same_host_redirects` in `sdk/providers/src/http/client.rs`. *Done when:* a
  loopback test with a cross-host redirect shows the key not sent, with the
  policy reused or moved to a shared place.
- **The Model tab says `No API key: ctrl+e to add one` for a key lulu will not
  use.** A key a project config took away, or one whose entry records another
  address, gets that generic line (and a keyless custom address a project
  changed has no note at all); the provider form's key row says why, and so does
  the notice at start. *From:* #265. *Where:* `spawn_models_fetch_within` in
  `clients/cli/src/panels/model.rs`, after `docs/design/tui.md`. *Done when:* the
  line names the reason, with a golden screen.
- **A rename onto a name that already holds a keyring entry overwrites it.** A
  stale or orphan entry under the new name is replaced by the copied key, which
  the model of #281 showed as a lost key (never a key sent anywhere). *From:*
  #281 review. *Where:* `clients/cli/src/panels/providers/form/rename.rs`.
  *Done when:* the rename refuses, or asks, when the target account holds an
  entry that is not this provider's, with a test over a store holding an orphan.
- **Rename's keyring handling has residuals.** The macOS Keychain's real
  behaviour for two names that differ only in case was not checked (the sequence
  is right for a case-folding and a case-sensitive store, tested with doubles);
  if the read of the old entry fails once after another process stored a newer
  key, the older session key is copied; and a project that restates a provider
  with the same values cannot be told from one that does not, so a rename is
  allowed and leaves the project's old-name section without a protocol (the
  project config then fails to load; no key leaks). *From:* #260 review.
  *Where:* the same file and `project_sets_provider` in
  `clients/cli/src/panels/providers/form/rename.rs`. *Done when:* the Keychain case is
  checked by hand on a throwaway service and recorded in `docs/design/tui.md`.
- **A save that times out may still land.** The writer's flush waits 2 s; a
  rename or a re-pointing whose save takes longer takes nothing back and says it
  may or may not have happened, because undoing a write that can still land would
  race it. The late write can also refill the client's settlement slot. #281
  makes the worst case a key that is refused, not one sent. *From:* #254, #260
  reviews. *Where:* `ConfigWriter` (`clients/cli/src/config_writer.rs`), the
  rustdoc of `save_config_to_path`. *Done when:* a settlement is guarded by a
  generation (or the flush answers with the write's own outcome), with a test
  over `ConfigWriter::stalled`.
- **The reload baseline has windows left.** Each is microseconds wide and only
  for a writer that does not take the lock. *From:* #275 review. (1) The save
  takes the file's time (`merged_over`) before it parses the file and `written()`
  after the rename, not from the temp file before it, so another writer's save in
  between looks like ours (`sdk/config/src/loader/writer.rs`). (2) Comparing
  `(mtime, inode)` instead of the time alone would tell a write in the same clock
  tick from ours (`Writes` in `clients/cli/src/config_writer.rs`). (3) A save whose
  time could not be read (`written()` is `None`) sets the baseline to `None`
  instead of keeping the old one (`record_config_mtime`,
  `clients/cli/src/app/state.rs`). *Done when:* a test for each with fixed times.
- **`persist_config` can run while a watcher-started reload is pending**, and the
  reload's commit then replaces the live documents with ones read before our save
  (it was so before #275). *Where:* `clients/cli/src/events/config_reload.rs` and
  `App::persist_config`. *Done when:* a test saves between a reload's start and
  its commit and the setting survives.
- **The `settled` field's doc is stale.** `ConfigWriter::settled` is documented
  as the keyring marks of the last write (`None` after a failed one), but it also
  carries the writes record the watcher's baseline takes, each taken once. *From:*
  #275 review. *Where:* `clients/cli/src/config_writer.rs`. *Done when:* the doc
  says what the struct holds.

